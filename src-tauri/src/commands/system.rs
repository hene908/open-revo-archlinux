//! 系统命令：配置、日志、自启、数据目录、更新、OSD、窗口、剪贴板、机型档案。

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

use super::{emit_all, st};
use crate::state::{config_dir, data_dir, AppState};

pub fn open_path(path: &Path) -> Result<(), String> {
    let p = path.to_string_lossy().to_string();
    std::process::Command::new("xdg-open")
        .arg(&p)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("xdg-open 失败: {e}"))
}

// ───────────────────────── 配置 ─────────────────────────

#[tauri::command]
pub fn get_app_config(app: tauri::AppHandle) -> Value {
    Value::Object(st(&app).cfg.lock().clone())
}

#[tauri::command]
pub fn save_app_config(cfg: Value, app: tauri::AppHandle) -> Result<(), String> {
    let state = st(&app);
    if let Value::Object(m) = cfg {
        let mut guard = state.cfg.lock();
        for (k, v) in m {
            guard.insert(k, v);
        }
        drop(guard);
        state.persist();
    }
    Ok(())
}

#[tauri::command]
pub fn get_classic_webview(app: tauri::AppHandle) -> bool {
    st(&app).get_bool("use_classic_webview", false)
}

#[tauri::command]
pub fn set_classic_webview(enabled: bool, app: tauri::AppHandle) -> Result<(), String> {
    st(&app).set("use_classic_webview", Value::from(enabled));
    Ok(())
}

#[tauri::command]
pub fn get_update_channel(app: tauri::AppHandle) -> String {
    st(&app).get_string("update_channel", "stable")
}

#[tauri::command]
pub fn set_update_channel(channel: String, app: tauri::AppHandle) -> Result<(), String> {
    st(&app).set("update_channel", Value::from(channel));
    Ok(())
}

#[tauri::command]
pub fn get_mini_auto_hide(app: tauri::AppHandle) -> bool {
    st(&app).get_bool("mini_auto_hide", true)
}

#[tauri::command]
pub fn set_mini_auto_hide(enabled: bool, app: tauri::AppHandle) -> Result<(), String> {
    st(&app).set("mini_auto_hide", Value::from(enabled));
    Ok(())
}

#[tauri::command]
pub fn get_wake_window_mode(app: tauri::AppHandle) -> String {
    st(&app).get_string("wake_window_mode", "mini")
}

#[tauri::command]
pub fn set_wake_window_mode(mode: String, app: tauri::AppHandle) -> Result<(), String> {
    st(&app).set("wake_window_mode", Value::from(mode));
    Ok(())
}

// ───────────────────────── 日志 ─────────────────────────

fn log_file() -> PathBuf {
    data_dir().join("open-revo.log")
}

fn log_status(state: &AppState) -> Value {
    // 注意：parking_lot Mutex 不可重入，必须逐个取出，不能在同一表达式里重复加锁
    let level = *state.log_level.lock();
    let filter = state.log_filter.lock().clone();
    json!({
        "visible": false,
        "enabled": level > 0,
        "level": level,
        "path": log_file().to_string_lossy(),
        "filter": filter,
    })
}

#[tauri::command]
pub fn get_log_status(app: tauri::AppHandle) -> Value {
    log_status(&st(&app))
}

#[tauri::command]
pub fn set_log_level(level: u8, app: tauri::AppHandle) -> Value {
    let state = st(&app);
    *state.log_level.lock() = level;
    log_status(&state)
}

#[tauri::command]
pub fn set_log_filter(filter: Option<String>, app: tauri::AppHandle) -> Value {
    let state = st(&app);
    *state.log_filter.lock() = filter;
    log_status(&state)
}

#[tauri::command]
pub fn open_log_file() -> Result<(), String> {
    open_path(&log_file())
}

#[tauri::command]
#[allow(unused_variables)]
pub fn plugin_log(plugin_id: String, level: String, message: String, tag: Option<String>) -> Result<(), String> {
    Ok(())
}

// ───────────────────────── 数据目录 ─────────────────────────

#[tauri::command]
pub fn get_user_data_dir_info() -> Result<Value, String> {
    Ok(json!({
        "path": data_dir().to_string_lossy(),
        "mode": "standard",
    }))
}

#[tauri::command]
pub fn open_user_data_dir() -> Result<(), String> {
    let d = data_dir();
    std::fs::create_dir_all(&d).ok();
    open_path(&d)
}

