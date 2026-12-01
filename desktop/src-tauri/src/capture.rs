use crate::winapi::{self, *};
use openh264::encoder::{Encoder as H264Encoder, EncoderConfig, FrameType, RateControlMode, UsageType};
use openh264::formats::{BgraSliceU8, YUVBuffer};
use openh264::OpenH264API;
use std::io::Write;

const TILE: i32 = 32;
const HEAVY_RATIO: f64 = 0.6;
// flags bit1：视频帧为关键帧（IDR/I）
const FLAG_KEY: u8 = 2;
// flags bit2：请求的视频编码不可用，本帧已回退为整帧 JPEG
const FLAG_FALLBACK: u8 = 4;

/// GDI 抓屏器：把虚拟屏幕上的某个矩形缩放拷贝到内存 DIB（BGRA，上到下）。
pub struct Capturer {
    screen: HDC,
    mem: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}

impl Capturer {
    pub fn new() -> Self {
        unsafe {
            let screen = winapi::GetDC(0);
            let mem = winapi::CreateCompatibleDC(screen);
            winapi::SetStretchBltMode(mem, COLORONCOLOR);
            Capturer {
                screen,
                mem,
                bitmap: 0,
                old: 0,
                bits: std::ptr::null_mut(),
                w: 0,
                h: 0,
            }
        }
    }

    fn ensure(&mut self, w: i32, h: i32) -> bool {
        if self.bitmap != 0 && self.w == w && self.h == h {
            return true;
        }
        unsafe {
            if self.bitmap != 0 {
                winapi::SelectObject(self.mem, self.old);
                winapi::DeleteObject(self.bitmap);
                self.bitmap = 0;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    // 负高度 => 上到下存放
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: (w * h * 4) as u32,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [RGBQUAD {
                    rgbBlue: 0,
                    rgbGreen: 0,
                    rgbRed: 0,
                    rgbReserved: 0,
                }],
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let bmp = winapi::CreateDIBSection(
                self.mem,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                0,
                0,
            );
            if bmp == 0 || bits.is_null() {
                return false;
            }
            self.old = winapi::SelectObject(self.mem, bmp);
            self.bitmap = bmp;
            self.bits = bits as *mut u8;
            self.w = w;
            self.h = h;
            true
        }
    }

    /// 抓取 rect 区域，按 max_w 缩放（max_w<=0 表示原生分辨率）。
    /// 返回 (宽, 高, BGRA 数据切片)。
    pub fn capture(&mut self, rect: RECT, max_w: i32) -> Option<(u16, u16, &[u8])> {
        let sw = rect.width();
        let sh = rect.height();
        if sw <= 0 || sh <= 0 {
            return None;
        }
        let (ow, oh) = if max_w > 0 && sw > max_w {
            let oh = ((sh as i64 * max_w as i64) / sw as i64).max(1) as i32;
            (max_w, oh)
        } else {
            (sw, sh)
        };
        if !self.ensure(ow, oh) {
            return None;
        }
        unsafe {
            let ok = winapi::StretchBlt(
                self.mem,
                0,
                0,
                ow,
                oh,
                self.screen,
                rect.left,
                rect.top,
                sw,
                sh,
                SRCCOPY | CAPTUREBLT,
            );
            if ok == 0 {
                return None;
            }
            let len = (ow as usize) * (oh as usize) * 4;
            let buf = std::slice::from_raw_parts(self.bits as *const u8, len);
            Some((ow as u16, oh as u16, buf))
        }
    }
}

impl Drop for Capturer {
    fn drop(&mut self) {
        unsafe {
            if self.bitmap != 0 {
                winapi::SelectObject(self.mem, self.old);
                winapi::DeleteObject(self.bitmap);
            }
            winapi::DeleteDC(self.mem);
            winapi::ReleaseDC(0, self.screen);
        }
    }
}

/// 把连续 BGRA 帧编码为 WebSocket 二进制帧：
/// [kind u8][flags u8][width u16][height u16][payloadLen u32][payload]
/// kind: 0 = 瓦片差分, 1 = 整帧 JPEG。flags bit0 = payload 为 zlib(deflate) 压缩。
/// 无变化时返回空 Vec。
pub struct FrameEncoder {
    prev: Vec<u8>,
    pw: u16,
    ph: u16,
    tiles: Vec<u8>,
    soft_buf: Vec<u8>,
    rgba: Vec<u8>,
    h264: Option<H264Encoder>,
    h264_active: bool,
    h264_frames: u32,
    h264_buf: Vec<u8>,
    h265: Option<crate::hevc::HevcEncoder>,
    h265_buf: Vec<u8>,
}

impl FrameEncoder {
    pub fn new() -> Self {
        FrameEncoder {
            prev: Vec::new(),
            pw: 0,
            ph: 0,
            tiles: Vec::new(),

            soft_buf: Vec::new(),
            rgba: Vec::new(),
            h264: None,
            h264_active: false,
            h264_frames: 0,
            h264_buf: Vec::new(),
            h265: None,
            h265_buf: Vec::new(),
        }
    }

