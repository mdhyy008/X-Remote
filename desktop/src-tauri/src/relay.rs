//! 中继客户端：被控端注册常驻控制通道、接回拨开隧道；主控端取在线设备、解析中继地址。

use crate::host;
use crate::settings::{self, Settings};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

pub const STATE_OFF: u8 = 0;
pub const STATE_CONNECTING: u8 = 1;
pub const STATE_ONLINE: u8 = 2;

static RELAY_STATE: AtomicU8 = AtomicU8::new(STATE_OFF);

pub fn state() -> u8 {
    RELAY_STATE.load(Ordering::Relaxed)
}

fn set_state(app: &AppHandle, v: u8) {
    if RELAY_STATE.swap(v, Ordering::Relaxed) != v {
        let _ = app.emit("relay-state-changed", ());
    }
}

/// 把用户填的中继地址统一成 ws:// 或 wss:// 基础地址（不含路径）。
/// 域名默认走 wss://（443），IP 默认走 ws://（41051）；显式带 scheme 或端口时以用户为准。
pub fn normalize_relay(input: &str) -> Option<String> {
    let s = input.trim().trim_end_matches('/');
    if s.is_empty() {
        return None;
    }
    if let Some(rest) = s.strip_prefix("https://") {
        return Some(format!("wss://{rest}"));
    }
    if let Some(rest) = s.strip_prefix("http://") {
        return Some(format!("ws://{rest}"));
    }
    if s.starts_with("ws://") || s.starts_with("wss://") {
        return Some(s.to_string());
    }
    let hostport = s.split('/').next().unwrap_or(s);
    if hostport.is_empty() {
        return None;
    }
    let (host, has_port) = split_host_port(hostport);
    if is_ip_literal(host) {
        if has_port {
            Some(format!("ws://{hostport}"))
        } else {
            Some(format!("ws://{hostport}:41051"))
        }
    } else if has_port {
        Some(format!("wss://{hostport}"))
    } else {
        Some(format!("wss://{hostport}"))
    }
}

fn split_host_port(s: &str) -> (&str, bool) {
    if let Some(rest) = s.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let has_port = rest[end + 1..].starts_with(':');
            return (&rest[..end], has_port);
        }
    }
    match s.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (h, true),
        _ => (s, false),
    }
}

fn is_ip_literal(s: &str) -> bool {
    s.parse::<std::net::IpAddr>().is_ok()
}

/// 9 位纯数字（允许夹空格）即视为中继设备 ID。
pub fn is_relay_id(s: &str) -> bool {
    let t: Vec<u8> = s
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    t.len() == 9 && t.iter().all(|b| b.is_ascii_digit())
}

