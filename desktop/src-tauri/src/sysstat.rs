// 系统与进程的 CPU / 内存占用采样（Win32，无额外依赖）。
// 本应用占用按进程树汇总：XRemote.exe 及其全部子进程（WebView2 的
// browser/gpu/network/storage 等进程都由本进程派生），与任务管理器口径一致。
use crate::winapi;
use serde::Serialize;
use std::sync::Mutex;

#[derive(Serialize, Clone, Copy, Default)]
#[serde(rename_all = "camelCase")]
pub struct SysStats {
    /// 全机 CPU 占用（0~100）
    pub cpu_total: f32,
    /// 本应用进程树 CPU 占用，相对全机（0~100）
    pub cpu_app: f32,
    pub mem_total: u64,
    pub mem_used: u64,
    /// 本应用进程树工作集合计
    pub mem_app: u64,
}

struct Sample {
    idle: u64,
    kernel: u64,
    user: u64,
    proc_kernel: u64,
    proc_user: u64,
}

static PREV: Mutex<Option<Sample>> = Mutex::new(None);

fn ft(f: &winapi::FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

/// 收集根进程及其所有后代进程 pid。
fn process_tree(root: u32) -> Vec<u32> {
    unsafe {
        let snap = winapi::CreateToolhelp32Snapshot(winapi::TH32CS_SNAPPROCESS, 0);
        if snap == winapi::INVALID_HANDLE_VALUE {
            return vec![root];
        }
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        let mut entry = winapi::PROCESSENTRY32W::default();
        if winapi::Process32FirstW(snap, &mut entry) != 0 {
            loop {
                pairs.push((entry.th32ProcessID, entry.th32ParentProcessID));
                if winapi::Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        winapi::CloseHandle(snap);

        let mut out = vec![root];
        let mut i = 0;
        while i < out.len() {
            let parent = out[i];
            for &(pid, ppid) in &pairs {
                if ppid == parent && pid != parent && !out.contains(&pid) {
                    out.push(pid);
                }
            }
            i += 1;
        }
        out
    }
}

fn read_cpu(pids: &[u32]) -> Option<Sample> {
    unsafe {
        let (mut idle, mut kernel, mut user) = (
            winapi::FILETIME::default(),
            winapi::FILETIME::default(),
            winapi::FILETIME::default(),
        );
        if winapi::GetSystemTimes(&mut idle, &mut kernel, &mut user) == 0 {
            return None;
        }
        let (mut proc_kernel, mut proc_user) = (0u64, 0u64);
        for &pid in pids {
            let h = winapi::OpenProcess(winapi::PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h == 0 {
                continue;
            }
            let (mut c, mut e, mut pk, mut pu) = (
                winapi::FILETIME::default(),
                winapi::FILETIME::default(),
                winapi::FILETIME::default(),
                winapi::FILETIME::default(),
            );
            if winapi::GetProcessTimes(h, &mut c, &mut e, &mut pk, &mut pu) != 0 {
                proc_kernel += ft(&pk);
                proc_user += ft(&pu);
            }
            winapi::CloseHandle(h);
        }
        Some(Sample {
            idle: ft(&idle),
            kernel: ft(&kernel),
            user: ft(&user),
            proc_kernel,
            proc_user,
        })
    }
}

fn app_memory(pids: &[u32]) -> u64 {
    let mut total = 0u64;
    unsafe {
        for &pid in pids {
            let h = winapi::OpenProcess(
                winapi::PROCESS_QUERY_LIMITED_INFORMATION | winapi::PROCESS_VM_READ,
                0,
                pid,
            );
            if h == 0 {
                continue;
            }
            let mut pmc = winapi::PROCESS_MEMORY_COUNTERS {
                cb: std::mem::size_of::<winapi::PROCESS_MEMORY_COUNTERS>() as u32,
                ..Default::default()
            };
            if winapi::GetProcessMemoryInfo(h, &mut pmc, pmc.cb) != 0 {
                total += pmc.WorkingSetSize as u64;
            }
            winapi::CloseHandle(h);
        }
    }
    total
}

pub fn sample() -> SysStats {
    let mut stats = SysStats::default();

    unsafe {
        let mut mem = winapi::MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<winapi::MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if winapi::GlobalMemoryStatusEx(&mut mem) != 0 {
            stats.mem_total = mem.ullTotalPhys;
            stats.mem_used = mem.ullTotalPhys.saturating_sub(mem.ullAvailPhys);
        }
    }

    let pids = process_tree(unsafe { winapi::GetCurrentProcessId() });
    stats.mem_app = app_memory(&pids);

    if let Some(now) = read_cpu(&pids) {
        let mut prev = PREV.lock().unwrap();
        if let Some(p) = prev.as_ref() {
            // GetSystemTimes 的 kernel 时间含 idle，全机总能力 = kernel + user
            let d_idle = now.idle.saturating_sub(p.idle);
            let d_kernel = now.kernel.saturating_sub(p.kernel);
            let d_user = now.user.saturating_sub(p.user);
            let total = d_kernel.saturating_add(d_user);
            if total > 0 {
                let busy = total.saturating_sub(d_idle);
                stats.cpu_total = (busy as f64 / total as f64 * 100.0) as f32;
                let d_proc = now
                    .proc_kernel
                    .saturating_sub(p.proc_kernel)
                    .saturating_add(now.proc_user.saturating_sub(p.proc_user));
                stats.cpu_app = (d_proc.min(total) as f64 / total as f64 * 100.0) as f32;
            }
        }
        *prev = Some(now);
    }

    stats.cpu_total = stats.cpu_total.clamp(0.0, 100.0);
    stats.cpu_app = stats.cpu_app.clamp(0.0, stats.cpu_total.max(0.0));
    stats
}