    /// 切换显示器或分辨率时清空基准，强制下一帧整帧发送。
    pub fn reset(&mut self) {
        self.prev.clear();
        self.pw = 0;
        self.ph = 0;
        self.h264 = None;
        self.h264_active = false;
        self.h264_frames = 0;
        self.h265 = None;
    }

    pub fn encode(
        &mut self,
        cur: &[u8],
        w: u16,
        h: u16,
        jpeg_q: u8,
        fps: u16,
        deflate: bool,
        soft: bool,
        codec: &str,
    ) -> Vec<u8> {
        let mut soft_buf = std::mem::take(&mut self.soft_buf);
        let out = self.encode_inner(cur, w, h, jpeg_q, fps, deflate, soft, codec, &mut soft_buf);
        self.soft_buf = soft_buf;
        out
    }

    fn encode_inner(
        &mut self,
        cur: &[u8],
        w: u16,
        h: u16,
        jpeg_q: u8,
        fps: u16,
        deflate: bool,
        soft: bool,
        codec: &str,
        soft_buf: &mut Vec<u8>,
    ) -> Vec<u8> {
        let w_i = w as i32;
        let h_i = h as i32;
        if w_i <= 0 || h_i <= 0 || cur.len() < (w as usize) * (h as usize) * 4 {
            return Vec::new();
        }
        let prev_h264_active = self.h264_active;
        self.h264_active = codec == "h264";
        // WebP / H.264 / H.265 都是整帧视频伴侣：不走瓦片差分，清空差分基准
        if codec == "webp" || codec == "h264" || codec == "h265" {
            self.prev.clear();
            self.pw = 0;
            self.ph = 0;
        }
        if codec == "webp" {
            return self.encode_webp(cur, w, h, jpeg_q);
        }
        if codec == "h264" {
            return self.encode_h264(cur, w, h, jpeg_q, fps, !prev_h264_active);
        }
        if codec == "h265" {
            return self.encode_h265(cur, w, h, jpeg_q, fps);
        }
        // 无损模式：不做柔化、不回退 JPEG，始终走瓦片差分
        let lossless = codec == "lossless";
        let soft = soft && !lossless;
        if soft {
            soften_into(soft_buf, cur, w as usize, h as usize);
        }
        let cur: &[u8] = if soft { &soft_buf[..] } else { cur };
        let cols = (w_i + TILE - 1) / TILE;
        let rows = (h_i + TILE - 1) / TILE;
        let tile_count = cols * rows;
        let dims_match = self.pw == w && self.ph == h && !self.prev.is_empty();
        let prev = if dims_match { Some(self.prev.as_slice()) } else { None };

        // 统计并收集脏瓦片
        self.tiles.clear();
        self.tiles.extend_from_slice(&[0u8, 0u8]); // 占位 dirtyCount
        let mut dirty: u16 = 0;
        for ty in 0..rows {
            for tx in 0..cols {
                let x = tx * TILE;
                let y = ty * TILE;
                let tw = (TILE).min(w_i - x);
                let th = (TILE).min(h_i - y);
                let same = match prev {
                    Some(p) => tile_equal(p, cur, w_i, x, y, tw, th),
                    None => false,
                };
                if same {
                    continue;
                }
                dirty += 1;
                self.tiles.push((x & 0xFF) as u8);
                self.tiles.push(((x >> 8) & 0xFF) as u8);
                self.tiles.push((y & 0xFF) as u8);
                self.tiles.push(((y >> 8) & 0xFF) as u8);
                self.tiles.push(tw as u8);
                self.tiles.push(th as u8);
                // BGRA -> RGBA
                for r in 0..th {
                    let row = ((y + r) as usize) * (w as usize) * 4;
                    for c in 0..tw {
                        let i = row + ((x + c) as usize) * 4;
                        self.tiles.push(cur[i + 2]);
                        self.tiles.push(cur[i + 1]);
                        self.tiles.push(cur[i]);
                        self.tiles.push(255);
                    }
                }
            }
        }
        if dirty == 0 {
            return Vec::new();
        }
        let dc = dirty.to_le_bytes();
        self.tiles[0] = dc[0];
        self.tiles[1] = dc[1];

        let heavy = !lossless && (prev.is_none() || (dirty as f64) > HEAVY_RATIO * tile_count as f64);

        // 保存当前帧作为下一次的基准
        self.prev.clear();
        self.prev.extend_from_slice(&cur[..(w as usize) * (h as usize) * 4]);
        self.pw = w;
        self.ph = h;

        if heavy {
            if let Some(jpeg) = self.encode_jpeg(cur, w_i, h_i, jpeg_q) {
                return wrap(1, 0, w, h, &jpeg);
            }
        }
        if deflate && self.tiles.len() > 128 {
            if let Some(packed) = zlib(&self.tiles) {
                return wrap(0, 1, w, h, &packed);
            }
        }
        wrap(0, 0, w, h, &self.tiles)
    }

