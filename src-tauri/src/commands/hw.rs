//! 硬件核心命令：状态、功耗模式、风扇、电池、外设开关、显示、GPU、CPU。

use serde_json::{json, Value};
use std::process::Command;

use super::{build_hardware_state, emit_all, gpu_caps, st};
use crate::hal::{display, gpu, hwmon, registry, sysfs};
use crate::state::AppState;

// ───────────────────────────── 状态与能力 ─────────────────────────────

#[tauri::command]
pub fn get_hardware_status(app: tauri::AppHandle) -> Value {
    build_hardware_state(&st(&app))
}

#[tauri::command]
pub fn get_model_capabilities(app: tauri::AppHandle) -> Value {
    let state = st(&app);
    let cpu_name = sysfs::cpu_model();
    let is_amd = cpu_name.to_lowercase().contains("amd") || cpu_name.to_lowercase().contains("ryzen");
    let gpu = state.gpu_cached();
    let ec_ok = state.ec.lock().available();
    let rgb = crate::hal::rgb::find_device().is_some();
    let battery_limit = sysfs::get_charge_threshold().is_some();
    let profile_opts = sysfs::platform_profile_options();
    let fan_curve = state.ec.lock().available()
        && registry::addr("ADDR_RAMFAN_CPU_DUTY_BASE").is_some();
    // 机型库：给出真实的出厂瓦数与键盘灯后端，避免用通用猜测值
    let db_watts = crate::hal::modeldb::power_mode_watts();
    let db_kb = crate::hal::modeldb::keyboard_type();
    let db_water = crate::hal::modeldb::has_water_cooler();

    json!({
        "id": "linux_arch_generic",
        "name": format!("{} (Linux 移植)", sysfs::product_name()),
        "form_factor": "gaming",
        "ui_preset": "default",
        "discrete_gpu": gpu.present,
        "water_cooling": db_water.unwrap_or(false),
        "fan_custom_curve": fan_curve,
        "fan_independent_channels": fan_curve && crate::hal::modeldb::fan_control_respective(),
        "fan_ramp_rate": ec_ok,
        "fan_control_mode": if fan_curve { "discrete_table_16" } else { "none" },
        "fan_boost_mode": if ec_ok || !hwmon::fan_rpms().is_empty() { "hardware_toggle" } else { "none" },
        "max_fan_rpm": 6000,
        "cpu_vendor": if is_amd { "amd" } else { "intel" },
        "cpu_tuning_type": if is_amd { "amd_smu" } else { "intel_pl" },
        "cpu_supports_fppt": is_amd,
        "gpu_power_tuning_mode": if gpu.present { "discrete_manual" } else { "none" },
        "cpu_name": cpu_name,
        "battery_charge_limit": battery_limit,
        "battery_limit_mode": if battery_limit { "threshold" } else { "none" },
        "fn_lock": false,
        "power_modes": if profile_opts.is_empty() { Vec::<String>::new() } else { vec!["office".to_string(), "balance".to_string(), "turbo".to_string(), "custom".to_string()] },
        "power_mode_watts": db_watts.unwrap_or_else(|| json!({
            "office": 45, "balance": 75, "turbo": 130, "custom": 100
        })),
        "model_db_name": crate::hal::modeldb::model_name(),
        "gpu_mux_modes": crate::hal::modeldb::gpu_mux_modes(),
        "fan_temp_levels": crate::hal::modeldb::temp_levels(),
        "rgb_keyboard": {
            "supported": rgb || db_kb.is_some(),
            "type": db_kb.unwrap_or_else(|| if rgb { "SingleZone".to_string() } else { "None".to_string() }),
            "steps": if rgb { vec![0,1,2,3] } else { Vec::<u8>::new() },
            "sleep_timeout_supported": rgb,
            "hardware_autonomous": false,
            "hotkey_osd_only": false,
        },
        "is_adapted": ec_ok || !profile_opts.is_empty() || rgb,
        "is_debug_mode": *state.log_level.lock() >= 4,
    })
}

