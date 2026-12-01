use crate::winapi::{self, *};

fn send(input: INPUT) {
    unsafe {
        winapi::SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
    }
}

pub fn set_cursor(x: i32, y: i32) {
    unsafe {
        winapi::SetCursorPos(x, y);
    }
}

fn mouse_event(flags: u32, data: u32) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        u: INPUT_UNION {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    send(input);
}

/// button: 0=左 1=中 2=右 3=X1 4=X2
pub fn mouse_button(x: i32, y: i32, button: u8, down: bool) {
    set_cursor(x, y);
    let (flags, data) = match button {
        1 => (if down { MOUSEEVENTF_MIDDLEDOWN } else { MOUSEEVENTF_MIDDLEUP }, 0),
        2 => (if down { MOUSEEVENTF_RIGHTDOWN } else { MOUSEEVENTF_RIGHTUP }, 0),
        3 => (if down { MOUSEEVENTF_XDOWN } else { MOUSEEVENTF_XUP }, XBUTTON1),
        4 => (if down { MOUSEEVENTF_XDOWN } else { MOUSEEVENTF_XUP }, XBUTTON2),
        _ => (if down { MOUSEEVENTF_LEFTDOWN } else { MOUSEEVENTF_LEFTUP }, 0),
    };
    mouse_event(flags, data);
}

pub fn wheel(x: i32, y: i32, delta: i32) {
    set_cursor(x, y);
    mouse_event(MOUSEEVENTF_WHEEL, delta as u32);
}

pub fn key(scan: u16, extended: bool, down: bool) {
    if scan == 0 {
        return;
    }
    let mut flags = KEYEVENTF_SCANCODE;
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        u: INPUT_UNION {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    send(input);
}
