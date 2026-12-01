mod autostart;
mod capture;
mod clipboard;
mod conpty;
mod discovery;
mod host;
mod hevc;
mod input;
mod monitors;
mod protocol;
mod relay;
mod settings;
mod sysstat;
mod wallpaper;
mod web;
mod winapi;

use discovery::{DiscoveryState, Peer};
use protocol::normalize_preset;
use serde::Serialize;
use settings::Settings;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager};

pub struct AppState {
    settings: Arc<RwLock<Settings>>,
    discovery: Arc<DiscoveryState>,
    host_running: Arc<AtomicBool>,
    running_port: Arc<AtomicU16>,
    running_ipv6: Arc<AtomicBool>,
    shutdown: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalInfo {
    name: String,
    ips: Vec<String>,
    ipv6: Vec<String>,
    port: u16,
    password: String,
    host_running: bool,
    controlling: bool,
    otp: String,
    auth_mode: String,
    web_url: String,
    relay_id: String,
    relay_state: String,
}

#[tauri::command]
fn get_settings(state: tauri::State<AppState>) -> Settings {
    state.settings.read().unwrap().clone()
}

#[tauri::command]
async fn save_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    settings: Settings,
) -> Result<Settings, String> {
    let mut next = settings;
    next.preset = normalize_preset(&next.preset);
    if next.port < 1024 {
        next.port = 41050;
    }
    if next.auth_mode == "otp" {
        // 运行时的一次性密码不落盘，保存其他设置时沿用当前值，避免每次保存都重置
        let existing = state
            .settings
            .read()
            .map(|s| s.otp.clone())
            .unwrap_or_default();
        next.otp = if existing.is_empty() {
            settings::new_otp()
        } else {
            existing
        };
    }
    // 前端保存设置时没有 recent 字段，沿用当前记录，避免被清空
    next.recent = state
        .settings
        .read()
        .map(|s| s.recent.clone())
        .unwrap_or_default();
    // 设备编码记忆、文件双栏模式与中继 ID 只由各自命令维护，设置页的旧草稿不能覆盖
    let (old_allow_web, old_token, old_codecs, old_file_dual, old_relay_id) = state
        .settings
        .read()
        .map(|s| {
            (
                s.allow_web,
                s.web_token.clone(),
                s.codecs.clone(),
                s.file_dual,
                s.relay_id.clone(),
            )
        })
        .unwrap_or((false, String::new(), Default::default(), false, String::new()));
    next.codecs = old_codecs;
    next.file_dual = old_file_dual;
    next.relay_id = old_relay_id;
    // 网页控制密钥：开启时(重新)生成，客户端传回的值一律忽略
    next.web_token = if next.allow_web && (!old_allow_web || old_token.is_empty()) {
        settings::new_web_token()
    } else {
        old_token
    };
    // 开关没变就不碰注册表，避免每次自动保存都起 reg 进程
    let autostart_changed = state
        .settings
        .read()
        .map(|s| s.autostart != next.autostart)
        .unwrap_or(true);
    settings::save(&next);
    state
        .discovery
        .locked
        .store(settings::needs_auth(&next), Ordering::Relaxed);
    state
        .discovery
        .blocked
        .store(next.block_discovery, Ordering::Relaxed);
    if autostart_changed {
        autostart::set(next.autostart);
    }
    *state.settings.write().unwrap() = next.clone();
    let _ = app.emit("settings-changed", &next);

    // 端口 / IPv6 变更要重启被控服务才会生效
    let port = next.port;
    let ipv6 = next.ipv6;
    if state.running_port.load(Ordering::Relaxed) != port
        || state.running_ipv6.load(Ordering::Relaxed) != ipv6
    {
        state.running_port.store(port, Ordering::Relaxed);
        state.running_ipv6.store(ipv6, Ordering::Relaxed);
        if let Some(tx) = state.shutdown.lock().unwrap().take() {
            let _ = tx.send(());
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        *state.shutdown.lock().unwrap() = Some(tx);
        let s = state.settings.clone();
        let r = state.host_running.clone();
        let a = app.clone();
        tauri::async_runtime::spawn(async move {
            // 等旧监听退出后再重绑端口，避免 address in use
            for _ in 0..100 {
                if !r.load(Ordering::Relaxed) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            host::run_server(a, port, ipv6, s, rx, r).await;
        });
    }

    Ok(next)
}

#[tauri::command]
fn get_local_info(state: tauri::State<AppState>) -> LocalInfo {
    let s = state.settings.read().unwrap().clone();
    let ips = settings::local_ipv4();
    let host_running = state.host_running.load(Ordering::Relaxed);
    let port = state.running_port.load(Ordering::Relaxed);
    let web_url = if s.allow_web && host_running && !s.web_token.is_empty() {
        ips.first()
            .map(|ip| format!("http://{ip}:{port}/?k={}", s.web_token))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let relay_state = match relay::state() {
        relay::STATE_CONNECTING => "connecting",
        relay::STATE_ONLINE => "online",
        _ => "off",
    };
    LocalInfo {
        name: settings::machine_name(),
        ips,
        ipv6: if s.ipv6 {
            settings::local_ipv6()
        } else {
            Vec::new()
        },
        port,
        password: s.password,
        host_running,
        controlling: host::active_sessions() > 0,
        otp: s.otp,
        auth_mode: s.auth_mode,
        web_url,
        relay_id: s.relay_id,
        relay_state: relay_state.to_string(),
    }
}

/// 记住文件管理上次使用的单双栏模式。
#[tauri::command]
fn set_file_dual(app: tauri::AppHandle, state: tauri::State<'_, AppState>, dual: bool) {
    let mut next = state.settings.read().unwrap().clone();
    next.file_dual = dual;
    settings::save(&next);
    *state.settings.write().unwrap() = next.clone();
    let _ = app.emit("settings-changed", &next);
}

/// 记住某台设备最后选择的编码方式，下次连接自动沿用。
#[tauri::command]
fn set_device_codec(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    url: String,
    codec: String,
) {
    let codec = protocol::normalize_codec(&codec);
    let mut next = state.settings.read().unwrap().clone();
    next.codecs.insert(url, codec);
    settings::save(&next);
    *state.settings.write().unwrap() = next.clone();
    let _ = app.emit("settings-changed", &next);
}

/// 拉取中继上的在线设备名单。
#[tauri::command]
async fn relay_devices(state: tauri::State<'_, AppState>) -> Result<Vec<relay::RelayDevice>, String> {
    let relay = state
        .settings
        .read()
        .map(|s| s.relay.clone())
        .unwrap_or_default();
    relay::fetch_devices(&relay).await
}

/// 主控端地址解析：9 位纯数字视为中继 ID，拼成中继的 /ws/client 地址；其余原样返回。
#[tauri::command]
fn resolve_target(state: tauri::State<AppState>, url: String) -> Result<String, String> {
    let trimmed = url.trim();
    if relay::is_relay_id(trimmed) {
        let id: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
        let relay = state
            .settings
            .read()
            .map(|s| s.relay.clone())
            .unwrap_or_default();
        let base = relay::normalize_relay(&relay).ok_or("未配置中继服务器")?;
        return Ok(format!("{base}/ws/client?id={id}"));
    }
    Ok(url)
}

#[tauri::command]
async fn remember_device(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    url: String,
    name: String,
    password: String,
    platform: Option<String>,
) -> Result<(), String> {
    if url.is_empty() {
        return Ok(());
    }
    let mut next = state.settings.read().unwrap().clone();
    let name = name.trim().to_string();
    let platform = platform
        .map(|p| p.trim().to_lowercase())
        .filter(|p| !p.is_empty())
        .or_else(|| {
            next.recent
                .iter()
                .find(|d| d.url == url)
                .map(|d| d.platform.clone())
                .filter(|p| !p.is_empty())
        })
        .unwrap_or_default();
    // 已打开的同类标签同步成这次成功的密码，避免下次点卡片又拿旧密码重连
    if let Ok(mut reg) = registry().lock() {
        for s in reg.iter_mut().filter(|s| s.url == url) {
            s.password = password.clone();
        }
    }
    next.recent.retain(|d| d.url != url);
    next.recent.insert(
        0,
        settings::RecentDevice {
            url,
            name,
            password,
            last: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            platform,
        },
    );
    next.recent.truncate(12);
    settings::save(&next);
    *state.settings.write().unwrap() = next.clone();
    let _ = app.emit("settings-changed", &next);
    Ok(())
}

/// 从「连接过的设备」里移除一台。
#[tauri::command]
fn forget_device(app: tauri::AppHandle, state: tauri::State<'_, AppState>, url: String) {
    let mut next = state.settings.read().unwrap().clone();
    next.recent.retain(|d| d.url != url);
    settings::save(&next);
    *state.settings.write().unwrap() = next.clone();
    let _ = app.emit("settings-changed", &next);
}

/// 重命名「连接过的设备」的显示名。
#[tauri::command]
fn rename_device(app: tauri::AppHandle, state: tauri::State<'_, AppState>, url: String, name: String) {
    let name = name.trim().to_string();
    if name.is_empty() {
        return;
    }
    let mut next = state.settings.read().unwrap().clone();
    if let Some(d) = next.recent.iter_mut().find(|d| d.url == url) {
        d.name = name;
    }
    settings::save(&next);
    *state.settings.write().unwrap() = next.clone();
    let _ = app.emit("settings-changed", &next);
}

/// 弹出系统文件夹选择框，返回所选目录；取消返回空。
#[tauri::command]
async fn pick_folder(title: String) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || unsafe {
        // SHBrowseForFolder 要求调用线程已初始化 COM，失败多为已初始化，忽略即可
        crate::winapi::CoInitializeEx(std::ptr::null_mut(), crate::winapi::COINIT_APARTMENTTHREADED);
        let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let mut name_buf = [0u16; 260];
        let mut bi = crate::winapi::BROWSEINFOW {
            hwndOwner: 0,
            pidlRoot: std::ptr::null_mut(),
            pszDisplayName: name_buf.as_mut_ptr(),
            lpszTitle: title_w.as_ptr(),
            ulFlags: crate::winapi::BIF_RETURNONLYFSDIRS | crate::winapi::BIF_NEWDIALOGSTYLE,
            lpfn: None,
            lParam: 0,
            iImage: 0,
        };
        let pidl = crate::winapi::SHBrowseForFolderW(&mut bi);
        let mut out = None;
        if !pidl.is_null() {
            let mut path_buf = [0u16; 260];
            if crate::winapi::SHGetPathFromIDListW(pidl, path_buf.as_mut_ptr()) != 0 {
                let s = String::from_utf16_lossy(&path_buf);
                let s = s.trim_end_matches('\0').to_string();
                if !s.is_empty() {
                    out = Some(s);
                }
            }
            crate::winapi::CoTaskMemFree(pidl);
        }
        crate::winapi::CoUninitialize();
        out
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
async fn discover() -> Vec<Peer> {
    let local: std::collections::HashSet<String> = settings::local_ipv4().into_iter().collect();
    tokio::task::spawn_blocking(move || discovery::scan(800))
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|p| !local.contains(&p.ip))
        .collect()
}

static SESSION_SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionTarget {
    id: u64,
    url: String,
    password: String,
    label: String,
    name: String,
    // screen | term | files
    kind: String,
    // 打开后先让主控端输入密码再连接
    ask_password: bool,
}

fn registry() -> &'static Mutex<Vec<SessionTarget>> {
    static REG: std::sync::OnceLock<Mutex<Vec<SessionTarget>>> = std::sync::OnceLock::new();
    REG.get_or_init(|| Mutex::new(Vec::new()))
}

async fn open_tab(
    app: tauri::AppHandle,
    url: String,
    password: String,
    label: String,
    name: String,
    kind: &str,
    ask_password: bool,
) -> Result<(), String> {
    // 同一设备同类标签已打开 → 有新密码就更新并让该标签重连，否则只聚焦
    if let Some(existing) = registry()
        .lock()
        .unwrap()
        .iter()
        .find(|s| s.url == url && s.kind == kind)
        .cloned()
    {
        let password_changed = !password.is_empty() && password != existing.password;
        let list = if password_changed {
            let mut reg = registry().lock().unwrap();
            if let Some(s) = reg.iter_mut().find(|s| s.id == existing.id) {
                s.password = password.clone();
            }
            Some(reg.clone())
        } else {
            None
        };
        if let Some(win) = app.get_webview_window("control") {
            match list {
                Some(l) => {
                    let _ = win.emit("sessions-changed", &l);
                }
                None => {
                    let _ = win.emit("focus-session", existing.id);
                }
            }
            let _ = win.set_focus();
        }
        return Ok(());
    }

    let id = SESSION_SEQ.fetch_add(1, Ordering::Relaxed) as u64;
    let entry = SessionTarget {
        id,
        url: url.clone(),
        password,
        label: label.clone(),
        name,
        kind: kind.to_string(),
        ask_password,
    };

    // 控制窗口已存在 → 追加标签并聚焦
    if let Some(win) = app.get_webview_window("control") {
        let list = {
            let mut reg = registry().lock().unwrap();
            reg.push(entry);
            reg.clone()
        };
        eprintln!("[session] 追加标签 {id} ({kind}) -> {url}");
        let _ = win.emit("sessions-changed", &list);
        // 新开的标签（如文件管理 / 终端）直接切换到前台
        let _ = win.emit("focus-session", id);
        let _ = win.set_focus();
        return Ok(());
    }

    // 否则创建控制窗口，注入初始会话列表
    let list = {
        let mut reg = registry().lock().unwrap();
        reg.push(entry);
        reg.clone()
    };
    let json = serde_json::to_string(&list).unwrap_or_else(|_| "[]".into());
    let script = format!("window.__IS_CONTROL__ = true; window.__XREMOTE_SESSIONS__ = {json};");
    let title = if label.is_empty() {
        "X远控".to_string()
    } else {
        label.clone()
    };
    eprintln!("[session] 打开控制窗口 ({kind}) -> {url}");
    let win =
        tauri::WebviewWindowBuilder::new(&app, "control", tauri::WebviewUrl::App("index.html".into()))
            .title(title)
            .inner_size(1280.0, 800.0)
            .center()
            .decorations(false)
            .shadow(true)
            .initialization_script(script)
            .browser_accelerator_keys(false)
            .visible(true)
            .focused(true)
            .build()
            .map_err(|e| {
                eprintln!("[session] 创建控制窗口失败: {e}");
                e.to_string()
            })?;
    win.on_window_event(|event| {
        if let tauri::WindowEvent::Destroyed = event {
            if let Ok(mut reg) = registry().lock() {
                reg.clear();
            }
        }
    });
    Ok(())
}

#[tauri::command]
async fn open_session(
    app: tauri::AppHandle,
    url: String,
    password: String,
    label: String,
    name: String,
    ask_password: Option<bool>,
) -> Result<(), String> {
    open_tab(app, url, password, label, name, "screen", ask_password.unwrap_or(false)).await
}

#[tauri::command]
async fn open_terminal(
    app: tauri::AppHandle,
    url: String,
    password: String,
    label: String,
    name: String,
    ask_password: Option<bool>,
) -> Result<(), String> {
    open_tab(app, url, password, label, name, "term", ask_password.unwrap_or(false)).await
}

#[tauri::command]
async fn open_files(
    app: tauri::AppHandle,
    url: String,
    password: String,
    label: String,
    name: String,
    ask_password: Option<bool>,
) -> Result<(), String> {
    open_tab(app, url, password, label, name, "files", ask_password.unwrap_or(false)).await
}

#[tauri::command]
async fn remove_session(app: tauri::AppHandle, id: u64) {
    let list = {
        let mut reg = registry().lock().unwrap();
        reg.retain(|s| s.id != id);
        reg.clone()
    };
    let Some(win) = app.get_webview_window("control") else {
        return;
    };
    if list.is_empty() {
        // 关掉最后一个标签时直接销毁窗口，跳过窗口关闭确认（用户已确认过）
        let _ = win.destroy();
    } else {
        let _ = win.emit("sessions-changed", &list);
    }
}

#[tauri::command]
async fn rename_session(app: tauri::AppHandle, id: u64, name: String) {
    let name = name.trim().to_string();
    if name.is_empty() {
        return;
    }
    let list = {
        let mut reg = registry().lock().unwrap();
        if let Some(s) = reg.iter_mut().find(|s| s.id == id) {
            s.label = name;
        }
        reg.clone()
    };
    if let Some(win) = app.get_webview_window("control") {
        let _ = win.emit("sessions-changed", &list);
    }
}

#[tauri::command]
fn reply_connection(id: u64, accept: bool) {
    host::resolve_confirm(id, accept);
}

#[tauri::command]
fn read_clipboard_text() -> String {
    crate::clipboard::get_text().unwrap_or_default()
}

#[tauri::command]
fn write_clipboard_text(text: String) {
    crate::clipboard::set_text(&text);
}

#[tauri::command]
fn clipboard_files() -> Vec<String> {
    crate::clipboard::get_files()
}

#[tauri::command]
fn open_url(url: String) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    let wide: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    let op: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        winapi::ShellExecuteW(
            0,
            op.as_ptr(),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1, // SW_SHOWNORMAL
        );
    }
}

