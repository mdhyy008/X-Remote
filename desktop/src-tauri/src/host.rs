use crate::capture::{Capturer, FrameEncoder};
use crate::input;
use crate::monitors;
use crate::protocol::{
    normalize_codec, normalize_preset, preset_params, supported_codecs, ClientMsg, InputEvent, TILE,
};
use crate::settings::{self, Settings};
use crate::wallpaper;
use crate::winapi::RECT;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

type WsWrite<S = TcpStream> =
    futures_util::stream::SplitSink<tokio_tungstenite::WebSocketStream<S>, Message>;
type WsRead<S = TcpStream> =
    futures_util::stream::SplitStream<tokio_tungstenite::WebSocketStream<S>>;

enum OutMsg {
    Frame(Vec<u8>),
    Text(String),
}

struct ConnState {
    monitor_id: u32,
    preset: String,
    codec: String,
}

static CONFIRM_SEQ: AtomicU64 = AtomicU64::new(1);

static ACTIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// 当前正在被控制的会话数。
pub fn active_sessions() -> usize {
    ACTIVE.load(Ordering::Relaxed)
}

fn pending() -> &'static Mutex<HashMap<u64, oneshot::Sender<bool>>> {
    static P: OnceLock<Mutex<HashMap<u64, oneshot::Sender<bool>>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 被控端用户对“是否接受连接”的选择。
pub fn resolve_confirm(id: u64, accept: bool) -> bool {
    if let Ok(mut m) = pending().lock() {
        if let Some(tx) = m.remove(&id) {
            let _ = tx.send(accept);
            return true;
        }
    }
    false
}

fn prompt_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// 独立的确认小窗：固定显示在屏幕右下角，不打扰被控端主窗口。
fn show_confirm(app: &AppHandle, id: u64, peer: &str) {
    if let Some(w) = app.get_webview_window("confirm") {
        let _ = w.emit("confirm-connection", json!({ "id": id, "peer": peer }));
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let data = json!({ "id": id, "peer": peer });
    let script = format!("window.__CONFIRM__ = {data};");
    let win = tauri::WebviewWindowBuilder::new(
        app,
        "confirm",
        tauri::WebviewUrl::App("index.html".into()),
    )
    .title("连接确认")
    .inner_size(340.0, 168.0)
    .resizable(false)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .initialization_script(&script)
    .visible(true)
    .focused(true)
    .build();
    let Ok(win) = win else {
        eprintln!("[host] 创建确认窗口失败");
        return;
    };
    if let Ok(Some(mon)) = app.primary_monitor() {
        let sf = mon.scale_factor();
        let area = mon.work_area();
        let margin = 16.0 * sf;
        let x = area.position.x as f64 + area.size.width as f64 - 340.0 * sf - margin;
        let y = area.position.y as f64 + area.size.height as f64 - 168.0 * sf - margin;
        let _ = win.set_position(tauri::PhysicalPosition::new(x as i32, y as i32));
    }
}

pub async fn run_server(
    app: AppHandle,
    port: u16,
    ipv6: bool,
    settings: Arc<RwLock<Settings>>,
    mut shutdown: oneshot::Receiver<()>,
    running: Arc<AtomicBool>,
) {
    let listener = match TcpListener::bind(("0.0.0.0", port)).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[host] 端口 {port} 绑定失败: {e}");
            running.store(false, Ordering::Relaxed);
            return;
        }
    };
    running.store(true, Ordering::Relaxed);
    eprintln!("[host] 被控服务监听 0.0.0.0:{port}");

    let hub = crate::web::Hub::start(settings.clone());

    if ipv6 {
        let v6_settings = settings.clone();
        let v6_app = app.clone();
        let v6_running = running.clone();
        let v6_hub = hub.clone();
        tokio::spawn(async move {
            match TcpListener::bind(("::", port)).await {
                Ok(l) => {
                    eprintln!("[host] 被控服务监听 [::]:{port}");
                    loop {
                        if !v6_running.load(Ordering::Relaxed) {
                            break;
                        }
                        match tokio::time::timeout(Duration::from_millis(500), l.accept()).await {
                            Ok(Ok((stream, _))) => {
                                let s = v6_settings.clone();
                                let a = v6_app.clone();
                                let h = v6_hub.clone();
                                tokio::spawn(async move {
                                    let _ = handle_conn(a, stream, s, h).await;
                                });
                            }
                            Ok(Err(_)) => break,
                            Err(_) => continue,
                        }
                    }
                }
                Err(e) => eprintln!("[host] IPv6 端口 {port} 绑定失败: {e}"),
            }
        });
    }

    loop {
        tokio::select! {
            _ = &mut shutdown => break,
            accept = listener.accept() => {
                match accept {
                    Ok((stream, _)) => {
                        let s = settings.clone();
                        let a = app.clone();
                        let h = hub.clone();
                        tokio::spawn(async move {
                            let _ = handle_conn(a, stream, s, h).await;
                        });
                    }
                    Err(_) => break,
                }
            }
        }
    }
    hub.stop();
    running.store(false, Ordering::Relaxed);
}

fn error_json(msg: &str) -> String {
    json!({ "t": "error", "message": msg }).to_string()
}

