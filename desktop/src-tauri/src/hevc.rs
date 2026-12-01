//! Windows Media Foundation H.265(HEVC) 硬件编码器。
//!
//! 通过 MFTEnumEx 找一个能输出 HEVC 的视频编码 MFT（优先硬件），
//! 输入 NV12，输出 Annex-B 码流。没有可用编码器时 `available()` 返回 false，
//! 上层据此决定是否对外宣告 h265。

use std::ptr::{null_mut, read};
use std::sync::Once;

use windows::core::Result as WinResult;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};

static MF_START: Once = Once::new();

fn ensure_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn ensure_mf() {
    MF_START.call_once(|| unsafe {
        // FULL 才能完整初始化编解码 MFT；LITE 下可能枚举/激活不到硬件编码器
        let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
    });
}

fn pack(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | (lo as u64)
}

/// 给一个编码器 MFT 协商 HEVC 输出 + NV12 输入；成功返回 true。
unsafe fn setup_types(t: &IMFTransform, w: u32, h: u32, fps: u32, bitrate: u32) -> bool {
    let want_out = match make_type(&MFVideoFormat_HEVC, w, h, fps, Some(bitrate)) {
        Ok(t) => t,
        Err(_) => return false,
    };
    if t.SetOutputType(0, &want_out, 0).is_err() {
        let mut ok = false;
        for i in 0..64u32 {
            let ot = match t.GetOutputAvailableType(0, i) {
                Ok(x) => x,
                Err(_) => break,
            };
            let sub = ot.GetGUID(&MF_MT_SUBTYPE).unwrap_or_default();
            if sub == MFVideoFormat_HEVC {
                let _ = ot.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h));
                let _ = ot.SetUINT64(&MF_MT_FRAME_RATE, pack(fps.max(1), 1));
                let _ = ot.SetUINT32(&MF_MT_AVG_BITRATE, bitrate);
                if t.SetOutputType(0, &ot, 0).is_ok() {
                    ok = true;
                    break;
                }
            }
        }
        if !ok {
            return false;
        }
    }
    let want_in = match make_type(&MFVideoFormat_NV12, w, h, fps, None) {
        Ok(t) => t,
        Err(_) => return false,
    };
    if t.SetInputType(0, &want_in, 0).is_err() {
        let mut ok = false;
        for i in 0..64u32 {
            let it = match t.GetInputAvailableType(0, i) {
                Ok(x) => x,
                Err(_) => break,
            };
            let sub = it.GetGUID(&MF_MT_SUBTYPE).unwrap_or_default();
            if sub == MFVideoFormat_NV12 {
                let _ = it.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h));
                let _ = it.SetUINT64(&MF_MT_FRAME_RATE, pack(fps.max(1), 1));
                if t.SetInputType(0, &it, 0).is_ok() {
                    ok = true;
                    break;
                }
            }
        }
        if !ok {
            return false;
        }
    }
    true
}

/// 枚举 HEVC 编码 MFT，返回第一个能用 CPU NV12 喂数据的编码器。
/// 硬件 MFT 一般只接受 D3D11 纹理（NV12 协商失败），软件 MFT 可直接吃 CPU 内存。
unsafe fn find_encoder(w: u32, h: u32, fps: u32, bitrate: u32) -> Option<IMFTransform> {
    let out_info = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_HEVC,
    };
    let mut array: *mut Option<IMFActivate> = null_mut();
    let mut count: u32 = 0;
    MFTEnumEx(
        MFT_CATEGORY_VIDEO_ENCODER,
        MFT_ENUM_FLAG(MFT_ENUM_FLAG_ALL.0),
        None,
        Some(&out_info),
        &mut array,
        &mut count,
    )
    .ok()?;
    let mut chosen: Option<IMFTransform> = None;
    if !array.is_null() {
        for i in 0..count as usize {
            if chosen.is_some() {
                break;
            }
            if let Some(a) = &*(array.add(i)) {
                let tf = a.GetUINT32(&MF_TRANSFORM_FLAGS_Attribute).unwrap_or(0);
                // 暂不支持异步 MFT
                if tf & (MFT_ENUM_FLAG_ASYNCMFT.0 as u32) != 0 {
                    continue;
                }
                let activated: WinResult<IMFTransform> = a.ActivateObject();
                if let Ok(t) = activated {
                    if setup_types(&t, w, h, fps, bitrate) {
                        chosen = Some(t);
                    }
                }
            }
        }
        for i in 0..count as usize {
            drop(read(array.add(i)));
        }
        CoTaskMemFree(Some(array as *const _));
    }
    chosen
}

/// 是否存在可用（能用 CPU 数据驱动）的 HEVC 编码器。
pub fn available() -> bool {
    ensure_com();
    ensure_mf();
    unsafe { find_encoder(1280, 720, 30, 2_000_000).is_some() }
}