const MANUAL_HTML: &str = include_str!("manual.html");
const BOOTSTRAP_CSS: &str = include_str!("bootstrap.min.css");
const BOOTSTRAP_ICONS_CSS: &str = include_str!("bootstrap-icons.min.css");
const BOOTSTRAP_BUNDLE_JS: &str = include_str!("bootstrap.bundle.min.js");
const ICONS_WOFF2: &[u8] = include_bytes!("fonts/bootstrap-icons.woff2");
const MANUAL_MAIN_JPG: &[u8] = include_bytes!("manual_main.jpg");
const MANUAL_SETTINGS_JPG: &[u8] = include_bytes!("manual_settings.jpg");
const MANUAL_CONNECT_JPG: &[u8] = include_bytes!("manual_connect.jpg");
const MANUAL_SCREEN_JPG: &[u8] = include_bytes!("manual_screen.jpg");

#[tauri::command]
fn open_manual() -> Result<(), String> {
    let dir = settings::data_dir().join("manual");
    std::fs::create_dir_all(dir.join("fonts")).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("bootstrap.min.css"), BOOTSTRAP_CSS).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("bootstrap-icons.min.css"), BOOTSTRAP_ICONS_CSS)
        .map_err(|e| e.to_string())?;
    std::fs::write(dir.join("bootstrap.bundle.min.js"), BOOTSTRAP_BUNDLE_JS)
        .map_err(|e| e.to_string())?;
    std::fs::write(dir.join("fonts/bootstrap-icons.woff2"), ICONS_WOFF2)
        .map_err(|e| e.to_string())?;
    std::fs::write(dir.join("manual_main.jpg"), MANUAL_MAIN_JPG).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("manual_settings.jpg"), MANUAL_SETTINGS_JPG)
        .map_err(|e| e.to_string())?;
    std::fs::write(dir.join("manual_connect.jpg"), MANUAL_CONNECT_JPG)
        .map_err(|e| e.to_string())?;
    std::fs::write(dir.join("manual_screen.jpg"), MANUAL_SCREEN_JPG).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(dir.join("manual_main.png"));
    let _ = std::fs::remove_file(dir.join("manual_settings.png"));
    let index = dir.join("index.html");
    std::fs::write(&index, MANUAL_HTML).map_err(|e| e.to_string())?;
    let path = index.to_string_lossy().to_string();
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let op: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        winapi::ShellExecuteW(
            0,
            op.as_ptr(),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1, // SW_SHOWNORMAL
        );
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalFileMeta {
    name: String,
    size: u64,
    is_dir: bool,
}

