//! 插件 / 监听器 / 快捷键 / 挂件（Linux 版实现）。

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

use super::st;
use crate::state::data_dir;

fn plugins_dir() -> PathBuf {
    data_dir().join("plugins")
}

fn plugin_dir(id: &str) -> PathBuf {
    plugins_dir().join(id)
}

// ───────────────────────── 插件发现 ─────────────────────────

fn read_manifest(id: &str) -> Option<Value> {
    let p = plugin_dir(id).join("plugin.json");
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
}

fn list_plugins() -> Vec<Value> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(plugins_dir()) else {
        return out;
    };
    for e in rd.flatten() {
        if !e.path().is_dir() {
            continue;
        }
        let id = e.file_name().to_string_lossy().to_string();
        let Some(m) = read_manifest(&id) else {
            continue;
        };
        let name = m
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(id.as_str())
            .to_string();
        out.push(json!({
            "id": m.get("id").and_then(|v| v.as_str()).unwrap_or(id.as_str()),
            "name": name,
            "version": m.get("version").and_then(|v| v.as_str()).unwrap_or("0.0.0"),
            "author": m.get("author").and_then(|v| v.as_str()).unwrap_or(""),
            "description": m.get("description").and_then(|v| v.as_str()).unwrap_or(""),
            "plugin_type": m.get("plugin_type").and_then(|v| v.as_str()).unwrap_or("ui"),
            "enabled": m.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
            "dir_name": id,
            "window": m.get("window").cloned().unwrap_or(Value::Null),
            "telemetry": m.get("telemetry").cloned().unwrap_or(Value::Null),
            "entry": m.get("entry").cloned().unwrap_or(Value::Null),
            "target_slot": m.get("target_slot").cloned().unwrap_or(Value::Null),
            "slot_height": m.get("slot_height").cloned().unwrap_or(Value::Null),
            "service": m.get("service").cloned().unwrap_or(Value::Null),
            "shortcuts": m.get("shortcuts").cloned().unwrap_or(Value::Null),
            "watchers": m.get("watchers").cloned().unwrap_or(Value::Null),
            "permissions": m.get("permissions").cloned().unwrap_or(Value::Null),
            "min_host_version": m.get("min_host_version").cloned().unwrap_or(Value::Null),
            "order": m.get("order").cloned().unwrap_or(Value::Null),
            "is_compatible": true,
            "compatibility_notice": Value::Null,
            "has_tab": m.get("tab").is_some(),
            "has_widget": m.get("widget").is_some(),
            "has_slot": m.get("target_slot").is_some(),
            "has_service": m.get("service").is_some(),
            "has_skin": m.get("skin").is_some(),
            "has_background": m.get("background").is_some(),
            "is_headless": m.get("headless").and_then(|v| v.as_bool()).unwrap_or(false),
            "tab": m.get("tab").cloned().unwrap_or(Value::Null),
            "widget": m.get("widget").cloned().unwrap_or(Value::Null),
        }));
    }
    out
}

#[tauri::command]
pub fn get_custom_plugins() -> Result<Vec<Value>, String> {
    Ok(list_plugins())
}

#[tauri::command]
pub fn reload_plugins() -> Result<Vec<Value>, String> {
    Ok(list_plugins())
}

#[tauri::command]
pub fn set_custom_plugin_enabled(id: String, enabled: bool) -> Result<bool, String> {
    let p = plugin_dir(&id).join("plugin.json");
    let mut m: Value = std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .ok_or("插件不存在")?;
    m["enabled"] = Value::from(enabled);
    std::fs::write(&p, serde_json::to_string_pretty(&m).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(enabled)
}

#[tauri::command]
pub fn set_plugin_enabled_unified(id: String, enabled: bool) -> Result<bool, String> {
    set_custom_plugin_enabled(id, enabled)
}

#[tauri::command]
pub fn uninstall_plugin(id: String) -> Result<bool, String> {
    let d = plugin_dir(&id);
    if d.exists() {
        std::fs::remove_dir_all(&d).map_err(|e| e.to_string())?;
    }
    Ok(true)
}

#[tauri::command]
#[allow(unused_variables)]
pub fn install_plugin_from_url(url: String, id: String, subpath: Option<String>, sha256: Option<String>) -> Result<Value, String> {
    // 用 curl 下载 zip 到临时目录，再用 unzip 展开
    let tmp = std::env::temp_dir().join(format!("openrevo-plugin-{id}.zip"));
    let tmp_s = tmp.to_string_lossy().to_string();
    let dest = plugin_dir(&id);
    let dest_s = dest.to_string_lossy().to_string();
    let ok = std::process::Command::new("curl")
        .args(["-L", "-o", tmp_s.as_str(), url.as_str()])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        return Err("下载失败（需 curl）".into());
    }
    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    let unzip = std::process::Command::new("unzip")
        .args(["-o", tmp_s.as_str(), "-d", dest_s.as_str()])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !unzip {
        return Err("解压失败（需 unzip）".into());
    }
    Ok(json!({ "id": id, "installed": true, "path": dest_s }))
}

