//! Tauri 命令层（Linux 实现）。
//!
//! 保持与 Windows 版完全一致的命令名、参数名（snake_case）与 JSON 返回结构，
//! 因此上游 React 前端可以**零改动**复用。差异只在「实现通道」：
//! EC/WMI → ec_sys + sysfs + hwmon + hidraw + nvidia-smi。

pub mod hw;
pub mod lighting;
pub mod plugin;
pub mod system;
pub mod tuning;
pub mod water;
pub mod window;

use serde_json::{json, Value};
use tauri::{Emitter, Manager};

use crate::hal::{hwmon, registry, sysfs};
use crate::state::AppState;

/// 便捷取全局状态。
pub fn st<'a>(app: &'a tauri::AppHandle) -> tauri::State<'a, AppState> {
    app.state::<AppState>()
}

/// 广播事件到所有窗口。
pub fn emit_all(app: &tauri::AppHandle, event: &str, payload: impl serde::Serialize + Clone) {
    let _ = app.emit(event, payload);
}

/// 是否具备任一硬件控制通道。
pub fn hardware_controllable(state: &AppState) -> bool {
    state.ec.lock().available() || sysfs::platform_profile_get().is_some()
}

/// 构造前端 `HardwareState`（字段与上游 TS 接口逐一对齐）。
pub fn build_hardware_state(state: &AppState) -> Value {
    let (usage, cpu_w) = state.cpu.lock().sample();
    let gpu = state.gpu_cached();
    let fans = hwmon::fan_rpms();
    let monitors = crate::hal::display::monitors();
    let refresh = monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| monitors.first())
        .map(|m| m.current_hz)
        .unwrap_or(0);
    let rates: Vec<u32> = monitors
        .iter()
        .find(|m| m.is_primary)
        .map(|m| m.supported_rates.clone())
        .unwrap_or_default();

    let ec_ok = state.ec.lock().available();
    let rgb = crate::hal::rgb::find_device().is_some();
    let battery_limit_supported = sysfs::get_charge_threshold().is_some();

    let power_mode = state.get_u8("power_mode", 2).clamp(1, 4);
    let battery_limit = sysfs::get_charge_threshold().unwrap_or_else(|| state.get_u8("battery_limit", 100));

    // 工厂功耗预设（能读到 EC 就取真值）
    let presets = {
        let mut ec = state.ec.lock();
        let mut read = |name: &str| -> u16 {
            registry::addr(name)
                .and_then(|a| ec.read(a))
                .map(|v| v as u16)
                .unwrap_or(0)
        };
        let off1 = read("ADDR_OFFICE_PL1");
        let off2 = read("ADDR_OFFICE_PL2");
        let bal1 = read("ADDR_BALANCE_PL1");
        let bal2 = read("ADDR_BALANCE_PL2");
        let tur1 = read("ADDR_TURBO_PL1");
        let tur2 = read("ADDR_TURBO_PL2");
        let hardware_read = off1 > 0 || bal1 > 0 || tur1 > 0;
        json!({
            "office_pl1": off1, "office_pl2": off2, "office_pl4": 0,
            "balance_pl1": bal1, "balance_pl2": bal2, "balance_pl4": 0,
            "turbo_pl1": tur1, "turbo_pl2": tur2, "turbo_pl4": 0,
            "base_tgp": 0, "max_db": 0,
            "hardware_read": hardware_read,
        })
    };

    json!({
        "power_mode": power_mode,
        "fan_boost": state.get_bool("fan_boost", false),
        "battery_limit": battery_limit,
        "cpu_temp": hwmon::cpu_temp(),
        "cpu_usage": usage.round() as u32,
        "cpu_freq": hwmon::cpu_freq_mhz(),
        "cpu_power_w": (cpu_w * 10.0).round() / 10.0,
        "gpu_temp": gpu.temp,
        "gpu_usage": gpu.util,
        "gpu_core_freq": gpu.core_mhz,
        "gpu_mem_freq": gpu.mem_mhz,
        "gpu_power_w": (gpu.power_w * 10.0).round() / 10.0,
        "gpu_vram_mb": gpu.vram_mb,
        "gpu_vram_used_mb": gpu.vram_used_mb,
        "cpu_fan_rpm": fans.first().copied().unwrap_or(0),
        "gpu_fan_rpm": fans.get(1).copied().unwrap_or(0),
        "refresh_rate": refresh,
        "available_refresh_rates": rates,
        "monitors": monitors,
        "auto_min_refresh_on_battery": state.get_bool("auto_min_refresh_on_battery", false),
        "unlock_battery_power_limit": state.get_bool("unlock_battery_power_limit", false),
        "win_key_locked": state.get_bool("win_key_locked", false),
        "is_mock": !hardware_controllable(state),
        "oem_running": false,
        "oem_installed": false,
        "autostart": crate::hal::autostart::is_enabled(),
        "is_intel_13_14_gen": false,
        "water_cooler_enabled": state.get_bool("water_cooler_enabled", false),
        "support_flags": {
            "has_fan_boost": ec_ok || !fans.is_empty(),
            "has_lightbar": rgb,
            "has_win_lock": ec_ok,
            "has_fn_lock": false,
            "has_battery_limit": battery_limit_supported,
            "is_rgb_keyboard": rgb,
            "has_water_cooler": false,
        },
        "cpu_name": sysfs::cpu_model(),
        "gpu_name": if gpu.present { gpu.name.clone() } else { "未检测到独立显卡".to_string() },
        "model_name": sysfs::product_name(),
        "board_name": sysfs::board_name(),
        "power_presets": presets,
        "is_dc_online": sysfs::ac_online(),
        "battery_level": sysfs::battery_percent(),
        "is_charging": sysfs::is_charging(),
        "is_ac_online": sysfs::ac_online(),
        "balanced_gpu_dynamic_boost": state.get_bool("balanced_gpu_dynamic_boost", true),
        "gpu_tuning_caps": gpu_caps(state),
    })
}

/// GPU 调校能力（基于 nvidia-smi 的功耗范围推断）。
pub fn gpu_caps(state: &AppState) -> Value {
    let gpu = state.gpu_cached();
    let (min, max, def) = crate::hal::gpu::power_limit_range().unwrap_or((0, 0, 0));
    let gen = gpu
        .name
        .split_whitespace()
        .find_map(|t| t.parse::<u32>().ok())
        .filter(|g| *g >= 10)
        .unwrap_or(0);
    json!({
        "gpu_generation": gen,
        "gpu_name": gpu.name,
        "supports_gpu_tuning": gpu.present && max > min && max > 0,
        "supports_db": false,
        "supports_ctgp": gpu.present && max > min && max > 0,
        "is_full_power": false,
        "ctgp_floor_watts": min,
        "base_tgp_max_watts": def,
        "max_db_watts": 0,
        "max_total_tgp": max,
        "is_pending": false,
    })
}