async fn handle_conn(
    app: AppHandle,
    stream: TcpStream,
    settings: Arc<RwLock<Settings>>,
    hub: Arc<crate::web::Hub>,
) -> Result<(), ()> {
    // 同端口分流：网页控制的普通 HTTP 请求交给 web 模块；WebSocket 升级照常走原流程。
    // peek 不消费字节，tungstenite 后续握手不受影响。
    if let Some(head) = crate::web::peek_head(&stream, Duration::from_secs(2)).await {
        let text = String::from_utf8_lossy(&head).to_ascii_lowercase();
        let is_http_method = text.starts_with("get ") || text.starts_with("post ");
        let is_ws = text.contains("upgrade: websocket") || text.contains("upgrade:websocket");
        if is_http_method && !is_ws {
            let _ = crate::web::handle_http(stream, settings, hub).await;
            return Ok(());
        }
    }

    // 一次性密码的轮换在 serve_ws 中完成
    conn_main(app, stream, settings).await
}

async fn conn_main(
    app: AppHandle,
    stream: TcpStream,
    settings: Arc<RwLock<Settings>>,
) -> Result<(), ()> {
    let peer_text = stream
        .peer_addr()
        .map(|p| p.to_string())
        .unwrap_or_default();
    if !peer_text.is_empty() {
        eprintln!("[host] 新连接 {peer_text}");
    }
    let ws = match tokio_tungstenite::accept_async(stream).await {
        Ok(w) => w,
        Err(_) => return Err(()),
    };
    serve_ws(app, ws, peer_text, settings).await;
    Ok(())
}

/// 中继回拨连接也走这里：WebSocket 已建立，之后的会话流程与直连完全相同。
pub async fn serve_ws<S>(
    app: AppHandle,
    ws: tokio_tungstenite::WebSocketStream<S>,
    peer_text: String,
    settings: Arc<RwLock<Settings>>,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    // 一次性密码只有被成功用于连接之后才轮换，连接失败/握手异常都不动
    let used_otp = Arc::new(AtomicBool::new(false));
    let _ = conn_session(app.clone(), ws, peer_text, settings.clone(), used_otp.clone()).await;
    if used_otp.load(Ordering::Relaxed) {
        let rotated = {
            let mut s = settings.write().unwrap();
            if s.auth_mode == "otp" {
                s.otp = settings::new_otp();
                true
            } else {
                false
            }
        };
        if rotated {
            if let Ok(s) = settings.read() {
                let _ = app.emit("settings-changed", &*s);
            }
        }
    }
}

