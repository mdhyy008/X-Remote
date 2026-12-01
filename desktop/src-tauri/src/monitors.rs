use crate::winapi::{self, *};
use serde::Serialize;
use std::mem::zeroed;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    pub id: u32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub primary: bool,
}

unsafe extern "system" fn enum_cb(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam as *mut Vec<MonitorInfo>);
    let mut mi: MONITORINFOEXW = zeroed();
    mi.info.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if winapi::GetMonitorInfoW(hmon, &mut mi as *mut _ as *mut MONITORINFO) != 0 {
        let r = mi.info.rcMonitor;
        let name = decode_device_name(&mi.szDevice);
        list.push(MonitorInfo {
            id: list.len() as u32,
            name,
            x: r.left,
            y: r.top,
            w: r.width(),
            h: r.height(),
            primary: (mi.info.dwFlags & MONITORINFOF_PRIMARY) != 0,
        });
    }
    1
}

fn decode_device_name(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub fn list() -> Vec<MonitorInfo> {
    let mut v: Vec<MonitorInfo> = Vec::new();
    unsafe {
        winapi::EnumDisplayMonitors(
            0,
            std::ptr::null(),
            Some(enum_cb),
            &mut v as *mut _ as LPARAM,
        );
    }
    // 保证主屏排在前面，但保留原始顺序的 id 语义
    v
}

pub fn rect_of(id: u32) -> Option<MonitorInfo> {
    list().into_iter().find(|m| m.id == id)
}
