use crate::protocol::{DISCOVERY_MAGIC, DISCOVERY_PORT};
use crate::settings;
use serde::{Deserialize, Serialize};
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Peer {
    pub name: String,
    pub ip: String,
    pub port: u16,
    pub locked: bool,
    // windows | android | macos | linux
    pub os: String,
}

/// 被控端回报的信息，运行时可变。
pub struct DiscoveryState {
    pub port: AtomicU16,
    pub locked: AtomicBool,
    pub blocked: AtomicBool,
}

impl DiscoveryState {
    pub fn new(port: u16, locked: bool) -> Self {
        DiscoveryState {
            port: AtomicU16::new(port),
            locked: AtomicBool::new(locked),
            blocked: AtomicBool::new(false),
        }
    }
}

#[derive(Deserialize)]
struct Reply {
    name: String,
    port: u16,
    #[serde(default)]
    locked: bool,
    #[serde(default)]
    os: String,
}

/// 启动局域网发现应答器（被控端用）。
pub fn start_responder(state: Arc<DiscoveryState>) {
    std::thread::spawn(move || {
        let sock = match UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)) {
            Ok(s) => s,
            Err(_) => return, // 端口被占用（例如已有实例在应答），静默跳过
        };
        let mut buf = [0u8; 256];
        loop {
            let (n, src) = match sock.recv_from(&mut buf) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let text = String::from_utf8_lossy(&buf[..n]);
            if !text.starts_with(DISCOVERY_MAGIC) {
                continue;
            }
            if state.blocked.load(Ordering::Relaxed) {
                continue;
            }
            let reply = serde_json::json!({
                "name": settings::machine_name(),
                "port": state.port.load(Ordering::Relaxed),
                "locked": state.locked.load(Ordering::Relaxed),
                "os": std::env::consts::OS,
            });
            let _ = sock.send_to(reply.to_string().as_bytes(), src);
        }
    });
}

/// 广播扫描局域网内的被控端（主控端用）。
pub fn scan(timeout_ms: u64) -> Vec<Peer> {
    let mut peers: Vec<Peer> = Vec::new();
    let sock = match UdpSocket::bind(("0.0.0.0", 0)) {
        Ok(s) => s,
        Err(_) => return peers,
    };
    if sock.set_broadcast(true).is_err() {
        return peers;
    }
    let addr: SocketAddr = match format!("255.255.255.255:{}", DISCOVERY_PORT).parse() {
        Ok(a) => a,
        Err(_) => return peers,
    };
    let _ = sock.send_to(DISCOVERY_MAGIC.as_bytes(), addr);

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut buf = [0u8; 512];
    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let _ = sock.set_read_timeout(Some(deadline - now));
        let (n, src) = match sock.recv_from(&mut buf) {
            Ok(v) => v,
            Err(_) => break,
        };
        if let Ok(reply) = serde_json::from_slice::<Reply>(&buf[..n]) {
            let ip = src.ip().to_string();
            if !peers.iter().any(|p| p.ip == ip && p.port == reply.port) {
                peers.push(Peer {
                    name: reply.name,
                    ip,
                    port: reply.port,
                    locked: reply.locked,
                    os: reply.os,
                });
            }
        }
    }
    peers
}