    fn encode_jpeg(&mut self, cur: &[u8], w: i32, h: i32, q: u8) -> Option<Vec<u8>> {
        encode_bgra_jpeg(cur, w as u16, h as u16, q)
    }

    /// WebP 有损整帧：BGRA -> RGBA，按 jpeg_q 作为质量编码。
    /// 失败时退回整帧 JPEG（kind 1），保证客户端始终能解。
    fn encode_webp(&mut self, cur: &[u8], w: u16, h: u16, q: u8) -> Vec<u8> {
        let n = (w as usize) * (h as usize);
        self.rgba.clear();
        self.rgba.reserve(n * 4);
        for i in 0..n {
            let p = i * 4;
            self.rgba.push(cur[p + 2]);
            self.rgba.push(cur[p + 1]);
            self.rgba.push(cur[p]);
            self.rgba.push(255);
        }
        let quality = q.clamp(1, 100) as f32;
        let mem = webp::Encoder::from_rgba(&self.rgba, w as u32, h as u32).encode(quality);
        if mem.is_empty() {
            return self.jpeg_fallback(cur, w, h, q);
        }
        wrap(2, 0, w, h, &mem[..])
    }

    /// H.264（OpenH264 软件编码）整帧：BGRA -> I420 -> Annex-B。
    /// 周期性（约 2 秒）强制关键帧，切换回本编码时首帧强制 IDR。
    /// 失败退回整帧 JPEG（kind 1）。
    fn encode_h264(
        &mut self,
        cur: &[u8],
        w: u16,
        h: u16,
        q: u8,
        fps: u16,
        force_first: bool,
    ) -> Vec<u8> {
        // I420 要求宽高为偶数
        let cw = (w & !1) as usize;
        let ch = (h & !1) as usize;
        if cw < 2 || ch < 2 {
            return self.jpeg_fallback(cur, w, h, q);
        }
        if self.h264.is_none() {
            let bitrate = (q.max(10) as u32) * 50_000;
            let cfg = EncoderConfig::new()
                .usage_type(UsageType::ScreenContentRealTime)
                .rate_control_mode(RateControlMode::Bitrate)
                .set_bitrate_bps(bitrate)
                .max_frame_rate(fps.max(1) as f32)
                // 远程桌面必须每帧输出：跳过静止帧会让客户端收不到画面而黑屏
                .enable_skip_frame(false);
            match H264Encoder::with_api_config(OpenH264API::from_source(), cfg) {
                Ok(e) => {
                    self.h264 = Some(e);
                    self.h264_frames = 0;
                }
                Err(_) => return self.jpeg_fallback(cur, w, h, q),
            }
        }
        // 需要偶数裁剪时拷到复用缓冲，避免每帧新建
        let need_crop = (cw as u16) != w || (ch as u16) != h;
        let src: &[u8] = if need_crop {
            let stride = w as usize * 4;
            let cstride = cw * 4;
            self.h264_buf.clear();
            self.h264_buf.reserve(cw * ch * 4);
            for y in 0..ch {
                let s = y * stride;
                self.h264_buf.extend_from_slice(&cur[s..s + cstride]);
            }
            &self.h264_buf[..]
        } else {
            cur
        };
        let yuv = YUVBuffer::from_rgb_source(BgraSliceU8::new(src, (cw, ch)));
        self.h264_frames = self.h264_frames.wrapping_add(1);
        let interval = (fps.max(1) as u32).saturating_mul(2);
        let mut bs: Vec<u8> = Vec::new();
        let key: bool;
        if let Some(enc) = self.h264.as_mut() {
            if force_first || (interval > 0 && self.h264_frames % interval == 0) {
                enc.force_intra_frame();
            }
            match enc.encode(&yuv) {
                Ok(stream) => {
                    key = matches!(stream.frame_type(), FrameType::IDR | FrameType::I);
                    stream.write_vec(&mut bs);
                }
                Err(_) => {
                    self.h264 = None;
                    return self.jpeg_fallback(cur, w, h, q);
                }
            }
        } else {
            return self.jpeg_fallback(cur, w, h, q);
        }
        if bs.is_empty() {
            return Vec::new();
        }
        wrap(3, if key { FLAG_KEY } else { 0 }, w, h, &bs)
    }

