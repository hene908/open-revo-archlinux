//! 窗口尺寸与形态控制（托盘抽屉 / 展开面板）。

use tauri::Manager;

const MINI_W: f64 = 395.0;
const MINI_H: f64 = 622.0;
const EXPANDED_W: f64 = 1180.0;
const EXPANDED_H: f64 = 760.0;

fn apply(app: &tauri::AppHandle, w: f64, h: f64) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.set_size(tauri::LogicalSize::new(w, h));
    }
}

#[tauri::command]
pub fn resize_window(expanded: bool, app: tauri::AppHandle) -> Result<(), String> {
    if expanded {
        apply(&app, EXPANDED_W, EXPANDED_H);
    } else {
        apply(&app, MINI_W, MINI_H);
    }
    Ok(())
}

#[tauri::command]
pub fn fit_mini_window_height(target_height: f64, app: tauri::AppHandle) -> Result<f64, String> {
    let h = target_height.clamp(160.0, 1400.0);
    apply(&app, MINI_W, h);
    Ok(h)
}

#[tauri::command]
pub fn toggle_maximize_window(app: tauri::AppHandle) -> Result<bool, String> {
    let Some(win) = app.get_webview_window("main") else {
        return Err("主窗口不存在".into());
    };
    let maximized = win.is_maximized().unwrap_or(false);
    if maximized {
        let _ = win.unmaximize();
    } else {
        let _ = win.maximize();
    }
    Ok(!maximized)
}

#[tauri::command]
pub fn toggle_screen_flip(app: tauri::AppHandle) -> Result<bool, String> {
    // 旋转屏幕：X11 下用 xrandr
    let out = std::process::Command::new("xrandr")
        .args(["--query"])
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    let output = text
        .lines()
        .find(|l| l.contains(" connected") && (l.contains("eDP") || l.contains("LVDS")))
        .and_then(|l| l.split_whitespace().next())
        .unwrap_or("eDP-1")
        .to_string();
    let flipped = text.contains("(normal left inverted right x axis y axis)") && text.contains(" inverted ");
    let rot = if flipped { "normal" } else { "inverted" };
    let ok = std::process::Command::new("xrandr")
        .args(["--output", output.as_str(), "--rotate", rot])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let _ = app;
    if ok {
        Ok(rot == "inverted")
    } else {
        Err("Wayland 或未安装 xrandr，无法旋转屏幕".into())
    }
}
