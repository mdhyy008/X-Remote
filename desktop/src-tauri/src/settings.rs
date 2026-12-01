use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RecentDevice {
    pub url: String,
    pub name: String,
    pub password: String,
    pub last: u64,
    // windows | android | macos | linux
    pub platform: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    // 网络
    pub port: u16,
    pub block_discovery: bool,
    pub auto_pause: bool,
    // 被控鉴权
    pub password: String,
    pub auth_mode: String, // fixed | otp | confirm
    pub two_factor: bool,
    // 被控端能力
    pub allow_input: bool,
    pub allow_clipboard: bool,
    pub allow_file_paste: bool,
    pub allow_file_transfer: bool,
    pub allow_terminal: bool,
    pub allow_reboot: bool,
    // 浏览器网页控制
    pub allow_web: bool,
    pub web_token: String,
    // 传输
    pub preset: String,
    pub remove_wallpaper: bool,
    pub texture_render: bool,
    pub ipv6: bool,
    pub relay: String,
    // 中继分配的设备 ID，由中继服务端下发
    pub relay_id: String,
    // 外观
    pub theme: String,      // light | dark | blue | green
    pub background: String, // data URL 或空
    pub language: String,   // zh | en
    // 体验
    pub confirm_close: bool,
    pub autostart: bool,
    pub pin_hash: String,
    // 连接过的设备
    pub recent: Vec<RecentDevice>,
    // 每台设备记忆的编码方式，键为设备 url
    pub codecs: std::collections::HashMap<String, String>,
    // 文件管理上次使用的单双栏模式
    pub file_dual: bool,
    // 运行时一次性密码，不落盘
    #[serde(skip)]
    pub otp: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            port: 41050,
            block_discovery: false,
            auto_pause: false,
            password: "123456".to_string(),
            auth_mode: "fixed".to_string(),
            two_factor: false,
            allow_input: true,
            allow_clipboard: true,
            allow_file_paste: true,
            allow_file_transfer: false,
            allow_terminal: false,
            allow_reboot: false,
            allow_web: false,
            web_token: String::new(),
            preset: "hd".to_string(),
            remove_wallpaper: false,
            texture_render: false,
            ipv6: false,
            relay: String::new(),
            relay_id: String::new(),
            theme: "light".to_string(),
            background: String::new(),
            language: "zh".to_string(),
            confirm_close: true,
            autostart: false,
            pin_hash: String::new(),
            recent: Vec::new(),
            codecs: std::collections::HashMap::new(),
            file_dual: false,
            otp: String::new(),
        }
    }
}

/// 是否需要密码校验（用于局域网列表上的“有密码”标记）。
pub fn needs_auth(s: &Settings) -> bool {
    s.two_factor
        || s.auth_mode == "otp"
        || s.auth_mode == "confirm"
        || (s.auth_mode == "fixed" && !s.password.is_empty())
}

/// 6 位数字一次性密码。
pub fn new_otp() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64 ^ d.as_secs())
        .unwrap_or(0);
    let mut x = nanos.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    x ^= x >> 33;
    format!("{:06}", (x % 1_000_000) as u32)
}

/// 网页控制访问密钥：32 位十六进制，无 rand 依赖。
pub fn new_web_token() -> String {
    fn mix(mut x: u64) -> u64 {
        x = x.wrapping_add(0x9e3779b97f4a7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
        x ^ (x >> 31)
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let stack = &nanos as *const _ as u64;
    let name: u64 = machine_name()
        .bytes()
        .fold(0u64, |h, b| h.wrapping_mul(1099511628211) ^ b as u64);
    let a = mix(nanos ^ stack);
    let b = mix(a ^ (std::process::id() as u64) ^ name);
    format!("{a:016x}{b:016x}")
}

/// 程序目录/data —— 不写系统盘用户目录。
pub fn data_dir() -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("data");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn load() -> Settings {
    match fs::read_to_string(config_path()) {
        Ok(s) => serde_json::from_str::<Settings>(&s).unwrap_or_default(),
        Err(_) => Settings::default(),
    }
}

pub fn save(settings: &Settings) {
    if let Ok(s) = serde_json::to_string_pretty(settings) {
        let _ = fs::write(config_path(), s);
    }
}

pub fn machine_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".to_string())
}

pub fn local_ipv6() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(ifas) = local_ip_address::list_afinet_netifas() {
        for (_name, ip) in ifas {
            if let std::net::IpAddr::V6(v6) = ip {
                if v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || v6.is_unicast_link_local()
                {
                    continue;
                }
                out.push(v6.to_string());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

pub fn local_ipv4() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(ifas) = local_ip_address::list_afinet_netifas() {
        for (_name, ip) in ifas {
            if let std::net::IpAddr::V4(v4) = ip {
                if !v4.is_loopback() && !v4.is_link_local() {
                    out.push(v4.to_string());
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}