    /// H.265（Media Foundation 硬件编码）整帧：BGRA -> NV12 -> Annex-B。
    /// 没有可用硬件编码器时退回整帧 JPEG（kind 1）。
    fn encode_h265(&mut self, cur: &[u8], w: u16, h: u16, q: u8, fps: u16) -> Vec<u8> {
        let cw = (w & !1) as usize;
        let ch = (h & !1) as usize;
        if cw < 2 || ch < 2 {
            return self.jpeg_fallback(cur, w, h, q);
        }
        if self.h265.is_none() {
            let bitrate = (q.max(10) as u32) * 60_000;
            match crate::hevc::HevcEncoder::new(cw as u32, ch as u32, fps.max(1) as u32, bitrate) {
                Some(e) => self.h265 = Some(e),
                None => return self.jpeg_fallback(cur, w, h, q),
            }
        }
        let need_crop = (cw as u16) != w || (ch as u16) != h;
        let src: &[u8] = if need_crop {
            let stride = w as usize * 4;
            let cstride = cw * 4;
            self.h265_buf.clear();
            self.h265_buf.reserve(cw * ch * 4);
            for y in 0..ch {
                let s = y * stride;
                self.h265_buf.extend_from_slice(&cur[s..s + cstride]);
            }
            &self.h265_buf[..]
        } else {
            cur
        };
        let result = match self.h265.as_mut() {
            Some(enc) => enc.encode(src),
            None => None,
        };
        match result {
            Some((bs, key)) if !bs.is_empty() => wrap(4, if key { FLAG_KEY } else { 0 }, w, h, &bs),
            _ => return self.jpeg_fallback(cur, w, h, q),
        }
    }

