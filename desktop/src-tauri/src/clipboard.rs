// 剪贴板文本读写（仅 CF_UNICODETEXT，够同步文本用）。
use crate::winapi::*;

const MAX_UNITS: usize = 1_000_000;

pub fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

pub fn get_text() -> Option<String> {
    unsafe {
        if OpenClipboard(0) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT);
        if h == 0 {
            CloseClipboard();
            return None;
        }
        let p = GlobalLock(h) as *const u16;
        if p.is_null() {
            CloseClipboard();
            return None;
        }
        let mut len = 0usize;
        while len < MAX_UNITS && *p.add(len) != 0 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
        GlobalUnlock(h);
        CloseClipboard();
        Some(s)
    }
}

/// 读取资源管理器复制到剪贴板的文件/文件夹列表（CF_HDROP，只返回存在的项）。
pub fn get_files() -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(0) != 0 {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if !opened {
            return out;
        }
        let h = GetClipboardData(CF_HDROP);
        if h != 0 {
            let count = DragQueryFileW(h, 0xFFFF_FFFF, std::ptr::null_mut(), 0);
            for i in 0..count {
                let len = DragQueryFileW(h, i, std::ptr::null_mut(), 0);
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; len as usize + 1];
                let n = DragQueryFileW(h, i, buf.as_mut_ptr(), buf.len() as u32);
                if n == 0 {
                    continue;
                }
                let s = String::from_utf16_lossy(&buf[..n as usize]);
                if std::path::Path::new(&s).exists() {
                    out.push(s);
                }
            }
        }
        CloseClipboard();
    }
    out
}

#[repr(C)]
struct DropFiles {
    p_files: u32,
    pt_x: i32,
    pt_y: i32,
    f_nc: BOOL,
    f_wide: BOOL,
}

/// 把一组本地文件放进剪贴板（CF_HDROP），供资源管理器/桌面粘贴。成功返回 true。
pub fn set_files(paths: &[String]) -> bool {
    if paths.is_empty() {
        return false;
    }
    let mut wide: Vec<u16> = Vec::new();
    for p in paths {
        wide.extend(p.encode_utf16());
        wide.push(0);
    }
    wide.push(0);
    let header = std::mem::size_of::<DropFiles>();
    let bytes = header + wide.len() * 2;
    unsafe {
        // 剪贴板常被别的进程短暂占用，重试几次再放弃
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(0) != 0 {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if !opened {
            return false;
        }
        EmptyClipboard();
        let mut ok = false;
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if h != 0 {
            let p = GlobalLock(h) as *mut u8;
            if !p.is_null() {
                let df = DropFiles {
                    p_files: header as u32,
                    pt_x: 0,
                    pt_y: 0,
                    f_nc: 0,
                    f_wide: 1,
                };
                std::ptr::copy_nonoverlapping(&df as *const DropFiles as *const u8, p, header);
                std::ptr::copy_nonoverlapping(
                    wide.as_ptr() as *const u8,
                    p.add(header),
                    wide.len() * 2,
                );
                GlobalUnlock(h);
                if SetClipboardData(CF_HDROP, h) == 0 {
                    GlobalFree(h);
                } else {
                    ok = true;
                }
            } else {
                GlobalFree(h);
            }
        }
        CloseClipboard();
        ok
    }
}

pub fn set_text(text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if OpenClipboard(0) == 0 {
            return;
        }
        EmptyClipboard();
        let bytes = wide.len() * 2;
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if h != 0 {
            let p = GlobalLock(h) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                GlobalUnlock(h);
                SetClipboardData(CF_UNICODETEXT, h);
            }
        }
        CloseClipboard();
    }
}