// ───────────────────────────── 功耗模式 ─────────────────────────────

fn apply_power_mode(state: &AppState, mode: u8) -> Result<(), String> {
    let profile = match mode {
        1 => "low-power",
        2 => "balanced",
        _ => "performance",
    };
    let mut applied = false;

    // 1) power-profiles-daemon（普通用户经 polkit 即可，最推荐）
    let ppd = match mode {
        1 => "power-saver",
        2 => "balanced",
        _ => "performance",
    };
    if std::process::Command::new("powerprofilesctl")
        .args(["set", ppd])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
    {
        applied = true;
    }

    // 2) 内核 platform_profile（需 root 或 udev 放行）
    let choices = sysfs::platform_profile_options();
    if choices.iter().any(|c| c == profile) && sysfs::platform_profile_set(profile) {
        applied = true;
    }

    // 3) 进阶：写 EC 模式索引（需 ec_sys + 机型适配）
    {
        let mut ec = state.ec.lock();
        if ec.available() {
            if let Some(a) = registry::addr("ADDR_MODE_INDEX") {
                if ec.write(a, mode) {
                    applied = true;
                }
            }
        }
    }

    if applied {
        Ok(())
    } else {
        Err("没有可用的功耗模式通道：请安装 power-profiles-daemon，或以具备 EC 权限的用户运行".into())
    }
}

#[tauri::command]
pub fn set_power_mode(mode: u8, app: tauri::AppHandle) -> Result<(), String> {
    let state = st(&app);
    let mode = mode.clamp(1, 4);
    apply_power_mode(&state, mode)?;
    state.set("power_mode", Value::from(mode));
    if sysfs::ac_online() {
        state.set("power_mode_ac", Value::from(mode));
    } else {
        state.set("power_mode_battery", Value::from(mode));
    }
    emit_all(&app, "physical-mode-switched", mode);
    Ok(())
}

#[tauri::command]
pub fn get_turbo_submode_state(app: tauri::AppHandle) -> Value {
    let state = st(&app);
    json!({ "supported": false, "silent": state.get_bool("turbo_silent", false) })
}

#[tauri::command]
pub fn set_turbo_submode(silent: bool, app: tauri::AppHandle) -> Result<Value, String> {
    let state = st(&app);
    state.set("turbo_silent", Value::from(silent));
    Ok(json!({ "supported": false, "silent": silent }))
}

#[tauri::command]
pub fn apply_turbo_profile(silent: bool, app: tauri::AppHandle) -> Result<Value, String> {
    let state = st(&app);
    let mode = if silent { 2 } else { 3 };
    apply_power_mode(&state, mode)?;
    state.set("power_mode", Value::from(mode));
    state.set("turbo_silent", Value::from(silent));
    emit_all(&app, "physical-mode-switched", mode);
    Ok(json!({ "supported": true, "silent": silent }))
}

#[tauri::command]
pub fn set_turbo_oc_enabled(enabled: bool, app: tauri::AppHandle) -> Result<bool, String> {
    st(&app).set("turbo_oc_enabled", Value::from(enabled));
    Ok(enabled)
}

// ───────────────────────────── 风扇 ─────────────────────────────

