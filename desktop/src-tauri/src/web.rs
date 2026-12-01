// 浏览器网页控制：同端口 HTTP 服务（MJPEG 画面 + 输入注入）。
// 访问密钥随 URL 携带（?k=），与被控端口共用，按请求头分流（见 host.rs）。
use crate::capture::{encode_bgra_jpeg, Capturer};
use crate::input;
use crate::protocol::{normalize_preset, preset_params};
use crate::settings::Settings;
use crate::winapi;
use serde_json::Value;
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const PAGE: &str = include_str!("web_page.html");
const MAX_HEAD: usize = 16 * 1024;
const MAX_BODY: usize = 64 * 1024;

pub struct Hub {
    latest: Mutex<Option<Arc<Vec<u8>>>>,
    version: AtomicU64,
    // 当前画面在屏幕坐标系中的矩形 (x, y, w, h)
    rect: Mutex<Option<(i32, i32, i32, i32)>>,
    subs: AtomicUsize,
    stop: AtomicBool,
    // 网页端选择的画质与显示器；空/None 表示默认
    preset: Mutex<String>,
    monitor: Mutex<Option<u32>>,
    // 滚动统计（帧率 / 码率 / 分辨率），供网页监测面板读取
    stats: Mutex<StatSample>,
}

struct StatSample {
    frames: u64,
    bytes: u64,
    at: Instant,
    fps: u32,
    kbps: u32,
    w: u16,
    h: u16,
}

impl Hub {
    pub fn start(settings: Arc<RwLock<Settings>>) -> Arc<Hub> {
        let hub = Arc::new(Hub {
            latest: Mutex::new(None),
            version: AtomicU64::new(0),
            rect: Mutex::new(None),
            subs: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
            preset: Mutex::new("hd".to_string()),
            monitor: Mutex::new(None),
            stats: Mutex::new(StatSample {
                frames: 0,
                bytes: 0,
                at: Instant::now(),
                fps: 0,
                kbps: 0,
                w: 0,
                h: 0,
            }),
        });
        let h = hub.clone();
        std::thread::spawn(move || capture_thread(h, settings));
        hub
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct SubGuard(Arc<Hub>);

impl SubGuard {
    fn new(hub: &Arc<Hub>) -> SubGuard {
        hub.subs.fetch_add(1, Ordering::Relaxed);
        SubGuard(hub.clone())
    }
}

impl Drop for SubGuard {
    fn drop(&mut self) {
        self.0.subs.fetch_sub(1, Ordering::Relaxed);
    }
}

/// 无观众或开关关闭时休眠，抓屏线程常驻但零消耗。
fn capture_thread(hub: Arc<Hub>, settings: Arc<RwLock<Settings>>) {
    let mut cap = Capturer::new();
    let mut fails = 0u32;
    let mut mon: Option<crate::monitors::MonitorInfo> = None;
    let mut mon_id: Option<u32> = None;
    let mut mon_at = Instant::now() - Duration::from_secs(10);
    loop {
        if hub.stop.load(Ordering::Relaxed) {
            break;
        }
        let (allow, settings_preset) = {
            let s = settings.read().unwrap();
            (s.allow_web, s.preset.clone())
        };
        if !allow || hub.subs.load(Ordering::Relaxed) == 0 {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let preset = {
            let p = hub.preset.lock().unwrap().clone();
            if p.is_empty() {
                settings_preset
            } else {
                p
            }
        };
        let want_mon = *hub.monitor.lock().unwrap();
        if mon_at.elapsed() > Duration::from_secs(5) || want_mon != mon_id {
            let list = crate::monitors::list();
            mon = match want_mon {
                Some(id) => list.iter().find(|m| m.id == id).cloned(),
                None => None,
            }
            .or_else(|| list.iter().find(|m| m.primary).cloned())
            .or_else(|| list.first().cloned());
            mon_id = want_mon;
            mon_at = Instant::now();
        }
        let Some(m) = mon.as_ref() else {
            std::thread::sleep(Duration::from_millis(500));
            continue;
        };
        let rect = winapi::RECT {
            left: m.x,
            top: m.y,
            right: m.x + m.w,
            bottom: m.y + m.h,
        };
        let (max_w, fps, q, _) = preset_params(&preset);
        match cap.capture(rect, max_w) {
            Some((w, h, buf)) => {
                fails = 0;
                if let Some(jpg) = encode_bgra_jpeg(buf, w, h, q) {
                    let len = jpg.len() as u64;
                    *hub.latest.lock().unwrap() = Some(Arc::new(jpg));
                    *hub.rect.lock().unwrap() = Some((m.x, m.y, m.w, m.h));
                    hub.version.fetch_add(1, Ordering::Relaxed);
                    let mut st = hub.stats.lock().unwrap();
                    st.w = w;
                    st.h = h;
                    st.frames += 1;
                    st.bytes += len;
                    let dt = st.at.elapsed().as_secs_f64();
                    if dt >= 1.0 {
                        st.fps = (st.frames as f64 / dt).round() as u32;
                        st.kbps = ((st.bytes as f64 * 8.0 / dt) / 1000.0).round() as u32;
                        st.frames = 0;
                        st.bytes = 0;
                        st.at = Instant::now();
                    }
                }
                let target = Duration::from_millis(1000 / fps.max(1) as u64);
                std::thread::sleep(target);
            }
            None => {
                fails += 1;
                if fails >= 50 {
                    cap = Capturer::new();
                    fails = 0;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4)
}

/// 窥视请求头用于分流，不消费字节（交给 tungstenite 或 HTTP 解析）。
pub async fn peek_head(stream: &TcpStream, timeout: Duration) -> Option<Vec<u8>> {
    let deadline = Instant::now() + timeout;
    let mut buf = [0u8; 8192];
    loop {
        match stream.peek(&mut buf).await {
            Ok(n) if n > 0 => {
                if find_header_end(&buf[..n]).is_some() {
                    return Some(buf[..n].to_vec());
                }
            }
            Ok(_) => {}
            Err(_) => return None,
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    content_length: usize,
    body: Vec<u8>,
}

fn parse_request(head: &[u8], rest: Vec<u8>) -> Option<Request> {
    let text = String::from_utf8_lossy(head);
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split_whitespace();
    let method = first.next()?.to_string();
    let target = first.next()?.to_string();
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), parse_query(q)),
        None => (target.clone(), HashMap::new()),
    };
    let mut content_length = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
        }
    }
    Some(Request {
        method,
        path,
        query,
        content_length,
        body: rest,
    })
}

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k.to_string(), percent_decode(v));
        }
    }
    map
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(b) => {
                        out.push(b);
                        i += 3;
                    }
                    None => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

async fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 2048];
    loop {
        if let Some(pos) = find_header_end(&buf) {
            let body = buf[pos..].to_vec();
            return parse_request(&buf[..pos], body);
        }
        if buf.len() > MAX_HEAD {
            return None;
        }
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut tmp))
            .await
            .ok()?
            .ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
}

async fn authorized(settings: &RwLock<Settings>, query: &HashMap<String, String>) -> bool {
    let s = settings.read().unwrap();
    s.allow_web
        && !s.web_token.is_empty()
        && query.get("k").map(|k| k == &s.web_token).unwrap_or(false)
}

async fn write_resp(stream: &mut TcpStream, status: &str, ctype: &str, body: &[u8]) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await
}

async fn forbidden(stream: &mut TcpStream) -> io::Result<()> {
    write_resp(stream, "403 Forbidden", "text/plain; charset=utf-8", "forbidden".as_bytes()).await
}

pub async fn handle_http(
    mut stream: TcpStream,
    settings: Arc<RwLock<Settings>>,
    hub: Arc<Hub>,
) -> io::Result<()> {
    let Some(req) = read_request(&mut stream).await else {
        return write_resp(&mut stream, "400 Bad Request", "text/plain", b"bad request").await;
    };
    if !authorized(&settings, &req.query).await {
        return forbidden(&mut stream).await;
    }
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => {
            let html = PAGE.replace("__APP_VERSION__", env!("CARGO_PKG_VERSION"));
            write_resp(&mut stream, "200 OK", "text/html; charset=utf-8", html.as_bytes()).await
        }
        ("GET", "/snapshot") => {
            let Some(jpg) = tokio::task::spawn_blocking(snapshot_jpeg).await.ok().flatten() else {
                return write_resp(&mut stream, "503 Service Unavailable", "text/plain", b"no frame")
                    .await;
            };
            write_resp(&mut stream, "200 OK", "image/jpeg", &jpg).await
        }
        ("GET", "/stream") => stream_frames(&mut stream, &settings, &hub, &req.query).await,
        ("POST", "/input") => handle_input(&mut stream, &settings, &hub, req).await,
        ("GET", "/config") => handle_config_get(&mut stream, &hub).await,
        ("POST", "/config") => handle_config_post(&mut stream, &hub, req).await,
        ("GET", "/stats") => handle_stats_get(&mut stream, &hub).await,
        _ => write_resp(&mut stream, "404 Not Found", "text/plain", b"not found").await,
    }
}

