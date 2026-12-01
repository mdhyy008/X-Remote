use std::process::Command;

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "XRemote";

pub fn set(enabled: bool) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let path = exe.to_string_lossy().to_string();
    if enabled {
        let _ = Command::new("reg")
            .args([
                "add",
                RUN_KEY,
                "/v",
                VALUE,
                "/t",
                "REG_SZ",
                "/d",
                &format!("\"{}\" --autostart", path),
                "/f",
            ])
            .output();
    } else {
        let _ = Command::new("reg")
            .args(["delete", RUN_KEY, "/v", VALUE, "/f"])
            .output();
    }
}