pub struct HevcEncoder {
    transform: IMFTransform,
    w: u32,
    h: u32,
    provides_samples: bool,
    out_buf_size: u32,
    timestamp: i64,
    duration: i64,
}

// 仅在单一线程（capture_loop）内使用
unsafe impl Send for HevcEncoder {}

fn make_type(sub: &windows::core::GUID, w: u32, h: u32, fps: u32, bitrate: Option<u32>) -> WinResult<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pack(fps.max(1), 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        if let Some(br) = bitrate {
            t.SetUINT32(&MF_MT_AVG_BITRATE, br)?;
        }
        Ok(t)
    }
}

impl HevcEncoder {
    pub fn new(w: u32, h: u32, fps: u32, bitrate: u32) -> Option<Self> {
        ensure_com();
        ensure_mf();
        unsafe {
            // find_encoder 内已完成 HEVC 输出 + NV12 输入类型协商
            let transform = find_encoder(w, h, fps, bitrate)?;

            let info = transform.GetOutputStreamInfo(0).ok()?;
            let provides_samples = (info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) != 0;

            // 通知流开始
            let _ = transform.ProcessMessage(MFT_MESSAGE_TYPE(0x1000_0000), 0); // NOTIFY_BEGIN_STREAMING
            let _ = transform.ProcessMessage(MFT_MESSAGE_TYPE(0x1000_0003), 0); // NOTIFY_START_OF_STREAM

            Some(HevcEncoder {
                transform,
                w,
                h,
                provides_samples,
                out_buf_size: info.cbSize.max(w * h * 3 / 2),
                timestamp: 0,
                duration: (10_000_000 / fps.max(1) as i64).max(1),
            })
        }
    }

    /// 编码一帧 BGRA，返回 (Annex-B 码流, 是否关键帧)。失败返回 None。
    pub fn encode(&mut self, bgra: &[u8]) -> Option<(Vec<u8>, bool)> {
        unsafe {
            let mut nv12 = vec![0u8; (self.w * self.h * 3 / 2) as usize];
            bgra_to_nv12(bgra, self.w as usize, self.h as usize, &mut nv12);

            let buf = MFCreateMemoryBuffer(nv12.len() as u32).ok()?;
            {
                let mut p: *mut u8 = null_mut();
                buf.Lock(&mut p, None, Some(&mut 0u32)).ok()?;
                std::ptr::copy_nonoverlapping(nv12.as_ptr(), p, nv12.len());
                buf.Unlock().ok()?;
            }
            buf.SetCurrentLength(nv12.len() as u32).ok()?;

            let sample = MFCreateSample().ok()?;
            sample.AddBuffer(&buf).ok()?;
            sample.SetSampleTime(self.timestamp).ok()?;
            sample.SetSampleDuration(self.duration).ok()?;
            self.timestamp += self.duration;

            self.transform.ProcessInput(0, &sample, 0).ok()?;

            let mut out: Vec<u8> = Vec::new();
            for _ in 0..8 {
                let mut odb = MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: std::mem::ManuallyDrop::new(None),
                    dwStatus: 0,
                    pEvents: std::mem::ManuallyDrop::new(None),
                };
                if !self.provides_samples {
                    let ob = MFCreateMemoryBuffer(self.out_buf_size.max(1)).ok()?;
                    let os = MFCreateSample().ok()?;
                    os.AddBuffer(&ob).ok()?;
                    odb.pSample = std::mem::ManuallyDrop::new(Some(os));
                }
                let mut arr = [odb];
                let mut status = 0u32;
                match self.transform.ProcessOutput(0, &mut arr, &mut status) {
                    Ok(()) => {}
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => break,
                    Err(_) => break,
                }
                if let Some(s) = std::mem::ManuallyDrop::take(&mut arr[0].pSample) {
                    if let Ok(cb) = s.ConvertToContiguousBuffer() {
                        let mut p: *mut u8 = null_mut();
                        let mut len = 0u32;
                        if cb.Lock(&mut p, None, Some(&mut len)).is_ok() {
                            if !p.is_null() && len > 0 {
                                out.extend_from_slice(std::slice::from_raw_parts(p, len as usize));
                            }
                            let _ = cb.Unlock();
                        }
                    }
                }
                // 输出样本用完后释放
                if !self.provides_samples {
                    // 已在 ManuallyDrop::take 中释放
                }
                // 无更多输出则退出
                break;
            }
            if out.is_empty() {
                return None;
            }
            let annexb = to_annexb(&out);
            let key = detect_keyframe(&annexb);
            Some((annexb, key))
        }
    }
}