fn snapshot_jpeg() -> Option<Vec<u8>> {
    let list = crate::monitors::list();
    let m = list.iter().find(|m| m.primary).or_else(|| list.first())?;
    let rect = winapi::RECT {
        left: m.x,
        top: m.y,
        right: m.x + m.w,
        bottom: m.y + m.h,
    };
    let mut cap = Capturer::new();
    let (w, h, buf) = cap.capture(rect, 1280)?;
    encode_bgra_jpeg(buf, w, h, 75)
}

async fn stream_frames(
    stream: &mut TcpStream,
    settings: &RwLock<Settings>,
    hub: &Arc<Hub>,
    query: &HashMap<String, String>,
) -> io::Result<()> {
    // 鉴权在等待首帧期间也要持续有效
    let head = "HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=xframe\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
    stream.write_all(head.as_bytes()).await?;
    stream.flush().await?;
    let _guard = SubGuard::new(hub);
    let mut last_ver = 0u64;
    let mut last_sent = Instant::now();
    loop {
        if !authorized(settings, query).await {
            break;
        }
        let ver = hub.version.load(Ordering::Relaxed);
        if ver != last_ver {
            let frame = hub.latest.lock().unwrap().clone();
            if let Some(jpg) = frame {
                let part = format!(
                    "--xframe\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
                    jpg.len()
                );
                if stream.write_all(part.as_bytes()).await.is_err()
                    || stream.write_all(jpg.as_slice()).await.is_err()
                    || stream.write_all(b"\r\n").await.is_err()
                    || stream.flush().await.is_err()
                {
                    break;
                }
                last_ver = ver;
                last_sent = Instant::now();
            }
        }
        if last_sent.elapsed() > Duration::from_secs(5) {
            // 长时间没有新帧，主动断开让浏览器重连
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    Ok(())
}

async fn handle_input(
    stream: &mut TcpStream,
    settings: &RwLock<Settings>,
    hub: &Arc<Hub>,
    mut req: Request,
) -> io::Result<()> {
    if !settings.read().unwrap().allow_input {
        return forbidden(stream).await;
    }
    if req.content_length > MAX_BODY {
        return write_resp(stream, "413 Payload Too Large", "text/plain", b"too large").await;
    }
    fill_body(stream, &mut req).await;
    let Ok(v) = serde_json::from_slice::<Value>(&req.body) else {
        return write_resp(stream, "400 Bad Request", "text/plain", b"bad json").await;
    };
    apply_input(hub, &v);
    stream
        .write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await?;
    stream.flush().await
}

/// 读满请求体（头部解析时可能已带入部分字节）。
async fn fill_body(stream: &mut TcpStream, req: &mut Request) {
    let mut tmp = [0u8; 4096];
    while req.body.len() < req.content_length {
        let n = match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut tmp)).await {
            Ok(Ok(n)) if n > 0 => n,
            _ => break,
        };
        req.body.extend_from_slice(&tmp[..n]);
    }
}

