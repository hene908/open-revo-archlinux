//! Slint 挂件相关命令。
//!
//! 与 WebView2 插件是两套东西：插件跑在 WebView 里，挂件是 Slint 原生窗口。
//! 这里只负责把挂件进程拉起 / 关掉 / 列出来，遥测由后台节拍统一推送。

use serde_json::Value;

/// 拉起一个 Slint 挂件，返回进程 PID。
///
/// 前端调用：`invoke('launch_slint_widget', { path })`
#[tauri::command]
pub fn launch_slint_widget(path: String) -> Result<u32, String> {
    crate::hal::widgets::launch(&path)
}

/// 关闭指定挂件。
#[tauri::command]
pub fn close_slint_widget(pid: u32) -> bool {
    crate::hal::widgets::close(pid)
}

/// 当前运行中的挂件列表（含已退出进程的自动回收）。
#[tauri::command]
pub fn list_slint_widgets() -> Vec<Value> {
    crate::hal::widgets::list()
}