fn bgra_to_nv12(bgra: &[u8], w: usize, h: usize, dst: &mut [u8]) {
    let y_size = w * h;
    let (y_plane, uv_plane) = dst.split_at_mut(y_size);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let b = bgra[i] as i32;
            let g = bgra[i + 1] as i32;
            let r = bgra[i + 2] as i32;
            let yv = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
            y_plane[y * w + x] = yv.clamp(0, 255) as u8;
        }
    }
    let mut by = 0;
    while by < h {
        let mut bx = 0;
        while bx < w {
            let (mut r, mut g, mut b, mut cnt) = (0i32, 0i32, 0i32, 0i32);
            for yy in by..(by + 2).min(h) {
                for xx in bx..(bx + 2).min(w) {
                    let i = (yy * w + xx) * 4;
                    b += bgra[i] as i32;
                    g += bgra[i + 1] as i32;
                    r += bgra[i + 2] as i32;
                    cnt += 1;
                }
            }
            if cnt > 0 {
                r /= cnt;
                g /= cnt;
                b /= cnt;
            }
            let cb = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
            let cr = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
            let k = (by / 2) * w + (bx / 2) * 2;
            if k + 1 < uv_plane.len() {
                uv_plane[k] = cb.clamp(0, 255) as u8;
                uv_plane[k + 1] = cr.clamp(0, 255) as u8;
            }
            bx += 2;
        }
        by += 2;
    }
}

/// 若为长度前缀式（AVCC/hvcC），转成 Annex-B 起始码形式。
fn to_annexb(data: &[u8]) -> Vec<u8> {
    let is_annexb = data.len() >= 4
        && ((data[0] == 0 && data[1] == 0 && data[2] == 1)
            || (data[0] == 0 && data[1] == 0 && data[2] == 0 && data[3] == 1));
    if is_annexb {
        return data.to_vec();
    }
    let mut out = Vec::with_capacity(data.len() + 16);
    let mut i = 0;
    while i + 4 <= data.len() {
        let n = u32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
        i += 4;
        if n == 0 || i + n > data.len() {
            break;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&data[i..i + n]);
        i += n;
    }
    if out.is_empty() {
        data.to_vec()
    } else {
        out
    }
}

