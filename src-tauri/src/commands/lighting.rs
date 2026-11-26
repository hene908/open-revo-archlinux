//! 灯效命令：键盘 / 灯条 / Logo / 海岸灯 + BetterRGB 脚本工作室（Linux 版）。

use serde_json::{json, Value};

use super::{emit_all, st};
use crate::hal::rgb::{self, LightingState};
use crate::state::AppState;

fn brfx_dir() -> std::path::PathBuf {
    crate::state::data_dir().join("brfx")
}

fn lighting_json(s: &LightingState) -> Value {
    serde_json::to_value(s).unwrap_or(Value::Null)
}

fn save_lighting(state: &AppState, s: &LightingState) {
    *state.lighting.lock() = s.clone();
    let v = serde_json::to_value(s).unwrap_or(Value::Null);
    state.set("lighting", v);
}

#[tauri::command]
pub fn get_lighting_status(app: tauri::AppHandle) -> Value {
    lighting_json(&st(&app).lighting.lock().clone())
}

#[tauri::command]
pub fn get_lighting_state(app: tauri::AppHandle) -> Value {
    lighting_json(&st(&app).lighting.lock().clone())
}

#[tauri::command]
pub fn get_lighting_runtime_status(app: tauri::AppHandle) -> Value {
    let state = st(&app);
    let s = state.lighting.lock().clone();
    let online = rgb::find_device().is_some();
    json!({
        "keyboard_engine": if s.kb_engine == "streamer" { "streamer" } else { "hardware" },
        "keyboard_online": online,
        "keyboard_active": online && s.kb_enabled,
        "keyboard_fps": if s.kb_engine == "streamer" { s.kb_fps } else { 0 },
        "lightbar_online": false,
        "lightbar_active": false,
        "hinge_online": false,
        "hinge_active": false,
        "logo_online": false,
        "logo_active": false,
        "is_sleeping": false,
        "hardware_override": { "enabled": false, "keyboard": "auto", "front_bar": "auto", "ambient": "auto", "logo": "auto" },
        "detected_baseline": { "enabled": false, "keyboard": if online { "single_zone" } else { "none" }, "front_bar": "none", "ambient": "none", "logo": "none" },
    })
}

#[tauri::command]
pub fn get_keyboard_hardware_info(app: tauri::AppHandle) -> Value {
    let state = st(&app);
    let s = state.lighting.lock().clone();
    // 灯控可用性：hidraw 直连 ITE，或 EC 寄存器通道（同方/机械革命原生）任一可用
    let hid = rgb::find_device().is_some();
    let ec_ready = state.ec.lock().available();
    let online = hid || ec_ready;

    // 键盘类型优先取机型库（本机 SingleZone），其次按 hidraw 推断
    let db_type = crate::hal::modeldb::keyboard_type();
    let four_zone = online
        && (db_type.as_deref() == Some("FourZone")
            || std::env::var("OPENREVO_RGB_FOUR_ZONE")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false));

    let hw_type = if !online {
        "None".to_string()
    } else if four_zone {
        "FourZoneRgb".to_string()
    } else {
        "SingleZoneRgb".to_string()
    };
    let backend = crate::hal::modeldb::lighting_backend().unwrap_or_else(|| {
        if hid {
            "HID".to_string()
        } else {
            "EC".to_string()
        }
    });

    json!({
        "hardware_type": hw_type,
        "has_ite8291": hid,
        "has_ite7001": false,
        "has_ite7000": false,
        "has_front_lightbar": false,
        "is_ec_lightbar": false,
        "has_logo": false,
        "has_usb_logo": false,
        "is_ec_logo": false,
        "has_hinge": false,
        "is_ec_hinge": false,
        "is_four_zone": four_zone,
        "description": if !online {
            "未检测到灯控通道（hidraw 与 EC 均不可用）".to_string()
        } else if four_zone {
            "四分区 RGB".to_string()
        } else if hid {
            "ITE 8291 单区 RGB（hidraw）".to_string()
        } else {
            format!("单区 RGB（EC 后端，机型库 {backend}）")
        },
        "backend": backend,
        "brightness_level": s.kb_brightness,
        "is_on": s.kb_enabled,
    })
}