#[tauri::command]
pub fn set_fan_boost(enable: bool, app: tauri::AppHandle) -> Result<(), String> {
    let state = st(&app);
    let mut ok = false;
    {
        let mut ec = state.ec.lock();
        if ec.available() {
            if let Some(a) = registry::addr("ADDR_FAN_BOOST_CLAMP") {
                ok |= ec.write(a, if enable { 1 } else { 0 });
            }
            if let Some(a) = registry::addr("ADDR_TURBO_TRIGGER") {
                ok |= ec.write(a, if enable { 0x01 } else { 0x00 });
            }
        }
    }
    // hwmon PWM 兜底：拉满所有 pwm
    if !ok {
        for d in std::fs::read_dir("/sys/class/hwmon").into_iter().flatten().flatten() {
            let p = d.path().join("pwm1");
            if p.exists() {
                let max = std::fs::read_to_string(d.path().join("pwm1_max"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    .unwrap_or(255);
                let val = if enable { max } else { max / 2 };
                ok |= std::fs::write(&p, val.to_string()).is_ok();
            }
        }
    }
    state.set("fan_boost", Value::from(enable));
    if ok {
        Ok(())
    } else {
        Err("无法控制风扇（需要 ec_sys 写权限或 hwmon pwm 可写）".into())
    }
}

#[tauri::command]
#[allow(unused_variables)]
pub fn set_bld_fan_speed_cap(rpm: u16, app: tauri::AppHandle) -> Result<(), String> {
    let _ = st(&app);
    Err("宝龙达专用风扇限速在 Linux 版暂未适配".into())
}

// ───────────────────────────── 电池 ─────────────────────────────

fn power_settings_json(state: &AppState) -> Value {
    let limit = sysfs::get_charge_threshold().unwrap_or_else(|| state.get_u8("battery_limit", 100));
    let mode = match limit {
        0..=60 => "station",
        61..=80 => "balance",
        _ => "long_life",
    };
    json!({
        "battery_percent": sysfs::battery_percent(),
        "is_ac_online": sysfs::ac_online(),
        "is_charging": sysfs::is_charging(),
        "battery_mode": mode,
        "battery_limit": limit,
        "battery_hardware_limit_enabled": state.get_bool("battery_hardware_limit_enabled", false),
        "usb_charge_enabled": state.get_bool("usb_charge_enabled", false),
        "ac_recovery_enabled": state.get_bool("ac_recovery_enabled", false),
        "high_perf_scheme": false,
        "sleep_guard_enabled": state.get_bool("sleep_guard_enabled", false),
        "sleep_disconnect_net": state.get_bool("sleep_disconnect_net", false),
        "sleep_block_away": state.get_bool("sleep_block_away", false),
        "sleep_ignore_sysreq": state.get_bool("sleep_ignore_sysreq", false),
        "sleep_disable_wake_timers": state.get_bool("sleep_disable_wake_timers", false),
        "sleep_deep_sleep": state.get_bool("sleep_deep_sleep", false),
        "sleep_hibernate_30m": state.get_bool("sleep_hibernate_30m", false),
        "sleep_auto_office": state.get_bool("sleep_auto_office", false),
    })
}

#[tauri::command]
pub fn get_power_settings(app: tauri::AppHandle) -> Value {
    power_settings_json(&st(&app))
}

#[tauri::command]
pub fn set_battery_limit(limit: u8, app: tauri::AppHandle) -> Result<(), String> {
    let state = st(&app);
    let limit = limit.clamp(50, 100);
    let sys_ok = sysfs::set_charge_threshold(limit);
    let mut ec_ok = false;
    {
        let mut ec = state.ec.lock();
        if ec.available() {
            if let Some(a) = registry::addr("ADDR_BATTERY_LIMIT_UP") {
                ec_ok = ec.write(a, limit);
            }
        }
    }
    state.set("battery_limit", Value::from(limit));
    if sys_ok || ec_ok {
        Ok(())
    } else {
        Err("无法写入充电阈值（内核未暴露 charge_control_end_threshold）".into())
    }
}

#[tauri::command]
pub fn set_battery_mode(mode: String, app: tauri::AppHandle) -> Result<Value, String> {
    let limit = match mode.as_str() {
        "station" => 60,
        "balance" => 80,
        _ => 100,
    };
    set_battery_limit(limit, app.clone())?;
    Ok(power_settings_json(&st(&app)))
}

#[tauri::command]
pub fn set_battery_hardware_limit(enable: bool, app: tauri::AppHandle) -> Result<Value, String> {
    let state = st(&app);
    state.set("battery_hardware_limit_enabled", Value::from(enable));
    Ok(power_settings_json(&state))
}

#[tauri::command]
pub fn set_unlock_battery_power_limit(enable: bool, app: tauri::AppHandle) -> Result<bool, String> {
    let state = st(&app);
    state.set("unlock_battery_power_limit", Value::from(enable));
    emit_all(&app, "unlock-battery-power-limit-changed", enable);
    Ok(enable)
}

#[tauri::command]
pub fn set_power_option(option: String, enable: bool, app: tauri::AppHandle) -> Result<Value, String> {
    let state = st(&app);
    let key = match option.as_str() {
        "usb_charge" => "usb_charge_enabled",
        "ac_recovery" => "ac_recovery_enabled",
        other => other,
    };
    state.set(key, Value::from(enable));
    Ok(power_settings_json(&state))
}

#[tauri::command]
pub fn set_sleep_guard_option(option: String, enable: bool, app: tauri::AppHandle) -> Result<Value, String> {
    let state = st(&app);
    state.set(&format!("sleep_{option}"), Value::from(enable));
    Ok(power_settings_json(&state))
}

#[tauri::command]
pub fn set_master_sleep_guard(enable: bool, app: tauri::AppHandle) -> Result<Value, String> {
    let state = st(&app);
    state.set("sleep_guard_enabled", Value::from(enable));
    Ok(power_settings_json(&state))
}

#[tauri::command]
pub fn set_sleep_auto_office(enable: bool, app: tauri::AppHandle) -> Result<Value, String> {
    let state = st(&app);
    state.set("sleep_auto_office", Value::from(enable));
    Ok(power_settings_json(&state))
}

// ───────────────────────────── 外设开关 ─────────────────────────────

fn rfkill_state(kind: &str) -> bool {
    if let Ok(rd) = std::fs::read_dir("/sys/class/rfkill") {
        for e in rd.flatten() {
            let p = e.path();
            let t = std::fs::read_to_string(p.join("type")).unwrap_or_default();
            if t.trim() == kind {
                let soft = std::fs::read_to_string(p.join("soft")).unwrap_or_default();
                return soft.trim() == "0";
            }
        }
    }
    false
}

fn set_rfkill(kind: &str, enable: bool) -> bool {
    if let Ok(rd) = std::fs::read_dir("/sys/class/rfkill") {
        for e in rd.flatten() {
            let p = e.path();
            let t = std::fs::read_to_string(p.join("type")).unwrap_or_default();
            if t.trim() == kind {
                return std::fs::write(p.join("soft"), if enable { "0" } else { "1" }).is_ok();
            }
        }
    }
    false
}

#[tauri::command]
pub fn get_device_switches(app: tauri::AppHandle) -> Value {
    let state = st(&app);
    json!({
        "wifi": rfkill_state("wlan"),
        "bluetooth": rfkill_state("bluetooth"),
        "touchpad": state.get_bool("touchpad_enabled", true),
        "camera": state.get_bool("camera_enabled", true),
        "mic": state.get_bool("mic_enabled", true),
        "osd": state.get_bool("osd_enabled", true),
        "win_key": !state.get_bool("win_key_locked", false),
        "fn_lock": false,
        "keep_awake": state.get_bool("keep_awake", false),
    })
}

#[tauri::command]
pub fn set_device_switch(switch_name: String, enable: bool, app: tauri::AppHandle) -> Result<bool, String> {
    let state = st(&app);
    let ok = match switch_name.as_str() {
        "wifi" => set_rfkill("wlan", enable),
        "bluetooth" => set_rfkill("bluetooth", enable),
        "touchpad" => {
            state.set("touchpad_enabled", Value::from(enable));
            let out = Command::new("xinput")
                .args(["list", "--short"])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
                .unwrap_or_default();
            let mut any = false;
            for line in out.lines() {
                if line.to_lowercase().contains("touchpad") {
                    if let Some(id) = line.split_whitespace().nth(1) {
                        any |= Command::new("xinput")
                            .args([
                                if enable { "enable" } else { "disable" },
                                id,
                            ])
                            .status()
                            .map(|s| s.success())
                            .unwrap_or(false);
                    }
                }
            }
            any
        }
        "win_key" => {
            state.set("win_key_locked", Value::from(!enable));
            let mut ec = state.ec.lock();
            registry::addr("ADDR_FN_LOCK")
                .map(|a| ec.write(a, if enable { 0 } else { 1 }))
                .unwrap_or(false)
        }
        "camera" => {
            state.set("camera_enabled", Value::from(enable));
            let mut ec = state.ec.lock();
            registry::addr("ADDR_CAMERA_CUTOFF")
                .map(|a| ec.write(a, if enable { 0 } else { 1 }))
                .unwrap_or(false)
        }
        "mic" => {
            state.set("mic_enabled", Value::from(enable));
            true
        }
        "osd" => {
            state.set("osd_enabled", Value::from(enable));
            true
        }
        "keep_awake" => {
            state.set("keep_awake", Value::from(enable));
            true
        }
        _ => false,
    };
    Ok(ok)
}

#[tauri::command]
pub fn set_win_key_locked(locked: bool, app: tauri::AppHandle) -> bool {
    let state = st(&app);
    state.set("win_key_locked", Value::from(locked));
    let mut ec = state.ec.lock();
    registry::addr("ADDR_FN_LOCK")
        .map(|a| ec.write(a, if locked { 1 } else { 0 }))
        .unwrap_or(false);
    locked
}

// ───────────────────────────── 显示 ─────────────────────────────

#[tauri::command]
pub fn get_display_brightness() -> Result<u8, String> {
    Ok(display::brightness())
}

#[tauri::command]
pub fn set_display_brightness(brightness: u8, app: tauri::AppHandle) -> Result<(), String> {
    display::set_brightness(brightness)?;
    emit_all(&app, "brightness-changed", brightness);
    Ok(())
}

#[tauri::command]
pub fn get_display_monitors() -> Result<Value, String> {
    Ok(serde_json::to_value(display::monitors()).unwrap_or(Value::Array(vec![])))
}

#[tauri::command]
pub fn switch_refresh_rate(hz: u32) -> Result<(), String> {
    let r = display::set_refresh_rate(hz);
    display::invalidate_monitors();
    r
}

#[tauri::command]
#[allow(unused_variables)]
pub fn set_display_monitor_refresh_rate(device_name: String, hz: u32) -> Result<(), String> {
    let r = display::set_refresh_rate(hz);
    display::invalidate_monitors();
    r
}

#[tauri::command]
pub fn set_auto_min_refresh_on_battery(enable: bool, app: tauri::AppHandle) -> Result<bool, String> {
    st(&app).set("auto_min_refresh_on_battery", Value::from(enable));
    Ok(enable)
}

#[tauri::command]
pub fn get_miniled_support() -> Result<bool, String> {
    Ok(false)
}

#[tauri::command]
pub fn get_miniled_status() -> Result<bool, String> {
    Ok(false)
}

#[tauri::command]
#[allow(unused_variables)]
pub fn set_miniled_status(enabled: bool) -> Result<bool, String> {
    Err("MiniLED 局域控光为厂商私有 ACPI 接口，Linux 版未适配".into())
}

#[tauri::command]
pub fn turn_off_screen() -> Result<(), String> {
    let attempts: [(&str, Vec<&str>); 3] = [
        ("xset", vec!["dpms", "force", "off"]),
        ("swaymsg", vec!["output", "*", "dpms", "off"]),
        ("hyprctl", vec!["dispatch", "dpms", "off"]),
    ];
    for (cmd, args) in attempts {
        if Command::new(cmd).args(&args).status().map(|s| s.success()).unwrap_or(false) {
            return Ok(());
        }
    }
    Err("无法关闭屏幕（X11 需 xset，Wayland 需 swaymsg/hyprctl）".into())
}

// ───────────────────────────── GPU ─────────────────────────────

#[tauri::command]
pub fn get_gpu_mode_info(app: tauri::AppHandle) -> Value {
    let state = st(&app);
    let gpu = state.gpu_cached();
    let has_dgpu = gpu.present;
    let gpu_name = gpu.name.clone();
    let mux = crate::hal::gpumux::status_json();

    // 支持的模式：由 supergfxctl -S 的真实能力决定，而不是"有独显就算支持"
    let supported: Vec<String> = mux["supported_app_modes"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    let tool_ready = mux["installed"].as_bool().unwrap_or(false);
    let supports = |m: &str| has_dgpu && supported.iter().any(|s| s.as_str() == m);

    // 当前模式：优先工具上报的真实状态，退化为 PRIME 推断
    let mode = mux["current_mode"]
        .as_str()
        .map(|s| s.to_string())
        .unwrap_or_else(gpu::prime_mode);

    let has_igpu = std::fs::read_dir("/dev/dri")
        .map(|rd| {
            rd.flatten().any(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                n.starts_with("card")
            })
        })
        .unwrap_or(false);

    // 未装工具时明确告知，而不是假装能切
    let error = if !has_dgpu {
        Value::String("未检测到独立显卡，本机为纯核显架构".into())
    } else if !tool_ready {
        Value::String(
            "未安装 supergfxctl / envycontrol，显卡模式无法切换。请运行：sudo ./scripts/install-gpu-mux.sh"
                .into(),
        )
    } else {
        Value::Null
    };

    let reason_igpu = if supports("igpu") {
        Value::Null
    } else if !tool_ready {
        Value::String("需要先安装 MUX 切换工具".into())
    } else {
        Value::String("当前固件未开放核显模式（BIOS 无 MUX 或无 eDP 切换能力）".into())
    };

    json!({
        "current_mode": mode,
        "has_igpu_present": has_igpu,
        "has_dgpu": has_dgpu,
        "gpu_name": gpu_name.clone(),
        "cpu_guard_active": false,
        "platform": if sysfs::is_intel() { "intel" } else { "amd" },
        "cpu_name": sysfs::cpu_model(),
        "hardware_read": true,
        "error": error,
        // 额外字段：前端 TS 接口未声明，但便于诊断面板/插件读取
        "mux": mux,
        // 机型库声明本机固件支持的 MUX 模式（不代表 Linux 上有工具能切）
        "model_mux_modes": crate::hal::modeldb::gpu_mux_modes(),
        "capabilities": {
            "supports_dgpu": supports("dgpu"),
            "supports_hybrid": supports("hybrid"),
            "supports_igpu_only": supports("igpu"),
            "reason_igpu_unsupported": reason_igpu,
            "platform": if sysfs::is_intel() { "intel" } else { "amd" },
            "is_50_series": false,
            "is_30_series": false,
            "baseboard": sysfs::board_name(),
            "gpu_name": gpu_name,
            "is_safety_locked": false,
            "user_unlocked": false,
            // MUX 是固件级开关，任何情况下都必须重启生效，不存在热切换
            "supports_hotswitch": false,
            "acpi_igpu_active": !has_dgpu,
        },
    })
}

/// 切换显卡模式。
///
/// 前端调用：`invoke('set_gpu_mode', { mode, restart })`
/// 真实工作在 `hal::gpumux`：优先 supergfxctl（真 MUX），退化到 envycontrol（PRIME 卸载）。
/// 切换显卡模式。
///
/// 前端调用：`invoke('set_gpu_mode', { mode, restart })`
/// 可额外传 `backend`（`supergfxctl` / `envycontrol`）指定走哪条路径；
/// 不传则按用户偏好（配置项 `gpu_mux_backend` / 环境变量 `OPENREVO_GPU_BACKEND`），
/// 再不行就自动按 supergfxctl → envycontrol 的顺序尝试。
#[tauri::command]
pub fn set_gpu_mode(
    mode: String,
    restart: Option<bool>,
    backend: Option<String>,
    app: tauri::AppHandle,
) -> Result<Value, String> {
    if !crate::hal::gpumux::APP_MODES.contains(&mode.as_str()) {
        return Err(format!("未知显卡模式: {mode}（可选 dgpu / hybrid / igpu）"));
    }

    // 解析显式后端；给了但名字不合法要报错，不能悄悄忽略
    let chosen = match backend.as_deref() {
        None | Some("") | Some("auto") => None,
        Some(name) => Some(crate::hal::gpumux::Tool::from_name(name).ok_or_else(|| {
            format!("未知显卡后端: {name}（可选 auto / supergfxctl / envycontrol）")
        })?),
    };

    let (tool, real_mux) = crate::hal::gpumux::set_mode_with(&mode, chosen)?;
    st(&app).invalidate_gpu();
    let info = get_gpu_mode_info(app.clone());

    let flavour = if real_mux {
        "真 MUX 直连"
    } else {
        "PRIME 主 GPU 切换（不改固件 MUX，输出通路仍由固件决定）"
    };

    if restart.unwrap_or(false) {
        let _ = Command::new("sync").status();
        let ok = Command::new("systemctl")
            .arg("reboot")
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            return Err(format!(
                "已通过 {} 写入「{mode}」（{flavour}），但自动重启被拒绝（缺少 polkit 授权）。\
                 请手动重启使模式生效。",
                tool.bin()
            ));
        }
    }

    Ok(info)
}

#[tauri::command]
pub fn hot_switch_gpu_mode(
    target_mode: String,
    restart: Option<bool>,
    backend: Option<String>,
    app: tauri::AppHandle,
) -> Result<Value, String> {
    set_gpu_mode(target_mode, restart, backend, app)
}

/// MUX 工具自检：是否安装、是否真 MUX、守护进程状态、支持的模式。
/// 供诊断报告与安装后验证使用。
#[tauri::command]
pub fn get_gpu_mux_tool_status() -> Value {
    crate::hal::gpumux::status_json()
}

/// 可选后端列表（供「第二选择」用）。
#[tauri::command]
pub fn get_gpu_mux_backends() -> Value {
    crate::hal::gpumux::status_json()
}

/// 设置首选后端：`auto` / `supergfxctl` / `envycontrol`。
///
/// 写进配置项 `gpu_mux_backend`，同时更新进程内缓存与诊断可见状态。
#[tauri::command]
pub fn set_gpu_mux_backend(backend: String, app: tauri::AppHandle) -> Result<Value, String> {
    let state = st(&app);
    let name = backend.trim().to_lowercase();
    let pref = if name.is_empty() || name == "auto" {
        None
    } else {
        Some(
            crate::hal::gpumux::Tool::from_name(&name)
                .ok_or_else(|| format!("未知显卡后端: {backend}（可选 auto / supergfxctl / envycontrol）"))?,
        )
    };
    // 指定了后端但没装 → 明确报错，避免用户以为切了 A 实际走了 B
    if let Some(t) = pref {
        if !crate::hal::gpumux::is_installed(t) {
            return Err(format!("后端 {} 未安装，请先安装或改回 auto", t.bin()));
        }
    }
    crate::hal::gpumux::set_preferred(pref);
    state.set("gpu_mux_backend", Value::String(if name.is_empty() { "auto".into() } else { name }));
    Ok(crate::hal::gpumux::status_json())
}

#[tauri::command]
#[allow(unused_variables)]
pub fn set_experimental_igpu_unlock(unlock: bool, app: tauri::AppHandle) -> Result<Value, String> {
    Ok(get_gpu_mode_info(app))
}

#[tauri::command]
pub fn get_gpu_tuning_capabilities(app: tauri::AppHandle) -> Value {
    gpu_caps(&st(&app))
}

// ───────────────────────────── CPU ─────────────────────────────

#[tauri::command]
pub fn get_cpu_freq_info(app: tauri::AppHandle) -> Value {
    let state = st(&app);
    let (min, max) = hwmon::cpu_freq_range();
    let limit = state.get_u16("cpu_freq_limit_mhz", max as u16) as u32;
    let brand = sysfs::cpu_model();
    json!({
        "enabled": state.get_bool("cpu_freq_limit_enabled", false),
        "current_limit_mhz": if limit == 0 { max } else { limit },
        "min_mhz": min,
        "max_mhz": max,
        "recommended_mhz": max.saturating_sub(400),
        "is_intel_13_14": brand.to_lowercase().contains("intel"),
        "cpu_brand": brand,
        "cpu_tjmax": 100,
    })
}

#[tauri::command]
#[allow(unused_variables)]
pub fn set_cpu_freq_limit(enable: bool, mhz: u32, app: tauri::AppHandle) -> Result<u32, String> {
    let state = st(&app);
    let (_, max) = hwmon::cpu_freq_range();
    let mhz = mhz.clamp(400, max.max(400));
    state.set("cpu_freq_limit_mhz", Value::from(mhz));
    state.set("cpu_freq_limit_enabled", Value::from(true));
    // 写 intel_pstate max_perf_pct（近似）
    if max > 0 {
        let pct = ((mhz as f32 / max as f32) * 100.0).clamp(10.0, 100.0) as u32;
        let _ = std::fs::write("/sys/devices/system/cpu/intel_pstate/max_perf_pct", pct.to_string());
    }
    Ok(mhz)
}

#[tauri::command]
pub fn reset_cpu_freq_limit(app: tauri::AppHandle) -> Result<bool, String> {
    let state = st(&app);
    state.set("cpu_freq_limit_enabled", Value::from(false));
    let _ = std::fs::write("/sys/devices/system/cpu/intel_pstate/max_perf_pct", "100");
    Ok(true)
}

#[tauri::command]
pub fn set_cpu_safety_guard(enable: bool, app: tauri::AppHandle) -> Result<bool, String> {
    st(&app).set("cpu_safety_guard", Value::from(enable));
    Ok(enable)
}

// ───────────────────────────── 其它 ─────────────────────────────

#[tauri::command]
pub fn get_windows_power_schemes() -> Result<Vec<Value>, String> {
    // Linux 无 Windows 电源方案概念，返回 power-profiles-daemon 的档位
    let mut out = Vec::new();
    if let Some(cur) = sysfs::platform_profile_get() {
        let label = format!("platform_profile: {cur}");
        out.push(json!({ "guid": cur, "name": label, "active": true }));
    }
    Ok(out)
}

#[tauri::command]
#[allow(unused_variables)]
pub fn set_active_windows_power_scheme(guid: String, app: tauri::AppHandle) -> Result<(), String> {
    sysfs::platform_profile_set(&guid)
        .then_some(())
        .ok_or_else(|| "platform_profile 不可写".into())
}

#[tauri::command]
pub fn restore_official_power_plan(app: tauri::AppHandle) -> Result<String, String> {
    apply_power_mode(&st(&app), 2)?;
    Ok("balanced".into())
}

#[tauri::command]
pub fn toggle_oem_service(take_over: bool, app: tauri::AppHandle) -> Result<Value, String> {
    let state = st(&app);
    state.set("takeover_oem", Value::from(take_over));
    // Linux 无 OEM 后台服务可接管；仅做状态记录
    Ok(build_hardware_state(&state))
}
