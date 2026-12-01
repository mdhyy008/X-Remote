use serde::Deserialize;

pub const TILE: u16 = 32;
pub const DISCOVERY_PORT: u16 = 41051;
pub const DISCOVERY_MAGIC: &str = "XREMOTE_DISCOVER";

/// 主控端 -> 被控端 的控制消息（文本 JSON）。
#[derive(Debug, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum ClientMsg {
    Hello {
        #[serde(default)]
        password: Option<String>,
        #[serde(default)]
        name: Option<String>,
        // screen | terminal | files
        #[serde(default)]
        mode: Option<String>,
    },
    SelectMonitor {
        id: u32,
    },
    SetPreset {
        preset: String,
    },
    SetCodec {
        codec: String,
    },
    Input {
        ev: InputEvent,
    },
    Ping {
        #[serde(default)]
        ts: u64,
    },
    VerifyCode {
        code: String,
    },
    Clipboard {
        text: String,
    },
    // 剪贴板文件粘贴：申请被控端暂存目录 / 预建目录结构 / 把暂存文件放进被控端剪贴板
    PasteBegin {
        id: u64,
    },
    PasteMkdir {
        paths: Vec<String>,
    },
    PasteSetClipboard {
        paths: Vec<String>,
    },
    Exec {
        id: u64,
        cmd: String,
    },
    Reboot,
    // 交互终端
    TermInput {
        data: String,
    },
    TermResize {
        cols: u16,
        rows: u16,
    },
    // 文件管理
    FsDrives {
        id: u64,
    },
    // 被控端常用目录（桌面/下载等）
    FsQuick {
        id: u64,
    },
    FsList {
        id: u64,
        path: String,
    },
    FsDownload {
        id: u64,
        path: String,
    },
    FsUploadStart {
        id: u64,
        path: String,
    },
    FsUploadChunk {
        id: u64,
        data: String,
    },
    FsUploadEnd {
        id: u64,
    },
    FsMkdir {
        id: u64,
        path: String,
    },
    FsDelete {
        id: u64,
        paths: Vec<String>,
    },
    FsRename {
        id: u64,
        path: String,
        name: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "k", rename_all = "camelCase")]
pub enum InputEvent {
    Move { x: i32, y: i32 },
    Down { x: i32, y: i32, button: u8 },
    Up { x: i32, y: i32, button: u8 },
    Wheel { x: i32, y: i32, delta: i32 },
    Key { scan: u16, #[serde(default)] extended: bool, down: bool },
}

/// 预设 -> (最大宽度, 帧率, JPEG 质量, 是否降细节)
/// 四档统一最大宽度（等比例缩放后画面宽高一致）。
/// 流畅档以高帧率优先：目标 60fps、低质量、2×2 像素平均降细节。
/// 超高清档帧率与质量拉满：目标 60fps、质量 100。
pub fn preset_params(preset: &str) -> (i32, u16, u8, bool) {
    match preset {
        "smooth" => (2560, 60, 25, true),
        "ultra" => (2560, 60, 100, false),
        "hd" => (2560, 30, 92, false),
        _ => (2560, 30, 65, false),
    }
}

pub fn normalize_preset(preset: &str) -> String {
    match preset {
        "smooth" | "balance" | "hd" | "ultra" => preset.to_string(),
        _ => "balance".to_string(),
    }
}

/// 画面编码方式：auto = 现有瓦片差分 + 整帧 JPEG 混合。
pub fn normalize_codec(codec: &str) -> String {
    match codec {
        "auto" | "lossless" | "webp" | "h264" | "h265" => codec.to_string(),
        _ => "auto".to_string(),
    }
}

/// 被控端当前支持的编码方式（h265 需有可用硬件编码器）。
pub fn supported_codecs() -> Vec<&'static str> {
    let mut v = vec!["auto", "lossless", "webp", "h264"];
    if crate::hevc::available() {
        v.push("h265");
    }
    v
}