#[tauri::command]
pub fn clear_user_data_dir() -> Result<String, String> {
    let d = data_dir();
    if d.exists() {
        for e in std::fs::read_dir(&d).map_err(|e| e.to_string())?.flatten() {
            let p = e.path();
            if p.is_dir() {
                let _ = std::fs::remove_dir_all(&p);
            } else {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    Ok(d.to_string_lossy().to_string())
}

#[tauri::command]
pub fn migrate_user_data_dir(target_path: String) -> Result<String, String> {
    let src = data_dir();
    let dst = PathBuf::from(&target_path);
    std::fs::create_dir_all(&dst).map_err(|e| e.to_string())?;
    if src.exists() {
        for e in std::fs::read_dir(&src).map_err(|e| e.to_string())?.flatten() {
            let from = e.path();
            let to = dst.join(e.file_name());
            let _ = std::fs::copy(&from, &to);
        }
    }
    Ok(dst.to_string_lossy().to_string())
}

#[tauri::command]
pub fn open_plugins_dir() -> Result<(), String> {
    let d = data_dir().join("plugins");
    std::fs::create_dir_all(&d).ok();
    open_path(&d)
}

// ───────────────────────── 自启 / 重启 ─────────────────────────

#[tauri::command]
pub fn set_autostart_enabled(enabled: bool, app: tauri::AppHandle) -> Result<bool, String> {
    let r = crate::hal::autostart::set_enabled(enabled)?;
    st(&app).set("autostart", Value::from(r));
    Ok(r)
}

#[tauri::command]
pub fn restart_app(app: tauri::AppHandle) -> Result<(), String> {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).spawn();
    }
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub fn reboot_computer() -> Result<(), String> {
    std::process::Command::new("systemctl")
        .arg("reboot")
        .status()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

// ───────────────────────── 更新 ─────────────────────────

#[tauri::command]
#[allow(unused_variables)]
pub fn check_for_updates_cmd(channel: Option<String>, preferred_source: Option<String>) -> Result<Value, String> {
    // Linux 版通过 AUR / 包管理器分发，内置更新器仅做占位，避免误覆盖 pacman 管理的文件
    Ok(json!({
        "has_update": false,
        "channel": channel.unwrap_or_else(|| "stable".into()),
        "current_version": env!("CARGO_PKG_VERSION"),
        "current_commit": "",
        "latest_version": env!("CARGO_PKG_VERSION"),
        "latest_commit": "",
        "display_version": env!("CARGO_PKG_VERSION"),
        "notes": "Arch Linux 版请通过 AUR / pacman 更新：yay -Syu open-revo-git",
        "chosen_source": "pacman",
        "asset_type": "binary_only",
        "filename": "",
        "download_url": "",
        "size": 0,
        "sha256": "",
    }))
}

#[tauri::command]
#[allow(unused_variables)]
pub fn download_and_install_update_cmd(download_url: String, expected_sha256: String, filename: String, is_installer: bool) -> Result<(), String> {
    Err("Arch 版不支持自更新，请使用 pacman / AUR".into())
}

// ───────────────────────── OSD ─────────────────────────

#[tauri::command]
pub fn get_osd_config(app: tauri::AppHandle) -> Result<Value, String> {
    Ok(st(&app)
        .get("osd")
        .unwrap_or(json!({ "enabled": true, "theme": "dark", "scale": "medium", "position": "top-center" })))
}

fn save_osd(app: &tauri::AppHandle, config: Option<Value>, enabled: Option<bool>, theme: Option<String>, scale: Option<String>, position: Option<String>) -> Result<(), String> {
    let state = st(app);
    let mut cur = state
        .get("osd")
        .unwrap_or(json!({ "enabled": true, "theme": "dark", "scale": "medium", "position": "top-center" }));
    if let Some(Value::Object(m)) = config {
        for (k, v) in m {
            cur[k] = v;
        }
    }
    if let Some(v) = enabled {
        cur["enabled"] = Value::from(v);
    }
    if let Some(v) = theme {
        cur["theme"] = Value::from(v);
    }
    if let Some(v) = scale {
        cur["scale"] = Value::from(v);
    }
    if let Some(v) = position {
        cur["position"] = Value::from(v);
    }
    state.set("osd", cur);
    Ok(())
}

#[tauri::command]
pub fn set_osd_config(app: tauri::AppHandle, config: Option<Value>, enabled: Option<bool>, theme: Option<String>, scale: Option<String>, position: Option<String>) -> Result<(), String> {
    save_osd(&app, config, enabled, theme, scale, position)
}

#[tauri::command]
pub fn save_osd_config(app: tauri::AppHandle, config: Option<Value>, enabled: Option<bool>, theme: Option<String>, scale: Option<String>, position: Option<String>) -> Result<(), String> {
    save_osd(&app, config, enabled, theme, scale, position)
}

#[tauri::command]
pub fn trigger_osd_preview(app: tauri::AppHandle) -> Result<(), String> {
    emit_all(&app, "osd-preview", json!({ "text": "OSD 预览" }));
    Ok(())
}

#[tauri::command]
pub fn show_osd_window(app: tauri::AppHandle) {
    emit_all(&app, "osd-show", ());
}

#[tauri::command]
pub fn hide_osd_window(app: tauri::AppHandle) {
    emit_all(&app, "osd-hide", ());
}

// ───────────────────────── 窗口 ─────────────────────────

#[tauri::command]
pub fn report_window_visibility(visible: bool, app: tauri::AppHandle) -> Result<(), String> {
    *st(&app).window_visible.lock() = visible;
    Ok(())
}

#[tauri::command]
pub fn get_telemetry_heartbeat_status(app: tauri::AppHandle) -> Result<Value, String> {
    Ok(json!({ "alive": true, "uptime_ms": st(&app).boot.elapsed().as_millis() as u64 }))
}

#[tauri::command]
#[allow(unused_variables)]
pub fn register_telemetry_consumer(consumer_id: String, sensors: Option<Vec<String>>) -> Result<(), String> {
    Ok(())
}

#[tauri::command]
#[allow(unused_variables)]
pub fn unregister_telemetry_consumer(consumer_id: String) -> Result<(), String> {
    Ok(())
}

#[tauri::command]
pub fn emit_plugin_broadcast(event: String, payload: Value, app: tauri::AppHandle) -> Result<(), String> {
    emit_all(&app, &event, payload);
    Ok(())
}

// ───────────────────────── 皮肤 / 背景 ─────────────────────────

#[tauri::command]
pub fn get_active_skin(app: tauri::AppHandle) -> Result<Option<String>, String> {
    Ok(st(&app).get("active_skin").and_then(|v| v.as_str().map(|s| s.to_string())))
}

#[tauri::command]
pub fn set_active_skin(skin_id: Option<String>, app: tauri::AppHandle) -> Result<(), String> {
    st(&app).set("active_skin", skin_id.map(Value::from).unwrap_or(Value::Null));
    Ok(())
}

#[tauri::command]
pub fn get_active_background(app: tauri::AppHandle) -> Result<Option<String>, String> {
    Ok(st(&app).get("active_background").and_then(|v| v.as_str().map(|s| s.to_string())))
}

#[tauri::command]
pub fn set_active_background(background_id: Option<String>, app: tauri::AppHandle) -> Result<(), String> {
    st(&app).set("active_background", background_id.map(Value::from).unwrap_or(Value::Null));
    Ok(())
}

// ───────────────────────── 杂项 ─────────────────────────

#[tauri::command]
pub fn open_external_url(url: String) -> Result<bool, String> {
    std::process::Command::new("xdg-open")
        .arg(&url)
        .spawn()
        .map(|_| true)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn write_clipboard(text: String) -> Result<bool, String> {
    use std::io::Write;
    let tools: [(&str, Vec<&str>); 3] = [
        ("wl-copy", vec![]),
        ("xclip", vec!["-selection", "clipboard"]),
        ("xsel", vec!["--clipboard", "--input"]),
    ];
    for (cmd, args) in tools {
        if let Ok(mut child) = std::process::Command::new(cmd)
            .args(&args)
            .stdin(std::process::Stdio::piped())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            let _ = child.wait();
            return Ok(true);
        }
    }
    Err("未找到剪贴板工具（wl-clipboard / xclip / xsel）".into())
}

#[tauri::command]
pub fn get_boot_log(app: tauri::AppHandle) -> Result<String, String> {
    Ok(format!("OpenRevo Linux 启动完成，用时 {} ms", st(&app).boot.elapsed().as_millis()))
}

/// 往 `boot.log` 追加一条启动阶段记录。
///
/// 排查"打不开"类问题时按顺序看这个文件：
/// `[APP_START]` 出现 = 进程起来了；`[FRONTEND_READY]` 出现 = 前端加载完成且 IPC 打通。
/// 只有前者没有后者，说明问题在 WebView 加载或前端 JS 早期报错。
pub fn boot_trace(tag: &str, msg: &str) {
    use std::io::Write;
    let dir = data_dir();
    // 目录可能还不存在（首次启动），不建就写不进去
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("boot.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "{} [{tag}] {msg}", crate::state::now_iso());
    }
}

#[tauri::command]
pub fn frontend_ready(app: tauri::AppHandle) -> Result<u64, String> {
    let state = st(&app);
    let ms = state.boot.elapsed().as_millis() as u64;

    // 前端挂载完成并成功走通 IPC 才会走到这里
    boot_trace(
        "FRONTEND_READY",
        &format!("前端已挂载，IPC 可用，耗时 {ms} ms"),
    );

    Ok(ms)
}

// ───────────────────────── 机型档案 ─────────────────────────

fn models_file() -> PathBuf {
    config_dir().join("models.json")
}

#[tauri::command]
pub fn get_models_file_path() -> String {
    models_file().to_string_lossy().to_string()
}

#[tauri::command]
pub fn reload_model_profiles() -> Result<Value, String> {
    Ok(json!({ "hardware_read": false }))
}

#[tauri::command]
pub fn open_models_in_notepad() -> Result<(), String> {
    let f = models_file();
    if !f.exists() {
        std::fs::create_dir_all(config_dir()).ok();
        let _ = std::fs::write(&f, "{\n  \"models\": []\n}\n");
    }
    open_path(&f)
}

#[tauri::command]
pub fn export_models_json() -> Result<Option<String>, String> {
    Ok(std::fs::read_to_string(models_file()).ok())
}

#[tauri::command]
pub fn import_models_json(json_content: String) -> Result<String, String> {
    serde_json::from_str::<Value>(&json_content).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(config_dir()).map_err(|e| e.to_string())?;
    std::fs::write(models_file(), json_content).map_err(|e| e.to_string())?;
    Ok(models_file().to_string_lossy().to_string())
}

#[tauri::command]
pub fn get_model_profile_info() -> Value {
    json!({
        "matched": false,
        "model_id": "",
        "model_name": crate::hal::sysfs::product_name(),
        "source": "linux_generic",
        "confidence": 0.0,
    })
}

#[tauri::command]
pub fn get_module_toggles(app: tauri::AppHandle) -> Value {
    st(&app).get("module_toggles").unwrap_or(json!({}))
}

#[tauri::command]
pub fn set_module_enabled(id: String, enabled: bool, app: tauri::AppHandle) -> Result<bool, String> {
    let state = st(&app);
    let mut m = state.get("module_toggles").unwrap_or(json!({}));
    m[id.as_str()] = Value::from(enabled);
    state.set("module_toggles", m);
    Ok(enabled)
}

#[tauri::command]
pub fn export_device_diagnostic_report(app: tauri::AppHandle) -> Result<String, String> {
    let state = st(&app);
    // 先取出 EC 信息并释放锁，避免与 get_model_capabilities 内部再次加锁造成死锁
    let (ec_available, ec_writable, ec_path, ec_error) = {
        let mut ec = state.ec.lock();
        ec.probe();
        (
            ec.available(),
            ec.writable(),
            ec.path().map(|p| p.to_string_lossy().to_string()),
            ec.last_error.clone(),
        )
    };
    let hardware = super::build_hardware_state(&state);
    let capabilities = super::hw::get_model_capabilities(app.clone());
    let fan_table = super::tuning::get_fan_table_status(app.clone());
    let gpu_mode = crate::hal::gpumode::status_json();
    let report = json!({
        "generated_at": crate::state::now_iso(),
        "hardware": hardware,
        "capabilities": capabilities,
        "fan_table": fan_table,
        "gpu_mode": gpu_mode,
        "ec": {
            "available": ec_available,
            "writable": ec_writable,
            "path": ec_path,
            "error": ec_error,
        },
        "platform": {
            "vendor": crate::hal::sysfs::sys_vendor(),
            "product": crate::hal::sysfs::product_name(),
            "board": crate::hal::sysfs::board_name(),
            "profile_choices": crate::hal::sysfs::platform_profile_options(),
        }
    });
    let path = data_dir().join("diagnostic.json");
    std::fs::create_dir_all(data_dir()).ok();
    std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap_or_default()).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
pub fn get_cloud_icc_identity() -> Result<Value, String> {
    Ok(json!({ "device_id": "", "supported": false }))
}

#[tauri::command]
#[allow(unused_variables)]
pub fn fetch_cloud_icc_profile(candidate: String, method: Option<String>, server_url: Option<String>) -> Result<Value, String> {
    Err("云 ICC 校色在 Linux 版未接入".into())
}

// 供 OSD 独立窗口使用
pub fn ensure_osd_window(app: &tauri::AppHandle) -> Result<(), String> {
    if app.get_webview_window("osd").is_some() {
        return Ok(());
    }
    WebviewWindowBuilder::new(app, "osd", WebviewUrl::App("index.html".into()))
        .title("OSD")
        .inner_size(360.0, 90.0)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .build()
        .map(|_| ())
        .map_err(|e| e.to_string())
}
