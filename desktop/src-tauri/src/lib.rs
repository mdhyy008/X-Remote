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
mod settings;
mod sysstat;
mod wallpaper;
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
    LocalInfo {
        name: settings::machine_name(),
        ips: settings::local_ipv4(),
        ipv6: if s.ipv6 {
            settings::local_ipv6()
        } else {
            Vec::new()
        },
        port: state.running_port.load(Ordering::Relaxed),
        password: s.password,
        host_running: state.host_running.load(Ordering::Relaxed),
        controlling: host::active_sessions() > 0,
        otp: s.otp,
        auth_mode: s.auth_mode,
    }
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
fn fs_download_begin(name: String) -> Result<String, String> {
    let dir = settings::data_dir().join("downloads");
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
fn fs_download_dir_begin(name: String) -> Result<String, String> {
    let dir = settings::data_dir().join("downloads");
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
fn fs_download_end(path: String) {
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

fn build_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "显示主界面", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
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
            reply_connection,
            read_clipboard_text,
            write_clipboard_text,
            clipboard_files,
            open_url,
            local_file_meta,
            local_read_chunk,
            local_collect_tree,
            probe_devices,
            fs_download_begin,
            fs_download_dir_begin,
            fs_download_save,
            fs_download_chunk,
            fs_download_end,
            system_stats,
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