#[tauri::command]
#[allow(clippy::too_many_arguments, non_snake_case)]
pub fn apply_keyboard_lighting(
    app: tauri::AppHandle,
    enabled: bool,
    effect: u8,
    brightness: u8,
    speed: u8,
    direction: u8,
    color: String,
    engine: Option<String>,
    fps: Option<u32>,
    streamer_effect: Option<u8>,
    streamerEffect: Option<u8>,
    customScriptId: Option<String>,
    custom_script_id: Option<String>,
) -> Result<(), String> {
    let state = st(&app);
    let mut s = state.lighting.lock().clone();
    s.kb_enabled = enabled;
    s.kb_effect = effect;
    s.kb_brightness = brightness;
    s.kb_speed = speed;
    s.kb_direction = direction;
    s.kb_color = color;
    if let Some(e) = engine {
        s.kb_engine = e;
    }
    if let Some(f) = fps {
        s.kb_fps = f;
    }
    s.streamer_effect = streamer_effect.or(streamerEffect).unwrap_or(s.streamer_effect);
    s.custom_script_id = custom_script_id.or(customScriptId).unwrap_or(s.custom_script_id);
    save_lighting(&state, &s);
    // 灯控后端自适应：
    //   有 hidraw 灯控设备 → ITE 8291 直连（HID 报文）
    //   没有              → EC 寄存器通道（同方/机械革命原生，本机走这条）
    let res = if rgb::find_device().is_some() {
        rgb::apply_keyboard(&s)
    } else {
        let mut ec = state.ec.lock();
        crate::hal::ec_rgb::apply_single_zone(
            &mut *ec,
            s.kb_enabled,
            s.kb_brightness,
            s.kb_effect,
            &s.kb_color,
        )
    };
    emit_all(&app, "lighting-changed", lighting_json(&s));
    res
}

#[tauri::command]
pub fn apply_lightbar_lighting(
    enabled: bool,
    effect: u8,
    brightness: u8,
    speed: u8,
    color: String,
    app: tauri::AppHandle,
) -> Result<(), String> {
    let state = st(&app);
    let mut s = state.lighting.lock().clone();
    s.lb_enabled = enabled;
    s.lb_effect = effect;
    s.lb_brightness = brightness;
    s.lb_speed = speed;
    s.lb_color = color;
    save_lighting(&state, &s);
    Err("本机型未检测到独立灯条（ITE 7001）".into())
}

#[tauri::command]
pub fn apply_hinge_lighting(
    enabled: bool,
    effect: u8,
    brightness: u8,
    speed: u8,
    color: String,
    app: tauri::AppHandle,
) -> Result<(), String> {
    let state = st(&app);
    let mut s = state.lighting.lock().clone();
    s.hinge_enabled = enabled;
    s.hinge_effect = effect;
    s.hinge_brightness = brightness;
    s.hinge_speed = speed;
    s.hinge_color = color;
    save_lighting(&state, &s);
    Err("本机型未检测到海岸灯/出风口灯（ITE 7000）".into())
}

#[tauri::command]
pub fn apply_logo_lighting(
    enabled: bool,
    effect: u8,
    brightness: u8,
    color: String,
    app: tauri::AppHandle,
) -> Result<(), String> {
    let state = st(&app);
    let mut s = state.lighting.lock().clone();
    s.logo_enabled = enabled;
    s.logo_effect = effect;
    s.logo_brightness = brightness;
    s.logo_color = color;
    save_lighting(&state, &s);
    Err("本机型未检测到 A 面 Logo 灯".into())
}

#[tauri::command]
pub fn apply_four_zone_colors(
    zones: Vec<String>,
    brightness: Option<u8>,
    app: tauri::AppHandle,
) -> Result<(), String> {
    let state = st(&app);
    let mut s = state.lighting.lock().clone();
    // 前端只传 zones（4 个十六进制颜色），亮度沿用当前状态
    let mut next = s.kb_zones.clone();
    for (i, z) in zones.iter().take(4).enumerate() {
        next[i] = z.clone();
    }
    s.kb_zones = next;
    if let Some(b) = brightness {
        s.kb_brightness = b;
    }
    save_lighting(&state, &s);
    let zones = s.kb_zones.clone();
    rgb::apply_four_zone(&zones, s.kb_brightness)
}

#[tauri::command]
pub fn apply_lighting_hardware_override(override_cfg: Value, app: tauri::AppHandle) -> Result<Value, String> {
    let state = st(&app);
    state.set("lighting_hardware_override", override_cfg);
    Ok(get_lighting_runtime_status(app))
}

#[tauri::command]
pub fn get_lighting_hardware_override(app: tauri::AppHandle) -> Value {
    st(&app)
        .get("lighting_hardware_override")
        .unwrap_or(json!({ "enabled": false, "keyboard": "auto", "front_bar": "auto", "ambient": "auto", "logo": "auto" }))
}