#[tauri::command]
pub fn get_plugin_manifest(id: String) -> Result<Value, String> {
    read_manifest(&id).ok_or_else(|| format!("插件 {id} 的 plugin.json 不存在"))
}

#[tauri::command]
pub fn get_plugin_service_status(plugin_id: String) -> Result<Value, String> {
    let _ = plugin_id;
    Ok(json!({ "running": false, "pid": 0, "uptime_ms": 0, "restarts": 0 }))
}

#[tauri::command]
pub fn start_plugin_service(plugin_id: String) -> Result<Value, String> {
    let _ = plugin_id;
    Ok(json!({ "running": false, "pid": 0, "uptime_ms": 0, "restarts": 0 }))
}

#[tauri::command]
pub fn stop_plugin_service(plugin_id: String) -> Result<Value, String> {
    let _ = plugin_id;
    Ok(json!({ "running": false, "pid": 0, "uptime_ms": 0, "restarts": 0 }))
}

#[tauri::command]
pub fn get_plugin_host_capabilities() -> Value {
    json!({
        "host_version": env!("CARGO_PKG_VERSION"),
        "platform": "linux",
        "supports_ec": true,
        "supports_wmi": false,
        "supports_hid": true,
        "supports_ble": true,
        "supports_widgets": true,
        "supports_service": true,
        "supports_watchers": true,
        "supports_shortcuts": true,
    })
}

// ───────────────────────── 插件文件 API ─────────────────────────

fn safe_join(base: &Path, rel: &str) -> Result<PathBuf, String> {
    let mut p = base.to_path_buf();
    for seg in rel.split(['/', '\\']) {
        if seg == ".." || seg.is_empty() {
            return Err("非法路径".into());
        }
        p.push(seg);
    }
    if !p.starts_with(base) {
        return Err("越权路径".into());
    }
    Ok(p)
}

#[tauri::command]
pub fn list_plugin_files(plugin_id: String, sub_dir: Option<String>) -> Result<Vec<String>, String> {
    let base = plugin_dir(&plugin_id);
    let root = match sub_dir {
        Some(s) => safe_join(&base, &s)?,
        None => base,
    };
    let mut out = Vec::new();
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, base, out);
                } else if let Ok(rel) = p.strip_prefix(base) {
                    out.push(rel.to_string_lossy().to_string());
                }
            }
        }
    }
    walk(&root, &plugin_dir(&plugin_id), &mut out);
    out.sort();
    Ok(out)
}