/// 开机后常驻：按设置里的中继地址建立控制通道，断线自动重连。
pub fn start(app: AppHandle, settings: Arc<RwLock<Settings>>) {
    tauri::async_runtime::spawn(async move {
        loop {
            let relay = settings.read().map(|s| s.relay.clone()).unwrap_or_default();
            let Some(base) = normalize_relay(&relay) else {
                set_state(&app, STATE_OFF);
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            };
            set_state(&app, STATE_CONNECTING);
            let url = format!("{base}/ws/host");
            match tokio_tungstenite::connect_async(&url).await {
                Ok((ws, _)) => {
                    run_control(&app, &settings, &base, ws).await;
                    // 控制通道断开：稍后重连
                    set_state(&app, STATE_CONNECTING);
                }
                Err(e) => {
                    eprintln!("[relay] 连接 {url} 失败: {e}");
                }
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
}

async fn run_control(
    app: &AppHandle,
    settings: &Arc<RwLock<Settings>>,
    base: &str,
    ws: WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>,
) {
    let (mut write, mut read) = ws.split();
    let mut current_id = settings.read().map(|s| s.relay_id.clone()).unwrap_or_default();
    let reg = json!({
        "t": "register",
        "id": current_id,
        "name": settings::machine_name(),
        "os": "windows",
    });
    if write.send(Message::Text(reg.to_string().into())).await.is_err() {
        return;
    }

    loop {
        // 设置里的中继地址被清空或改掉时主动下线
        let relay = settings.read().map(|s| s.relay.clone()).unwrap_or_default();
        if normalize_relay(&relay).as_deref() != Some(base) {
            let _ = write.close().await;
            return;
        }

        let msg = tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(2)) => continue,
            m = read.next() => m,
        };
        let Some(Ok(msg)) = msg else { return };
        match msg {
            Message::Text(t) => {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) else {
                    continue;
                };
                match v.get("t").and_then(|x| x.as_str()).unwrap_or("") {
                    "registered" => {
                        let id = v
                            .get("id")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string();
                        if !id.is_empty() && id != current_id {
                            current_id = id.clone();
                            persist_relay_id(app, settings, id);
                        }
                        set_state(app, STATE_ONLINE);
                    }
                    "incoming" => {
                        let sid = v.get("sid").and_then(|x| x.as_str()).unwrap_or("");
                        let peer = v.get("peer").and_then(|x| x.as_str()).unwrap_or("");
                        if sid.is_empty() || current_id.is_empty() {
                            continue;
                        }
                        let url = format!("{base}/ws/tunnel?id={current_id}&sid={sid}");
                        let peer_text = if peer.is_empty() {
                            "中继连接".to_string()
                        } else {
                            peer.to_string()
                        };
                        let a = app.clone();
                        let s = settings.clone();
                        tokio::spawn(async move {
                            match tokio_tungstenite::connect_async(&url).await {
                                Ok((tunnel, _)) => {
                                    host::serve_ws(a, tunnel, peer_text, s).await;
                                }
                                Err(e) => eprintln!("[relay] 回拨失败: {e}"),
                            }
                        });
                    }
                    "error" => {
                        let m = v.get("message").and_then(|x| x.as_str()).unwrap_or("");
                        eprintln!("[relay] 服务器提示: {m}");
                    }
                    _ => {}
                }
            }
            Message::Ping(p) => {
                let _ = write.send(Message::Pong(p)).await;
            }
            Message::Close(_) => return,
            _ => {}
        }
    }
}

fn persist_relay_id(app: &AppHandle, settings: &Arc<RwLock<Settings>>, id: String) {
    let next = {
        let mut s = settings.write().unwrap();
        if s.relay_id == id {
            return;
        }
        s.relay_id = id;
        settings::save(&s);
        s.clone()
    };
    let _ = app.emit("settings-changed", &next);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayDevice {
    pub id: String,
    pub name: String,
    pub os: String,
}

#[derive(Deserialize)]
struct DevicesResp {
    devices: Vec<RelayDevice>,
}

/// 拉取中继在线设备名单。地址解析同控制通道。
pub async fn fetch_devices(relay: &str) -> Result<Vec<RelayDevice>, String> {
    let base = normalize_relay(relay).ok_or("未配置中继服务器")?;
    let (tls, rest) = if let Some(r) = base.strip_prefix("wss://") {
        (true, r)
    } else if let Some(r) = base.strip_prefix("ws://") {
        (false, r)
    } else {
        return Err("中继地址无法识别".into());
    };
    let (host, _) = split_host_port(rest);
    let port = port_str(rest).unwrap_or(if tls { 443 } else { 80 });
    let body = http_get(host, port, tls, "/api/devices").await?;
    let resp: DevicesResp = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    Ok(resp.devices)
}

fn port_str(rest: &str) -> Option<u16> {
    let (_, has_port) = split_host_port(rest);
    if !has_port {
        return None;
    }
    if let Some(r) = rest.strip_prefix('[') {
        if let Some(end) = r.find(']') {
            return r[end + 1..].strip_prefix(':').and_then(|p| p.parse().ok());
        }
    }
    rest.rsplit_once(':').and_then(|(_, p)| p.parse().ok())
}

async fn http_get(host: &str, port: u16, tls: bool, path: &str) -> Result<String, String> {
    let tcp = tokio::time::timeout(
        Duration::from_secs(4),
        tokio::net::TcpStream::connect((host, port)),
    )
    .await
    .map_err(|_| "连接中继超时".to_string())?
    .map_err(|e| e.to_string())?;
    // HTTP/1.0：服务器回完即关，省去解析 chunked
    let host_header = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let req = format!("GET {path} HTTP/1.0\r\nHost: {host_header}\r\n\r\n");
    if tls {
        let connector = native_tls::TlsConnector::builder()
            .build()
            .map(tokio_native_tls::TlsConnector::from)
            .map_err(|e| e.to_string())?;
        let stream = tokio::time::timeout(Duration::from_secs(6), connector.connect(host, tcp))
            .await
            .map_err(|_| "TLS 握手超时".to_string())?
            .map_err(|e| e.to_string())?;
        http_exchange(stream, req.as_bytes()).await
    } else {
        http_exchange(tcp, req.as_bytes()).await
    }
}

async fn http_exchange<S>(mut s: S, req: &[u8]) -> Result<String, String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    s.write_all(req).await.map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(6), s.read(&mut chunk))
            .await
            .map_err(|_| "读取中继响应超时".to_string())?
            .map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > 1 << 20 {
            break;
        }
    }
    let text = String::from_utf8_lossy(&buf).to_string();
    let Some(pos) = text.find("\r\n\r\n") else {
        return Err("中继响应无效".into());
    };
    let status = text[..pos].lines().next().unwrap_or("");
    if !status.contains(" 200") {
        return Err(format!("中继返回：{status}"));
    }
    Ok(text[pos + 4..].to_string())
}