    /// 请求的视频编码不可用时的回退帧：整帧 JPEG，并置 FLAG_FALLBACK 告知客户端。
    fn jpeg_fallback(&mut self, cur: &[u8], w: u16, h: u16, q: u8) -> Vec<u8> {
        match self.encode_jpeg(cur, w as i32, h as i32, q) {
            Some(j) => wrap(1, FLAG_FALLBACK, w, h, &j),
            None => Vec::new(),
        }
    }
}

/// 2×2 像素平均：尺寸不变，细节变糊，用于流畅档。
fn soften_into(dst: &mut Vec<u8>, src: &[u8], w: usize, h: usize) {
    dst.resize(w * h * 4, 0);
    for by in (0..h).step_by(2) {
        let ey = (by + 2).min(h);
        for bx in (0..w).step_by(2) {
            let ex = (bx + 2).min(w);
            let (mut b, mut g, mut r, mut a, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
            for yy in by..ey {
                for xx in bx..ex {
                    let i = (yy * w + xx) * 4;
                    b += src[i] as u32;
                    g += src[i + 1] as u32;
                    r += src[i + 2] as u32;
                    a += src[i + 3] as u32;
                    n += 1;
                }
            }
            let (b, g, r, a) = ((b / n) as u8, (g / n) as u8, (r / n) as u8, (a / n) as u8);
            for yy in by..ey {
                for xx in bx..ex {
                    let i = (yy * w + xx) * 4;
                    dst[i] = b;
                    dst[i + 1] = g;
                    dst[i + 2] = r;
                    dst[i + 3] = a;
                }
            }
        }
    }
}

fn tile_equal(prev: &[u8], cur: &[u8], w: i32, x: i32, y: i32, tw: i32, th: i32) -> bool {
    let row_bytes = (tw * 4) as usize;
    for r in 0..th {
        let off = (((y + r) as usize) * (w as usize) + x as usize) * 4;
        if prev[off..off + row_bytes] != cur[off..off + row_bytes] {
            return false;
        }
    }
    true
}

fn zlib(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = flate2::write::ZlibEncoder::new(&mut out, flate2::Compression::fast());
    enc.write_all(data).ok()?;
    enc.finish().ok()?;
    Some(out)
}

/// BGRA 整帧编码为 JPEG，供网页控制等需要直接图像字节的调用方复用。
pub fn encode_bgra_jpeg(cur: &[u8], w: u16, h: u16, q: u8) -> Option<Vec<u8>> {
    let n = (w as usize) * (h as usize);
    if cur.len() < n * 4 {
        return None;
    }
    let mut rgb = Vec::with_capacity(n * 3);
    for i in 0..n {
        let p = i * 4;
        rgb.push(cur[p + 2]);
        rgb.push(cur[p + 1]);
        rgb.push(cur[p]);
    }
    let mut out: Vec<u8> = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q);
    match enc.encode(&rgb, w as u32, h as u32, image::ExtendedColorType::Rgb8) {
        Ok(_) => Some(out),
        Err(_) => None,
    }
}

fn wrap(kind: u8, flags: u8, w: u16, h: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.push(kind);
    out.push(flags);
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&h.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(w: usize, h: usize) -> Vec<u8> {
        let mut v = vec![0u8; w * h * 4];
        for i in 0..w * h {
            let x = (i % w) as u8;
            let y = (i / w) as u8;
            v[i * 4] = x;
            v[i * 4 + 1] = y;
            v[i * 4 + 2] = x ^ y;
            v[i * 4 + 3] = 255;
        }
        v
    }

    #[test]
    fn webp_encodes_full_frame() {
        let (w, h) = (64u16, 48u16);
        let buf = sample(w as usize, h as usize);
        let mut e = FrameEncoder::new();
        let out = e.encode(&buf, w, h, 80, 30, false, false, "webp");
        assert_eq!(out[0], 2, "kind=webp");
        assert_eq!(&out[10..14], b"RIFF");
        assert_eq!(&out[18..22], b"WEBP");
    }

    #[test]
    fn h264_produces_annexb_keyframe() {
        let (w, h) = (64u16, 48u16);
        let buf = sample(w as usize, h as usize);
        let mut e = FrameEncoder::new();
        let out = e.encode(&buf, w, h, 80, 30, false, false, "h264");
        assert_eq!(out[0], 3, "kind=h264");
        assert!(out[1] & FLAG_KEY != 0, "first frame is keyframe");
        let payload = &out[10..];
        assert!(
            payload.windows(4).any(|s| s == [0, 0, 0, 1]),
            "annex-b start code"
        );
        let mut has_sps = false;
        for i in 0..payload.len().saturating_sub(5) {
            if payload[i..i + 4] == [0, 0, 0, 1] && payload[i + 4] & 0x1f == 7 {
                has_sps = true;
                break;
            }
        }
        assert!(has_sps, "SPS present in stream");
    }

    #[test]
    fn h264_roundtrip_decodes() {
        use openh264::decoder::Decoder;
        use openh264::formats::YUVSource;
        let (w, h) = (128u16, 96u16);
        let mut buf = sample(w as usize, h as usize);
        let mut e = FrameEncoder::new();
        let mut dec = Decoder::new().unwrap();
        let mut decoded_dims: Option<(usize, usize)> = None;
        let mut profile_idc = 0u8;
        for f in 0..6u8 {
            // 制造画面变化，避免被当作重复帧
            buf[0] = buf[0].wrapping_add(f.wrapping_mul(7));
            let out = e.encode(&buf, w, h, 80, 30, false, false, "h264");
            assert_eq!(out[0], 3, "kind=h264");
            let payload = &out[10..];
            if profile_idc == 0 {
                for i in 0..payload.len().saturating_sub(6) {
                    if payload[i..i + 4] == [0, 0, 0, 1] && payload[i + 4] & 0x1f == 7 {
                        profile_idc = payload[i + 5];
                        break;
                    }
                }
            }
            if let Ok(Some(frame)) = dec.decode(payload) {
                decoded_dims = Some(frame.dimensions());
            }
        }
        eprintln!("H264 SPS profile_idc={}", profile_idc);
        let (dw, dh) = decoded_dims.expect("stream decodes to a frame");
        assert_eq!((dw as u16, dh as u16), (w, h));
    }
}