/// 扫描 Annex-B 码流中的 NAL 类型，判断是否含 IRAP/IDR（关键帧）。
fn detect_keyframe(data: &[u8]) -> bool {
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            let hdr = i + 3;
            if hdr < data.len() {
                let t = (data[hdr] >> 1) & 0x3f;
                if (16..=21).contains(&t) {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    // 诊断：枚举本机所有 HEVC 视频编码 MFT，打印数量与属性。
    #[test]
    fn enum_hevc_encoders() {
        ensure_com();
        ensure_mf();
        unsafe {
            let out_info = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_HEVC,
            };
            let cases: [(&str, MFT_ENUM_FLAG); 3] = [
                ("ALL", MFT_ENUM_FLAG(MFT_ENUM_FLAG_ALL.0)),
                (
                    "HARDWARE",
                    MFT_ENUM_FLAG(MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0),
                ),
                (
                    "ANY(no filter)",
                    MFT_ENUM_FLAG(0),
                ),
            ];
            for (label, flags) in cases {
                let mut arr: *mut Option<IMFActivate> = null_mut();
                let mut count: u32 = 0;
                let hr = MFTEnumEx(
                    MFT_CATEGORY_VIDEO_ENCODER,
                    flags,
                    None,
                    Some(&out_info),
                    &mut arr,
                    &mut count,
                );
                eprintln!("[HEVC {label}] ok={} count={}", hr.is_ok(), count);
                if hr.is_ok() && !arr.is_null() {
                    for i in 0..count as usize {
                        if let Some(a) = &*(arr.add(i)) {
                            let tf = a.GetUINT32(&MF_TRANSFORM_FLAGS_Attribute).unwrap_or(0);
                            let hw = tf & (MFT_ENUM_FLAG_HARDWARE.0 as u32) != 0;
                            let asyncm = tf & (MFT_ENUM_FLAG_ASYNCMFT.0 as u32) != 0;
                            eprintln!("   - idx={i} tf=0x{tf:x} hw={hw} async={asyncm}");
                        }
                    }
                    for i in 0..count as usize {
                        drop(read(arr.add(i)));
                    }
                    CoTaskMemFree(Some(arr as *const _));
                }
            }
        }
    }

    // 端到端：在本机建一个 HEVC 编码器并编码几帧 BGRA。
    #[test]
    fn hevc_encoder_smoke() {
        if !available() {
            eprintln!("[HEVC smoke] 无可用硬件编码器，跳过");
            return;
        }
        let (w, h) = (640u32, 480u32);
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for i in 0..(w * h) as usize {
            bgra[i * 4] = (i % w as usize) as u8;
            bgra[i * 4 + 1] = 128;
            bgra[i * 4 + 2] = 64;
            bgra[i * 4 + 3] = 255;
        }
        let mut enc = match HevcEncoder::new(w, h, 30, 2_000_000) {
            Some(e) => e,
            None => {
                eprintln!("[HEVC smoke] HevcEncoder::new 返回 None（类型协商失败）");
                return;
            }
        };
        let mut ok = false;
        for f in 0..3u8 {
            bgra[0] = bgra[0].wrapping_add(f);
            match enc.encode(&bgra) {
                Some((bs, key)) => {
                    eprintln!("[HEVC smoke] frame {f} bytes={} key={key}", bs.len());
                    if !bs.is_empty() {
                        ok = true;
                    }
                }
                None => eprintln!("[HEVC smoke] frame {f} encode None"),
            }
        }
        assert!(ok, "至少产生一帧 HEVC 输出");
    }

    #[test]
    fn hevc_debug_types() {
        ensure_com();
        ensure_mf();
        unsafe {
            let t = match find_encoder(640, 480, 30, 2_000_000) {
                Some(t) => t,
                None => {
                    eprintln!("[dbg] find_encoder None");
                    return;
                }
            };
            eprintln!("[dbg] got transform");
            let want_out = make_type(&MFVideoFormat_HEVC, 640, 480, 30, Some(2_000_000)).unwrap();
            match t.SetOutputType(0, &want_out, 0) {
                Ok(()) => eprintln!("[dbg] SetOutputType HEVC ok"),
                Err(e) => {
                    eprintln!("[dbg] SetOutputType HEVC err=0x{:08x}", e.code().0);
                    for i in 0..32u32 {
                        match t.GetOutputAvailableType(0, i) {
                            Ok(ot) => {
                                let sub = ot.GetGUID(&MF_MT_SUBTYPE).unwrap_or_default();
                                eprintln!("[dbg]  out[{i}] hevc={}", sub == MFVideoFormat_HEVC);
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
            let want_in = make_type(&MFVideoFormat_NV12, 640, 480, 30, None).unwrap();
            match t.SetInputType(0, &want_in, 0) {
                Ok(()) => eprintln!("[dbg] SetInputType NV12 ok"),
                Err(e) => {
                    eprintln!("[dbg] SetInputType NV12 err=0x{:08x}", e.code().0);
                    for i in 0..32u32 {
                        match t.GetInputAvailableType(0, i) {
                            Ok(it) => {
                                let sub = it.GetGUID(&MF_MT_SUBTYPE).unwrap_or_default();
                                let nv12 = sub == MFVideoFormat_NV12;
                                let i420 = sub == MFVideoFormat_I420;
                                let yuy2 = sub == MFVideoFormat_YUY2;
                                let nv12g = sub == MFVideoFormat_NV12;
                                eprintln!(
                                    "[dbg]  in[{i}] nv12={nv12} i420={i420} yuy2={yuy2} nv12b={nv12g}"
                                );
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn hevc_try_all() {
        ensure_com();
        ensure_mf();
        unsafe {
            let out_info = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_HEVC,
            };
            let mut arr: *mut Option<IMFActivate> = null_mut();
            let mut count: u32 = 0;
            if MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                MFT_ENUM_FLAG(MFT_ENUM_FLAG_ALL.0),
                None,
                Some(&out_info),
                &mut arr,
                &mut count,
            )
            .is_err()
            {
                return;
            }
            for i in 0..count as usize {
                if let Some(a) = &*(arr.add(i)) {
                    let tf = a.GetUINT32(&MF_TRANSFORM_FLAGS_Attribute).unwrap_or(0);
                    let hw = tf & (MFT_ENUM_FLAG_HARDWARE.0 as u32) != 0;
                    let tr: WinResult<IMFTransform> = a.ActivateObject();
                    match tr {
                        Ok(t) => {
                            let wo =
                                make_type(&MFVideoFormat_HEVC, 640, 480, 30, Some(2_000_000)).unwrap();
                            let out_ok = t.SetOutputType(0, &wo, 0).is_ok();
                            let wi = make_type(&MFVideoFormat_NV12, 640, 480, 30, None).unwrap();
                            let in_res = t.SetInputType(0, &wi, 0);
                            let in_code = match in_res {
                                Ok(()) => 0i32,
                                Err(e) => e.code().0,
                            };
                            eprintln!(
                                "[all] idx={i} hw={hw} outHEVC={out_ok} inNV12_code=0x{in_code:08x}"
                            );
                        }
                        Err(e) => eprintln!("[all] idx={i} hw={hw} activate err 0x{:08x}", e.code().0),
                    }
                }
            }
            for i in 0..count as usize {
                drop(read(arr.add(i)));
            }
            CoTaskMemFree(Some(arr as *const _));
        }
    }
}
