use crate::winapi::*;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

struct State {
    count: usize,
    saved: Option<Vec<u16>>,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(State {
            count: 0,
            saved: None,
        })
    })
}

fn get_wallpaper() -> Option<Vec<u16>> {
    let mut buf = vec![0u16; 1024];
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            buf.as_mut_ptr() as *mut c_void,
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
    if len == 0 {
        return None;
    }
    buf.truncate(len + 1);
    Some(buf)
}

fn set_wallpaper(path: Option<&[u16]>) {
    let mut empty = [0u16; 1];
    let ptr = match path {
        Some(p) => p.as_ptr() as *mut c_void,
        None => empty.as_mut_ptr() as *mut c_void,
    };
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            ptr,
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        );
    }
}

fn acquire() {
    let mut st = state().lock().unwrap();
    if st.count == 0 {
        st.saved = get_wallpaper();
        set_wallpaper(None);
    }
    st.count += 1;
}

fn release() {
    let mut st = state().lock().unwrap();
    if st.count == 0 {
        return;
    }
    st.count -= 1;
    if st.count == 0 {
        if let Some(p) = st.saved.take() {
            set_wallpaper(Some(&p));
        } else {
            set_wallpaper(None);
        }
    }
}

/// 会话期间移除桌面壁纸，最后一个会话结束时恢复。
pub struct WallpaperGuard(());

impl Drop for WallpaperGuard {
    fn drop(&mut self) {
        release();
    }
}

pub fn guard() -> WallpaperGuard {
    acquire();
    WallpaperGuard(())
}