/// 网页端读取当前画质 / 显示器与可选显示器列表。
async fn handle_config_get(stream: &mut TcpStream, hub: &Arc<Hub>) -> io::Result<()> {
    let preset = hub.preset.lock().unwrap().clone();
    let monitor = *hub.monitor.lock().unwrap();
    let monitors: Vec<Value> = crate::monitors::list()
        .into_iter()
        .map(|m| serde_json::json!({ "id": m.id, "name": m.name, "primary": m.primary }))
        .collect();
    let body = serde_json::json!({
        "preset": preset,
        "monitor": monitor,
        "presets": ["smooth", "balance", "hd", "ultra"],
        "monitors": monitors,
    })
    .to_string();
    write_resp(stream, "200 OK", "application/json; charset=utf-8", body.as_bytes()).await
}

/// 网页端修改画质 / 显示器。
async fn handle_config_post(
    stream: &mut TcpStream,
    hub: &Arc<Hub>,
    mut req: Request,
) -> io::Result<()> {
    if req.content_length > MAX_BODY {
        return write_resp(stream, "413 Payload Too Large", "text/plain", b"too large").await;
    }
    fill_body(stream, &mut req).await;
    let Ok(v) = serde_json::from_slice::<Value>(&req.body) else {
        return write_resp(stream, "400 Bad Request", "text/plain", b"bad json").await;
    };
    if let Some(p) = v.get("preset").and_then(|x| x.as_str()) {
        *hub.preset.lock().unwrap() = normalize_preset(p);
    }
    if let Some(m) = v.get("monitor").and_then(|x| x.as_u64()) {
        *hub.monitor.lock().unwrap() = Some(m as u32);
    }
    stream
        .write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await?;
    stream.flush().await
}

/// 网页端监测面板：设备名 / 画质 / 分辨率 / 帧率 / 码率。
async fn handle_stats_get(stream: &mut TcpStream, hub: &Arc<Hub>) -> io::Result<()> {
    let preset = hub.preset.lock().unwrap().clone();
    let (w, h, fps, kbps) = {
        let st = hub.stats.lock().unwrap();
        (st.w, st.h, st.fps, st.kbps)
    };
    let body = serde_json::json!({
        "device": crate::settings::machine_name(),
        "preset": preset,
        "codec": "mjpeg",
        "width": w,
        "height": h,
        "fps": fps,
        "kbps": kbps,
    })
    .to_string();
    write_resp(stream, "200 OK", "application/json; charset=utf-8", body.as_bytes()).await
}

fn point(hub: &Hub, v: &Value) -> Option<(i32, i32)> {
    let nx = v.get("x")?.as_f64()?.clamp(0.0, 1.0);
    let ny = v.get("y")?.as_f64()?.clamp(0.0, 1.0);
    let rect = (*hub.rect.lock().unwrap())?;
    let (rx, ry, rw, rh) = rect;
    Some((
        rx + (nx * rw as f64) as i32,
        ry + (ny * rh as f64) as i32,
    ))
}

fn apply_input(hub: &Hub, v: &Value) {
    let kind = v.get("t").and_then(|x| x.as_str()).unwrap_or("");
    match kind {
        "move" => {
            if let Some((x, y)) = point(hub, v) {
                input::set_cursor(x, y);
            }
        }
        "down" | "up" => {
            if let Some((x, y)) = point(hub, v) {
                let b = v.get("b").and_then(|x| x.as_u64()).unwrap_or(0) as u8;
                input::mouse_button(x, y, b, kind == "down");
            }
        }
        "wheel" => {
            if let Some((x, y)) = point(hub, v) {
                let d = v
                    .get("d")
                    .and_then(|x| x.as_i64())
                    .unwrap_or(0)
                    .clamp(-1200, 1200) as i32;
                if d != 0 {
                    input::wheel(x, y, d);
                }
            }
        }
        "key" => {
            let vk = v.get("v").and_then(|x| x.as_u64()).unwrap_or(0);
            let down = v.get("down").and_then(|x| x.as_bool()).unwrap_or(false);
            if vk == 0 || vk > 0xFF {
                return;
            }
            let scan = unsafe { winapi::MapVirtualKeyW(vk as u32, 0) } as u16;
            let extended = matches!(vk as u32, 0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5C | 0x90 | 0xA3 | 0xA5);
            input::key(scan, extended, down);
        }
        _ => {}
    }
}
