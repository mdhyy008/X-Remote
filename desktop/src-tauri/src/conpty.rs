// ConPTY 伪控制台：给被控端开一个真正的交互式终端会话。

use std::ffi::c_void;
use tokio::sync::mpsc;

use crate::winapi as w;

pub struct PtySession {
    hpc: w::HPCON,
    input: w::HANDLE,
    process: w::HANDLE,
}

impl PtySession {
    /// 启动 cmd.exe 伪终端，输出按 UTF-8 解码后推入 `out`。
    pub fn spawn(out: mpsc::UnboundedSender<String>) -> Result<PtySession, String> {
        unsafe { Self::spawn_inner(out) }
    }

    unsafe fn spawn_inner(out: mpsc::UnboundedSender<String>) -> Result<PtySession, String> {
        let mut input_read: w::HANDLE = 0;
        let mut input_write: w::HANDLE = 0;
        let mut output_read: w::HANDLE = 0;
        let mut output_write: w::HANDLE = 0;
        let sa = w::SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<w::SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: 0,
        };
        if w::CreatePipe(&mut input_read, &mut input_write, &sa, 0) == 0 {
            return Err("创建输入管道失败".into());
        }
        if w::CreatePipe(&mut output_read, &mut output_write, &sa, 0) == 0 {
            w::CloseHandle(input_read);
            w::CloseHandle(input_write);
            return Err("创建输出管道失败".into());
        }
        let mut hpc: w::HPCON = 0;
        let hr = w::CreatePseudoConsole(
            w::COORD { X: 120, Y: 30 },
            input_read,
            output_write,
            0,
            &mut hpc,
        );
        // 伪控制台已接管这两端
        w::CloseHandle(input_read);
        w::CloseHandle(output_write);
        if hr != 0 {
            w::CloseHandle(input_write);
            w::CloseHandle(output_read);
            return Err(format!("创建伪终端失败（0x{hr:08x}）"));
        }

        let mut list_size: usize = 0;
        w::InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut list_size);
        let mut list_buf = vec![0u8; list_size.max(1)];
        let list = list_buf.as_mut_ptr() as *mut c_void;
        if w::InitializeProcThreadAttributeList(list, 1, 0, &mut list_size) == 0
            || w::UpdateProcThreadAttribute(
                list,
                0,
                w::PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                hpc as *mut c_void,
                std::mem::size_of::<w::HPCON>(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) == 0
        {
            w::ClosePseudoConsole(hpc);
            w::CloseHandle(input_write);
            w::CloseHandle(output_read);
            return Err("初始化伪终端属性失败".into());
        }

        let mut si: w::STARTUPINFOEXW = std::mem::zeroed();
        si.StartupInfo.cb = std::mem::size_of::<w::STARTUPINFOEXW>() as u32;
        si.lpAttributeList = list;
        let mut pi: w::PROCESS_INFORMATION = std::mem::zeroed();
        let mut cmdline: Vec<u16> = "cmd.exe\0".encode_utf16().collect();
        let ok = w::CreateProcessW(
            std::ptr::null(),
            cmdline.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            w::EXTENDED_STARTUPINFO_PRESENT | w::CREATE_UNICODE_ENVIRONMENT,
            std::ptr::null_mut(),
            std::ptr::null(),
            &mut si,
            &mut pi,
        );
        w::DeleteProcThreadAttributeList(list);
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            w::ClosePseudoConsole(hpc);
            w::CloseHandle(input_write);
            w::CloseHandle(output_read);
            return Err(format!("启动终端进程失败：{err}"));
        }
        w::CloseHandle(pi.hThread);

        std::thread::spawn(move || {
            let mut buf = vec![0u8; 16 * 1024];
            let mut pending: Vec<u8> = Vec::new();
            loop {
                let mut read: u32 = 0;
                let ok = w::ReadFile(
                    output_read,
                    buf.as_mut_ptr() as *mut c_void,
                    buf.len() as u32,
                    &mut read,
                    std::ptr::null_mut(),
                );
                if ok == 0 || read == 0 {
                    break;
                }
                let text = push_bytes(&mut pending, &buf[..read as usize]);
                if !text.is_empty() && out.send(text).is_err() {
                    break;
                }
            }
            w::CloseHandle(output_read);
        });

        Ok(PtySession {
            hpc,
            input: input_write,
            process: pi.hProcess,
        })
    }

    pub fn write(&self, data: &str) {
        let bytes = data.as_bytes();
        let mut written: u32 = 0;
        unsafe {
            w::WriteFile(
                self.input,
                bytes.as_ptr() as *const c_void,
                bytes.len() as u32,
                &mut written,
                std::ptr::null_mut(),
            );
        }
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        unsafe {
            w::ResizePseudoConsole(
                self.hpc,
                w::COORD {
                    X: cols as i16,
                    Y: rows as i16,
                },
            );
        }
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        unsafe {
            w::TerminateProcess(self.process, 0);
            w::ClosePseudoConsole(self.hpc);
            w::CloseHandle(self.input);
            w::CloseHandle(self.process);
        }
    }
}

/// 按 UTF-8 增量解码，跨块被截断的多字节字符留到下一块再处理。
fn push_bytes(pending: &mut Vec<u8>, chunk: &[u8]) -> String {
    pending.extend_from_slice(chunk);
    let mut out = String::new();
    loop {
        match std::str::from_utf8(pending) {
            Ok(s) => {
                out.push_str(s);
                pending.clear();
                break;
            }
            Err(e) => {
                let valid = e.valid_up_to();
                if valid > 0 {
                    out.push_str(unsafe { std::str::from_utf8_unchecked(&pending[..valid]) });
                    pending.drain(..valid);
                }
                match e.error_len() {
                    Some(n) => {
                        out.push('\u{FFFD}');
                        pending.drain(..n);
                    }
                    None => break,
                }
            }
        }
    }
    out
}
