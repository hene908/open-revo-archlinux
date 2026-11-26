//! XDG 自启动管理（替代 Windows 注册表 Run 项）。

use std::path::PathBuf;

fn autostart_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("autostart")
}

fn desktop_file() -> PathBuf {
    autostart_dir().join("open-revo.desktop")
}

pub fn is_enabled() -> bool {
    desktop_file().exists()
}

pub fn set_enabled(enabled: bool) -> Result<bool, String> {
    let path = desktop_file();
    if !enabled {
        if path.exists() {
            std::fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
        return Ok(false);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(autostart_dir()).map_err(|e| e.to_string())?;
    let content = format!(
        "[Desktop Entry]\nType=Application\nName=OpenRevo\nComment=Mechrevo Control Center (Linux)\nExec={}\nIcon=open-revo\nTerminal=false\nX-GNOME-Autostart-enabled=true\nCategories=System;Settings;\n",
        exe.display()
    );
    std::fs::write(&path, content).map_err(|e| e.to_string())?;
    Ok(true)
}