#[tauri::command]
async fn local_file_meta(path: String) -> Result<LocalFileMeta, String> {
    let p = std::path::PathBuf::from(&path);
    let meta = std::fs::metadata(&p).map_err(|e| e.to_string())?;
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    Ok(LocalFileMeta {
        name,
        size: meta.len(),
        is_dir: meta.is_dir(),
    })
}

#[tauri::command]
async fn local_read_chunk(path: String, offset: u64, len: u32) -> Result<String, String> {
    use base64::Engine as _;
    use std::io::{Read, Seek, SeekFrom};
    let data = tauri::async_runtime::spawn_blocking(move || -> std::io::Result<Vec<u8>> {
        let mut f = std::fs::File::open(&path)?;
        f.seek(SeekFrom::Start(offset))?;
        let mut buf = vec![0u8; len as usize];
        let mut filled = 0usize;
        while filled < buf.len() {
            let n = f.read(&mut buf[filled..])?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        buf.truncate(filled);
        Ok(buf)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    Ok(base64::engine::general_purpose::STANDARD.encode(data))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalTreeFile {
    path: String,
    rel: String,
    size: u64,
}

#[derive(Serialize)]
struct LocalTree {
    // 相对传入目录的路径，根为 "."
    dirs: Vec<String>,
    files: Vec<LocalTreeFile>,
}

fn collect_tree(root: &std::path::Path) -> std::io::Result<LocalTree> {
    if !root.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "不是文件夹",
        ));
    }
    fn walk(dir: &std::path::Path, rel: &str, tree: &mut LocalTree) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let child = if rel.is_empty() {
                name
            } else {
                format!("{rel}\\{name}")
            };
            if ft.is_dir() {
                tree.dirs.push(child.clone());
                walk(&entry.path(), &child, tree);
            } else if ft.is_file() {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                tree.files.push(LocalTreeFile {
                    path: entry.path().to_string_lossy().to_string(),
                    rel: child,
                    size,
                });
            }
        }
    }
    let mut tree = LocalTree {
        dirs: vec![".".to_string()],
        files: Vec::new(),
    };
    walk(root, "", &mut tree);
    Ok(tree)
}