#[tauri::command]
pub fn set_keyboard_engine(engine: String, app: tauri::AppHandle) -> Result<(), String> {
    let state = st(&app);
    let mut s = state.lighting.lock().clone();
    s.kb_engine = engine;
    save_lighting(&state, &s);
    Ok(())
}

#[tauri::command]
pub fn set_streamer_fps(fps: u32, app: tauri::AppHandle) -> Result<(), String> {
    let state = st(&app);
    let mut s = state.lighting.lock().clone();
    s.kb_fps = fps.clamp(15, 60);
    save_lighting(&state, &s);
    Ok(())
}

#[tauri::command]
pub fn set_lighting_sleep_timer(minutes: u8, app: tauri::AppHandle) -> Result<(), String> {
    let state = st(&app);
    let mut s = state.lighting.lock().clone();
    s.sleep_minutes = minutes;
    save_lighting(&state, &s);
    Ok(())
}

#[tauri::command]
pub fn set_ceremony_enabled(enabled: bool, app: tauri::AppHandle) -> Result<(), String> {
    let state = st(&app);
    let mut s = state.lighting.lock().clone();
    s.ceremony_enabled = enabled;
    save_lighting(&state, &s);
    Ok(())
}

#[tauri::command]
pub fn save_current_lighting_as_startup(app: tauri::AppHandle) -> Result<(), String> {
    let state = st(&app);
    let s = state.lighting.lock().clone();
    save_lighting(&state, &s);
    Ok(())
}

#[tauri::command]
pub fn trigger_lighting_welcome(app: tauri::AppHandle) -> Result<(), String> {
    let state = st(&app);
    let s = state.lighting.lock().clone();
    rgb::apply_keyboard(&s)
}

// ───────────── BetterRGB .brfx 脚本工作室 ─────────────

#[tauri::command]
pub fn get_custom_brfx_list() -> Result<Vec<Value>, String> {
    let dir = brfx_dir();
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x == "brfx").unwrap_or(false) {
                let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                out.push(json!({ "name": name, "size": size, "path": p.to_string_lossy() }));
            }
        }
    }
    Ok(out)
}

#[tauri::command]
pub fn save_custom_brfx(filename: String, content: String) -> Result<String, String> {
    let dir = brfx_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let safe = filename.replace(['/', '\\'], "_");
    let path = dir.join(format!("{safe}.brfx"));
    std::fs::write(&path, content).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
pub fn apply_custom_brfx_script(name: String, content: String, app: tauri::AppHandle) -> Result<(), String> {
    let dir = brfx_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(format!("{name}.brfx")), &content).map_err(|e| e.to_string())?;
    st(&app).set("active_brfx", Value::from(name));
    Err("逐键流式脚本引擎在 Linux 版为实验特性（Rhai 未移植），已保存脚本".into())
}

#[tauri::command]
pub fn clear_custom_brfx_script(app: tauri::AppHandle) -> Result<(), String> {
    st(&app).set("active_brfx", Value::Null);
    Ok(())
}

#[tauri::command]
pub fn open_brfx_in_notepad(filename: String) -> Result<(), String> {
    let path = brfx_dir().join(format!("{filename}.brfx"));
    super::system::open_path(&path)
}

#[tauri::command]
pub fn set_custom_fx_text(text: String, app: tauri::AppHandle) -> Result<(), String> {
    st(&app).set("custom_fx_text", Value::from(text));
    Ok(())
}

#[tauri::command]
pub fn get_custom_fx_text(app: tauri::AppHandle) -> Result<String, String> {
    Ok(st(&app).get_string("custom_fx_text", ""))
}

#[tauri::command]
pub fn get_keyboard_sleep_timeout(app: tauri::AppHandle) -> u32 {
    st(&app).get_u16("keyboard_sleep_timeout", 60) as u32
}

#[tauri::command]
pub fn set_keyboard_sleep_timeout(seconds: u32, app: tauri::AppHandle) -> Result<(), String> {
    st(&app).set("keyboard_sleep_timeout", Value::from(seconds));
    Ok(())
}

#[tauri::command]
pub fn set_auto_fallback_kb_on_battery(enable: bool, app: tauri::AppHandle) -> Result<bool, String> {
    st(&app).set("auto_fallback_kb_on_battery", Value::from(enable));
    Ok(enable)
}

#[tauri::command]
pub fn get_auto_fallback_kb_on_battery(app: tauri::AppHandle) -> Result<bool, String> {
    Ok(st(&app).get_bool("auto_fallback_kb_on_battery", false))
}