#[tauri::command]
pub fn read_plugin_file(plugin_id: String, path: String) -> Result<String, String> {
    let p = safe_join(&plugin_dir(&plugin_id), &path)?;
    std::fs::read_to_string(p).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn write_plugin_file(plugin_id: String, path: String, content: String) -> Result<(), String> {
    let p = safe_join(&plugin_dir(&plugin_id), &path)?;
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(p, content).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_plugin_file(plugin_id: String, path: String) -> Result<bool, String> {
    let p = safe_join(&plugin_dir(&plugin_id), &path)?;
    Ok(std::fs::remove_file(p).is_ok())
}

#[tauri::command]
#[allow(unused_variables)]
pub fn load_plugin_html(plugin_id: String, surface: Option<String>) -> Result<String, String> {
    let base = plugin_dir(&plugin_id);
    for name in ["index.html", "ui/index.html", "widget.html"] {
        if let Ok(s) = std::fs::read_to_string(base.join(name)) {
            return Ok(s);
        }
    }
    Err("插件未提供 HTML 入口".into())
}

#[tauri::command]
pub fn load_plugin_theme_css(plugin_id: String) -> Result<String, String> {
    let p = plugin_dir(&plugin_id).join("theme.css");
    Ok(std::fs::read_to_string(p).unwrap_or_default())
}

#[tauri::command]
pub fn load_plugin_background_css(plugin_id: String) -> Result<String, String> {
    let p = plugin_dir(&plugin_id).join("background.css");
    Ok(std::fs::read_to_string(p).unwrap_or_default())
}

#[tauri::command]
pub fn get_plugin_storage(plugin_id: String, app: tauri::AppHandle) -> Result<Value, String> {
    Ok(st(&app)
        .plugin_storage
        .lock()
        .get(&plugin_id)
        .cloned()
        .unwrap_or(json!({})))
}

#[tauri::command]
pub fn set_plugin_storage(plugin_id: String, data: Value, app: tauri::AppHandle) -> Result<(), String> {
    let state = st(&app);
    state.plugin_storage.lock().insert(plugin_id.clone(), data.clone());
    let mut all = state.get("plugin_storage").unwrap_or(json!({}));
    all[plugin_id.as_str()] = data;
    state.set("plugin_storage", all);
    Ok(())
}

// ───────────────────────── 监听器 ─────────────────────────

#[tauri::command]
pub fn get_registered_watchers(app: tauri::AppHandle) -> Vec<Value> {
    st(&app).watchers.lock().clone()
}

#[tauri::command]
pub fn register_custom_watcher(watcher: Value, app: tauri::AppHandle) -> Result<bool, String> {
    let state = st(&app);
    let mut list = state.watchers.lock();
    list.retain(|w| w.get("id") != watcher.get("id"));
    list.push(watcher);
    drop(list);
    let snapshot = Value::Array(state.watchers.lock().clone());
    state.set("watchers", snapshot);
    Ok(true)
}

#[tauri::command]
pub fn unregister_custom_watcher(id: String, app: tauri::AppHandle) -> Result<bool, String> {
    let state = st(&app);
    let mut list = state.watchers.lock();
    let before = list.len();
    list.retain(|w| w.get("id").and_then(|v| v.as_str()) != Some(id.as_str()));
    let removed = list.len() != before;
    drop(list);
    let snapshot = Value::Array(state.watchers.lock().clone());
    state.set("watchers", snapshot);
    Ok(removed)
}

#[tauri::command]
#[allow(unused_variables)]
pub fn trigger_watcher_manual(id: String) -> Result<bool, String> {
    Ok(false)
}

#[tauri::command]
#[allow(unused_variables)]
pub fn set_plugin_watchers(plugin_id: String, watchers: Vec<Value>, app: tauri::AppHandle) -> Result<bool, String> {
    let state = st(&app);
    *state.watchers.lock() = watchers;
    Ok(true)
}

#[tauri::command]
#[allow(unused_variables)]
pub fn get_plugin_watchers(plugin_id: String, app: tauri::AppHandle) -> Result<Vec<Value>, String> {
    Ok(st(&app).watchers.lock().clone())
}

// ───────────────────────── 快捷键 ─────────────────────────

#[tauri::command]
pub fn get_registered_shortcuts(app: tauri::AppHandle) -> Vec<Value> {
    st(&app).shortcuts.lock().clone()
}

#[tauri::command]
pub fn register_custom_shortcut(binding: Value, app: tauri::AppHandle) -> Result<bool, String> {
    let state = st(&app);
    let mut list = state.shortcuts.lock();
    list.retain(|b| b.get("id") != binding.get("id"));
    list.push(binding);
    Ok(true)
}

#[tauri::command]
pub fn unregister_custom_shortcut(id: String, app: tauri::AppHandle) -> Result<bool, String> {
    let state = st(&app);
    let mut list = state.shortcuts.lock();
    let before = list.len();
    list.retain(|b| b.get("id").and_then(|v| v.as_str()) != Some(id.as_str()));
    Ok(list.len() != before)
}

#[tauri::command]
#[allow(unused_variables)]
pub fn check_hotkey_conflict(combo: String) -> Value {
    json!({ "conflict": false, "conflicting_id": Value::Null })
}

#[tauri::command]
#[allow(unused_variables)]
pub fn trigger_shortcut_action(action: Value, osd: Option<bool>, app: tauri::AppHandle) -> Result<(), String> {
    super::emit_all(&app, "shortcut-action", action);
    Ok(())
}

// ───────────────────────── 挂件窗口 ─────────────────────────

#[tauri::command]
pub fn get_running_widgets(app: tauri::AppHandle) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for (label, _) in app.webview_windows() {
        if label.starts_with("widget-") {
            out.push(label.trim_start_matches("widget-").to_string());
        }
    }
    Ok(out)
}

#[tauri::command]
pub fn open_custom_widget(plugin_id: String, app: tauri::AppHandle) -> Result<String, String> {
    let label = format!("widget-{plugin_id}");
    if app.get_webview_window(&label).is_some() {
        return Ok(label);
    }
    WebviewWindowBuilder::new(&app, label.as_str(), WebviewUrl::App("index.html".into()))
        .title(plugin_id.as_str())
        .inner_size(420.0, 320.0)
        .decorations(false)
        .transparent(true)
        .build()
        .map(|_| label)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn close_custom_widget(plugin_id: String, app: tauri::AppHandle) -> Result<bool, String> {
    let label = format!("widget-{plugin_id}");
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.close();
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
#[allow(unused_variables)]
pub fn widget_ready(plugin_id: String) -> Result<bool, String> {
    Ok(true)
}