#[tauri::command]
async fn local_collect_tree(path: String) -> Result<LocalTree, String> {
    tauri::async_runtime::spawn_blocking(move || collect_tree(std::path::Path::new(&path)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalDrive {
    path: String,
    name: String,
    letter: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalEntry {
    name: String,
    dir: bool,
    size: u64,
    mtime: u64,
}

/// 枚举本机盘符（带卷标），供左栏「我的电脑文件」使用。
#[tauri::command]
fn local_drives() -> Vec<LocalDrive> {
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
                String::from_utf16_lossy(&label).trim_end_matches('\0').to_string()
            } else {
                String::new()
            };
            let display = if name.is_empty() {
                format!("本地磁盘 ({letter}:)")
            } else {
                format!("{name} ({letter}:)")
            };
            out.push(LocalDrive {
                path: root,
                name: display,
                letter: letter.to_string(),
            });
        }
    }
    out
}

/// 常用目录（桌面/下载/文档/图片），本机与被控端共用。
pub(crate) fn user_quick_dirs() -> Vec<(String, String)> {
    let profile = std::env::var("USERPROFILE").unwrap_or_default();
    if profile.is_empty() {
        return Vec::new();
    }
    let base = std::path::Path::new(&profile);
    let candidates: [(&str, Vec<std::path::PathBuf>); 4] = [
        ("桌面", vec![base.join("Desktop"), base.join("OneDrive").join("Desktop")]),
        ("下载", vec![base.join("Downloads")]),
        ("文档", vec![base.join("Documents"), base.join("OneDrive").join("Documents")]),
        ("图片", vec![base.join("Pictures"), base.join("OneDrive").join("Pictures")]),
    ];
    let mut out = Vec::new();
    for (name, paths) in candidates {
        if let Some(p) = paths.into_iter().find(|p| p.is_dir()) {
            out.push((name.to_string(), p.to_string_lossy().to_string()));
        }
    }
    out
}

#[tauri::command]
fn local_quick_dirs() -> Vec<LocalDrive> {
    user_quick_dirs()
        .into_iter()
        .map(|(name, path)| LocalDrive {
            path,
            name,
            letter: String::new(),
        })
        .collect()
}

#[tauri::command]
async fn local_list(path: String) -> Result<Vec<LocalEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<LocalEntry>, String> {
        let entries = std::fs::read_dir(&path).map_err(|e| e.to_string())?;
        let mut items = Vec::new();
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
            items.push(LocalEntry { name, dir, size, mtime });
        }
        items.sort_by(|a, b| {
            b.dir.cmp(&a.dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(items)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn local_mkdir(path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        std::fs::create_dir_all(&path).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn local_delete(paths: Vec<String>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut errs = String::new();
        for p in &paths {
            let r = match std::fs::symlink_metadata(p) {
                Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
                _ => std::fs::remove_file(p),
            };
            if let Err(e) = r {
                if !errs.is_empty() {
                    errs.push('\n');
                }
                errs.push_str(&format!("{p}: {e}"));
            }
        }
        if errs.is_empty() {
            Ok(())
        } else {
            Err(errs)
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn local_rename(path: String, name: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let src = std::path::Path::new(&path);
        let dst = match src.parent() {
            Some(p) => p.join(&name),
            None => std::path::PathBuf::from(&name),
        };
        std::fs::rename(src, dst).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn parse_ws_addr(url: &str) -> Option<(String, u16)> {
    let u = url.trim();
    let (rest, default_port) = if let Some(r) = u.strip_prefix("ws://") {
        (r, 80u16)
    } else if let Some(r) = u.strip_prefix("wss://") {
        (r, 443u16)
    } else {
        return None;
    };
    let rest = rest.split('/').next()?;
    if let Some(bracketed) = rest.strip_prefix('[') {
        let end = bracketed.find(']')?;
        let host = bracketed[..end].to_string();
        let port = bracketed[end + 1..]
            .strip_prefix(':')
            .and_then(|p| p.parse().ok())
            .unwrap_or(default_port);
        return Some((host, port));
    }
    match rest.rsplit_once(':') {
        Some((host, port)) => Some((host.to_string(), port.parse().ok()?)),
        None => Some((rest.to_string(), default_port)),
    }
}

/// 并发探测设备端口是否可连接（TCP 握手，1.5 秒超时）。
#[tauri::command]
async fn probe_devices(urls: Vec<String>) -> Vec<bool> {
    futures_util::future::join_all(urls.into_iter().map(|u| async move {
        let Some((host, port)) = parse_ws_addr(&u) else {
            return false;
        };
        matches!(
            tokio::time::timeout(
                std::time::Duration::from_millis(1500),
                tokio::net::TcpStream::connect((host.as_str(), port)),
            )
            .await,
            Ok(Ok(_))
        )
    }))
    .await
}

/// 下载文件落在程序目录 data/downloads，重名自动加序号。
#[tauri::command]
fn fs_download_begin(name: String, dir: Option<String>) -> Result<String, String> {
    let dir = match dir {
        Some(d) if !d.trim().is_empty() => std::path::PathBuf::from(d),
        _ => settings::data_dir().join("downloads"),
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let safe = std::path::Path::new(&name)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "download".into());
    let mut path = dir.join(&safe);
    if path.exists() {
        let stem = std::path::Path::new(&safe)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let ext = std::path::Path::new(&safe)
            .extension()
            .map(|s| s.to_string_lossy().to_string());
        for i in 1..10000 {
            let candidate = match &ext {
                Some(e) => format!("{stem} ({i}).{e}"),
                None => format!("{stem} ({i})"),
            };
            let p = dir.join(candidate);
            if !p.exists() {
                path = p;
                break;
            }
        }
    }
    std::fs::File::create(&path).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

/// 下载整个文件夹：在 data/downloads 下建唯一目录并返回其绝对路径。
#[tauri::command]
fn fs_download_dir_begin(name: String, dir: Option<String>) -> Result<String, String> {
    let dir = match dir {
        Some(d) if !d.trim().is_empty() => std::path::PathBuf::from(d),
        _ => settings::data_dir().join("downloads"),
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let safe = name.trim().trim_end_matches([':', '\\', '/']).trim();
    let safe = if safe.is_empty() { "folder" } else { safe };
    let mut path = dir.join(safe);
    for i in 1..10000 {
        if !path.exists() {
            break;
        }
        path = dir.join(format!("{safe} ({i})"));
    }
    std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

/// 把远端相对路径落到本地下载目录，返回本地文件路径。
#[tauri::command]
fn fs_download_save(root: String, rel: String) -> Result<String, String> {
    let mut path = std::path::PathBuf::from(&root);
    for part in rel.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        let mut name: String = part
            .chars()
            .map(|c| {
                if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        let trimmed = name.trim_end_matches(['.', ' ']).to_string();
        name = if trimmed.is_empty() || trimmed == ".." {
            "_".into()
        } else {
            trimmed
        };
        path.push(name);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::File::create(&path).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
async fn fs_download_chunk(path: String, data: String) -> Result<(), String> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.as_bytes())
        .map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(&path)?;
        f.write_all(&bytes)?;
        f.flush()
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn fs_download_end(path: String, reveal: Option<bool>) {
    if !reveal.unwrap_or(true) {
        return;
    }
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("explorer")
        .arg(format!("/select,{path}"))
        .creation_flags(0x0800_0000)
        .spawn();
}

#[tauri::command]
fn system_stats() -> sysstat::SysStats {
    sysstat::sample()
}

#[tauri::command]
fn hide_to_tray(app: tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
}

#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    app.exit(0);
}

fn tray_connection_text(app: &tauri::AppHandle) -> String {
    let Some(state) = app.try_state::<AppState>() else {
        return String::new();
    };
    let s = state.settings.read().unwrap().clone();
    let port = state.running_port.load(Ordering::Relaxed);
    let ips = settings::local_ipv4();
    let mut lines: Vec<String> = Vec::new();
    if ips.is_empty() {
        lines.push("IP：未获取到".to_string());
    } else {
        for ip in ips {
            lines.push(format!("IP：{ip}"));
        }
    }
    lines.push(format!("端口：{port}"));
    match s.auth_mode.as_str() {
        "otp" if !s.otp.is_empty() => lines.push(format!("一次性密码：{}", s.otp)),
        "fixed" if !s.password.is_empty() => lines.push(format!("密码：{}", s.password)),
        "confirm" => lines.push("连接时需被控端确认".to_string()),
        _ => {}
    }
    if s.two_factor {
        lines.push("需二次验证".to_string());
    }
    lines.join("\n")
}

fn tray_message(text: &str, caption: &str) {
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let t = wide(text);
    let c = wide(caption);
    unsafe {
        winapi::MessageBoxW(0, t.as_ptr(), c.as_ptr(), 0x40);
    }
}

fn tray_web_url(app: &tauri::AppHandle) -> String {
    let Some(state) = app.try_state::<AppState>() else {
        return String::new();
    };
    let s = state.settings.read().unwrap().clone();
    let running = state.host_running.load(Ordering::Relaxed);
    let port = state.running_port.load(Ordering::Relaxed);
    if !s.allow_web || !running || s.web_token.is_empty() {
        return String::new();
    }
    match settings::local_ipv4().into_iter().next() {
        Some(ip) => format!("http://{ip}:{port}/?k={}", s.web_token),
        None => String::new(),
    }
}

fn build_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "显示主界面", true, None::<&str>)?;
    let copy_conn = MenuItem::with_id(app, "copy_conn", "复制连接信息", true, None::<&str>)?;
    let copy_relay = MenuItem::with_id(app, "copy_relay", "复制设备编码", true, None::<&str>)?;
    let copy_web = MenuItem::with_id(app, "copy_web", "复制网页控制地址", true, None::<&str>)?;
    let manual = MenuItem::with_id(app, "manual", "打开说明书", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[&show, &copy_conn, &copy_relay, &copy_web, &manual, &quit],
    )?;
    let icon = app.default_window_icon().cloned();
    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
            }
            "copy_conn" => {
                let text = tray_connection_text(app);
                if !text.is_empty() {
                    crate::clipboard::set_text(&text);
                }
            }
            "copy_relay" => {
                let id = app
                    .try_state::<AppState>()
                    .map(|st| st.settings.read().unwrap().relay_id.clone())
                    .unwrap_or_default();
                if relay::state() != relay::STATE_ONLINE || id.is_empty() {
                    tray_message("没有连接中继服务器", "X远控");
                } else {
                    crate::clipboard::set_text(&id);
                }
            }
            "copy_web" => {
                let url = tray_web_url(app);
                if !url.is_empty() {
                    crate::clipboard::set_text(&url);
                }
            }
            "manual" => {
                let _ = open_manual();
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
            }
        });
    if let Some(icon) = icon {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
}

/// 主窗口按物理像素在主显示器上居中，避免高 DPI 下坐标换算偏差。
fn center_on_primary(win: &tauri::WebviewWindow) {
    let Ok(Some(mon)) = win.primary_monitor() else {
        return;
    };
    let Ok(size) = win.outer_size() else {
        return;
    };
    let mp = mon.position();
    let ms = mon.size();
    let x = mp.x + (ms.width as i32 - size.width as i32) / 2;
    let y = mp.y + (ms.height as i32 - size.height as i32) / 2;
    let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    unsafe {
        winapi::SetProcessDpiAwarenessContext(winapi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let mut loaded = settings::load();
    if loaded.auth_mode == "otp" && loaded.otp.is_empty() {
        loaded.otp = settings::new_otp();
    }
    let settings_arc = Arc::new(RwLock::new(loaded.clone()));
    let discovery_state = Arc::new(DiscoveryState::new(
        loaded.port,
        settings::needs_auth(&loaded),
    ));
    discovery_state
        .blocked
        .store(loaded.block_discovery, Ordering::Relaxed);
    let host_running = Arc::new(AtomicBool::new(false));
    let running_port = Arc::new(AtomicU16::new(loaded.port));
    let running_ipv6 = Arc::new(AtomicBool::new(loaded.ipv6));
    let ipv6 = loaded.ipv6;
    let autostart_launch = std::env::args().skip(1).any(|a| a == "--autostart");

    let s_setup = settings_arc.clone();
    let d_setup = discovery_state.clone();
    let r_setup = host_running.clone();

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            get_local_info,
            discover,
            open_session,
            open_terminal,
            open_files,
            remove_session,
            rename_session,
            remember_device,
            relay_devices,
            resolve_target,
            reply_connection,
            read_clipboard_text,
            write_clipboard_text,
            clipboard_files,
            open_url,
            open_manual,
            local_file_meta,
            local_read_chunk,
            local_collect_tree,
            local_drives,
            local_quick_dirs,
            local_list,
            local_mkdir,
            local_delete,
            local_rename,
            probe_devices,
            fs_download_begin,
            fs_download_dir_begin,
            fs_download_save,
            fs_download_chunk,
            fs_download_end,
            system_stats,
            set_device_codec,
            set_file_dual,
            forget_device,
            rename_device,
            pick_folder,
            hide_to_tray,
            quit_app
        ])
        .setup(move |app| {
            app.manage(AppState {
                settings: s_setup.clone(),
                discovery: d_setup.clone(),
                host_running: r_setup.clone(),
                running_port,
                running_ipv6,
                shutdown: Mutex::new(None),
            });

            discovery::start_responder(d_setup.clone());
            host::cleanup_paste_dirs();
            relay::start(app.handle().clone(), s_setup.clone());

            let (tx, rx) = tokio::sync::oneshot::channel();
            {
                let s = s_setup.clone();
                let r = r_setup.clone();
                let app_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    host::run_server(app_handle, loaded.port, ipv6, s, rx, r).await;
                });
            }
            if let Some(state) = app.try_state::<AppState>() {
                *state.shutdown.lock().unwrap() = Some(tx);
            }

            autostart::set(loaded.autostart);

            build_tray(app.handle())?;

            if let Some(win) = app.get_webview_window("main") {
                center_on_primary(&win);
                if !autostart_launch {
                    let _ = win.show();
                }
                let w = win.clone();
                win.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = w.hide();
                    }
                });
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("运行 Tauri 应用失败");
}
