use crate::winapi::{self, *};
use std::io::Write;

const TILE: i32 = 32;
const HEAVY_RATIO: f64 = 0.6;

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
    rgb: Vec<u8>,
    soft_buf: Vec<u8>,
}

impl FrameEncoder {
    pub fn new() -> Self {
        FrameEncoder {
            prev: Vec::new(),
            pw: 0,
            ph: 0,
            tiles: Vec::new(),
            rgb: Vec::new(),
            soft_buf: Vec::new(),
        }
    }

    /// 切换显示器或分辨率时清空基准，强制下一帧整帧发送。
    pub fn reset(&mut self) {
        self.prev.clear();
        self.pw = 0;
        self.ph = 0;
    }

    pub fn encode(
        &mut self,
        cur: &[u8],
        w: u16,
        h: u16,
        jpeg_q: u8,
        deflate: bool,
        soft: bool,
    ) -> Vec<u8> {
        let mut soft_buf = std::mem::take(&mut self.soft_buf);
        let out = self.encode_inner(cur, w, h, jpeg_q, deflate, soft, &mut soft_buf);
        self.soft_buf = soft_buf;
        out
    }

    fn encode_inner(
        &mut self,
        cur: &[u8],
        w: u16,
        h: u16,
        jpeg_q: u8,
        deflate: bool,
        soft: bool,
        soft_buf: &mut Vec<u8>,
    ) -> Vec<u8> {
        let w_i = w as i32;
        let h_i = h as i32;
        if w_i <= 0 || h_i <= 0 || cur.len() < (w as usize) * (h as usize) * 4 {
            return Vec::new();
        }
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

        let heavy = prev.is_none() || (dirty as f64) > HEAVY_RATIO * tile_count as f64;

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
        self.rgb.clear();
        let n = (w as usize) * (h as usize);
        self.rgb.reserve(n * 3);
        for i in 0..n {
            let p = i * 4;
            self.rgb.push(cur[p + 2]);
            self.rgb.push(cur[p + 1]);
            self.rgb.push(cur[p]);
        }
        let mut out: Vec<u8> = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q);
        match enc.encode(&self.rgb, w as u32, h as u32, image::ExtendedColorType::Rgb8) {
            Ok(_) => Some(out),
            Err(_) => None,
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