async fn conn_session<S>(
    app: AppHandle,
    ws: tokio_tungstenite::WebSocketStream<S>,
    peer_text: String,
    settings: Arc<RwLock<Settings>>,
    used_otp: Arc<AtomicBool>,
) -> Result<(), ()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut write, mut read) = ws.split();

    // 读取握手
    let mut password: Option<String> = None;
    let mut peer_name: Option<String> = None;
    let mut mode: Option<String> = None;
    if let Ok(Some(Ok(Message::Text(t)))) =
        tokio::time::timeout(Duration::from_secs(6), read.next()).await
    {
        if let Ok(ClientMsg::Hello {
            password: pw,
            name,
            mode: md,
        }) = serde_json::from_str::<ClientMsg>(t.as_str())
        {
            password = Some(pw.unwrap_or_default());
            peer_name = name;
            mode = md;
        }
    }
    let password = match password {
        Some(p) => p,
        None => {
            let _ = write.send(Message::Text(error_json("握手无效").into())).await;
            let _ = write.close().await;
            return Err(());
        }
    };

    let (auth_mode, fixed, two_factor) = {
        let mut s = settings.write().unwrap();
        if s.auth_mode == "otp" && s.otp.is_empty() {
            s.otp = settings::new_otp();
        }
        (s.auth_mode.clone(), s.password.clone(), s.two_factor)
    };

    let authorized = match auth_mode.as_str() {
        // 无密码：不校验密码，直接放行
        "none" => true,
        "otp" => {
            let otp = settings.read().map(|s| s.otp.clone()).unwrap_or_default();
            !otp.is_empty() && password == otp
        }
        "confirm" => {
            let id = CONFIRM_SEQ.fetch_add(1, Ordering::Relaxed);
            let (tx, rx) = oneshot::channel::<bool>();
            if let Ok(mut m) = pending().lock() {
                m.insert(id, tx);
            }
            // 优先显示对方设备名，拿不到才退回地址
            let display = peer_name
                .clone()
                .map(|n| n.trim().to_string())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| peer_text.clone());
            eprintln!("[host] 等待本机确认连接 {id} ({display})");
            let _ = write
                .send(Message::Text(json!({ "t": "waiting" }).to_string().into()))
                .await;
            show_confirm(&app, id, &display);
            match tokio::time::timeout(Duration::from_secs(60), rx).await {
                Ok(Ok(true)) => true,
                _ => {
                    if let Ok(mut m) = pending().lock() {
                        m.remove(&id);
                    }
                    let _ = app.emit_to("confirm", "confirm-cancelled", id);
                    let _ = write.send(Message::Text(error_json("已拒绝连接").into())).await;
                    let _ = write.close().await;
                    return Err(());
                }
            }
        }
        _ => fixed.is_empty() || password == fixed,
    };

    if !authorized {
        let _ = write.send(Message::Text(error_json("连接密码错误").into())).await;
        let _ = write.close().await;
        return Err(());
    }

    if auth_mode == "otp" {
        used_otp.store(true, Ordering::Relaxed);
    }

    // 双重认证验证码
    if two_factor {
        let code = settings::new_otp();
        eprintln!("[host] 双重认证验证码 {code}");
        prompt_main(&app);
        let _ = app.emit("two-factor-code", json!({ "code": code }));
        if write
            .send(Message::Text(json!({ "t": "needCode" }).to_string().into()))
            .await
            .is_err()
        {
            return Err(());
        }
        let mut input = String::new();
        if let Ok(Some(Ok(Message::Text(t)))) =
            tokio::time::timeout(Duration::from_secs(90), read.next()).await
        {
            if let Ok(ClientMsg::VerifyCode { code: c }) =
                serde_json::from_str::<ClientMsg>(t.as_str())
            {
                input = c;
            }
        }
        if input != code {
            let _ = write.send(Message::Text(error_json("验证码错误").into())).await;
            let _ = write.close().await;
            return Err(());
        }
    }

    // 终端 / 文件管理连接：独立会话，不推画面
    let mode = mode.unwrap_or_else(|| "screen".to_string());
    if mode == "term" || mode == "files" {
        let allowed = settings
            .read()
            .map(|s| {
                if mode == "term" {
                    s.allow_terminal
                } else {
                    s.allow_file_transfer
                }
            })
            .unwrap_or(false);
        if !allowed {
            let msg = if mode == "term" {
                "未允许远程终端"
            } else {
                "未允许文件管理"
            };
            let _ = write.send(Message::Text(error_json(msg).into())).await;
            let _ = write.close().await;
            return Err(());
        }
        let welcome = json!({
            "t": "welcome",
            "name": settings::machine_name(),
            "os": std::env::consts::OS,
            "monitors": [],
            "tile": TILE,
            "canDeflate": true,
            "preset": "balance",
        });
        if write
            .send(Message::Text(welcome.to_string().into()))
            .await
            .is_err()
        {
            return Err(());
        }
        ACTIVE.fetch_add(1, Ordering::Relaxed);
        let _ = app.emit("host-state-changed", ());
        let result = if mode == "term" {
            term_loop(write, read).await
        } else {
            files_loop(write, read, settings.clone()).await
        };
        ACTIVE.fetch_sub(1, Ordering::Relaxed);
        let _ = app.emit("host-state-changed", ());
        return result;
    }

    // 被控期间移除桌面壁纸，会话结束（含异常断开）恢复
    let remove_bg = settings
        .read()
        .map(|s| s.remove_wallpaper)
        .unwrap_or(false);
    let _wallpaper = if remove_bg {
        Some(wallpaper::guard())
    } else {
        None
    };

    let mons = monitors::list();
    let primary = mons.iter().find(|m| m.primary).map(|m| m.id).unwrap_or(0);
    let preset = settings
        .read()
        .map(|s| normalize_preset(&s.preset))
        .unwrap_or_else(|_| "balance".to_string());
    let welcome = json!({
        "t": "welcome",
        "name": settings::machine_name(),
        "os": std::env::consts::OS,
        "monitors": mons,
        "tile": TILE,
        "canDeflate": true,
        "preset": preset,
        "codec": "auto",
        "codecs": supported_codecs(),
    });
    if write
        .send(Message::Text(welcome.to_string().into()))
        .await
        .is_err()
    {
        return Err(());
    }

    // 连接建立：关掉确认/双重认证弹窗，被控端主窗口收进托盘
    ACTIVE.fetch_add(1, Ordering::Relaxed);
    let _ = app.emit_to("main", "connection-established", ());
    let _ = app.emit("host-state-changed", ());
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }

    let state = Arc::new(Mutex::new(ConnState {
        monitor_id: primary,
        preset,
        codec: "auto".to_string(),
    }));
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<OutMsg>();
    let stop = Arc::new(AtomicBool::new(false));

    // 抓屏线程（GDI 对象不跨线程）
    {
        let tx = out_tx.clone();
        let st = state.clone();
        let sp = stop.clone();
        std::thread::spawn(move || capture_loop(st, tx, sp));
    }

    // 剪贴板同步线程：允许时把本机剪贴板文本变化推给主控端
    {
        let tx = out_tx.clone();
        let sp = stop.clone();
        let st = settings.clone();
        std::thread::spawn(move || clipboard_loop(tx, sp, st));
    }

    // 下发任务
    let mut writer = write;
    let writer_task = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            let m = match msg {
                OutMsg::Frame(v) => Message::Binary(v.into()),
                OutMsg::Text(t) => Message::Text(t.into()),
            };
            if writer.send(m).await.is_err() {
                break;
            }
        }
        let _ = writer.close().await;
    });

    // 读取控制/输入
    let mut paste_uploads: HashMap<u64, std::fs::File> = HashMap::new();
    while let Some(msg) = read.next().await {
        match msg {
            Ok(Message::Text(t)) => {
                if let Ok(cm) = serde_json::from_str::<ClientMsg>(t.as_str()) {
                    match cm {
                        ClientMsg::Hello { .. } => {}
                        ClientMsg::SelectMonitor { id } => {
                            if let Ok(mut s) = state.lock() {
                                s.monitor_id = id;
                            }
                        }
                        ClientMsg::SetPreset { preset } => {
                            if let Ok(mut s) = state.lock() {
                                s.preset = normalize_preset(&preset);
                            }
                        }
                        ClientMsg::SetCodec { codec } => {
                            if let Ok(mut s) = state.lock() {
                                s.codec = normalize_codec(&codec);
                            }
                        }
                        ClientMsg::Input { ev } => {
                            let allow = settings
                                .read()
                                .map(|s| s.allow_input)
                                .unwrap_or(true);
                            if allow {
                                apply_input(ev);
                            }
                        }
                        ClientMsg::Ping { ts } => {
                            let _ = out_tx.send(OutMsg::Text(
                                json!({ "t": "pong", "ts": ts }).to_string(),
                            ));
                        }
                        ClientMsg::VerifyCode { .. } => {}
                        ClientMsg::Clipboard { text } => {
                            let allow = settings
                                .read()
                                .map(|s| s.allow_clipboard)
                                .unwrap_or(false);
                            if allow {
                                crate::clipboard::set_text(&text);
                            }
                        }
                        ClientMsg::PasteBegin { id } => {
                            let allow = settings
                                .read()
                                .map(|s| s.allow_file_paste)
                                .unwrap_or(false);
                            let msg = if allow {
                                let dir = unique_paste_dir();
                                match std::fs::create_dir_all(&dir) {
                                    Ok(_) => json!({ "t": "pasteDir", "id": id, "ok": true, "path": dir.to_string_lossy() }),
                                    Err(e) => json!({ "t": "pasteDir", "id": id, "ok": false, "message": e.to_string() }),
                                }
                            } else {
                                json!({ "t": "pasteDir", "id": id, "ok": false, "message": "未允许复制粘贴文件" })
                            };
                            let _ = out_tx.send(OutMsg::Text(msg.to_string()));
                        }
                        ClientMsg::PasteMkdir { paths } => {
                            let allow = settings
                                .read()
                                .map(|s| s.allow_file_paste)
                                .unwrap_or(false);
                            if allow {
                                let root = settings::data_dir().join("paste");
                                for p in &paths {
                                    if within_root(p, &root) {
                                        let _ = std::fs::create_dir_all(p);
                                    }
                                }
                            }
                        }
                        ClientMsg::PasteSetClipboard { paths } => {
                            let (allow, allow_input) = settings
                                .read()
                                .map(|s| (s.allow_file_paste, s.allow_input))
                                .unwrap_or((false, true));
                            if allow {
                                if crate::clipboard::set_files(&paths) {
                                    // 剪贴板设好后再模拟一次 Ctrl+V，让资源管理器把文件落到当前目录
                                    if allow_input {
                                        tokio::spawn(async move {
                                            tokio::time::sleep(Duration::from_millis(150)).await;
                                            input::key(0x1d, false, true);
                                            input::key(0x2f, false, true);
                                            tokio::time::sleep(Duration::from_millis(30)).await;
                                            input::key(0x2f, false, false);
                                            input::key(0x1d, false, false);
                                        });
                                    }
                                } else {
                                    let _ = out_tx.send(OutMsg::Text(
                                        json!({ "t": "notice", "message": "粘贴失败：无法写入剪贴板" })
                                            .to_string(),
                                    ));
                                }
                            }
                        }
                        ClientMsg::FsUploadStart { id, path } => {
                            let allow = settings
                                .read()
                                .map(|s| s.allow_file_paste)
                                .unwrap_or(false);
                            let root = settings::data_dir().join("paste");
                            let in_root = within_root(&path, &root);
                            let result = if allow && in_root {
                                let p = std::path::Path::new(&path);
                                let parent_ok = p
                                    .parent()
                                    .map(|d| std::fs::create_dir_all(d).is_ok())
                                    .unwrap_or(false);
                                if parent_ok {
                                    std::fs::File::create(p)
                                } else {
                                    Err(std::io::Error::new(
                                        std::io::ErrorKind::Other,
                                        "无法创建目标目录",
                                    ))
                                }
                            } else {
                                Err(std::io::Error::new(
                                    std::io::ErrorKind::PermissionDenied,
                                    "未允许复制粘贴文件",
                                ))
                            };
                            match result {
                                Ok(f) => {
                                    let _ = paste_uploads.insert(id, f);
                                    let _ = out_tx.send(OutMsg::Text(
                                        json!({ "t": "fsResult", "id": id, "ok": true, "kind": "uploadStart" }).to_string(),
                                    ));
                                }
                                Err(e) => {
                                    let _ = out_tx.send(OutMsg::Text(
                                        json!({ "t": "fsResult", "id": id, "ok": false, "kind": "uploadStart", "message": e.to_string() }).to_string(),
                                    ));
                                }
                            }
                        }
                        ClientMsg::FsUploadChunk { id, data } => {
                            use base64::Engine as _;
                            use std::io::Write as _;
                            if let Some(f) = paste_uploads.get_mut(&id) {
                                if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data.as_bytes()) {
                                    let _ = f.write_all(&bytes);
                                }
                            }
                        }
                        ClientMsg::FsUploadEnd { id } => {
                            use std::io::Write as _;
                            match paste_uploads.remove(&id) {
                                Some(mut f) => {
                                    let _ = f.flush();
                                    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
                                    let _ = out_tx.send(OutMsg::Text(
                                        json!({ "t": "fsUploadDone", "id": id, "ok": true, "message": "", "size": size }).to_string(),
                                    ));
                                }
                                None => {
                                    let _ = out_tx.send(OutMsg::Text(
                                        json!({ "t": "fsUploadDone", "id": id, "ok": false, "message": "上传会话不存在" }).to_string(),
                                    ));
                                }
                            }
                        }
                        ClientMsg::Exec { id, cmd } => {
                            let allow = settings
                                .read()
                                .map(|s| s.allow_terminal)
                                .unwrap_or(false);
                            let tx = out_tx.clone();
                            if allow {
                                tokio::spawn(async move {
                                    let (output, _) = run_cmd(&cmd).await;
                                    let _ = tx.send(OutMsg::Text(
                                        json!({ "t": "execResult", "id": id, "output": output })
                                            .to_string(),
                                    ));
                                });
                            } else {
                                let _ = tx.send(OutMsg::Text(
                                    json!({
                                        "t": "execResult",
                                        "id": id,
                                        "output": "未允许远程终端\r\n",
                                    })
                                    .to_string(),
                                ));
                            }
                        }
                        ClientMsg::Reboot => {
                            let allow = settings
                                .read()
                                .map(|s| s.allow_reboot)
                                .unwrap_or(false);
                            if allow {
                                let _ = out_tx.send(OutMsg::Text(
                                    json!({ "t": "reboot", "ok": true }).to_string(),
                                ));
                                tokio::spawn(async {
                                    tokio::time::sleep(Duration::from_millis(600)).await;
                                    let _ = tokio::process::Command::new("shutdown")
                                        .args(["/r", "/t", "3", "/f"])
                                        .creation_flags(0x0800_0000)
                                        .status()
                                        .await;
                                });
                            } else {
                                let _ = out_tx.send(OutMsg::Text(
                                    json!({ "t": "notice", "message": "未允许远程重启" })
                                        .to_string(),
                                ));
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    stop.store(true, Ordering::Relaxed);
    writer_task.abort();
    ACTIVE.fetch_sub(1, Ordering::Relaxed);
    let _ = app.emit("host-state-changed", ());
    Ok(())
}

/// 暂存通道只允许操作 data/paste 下的路径；拒绝含 `..` 的越界路径。
fn within_root(path: &str, root: &std::path::Path) -> bool {
    let p = std::path::Path::new(path);
    p.starts_with(root)
        && !p
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
}

fn unique_paste_dir() -> std::path::PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    settings::data_dir().join("paste").join(format!("{ts}-{n}"))
}

/// 清理一天前的粘贴暂存目录，避免长期堆积。
pub fn cleanup_paste_dirs() {
    let root = settings::data_dir().join("paste");
    let Ok(rd) = std::fs::read_dir(&root) else {
        return;
    };
    let Some(cutoff) = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(86400))
    else {
        return;
    };
    for e in rd.flatten() {
        let Ok(meta) = e.metadata() else { continue };
        let Ok(t) = meta.modified() else { continue };
        if t >= cutoff {
            continue;
        }
        let p = e.path();
        let _ = if meta.is_dir() {
            std::fs::remove_dir_all(&p)
        } else {
            std::fs::remove_file(&p)
        };
    }
}

fn clipboard_loop(
    tx: mpsc::UnboundedSender<OutMsg>,
    stop: Arc<AtomicBool>,
    settings: Arc<RwLock<Settings>>,
) {
    let mut last_seq = crate::clipboard::sequence();
    let mut last_text = String::new();
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(700));
        let enabled = settings
            .read()
            .map(|s| s.allow_clipboard)
            .unwrap_or(false);
        if !enabled {
            continue;
        }
        let seq = crate::clipboard::sequence();
        if seq == last_seq {
            continue;
        }
        last_seq = seq;
        if let Some(text) = crate::clipboard::get_text() {
            if !text.is_empty() && text != last_text {
                last_text = text.clone();
                let _ = tx.send(OutMsg::Text(
                    json!({ "t": "clipboard", "text": text }).to_string(),
                ));
            }
        }
    }
}

/// 交互终端会话：ConPTY 输出实时推给主控端，键盘输入写回伪终端。
async fn term_loop<S>(mut write: WsWrite<S>, mut read: WsRead<S>) -> Result<(), ()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    let pty = match crate::conpty::PtySession::spawn(out_tx) {
        Ok(p) => p,
        Err(e) => {
            let _ = write.send(Message::Text(error_json(&e).into())).await;
            let _ = write.close().await;
            return Err(());
        }
    };
    loop {
        tokio::select! {
            chunk = out_rx.recv() => {
                let Some(data) = chunk else { break };
                if write
                    .send(Message::Text(json!({ "t": "termData", "data": data }).to_string().into()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
            msg = read.next() => {
                match msg {
                    Some(Ok(Message::Text(t))) => {
                        if let Ok(cm) = serde_json::from_str::<ClientMsg>(t.as_str()) {
                            match cm {
                                ClientMsg::TermInput { data } => pty.write(&data),
                                ClientMsg::TermResize { cols, rows } => pty.resize(cols, rows),
                                ClientMsg::Ping { ts } => {
                                    let _ = write
                                        .send(Message::Text(
                                            json!({ "t": "pong", "ts": ts }).to_string().into(),
                                        ))
                                        .await;
                                }
                                _ => {}
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }
    let _ = write
        .send(Message::Text(json!({ "t": "termExit" }).to_string().into()))
        .await;
    let _ = write.close().await;
    drop(pty);
    Ok(())
}

/// 文件管理会话：盘符 / 目录浏览、分块下载、分块上传与增删改。
async fn files_loop<S>(
    mut write: WsWrite<S>,
    mut read: WsRead<S>,
    settings: Arc<RwLock<Settings>>,
) -> Result<(), ()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    use std::io::{Read as _, Write as _};
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine as _;

    const CHUNK: usize = 384 * 1024;
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let mut uploads: HashMap<u64, std::fs::File> = HashMap::new();

    loop {
        tokio::select! {
            out = rx.recv() => {
                let Some(text) = out else { break };
                if write.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
            msg = read.next() => {
                let t = match msg {
                    Some(Ok(Message::Text(t))) => t,
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(_)) => continue,
                };
                let Ok(cm) = serde_json::from_str::<ClientMsg>(t.as_str()) else { continue };
                match cm {
                    ClientMsg::FsDrives { id } => {
                        let allowed = settings.read().map(|s| s.allow_file_transfer).unwrap_or(false);
                        let drives: Vec<serde_json::Value> =
                            if allowed { list_drives() } else { Vec::new() };
                        let _ = tx.send(
                            json!({ "t": "fsResult", "id": id, "ok": allowed, "kind": "drives", "drives": drives, "message": if allowed { String::new() } else { "未允许文件管理".into() } })
                                .to_string(),
                        );
                    }
                    ClientMsg::FsQuick { id } => {
                        let allowed = settings.read().map(|s| s.allow_file_transfer).unwrap_or(false);
                        let dirs: Vec<_> = if allowed {
                            crate::user_quick_dirs()
                                .into_iter()
                                .map(|(name, path)| json!({ "path": path, "name": name, "letter": "" }))
                                .collect()
                        } else {
                            Vec::new()
                        };
                        let _ = tx.send(
                            json!({ "t": "fsResult", "id": id, "ok": true, "kind": "quick", "drives": dirs })
                                .to_string(),
                        );
                    }
                    ClientMsg::FsList { id, path } => {
                        let allowed = settings.read().map(|s| s.allow_file_transfer).unwrap_or(false);
                        if !allowed {
                            let _ = tx.send(
                                json!({ "t": "fsResult", "id": id, "ok": false, "kind": "list", "path": path, "entries": [], "message": "未允许文件管理" })
                                    .to_string(),
                            );
                            continue;
                        }
                        match list_dir(&path) {
                            Ok(entries) => {
                                let _ = tx.send(
                                    json!({ "t": "fsResult", "id": id, "ok": true, "kind": "list", "path": path, "entries": entries })
                                        .to_string(),
                                );
                            }
                            Err(e) => {
                                let _ = tx.send(
                                    json!({ "t": "fsResult", "id": id, "ok": false, "kind": "list", "path": path, "entries": [], "message": e })
                                        .to_string(),
                                );
                            }
                        }
                    }
                    ClientMsg::FsDownload { id, path } => {
                        let allowed = settings.read().map(|s| s.allow_file_transfer).unwrap_or(false);
                        if !allowed {
                            let _ = tx.send(
                                json!({ "t": "fsDone", "id": id, "ok": false, "message": "未允许文件管理", "size": 0 })
                                    .to_string(),
                            );
                            continue;
                        }
                        let tx2 = tx.clone();
                        tokio::task::spawn_blocking(move || {
                            let root = std::path::PathBuf::from(&path);
                            if root.is_dir() {
                                match walk_send_dir(&root, &root, id, &tx2) {
                                    Ok(total) => {
                                        let _ = tx2.send(
                                            json!({ "t": "fsDone", "id": id, "ok": true, "message": "", "size": total, "dir": true })
                                                .to_string(),
                                        );
                                    }
                                    Err(e) => {
                                        let _ = tx2.send(
                                            json!({ "t": "fsDone", "id": id, "ok": false, "message": e.to_string(), "size": 0, "dir": true })
                                                .to_string(),
                                        );
                                    }
                                }
                                return;
                            }
                            let result = std::fs::File::open(&path).and_then(|mut f| {
                                let total = f.metadata()?.len();
                                let mut buf = vec![0u8; CHUNK];
                                loop {
                                    let n = f.read(&mut buf)?;
                                    if n == 0 { break; }
                                    let data = B64.encode(&buf[..n]);
                                    if tx2.send(json!({ "t": "fsChunk", "id": id, "data": data }).to_string()).is_err() {
                                        return Ok(total);
                                    }
                                }
                                Ok(total)
                            });
                            match result {
                                Ok(size) => {
                                    let _ = tx2.send(
                                        json!({ "t": "fsDone", "id": id, "ok": true, "message": "", "size": size })
                                            .to_string(),
                                    );
                                }
                                Err(e) => {
                                    let _ = tx2.send(
                                        json!({ "t": "fsDone", "id": id, "ok": false, "message": e.to_string(), "size": 0 })
                                            .to_string(),
                                    );
                                }
                            }
                        });
                    }
                    ClientMsg::FsUploadStart { id, path } => {
                        let allowed = settings.read().map(|s| s.allow_file_transfer).unwrap_or(false);
                        let result = if allowed {
                            std::fs::File::create(&path)
                        } else {
                            Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "未允许文件管理"))
                        };
                        match result {
                            Ok(f) => {
                                uploads.insert(id, f);
                                let _ = tx.send(json!({ "t": "fsResult", "id": id, "ok": true, "kind": "uploadStart" }).to_string());
                            }
                            Err(e) => {
                                let _ = tx.send(
                                    json!({ "t": "fsResult", "id": id, "ok": false, "kind": "uploadStart", "message": e.to_string() })
                                        .to_string(),
                                );
                            }
                        }
                    }
                    ClientMsg::FsUploadChunk { id, data } => {
                        if let Some(f) = uploads.get_mut(&id) {
                            match B64.decode(data.as_bytes()) {
                                Ok(bytes) => {
                                    let _ = f.write_all(&bytes);
                                }
                                Err(e) => {
                                    uploads.remove(&id);
                                    let _ = tx.send(
                                        json!({ "t": "fsUploadDone", "id": id, "ok": false, "message": format!("数据损坏：{e}") })
                                            .to_string(),
                                    );
                                }
                            }
                        }
                    }
                    ClientMsg::FsUploadEnd { id } => {
                        match uploads.remove(&id) {
                            Some(mut f) => {
                                let _ = f.flush();
                                let size = f.metadata().map(|m| m.len()).unwrap_or(0);
                                let _ = tx.send(
                                    json!({ "t": "fsUploadDone", "id": id, "ok": true, "message": "", "size": size })
                                        .to_string(),
                                );
                            }
                            None => {
                                let _ = tx.send(
                                    json!({ "t": "fsUploadDone", "id": id, "ok": false, "message": "上传会话不存在" })
                                        .to_string(),
                                );
                            }
                        }
                    }
                    ClientMsg::FsMkdir { id, path } => {
                        let allowed = settings.read().map(|s| s.allow_file_transfer).unwrap_or(false);
                        let msg = if !allowed {
                            "未允许文件管理".to_string()
                        } else {
                            match std::fs::create_dir_all(&path) {
                                Ok(_) => String::new(),
                                Err(e) => e.to_string(),
                            }
                        };
                        let _ = tx.send(
                            json!({ "t": "fsResult", "id": id, "ok": msg.is_empty(), "kind": "op", "message": msg })
                                .to_string(),
                        );
                    }
                    ClientMsg::FsDelete { id, paths } => {
                        let allowed = settings.read().map(|s| s.allow_file_transfer).unwrap_or(false);
                        let mut err = String::new();
                        if !allowed {
                            err = "未允许文件管理".to_string();
                        } else {
                            for p in &paths {
                                let meta = std::fs::symlink_metadata(p);
                                let r = match meta {
                                    Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
                                    _ => std::fs::remove_file(p),
                                };
                                if let Err(e) = r {
                                    if !err.is_empty() { err.push('\n'); }
                                    err.push_str(&format!("{p}: {e}"));
                                }
                            }
                        }
                        let _ = tx.send(
                            json!({ "t": "fsResult", "id": id, "ok": err.is_empty(), "kind": "op", "message": err })
                                .to_string(),
                        );
                    }
                    ClientMsg::FsRename { id, path, name } => {
                        let allowed = settings.read().map(|s| s.allow_file_transfer).unwrap_or(false);
                        let msg = if !allowed {
                            "未允许文件管理".to_string()
                        } else {
                            let src = std::path::Path::new(&path);
                            let dst = match src.parent() {
                                Some(p) => p.join(&name),
                                None => std::path::PathBuf::from(&name),
                            };
                            match std::fs::rename(src, dst) {
                                Ok(_) => String::new(),
                                Err(e) => e.to_string(),
                            }
                        };
                        let _ = tx.send(
                            json!({ "t": "fsResult", "id": id, "ok": msg.is_empty(), "kind": "op", "message": msg })
                                .to_string(),
                        );
                    }
                    _ => {}
                }
            }
        }
    }
    uploads.clear();
    Ok(())
}

/// 枚举本机可用的盘符，带回卷标。
fn list_drives() -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    unsafe {
        let mask = crate::winapi::GetLogicalDrives();
        for i in 0..26u32 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = (b'A' + i as u8) as char;
            let root = format!("{letter}:\\");
            let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
            let mut label = [0u16; 64];
            let mut fs_name = [0u16; 32];
            let mut serial: u32 = 0;
            let mut maxlen: u32 = 0;
            let mut flags: u32 = 0;
            let ok = crate::winapi::GetVolumeInformationW(
                wide.as_ptr(),
                label.as_mut_ptr(),
                label.len() as u32,
                &mut serial,
                &mut maxlen,
                &mut flags,
                fs_name.as_mut_ptr(),
                fs_name.len() as u32,
            );
            let name = if ok != 0 {
                let s = String::from_utf16_lossy(&label);
                s.trim_end_matches('\0').to_string()
            } else {
                String::new()
            };
            let display = if name.is_empty() {
                format!("本地磁盘 ({letter}:)")
            } else {
                format!("{name} ({letter}:)")
            };
            out.push(json!({ "path": root, "name": display, "letter": letter.to_string() }));
        }
    }
    out
}

/// 列目录：文件夹在前，同类型按名称不区分大小写排序。
/// 单个文件：先发带相对路径的 fsFile，再分块发 fsChunk。
fn send_file_chunks(
    path: &std::path::Path,
    rel: &str,
    id: u64,
    tx: &mpsc::UnboundedSender<String>,
) -> std::io::Result<u64> {
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine as _;
    use std::io::Read as _;
    const CHUNK: usize = 384 * 1024;
    let mut f = std::fs::File::open(path)?;
    let size = f.metadata()?.len();
    if tx
        .send(json!({ "t": "fsFile", "id": id, "rel": rel }).to_string())
        .is_err()
    {
        return Ok(0);
    }
    let mut buf = vec![0u8; CHUNK];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let data = B64.encode(&buf[..n]);
        if tx
            .send(json!({ "t": "fsChunk", "id": id, "data": data }).to_string())
            .is_err()
        {
            return Ok(0);
        }
    }
    Ok(size)
}

/// 递归遍历目录并逐个文件发送，返回累计字节数。
fn walk_send_dir(
    root: &std::path::Path,
    dir: &std::path::Path,
    id: u64,
    tx: &mpsc::UnboundedSender<String>,
) -> std::io::Result<u64> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    let mut sent = 0u64;
    for ent in entries {
        let p = ent.path();
        let meta = match ent.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.is_dir() {
            if let Ok(n) = walk_send_dir(root, &p, id, tx) {
                sent += n;
            }
        } else if meta.is_file() {
            let rel = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            if let Ok(n) = send_file_chunks(&p, &rel, id, tx) {
                sent += n;
            }
        }
    }
    Ok(sent)
}

fn list_dir(path: &str) -> Result<Vec<serde_json::Value>, String> {
    let entries = std::fs::read_dir(path).map_err(|e| e.to_string())?;
    let mut items: Vec<serde_json::Value> = Vec::new();
    for ent in entries.flatten() {
        let name = ent.file_name().to_string_lossy().to_string();
        let meta = match ent.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let dir = meta.is_dir();
        let size = if dir { 0 } else { meta.len() };
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        items.push(json!({ "name": name, "dir": dir, "size": size, "mtime": mtime }));
    }
    items.sort_by(|a, b| {
        let ad = a["dir"].as_bool().unwrap_or(false);
        let bd = b["dir"].as_bool().unwrap_or(false);
        bd.cmp(&ad).then_with(|| {
            let an = a["name"].as_str().unwrap_or("").to_lowercase();
            let bn = b["name"].as_str().unwrap_or("").to_lowercase();
            an.cmp(&bn)
        })
    });
    Ok(items)
}

async fn run_cmd(cmd: &str) -> (String, bool) {
    use std::process::Stdio;
    let mut c = tokio::process::Command::new("cmd");
    c.args(["/C", cmd])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    c.creation_flags(0x0800_0000);
    match tokio::time::timeout(Duration::from_secs(30), c.output()).await {
        Ok(Ok(o)) => {
            let mut bytes = o.stdout;
            bytes.extend_from_slice(&o.stderr);
            let text = decode_output(&bytes);
            (truncate_output(text), o.status.success())
        }
        Ok(Err(e)) => (format!("执行失败：{e}"), false),
        Err(_) => ("执行超时（30 秒）".to_string(), false),
    }
}

fn decode_output(bytes: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    let (s, _, _) = encoding_rs::GBK.decode(bytes);
    s.into_owned()
}

fn truncate_output(mut s: String) -> String {
    const MAX: usize = 200_000;
    if s.len() > MAX {
        let mut end = MAX;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
        s.push_str("\r\n…（输出过长已截断）");
    }
    s
}

fn apply_input(ev: InputEvent) {
    match ev {
        InputEvent::Move { x, y } => input::set_cursor(x, y),
        InputEvent::Down { x, y, button } => input::mouse_button(x, y, button, true),
        InputEvent::Up { x, y, button } => input::mouse_button(x, y, button, false),
        InputEvent::Wheel { x, y, delta } => input::wheel(x, y, delta),
        InputEvent::Key { scan, extended, down } => input::key(scan, extended, down),
    }
}

fn capture_loop(
    state: Arc<Mutex<ConnState>>,
    tx: mpsc::UnboundedSender<OutMsg>,
    stop: Arc<AtomicBool>,
) {
    let mut cap = Capturer::new();
    let mut enc = FrameEncoder::new();
    let mut cached_id = u32::MAX;
    let mut cached: Option<monitors::MonitorInfo> = None;

    while !stop.load(Ordering::Relaxed) {
        let (mid, preset, codec) = {
            let s = state.lock().unwrap();
            (s.monitor_id, s.preset.clone(), s.codec.clone())
        };
        let (max_w, fps, q, soft) = preset_params(&preset);
        if mid != cached_id {
            cached = monitors::rect_of(mid);
            cached_id = mid;
            enc.reset();
        }
        let start = Instant::now();
        match cached.as_ref() {
            Some(mon) => {
                let rect = RECT {
                    left: mon.x,
                    top: mon.y,
                    right: mon.x + mon.w,
                    bottom: mon.y + mon.h,
                };
                if let Some((w, h, buf)) = cap.capture(rect, max_w) {
                    let frame = enc.encode(buf, w, h, q, fps, true, soft, &codec);
                    if !frame.is_empty() && tx.send(OutMsg::Frame(frame)).is_err() {
                        break;
                    }
                }
            }
            None => {
                std::thread::sleep(Duration::from_millis(150));
                cached_id = u32::MAX;
                continue;
            }
        }
        let target = Duration::from_millis(1000 / fps.max(1) as u64);
        let el = start.elapsed();
        if el < target {
            std::thread::sleep(target - el);
        }
    }
}
