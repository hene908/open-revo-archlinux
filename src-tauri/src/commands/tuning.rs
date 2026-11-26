//! 调校命令：自定义功耗档、风扇曲线、GPU 调校、BIOS 高级菜单、裸 EC、屏幕校色。

use serde_json::{json, Value};

use super::{emit_all, st};
use crate::hal::{display, gpu, registry};
use crate::state::{data_dir, AppState};

fn profiles_dir() -> std::path::PathBuf {
    data_dir().join("profiles")
}

// ───────────────────────── 功耗墙（RAPL） ─────────────────────────

fn rapl_write(idx: u8, watts: u16) -> bool {
    let base = "/sys/class/powercap/intel-rapl:0";
    let path = format!("{base}/constraint_{idx}_power_limit_uw");
    std::fs::write(&path, (watts as u64 * 1_000_000).to_string()).is_ok()
}

fn rapl_read(idx: u8) -> Option<u16> {
    let path = format!("/sys/class/powercap/intel-rapl:0/constraint_{idx}_power_limit_uw");
    let s = std::fs::read_to_string(path).ok()?;
    s.trim().parse::<u64>().ok().map(|v| (v / 1_000_000) as u16)
}

/// AMD 平台的功耗墙：Linux 上 AMD 不提供可写 RAPL，只能走 SMU。
/// `ryzenadj` 是最通用的用户态入口（依赖 ryzen_smu 内核模块），
/// 单位是毫瓦，`--stapm/--slow` 对应长时功耗（PL1），`--fast` 对应短时（PL2）。
fn ryzenadj_write(pl1: Option<u16>, pl2: Option<u16>) -> bool {
    let mut args: Vec<String> = Vec::new();
    if let Some(v) = pl1 {
        let mw = v as u32 * 1000;
        args.push(format!("--stapm-limit={mw}"));
        args.push(format!("--slow-limit={mw}"));
    }
    if let Some(v) = pl2 {
        args.push(format!("--fast-limit={}", v as u32 * 1000));
    }
    if args.is_empty() {
        return false;
    }
    std::process::Command::new("ryzenadj")
        .args(&args)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// 写 CPU 功耗墙：按平台自动选通道。
fn cpu_power_write(pl1: Option<u16>, pl2: Option<u16>) -> bool {
    if crate::hal::sysfs::is_amd() {
        ryzenadj_write(pl1, pl2)
    } else {
        let mut ok = false;
        if let Some(v) = pl1 {
            ok |= rapl_write(0, v);
        }
        if let Some(v) = pl2 {
            ok |= rapl_write(1, v);
        }
        ok
    }
}

fn default_profile() -> Value {
    let amd = crate::hal::sysfs::is_amd();
    json!({
        "cpu_temp_target_enabled": false,
        "cpu_temp_target": 90,
        // Intel 从 RAPL 读当前值；AMD 读不到可写 RAPL，退到该级别机型的常见出厂值
        "cpu_pl1_watts": rapl_read(0).unwrap_or(if amd { 75 } else { 45 }),
        "cpu_pl2_watts": rapl_read(1).unwrap_or(if amd { 85 } else { 75 }),
        "cpu_pl4_watts": 0,
        "bios_oc_enabled": false,
        "gpu_super_perf": false,
        "gpu_ctgp_enabled": false,
        "gpu_ctgp_watts": 0,
        "gpu_db_enabled": false,
        "gpu_db_watts": 0,
        "gpu_core_offset_mhz": 0,
        "gpu_mem_offset_mhz": 0,
        "fan_ramp_rate": false,
        "fan_ramp_speed_ms": 300,
        "fan_isolated_output": false,
        "fan_curve_enabled": false,
        "cpu_fan_curve": [ { "temp": 40, "duty": 20 }, { "temp": 60, "duty": 45 }, { "temp": 75, "duty": 70 }, { "temp": 90, "duty": 100 } ],
        "gpu_fan_curve": [ { "temp": 40, "duty": 20 }, { "temp": 60, "duty": 45 }, { "temp": 75, "duty": 70 }, { "temp": 90, "duty": 100 } ],
        "fan_curve_linked": true,
    })
}

#[tauri::command]
pub fn get_custom_profile(app: tauri::AppHandle) -> Value {
    st(&app).get("custom_profile").unwrap_or_else(default_profile)
}

#[tauri::command]
pub fn reset_custom_profile_to_defaults(app: tauri::AppHandle) -> Value {
    let d = default_profile();
    st(&app).set("custom_profile", d.clone());
    d
}

fn apply_profile_values(state: &AppState, p: &Value) -> Result<(), String> {
    let mut ok = false;
    if let Some(v) = p.get("cpu_pl1_watts").and_then(|v| v.as_u64()) {
        ok |= rapl_write(0, v as u16);
    }
    if let Some(v) = p.get("cpu_pl2_watts").and_then(|v| v.as_u64()) {
        ok |= rapl_write(1, v as u16);
    }
    // EC 风扇曲线：走完整 UpT/DownT/Duty + 锁存时序，绝不只写 duty
    if p.get("fan_curve_enabled").and_then(|v| v.as_bool()).unwrap_or(false) {
        let cpu = p.get("cpu_fan_curve").cloned().unwrap_or(Value::Null);
        let gpu_c = p.get("gpu_fan_curve").cloned().unwrap_or(Value::Null);
        if let Ok(table) =
            crate::hal::fan::build_from_curve(&curve_points(&cpu), &curve_points(&gpu_c))
        {
            let mut ec = state.ec.lock();
            ok |= crate::hal::fan::apply_to_ec(&mut *ec, &table).is_ok();
        }
    }
    if ok {
        Ok(())
    } else {
        Err("没有可写入的调校通道（RAPL / EC 均不可用）".into())
    }
}

#[tauri::command]
pub fn apply_custom_profile(profile: Value, app: tauri::AppHandle) -> Result<(), String> {
    let state = st(&app);
    apply_profile_values(&state, &profile)?;
    state.set("custom_profile", profile);
    Ok(())
}

#[tauri::command]
#[allow(clippy::too_many_arguments, non_snake_case)]
pub fn apply_live_custom_tweak(
    app: tauri::AppHandle,
    pl1: Option<u16>,
    pl2: Option<u16>,
    pl4: Option<u16>,
    temp_target: Option<u8>,
    ctgp_enabled: Option<bool>,
    ctgp_watts: Option<u8>,
    db_enabled: Option<bool>,
    db_watts: Option<u8>,
    super_perf: Option<bool>,
    gpu_core_offset: Option<i32>,
    gpu_mem_offset: Option<i32>,
    fan_speed_cap: Option<u16>,
    fanSpeedCap: Option<u16>,
) -> Result<(), String> {
    let state = st(&app);
    let mut ok = false;
    // 记录 GPU 写入的错误，优先回传给界面 —— 否则会被下面的通用文案覆盖掉，
    // 用户就看不到「已弹出授权终端」这种关键提示
    let mut gpu_err: Option<String> = None;
    if pl1.is_some() || pl2.is_some() {
        ok |= cpu_power_write(pl1, pl2);
    }
    if let Some(w) = ctgp_watts {
        if gpu::present() {
            match gpu::set_power_limit(w as u32) {
                Ok(()) => ok = true,
                Err(e) => gpu_err = Some(e),
            }
        }
    }
    if let (Some(sp), Some(w)) = (super_perf, db_watts) {
        if sp && gpu::present() {
            match gpu::set_power_limit(w as u32) {
                Ok(()) => ok = true,
                Err(e) => gpu_err = Some(e),
            }
        }
    }
    let _ = (
        pl4,
        temp_target,
        ctgp_enabled,
        db_enabled,
        gpu_core_offset,
        gpu_mem_offset,
        fan_speed_cap,
        fanSpeedCap,
    );

    let mut cfg = state.get("custom_profile").unwrap_or_else(default_profile);
    if let Some(v) = pl1 {
        cfg["cpu_pl1_watts"] = Value::from(v);
    }
    if let Some(v) = pl2 {
        cfg["cpu_pl2_watts"] = Value::from(v);
    }
    state.set("custom_profile", cfg);

    if ok {
        Ok(())
    } else if let Some(e) = gpu_err {
        // GPU 提权/写入的具体原因优先透出（例如「已弹出授权终端」）
        Err(e)
    } else if crate::hal::sysfs::is_amd() {
        Err("AMD 平台功耗墙需要 ryzenadj（配合 ryzen_smu 内核模块）。\
             请安装： sudo pacman -S ryzenadj  （AUR）并确认 `sudo modprobe ryzen_smu` 成功"
            .into())
    } else {
        Err("RAPL 与 nvidia-smi 均不可写（需 root 权限）".into())
    }
}

// ───────────────────────── 风扇曲线 ─────────────────────────

/// 把前端 `[{temp,duty}]` 折线解析成 (温度, 占空比%) 序列。
fn curve_points(v: &Value) -> Vec<(u8, u8)> {
    v.as_array()
        .map(|arr| {
            let mut out: Vec<(u8, u8)> = arr
                .iter()
                .filter_map(|p| {
                    let t = p.get("temp")?.as_u64()? as u8;
                    let d = p.get("duty")?.as_u64()? as u8;
                    Some((t, d.min(100)))
                })
                .collect();
            out.sort_by_key(|(t, _)| *t);
            out
        })
        .unwrap_or_default()
}

/// 生成并下发 EC RAM 风扇表（完整 UpT/DownT/Duty + 锁存时序）。
fn write_fan_curve(state: &AppState, cpu: &Value, gpu_curve: &Value) -> Result<(), String> {
    // 老模具（10/20 系显卡）必须交给 EC 固件自己的曲线，写 RAM 表会破坏风扇状态机
    let gpu_name = state.gpu_cached().name;
    if crate::hal::fan::is_legacy_gpu(&gpu_name) {
        return Err(format!(
            "{gpu_name} 属 Legacy Pascal/Turing，EC 固件自带风扇曲线更安全，已拒绝写入"
        ));
    }

    let table = crate::hal::fan::build_from_curve(&curve_points(cpu), &curve_points(gpu_curve))?;
    let mut ec = state.ec.lock();
    crate::hal::fan::apply_to_ec(&mut *ec, &table)
}

#[tauri::command]
pub fn apply_fan_curve_live(cpu_curve: Vec<Value>, gpu_curve: Vec<Value>, app: tauri::AppHandle) -> Result<(), String> {
    let state = st(&app);
    let res = write_fan_curve(&state, &Value::Array(cpu_curve.clone()), &Value::Array(gpu_curve.clone()));
    let mut cfg = state.get("custom_profile").unwrap_or_else(default_profile);
    cfg["cpu_fan_curve"] = Value::Array(cpu_curve);
    cfg["gpu_fan_curve"] = Value::Array(gpu_curve);
    cfg["fan_curve_enabled"] = Value::from(true);
    state.set("custom_profile", cfg);
    res
}

#[tauri::command]
pub fn apply_fan_curve_linked(curve: Vec<Value>, app: tauri::AppHandle) -> Result<(), String> {
    apply_fan_curve_live(curve.clone(), curve, app)
}

#[tauri::command]
pub fn toggle_fan_curve_control(enable: bool, cpu_curve: Vec<Value>, gpu_curve: Vec<Value>, app: tauri::AppHandle) -> Result<(), String> {
    if enable {
        apply_fan_curve_live(cpu_curve, gpu_curve, app)
    } else {
        let state = st(&app);
        let mut ec = state.ec.lock();
        let _ = crate::hal::fan::release(&mut *ec);
        drop(ec);
        let mut cfg = state.get("custom_profile").unwrap_or_else(default_profile);
        cfg["fan_curve_enabled"] = Value::from(false);
        state.set("custom_profile", cfg);
        Ok(())
    }
}

#[tauri::command]
pub fn toggle_fan_isolated_output(
    enable: bool,
    cpu_curve: Option<Vec<Value>>,
    gpu_curve: Option<Vec<Value>>,
    app: tauri::AppHandle,
) -> Result<bool, String> {
    let state = st(&app);
    let mut ec = state.ec.lock();
    let ok = registry::addr("ADDR_FAN_ISOLATED")
        .map(|a| ec.write(a, if enable { 1 } else { 0 }))
        .unwrap_or(false);
    drop(ec);
    let mut cfg = state.get("custom_profile").unwrap_or_else(default_profile);
    cfg["fan_isolated_output"] = Value::from(enable);
    if let Some(c) = cpu_curve {
        cfg["cpu_fan_curve"] = Value::Array(c);
    }
    if let Some(c) = gpu_curve {
        cfg["gpu_fan_curve"] = Value::Array(c);
    }
    state.set("custom_profile", cfg);
    Ok(ok)
}

#[tauri::command]
pub fn toggle_fan_ramp_rate(enable: bool, speed_ms: Option<u16>, app: tauri::AppHandle) -> Result<bool, String> {
    let state = st(&app);
    let mut ec = state.ec.lock();
    let ok = registry::addr("ADDR_FAN_RAMP_RATE")
        .map(|a| ec.write(a, if enable { 1 } else { 0 }))
        .unwrap_or(false);
    drop(ec);
    let mut cfg = state.get("custom_profile").unwrap_or_else(default_profile);
    cfg["fan_ramp_rate"] = Value::from(enable);
    if let Some(ms) = speed_ms {
        cfg["fan_ramp_speed_ms"] = Value::from(ms);
    }
    state.set("custom_profile", cfg);
    Ok(ok)
}

// ───────────────────────── 风扇表诊断 ─────────────────────────

/// 风扇表可访问性诊断：用于判断是否已配置 EC bank、是否属老模具。
#[tauri::command]
pub fn get_fan_table_status(app: tauri::AppHandle) -> Value {
    let state = st(&app);
    let gpu_name = state.gpu_cached().name;
    let mut ec = state.ec.lock();
    let ec_available = ec.available();
    let ec_writable = ec.writable();
    let accessible = crate::hal::fan::table_accessible(&mut *ec);
    let table = if accessible {
        crate::hal::fan::read_from_ec(&mut *ec)
            .ok()
            .map(|t| crate::hal::fan::snapshot_json(&t))
    } else {
        None
    };
    drop(ec);
    json!({
        "ec_available": ec_available,
        "ec_writable": ec_writable,
        "bank_configured": std::env::var("OPENREVO_EC_BANK_REG").is_ok(),
        "table_accessible": accessible,
        "legacy_gpu": crate::hal::fan::is_legacy_gpu(&gpu_name),
        "gpu_name": gpu_name,
        "table": table,
    })
}

// ───────────────────────── 预设管理 ─────────────────────────

fn builtin_presets() -> Vec<Value> {
    ["办公静音", "均衡日常", "狂暴性能"]
        .iter()
        .enumerate()
        .map(|(i, name)| {
            // json! 的宏规则会把 `[...][i]` 当成数组字面量开头而报错，先绑定到局部变量
            let icon_key = ["leaf", "balance", "flame"][i];
            json!({
                "id": format!("builtin_{i}"),
                "name": name,
                "file_name": format!("builtin_{i}.json"),
                "icon_key": icon_key,
                "is_builtin": true,
                "profile": default_profile(),
            })
        })
        .collect()
}

#[tauri::command]
pub fn get_default_builtin_presets() -> Result<Vec<Value>, String> {
    Ok(builtin_presets())
}

#[tauri::command]
pub fn get_profiles_list() -> Result<Vec<Value>, String> {
    let mut out = builtin_presets();
    if let Ok(rd) = std::fs::read_dir(profiles_dir()) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x == "json").unwrap_or(false) {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    if let Ok(v) = serde_json::from_str::<Value>(&text) {
                        out.push(v);
                    }
                }
            }
        }
    }
    Ok(out)
}

#[tauri::command]
pub fn get_active_profile_id(app: tauri::AppHandle) -> Result<String, String> {
    Ok(st(&app).get_string("active_profile_id", "builtin_1"))
}

#[tauri::command]
pub fn set_active_profile_id(id: String, app: tauri::AppHandle) -> Result<Value, String> {
    let state = st(&app);
    state.set("active_profile_id", Value::from(id.clone()));
    let found = get_profiles_list()?
        .into_iter()
        .find(|p| p.get("id").and_then(|v| v.as_str()) == Some(id.as_str()));
    match found {
        Some(preset) => {
            if let Some(prof) = preset.get("profile") {
                let _ = apply_profile_values(&state, prof);
            }
            Ok(preset)
        }
        None => Err(format!("未找到预设 {id}")),
    }
}

#[tauri::command]
pub fn save_profile_preset(preset: Value) -> Result<(), String> {
    let id = preset.get("id").and_then(|v| v.as_str()).unwrap_or("custom").to_string();
    std::fs::create_dir_all(profiles_dir()).map_err(|e| e.to_string())?;
    std::fs::write(
        profiles_dir().join(format!("{id}.json")),
        serde_json::to_string_pretty(&preset).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn create_profile_preset(name: String, base_id: Option<String>, initial_profile: Option<Value>) -> Result<Value, String> {
    let id = format!("custom_{}", crate::state::now_millis());
    let file_name = format!("{id}.json");
    let profile = initial_profile.unwrap_or_else(default_profile);
    let preset = json!({
        "id": id,
        "name": name,
        "file_name": file_name,
        "icon_key": base_id.unwrap_or_else(|| "sliders".into()),
        "is_builtin": false,
        "profile": profile,
    });
    save_profile_preset(preset.clone())?;
    Ok(preset)
}

#[tauri::command]
pub fn reset_profile_preset(id: String) -> Result<Value, String> {
    let file_name = format!("{id}.json");
    let preset = json!({
        "id": id,
        "name": "已重置预设",
        "file_name": file_name,
        "icon_key": "sliders",
        "is_builtin": false,
        "profile": default_profile(),
    });
    save_profile_preset(preset.clone())?;
    Ok(preset)
}

#[tauri::command]
pub fn rename_profile_preset(id: String, new_name: String) -> Result<Value, String> {
    let path = profiles_dir().join(format!("{id}.json"));
    let mut v: Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({ "id": id, "is_builtin": false, "profile": default_profile() }));
    v["name"] = Value::from(new_name);
    save_profile_preset(v.clone())?;
    Ok(v)
}

#[tauri::command]
pub fn delete_profile_preset(id: String) -> Result<(), String> {
    let path = profiles_dir().join(format!("{id}.json"));
    if path.exists() {
        std::fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub fn import_profile_preset(json_content: String, file_name: Option<String>) -> Result<Value, String> {
    let mut v: Value = serde_json::from_str(&json_content).map_err(|e| e.to_string())?;
    if v.get("id").is_none() {
        v["id"] = Value::from(format!("imported_{}", crate::state::now_millis()));
    }
    if let Some(f) = file_name {
        v["file_name"] = Value::from(f);
    }
    save_profile_preset(v.clone())?;
    Ok(v)
}

#[tauri::command]
pub fn export_profile_preset(id: String) -> Result<Option<String>, String> {
    let path = profiles_dir().join(format!("{id}.json"));
    Ok(std::fs::read_to_string(path).ok())
}

#[tauri::command]
pub fn open_profiles_folder() -> Result<(), String> {
    super::system::open_path(&profiles_dir())
}

// ───────────────────────── BIOS 高级菜单 ─────────────────────────

#[tauri::command]
pub fn get_bios_advanced_menu_status() -> Value {
    json!({
        "supported": false,
        "enabled": false,
        "hardware_read": false,
        "error": "Linux 版不直接改写 UEFI NVRAM（风险过高），请在 BIOS 中手动开启",
        "cpu_oc_supported": false,
        "cpu_oc_enabled": false,
        "mem_oc_supported": false,
        "mem_oc_enabled": false,
    })
}

#[tauri::command]
#[allow(unused_variables)]
pub fn toggle_bios_advanced_menu(enable: bool) -> Result<Value, String> {
    Err("出于安全考虑，Linux 版不提供 NVRAM 直写；请使用固件自带菜单".into())
}

// ───────────────────────── 裸 EC 网关 ─────────────────────────

#[tauri::command]
pub fn get_raw_ec_capabilities(app: tauri::AppHandle) -> Value {
    let state = st(&app);
    let ec = state.ec.lock();
    json!({
        "available_protocols": if ec.available() { vec![json!({"type":"TongfangDirectEc"})] } else { Vec::<Value>::new() },
        "is_direct_ec_available": ec.available(),
        "is_bld_mailbox_available": false,
        "is_generic_wmi_available": false,
        "is_ite_hid_available": crate::hal::rgb::find_device().is_some(),
    })
}

#[tauri::command]
pub fn raw_ec_read(request: Value, app: tauri::AppHandle) -> Result<u8, String> {
    let addr = request
        .get("address")
        .or_else(|| request.get("addr"))
        .and_then(|v| v.as_u64())
        .ok_or("缺少 address 字段")? as u32;
    let state = st(&app);
    let mut ec = state.ec.lock();
    ec.read(addr).ok_or_else(|| format!("EC 读取失败 @0x{addr:04X}（需 ec_sys 与 bank 配置）"))
}

#[tauri::command]
pub fn raw_ec_write(request: Value, app: tauri::AppHandle) -> Result<bool, String> {
    let addr = request.get("address").and_then(|v| v.as_u64()).ok_or("缺少 address 字段")? as u32;
    let val = request.get("value").and_then(|v| v.as_u64()).ok_or("缺少 value 字段")? as u8;
    let state = st(&app);
    let mut ec = state.ec.lock();
    Ok(ec.write(addr, val))
}

#[tauri::command]
#[allow(unused_variables)]
pub fn raw_mailbox_invoke(request: Value) -> Result<Vec<u8>, String> {
    Err("WMI 邮箱协议在 Linux 不存在，未实现".into())
}

// ───────────────────────── GPU 调校 ─────────────────────────

fn gpu_truth(state: &AppState) -> Value {
    let g = state.gpu_cached();
    let (min, max, def) = gpu::power_limit_range().unwrap_or((0, 0, 0));
    json!({
        "super_perf": false,
        "db_enabled": false,
        "db_watts": 0,
        "offset_watts": 0,
        "current_tgp": def,
        "min_tgp": min,
        "max_tgp": max,
        "pending": false,
        "label": g.name,
        "error": Value::Null,
    })
}

#[tauri::command]
pub fn get_gpu_power_state_truth(app: tauri::AppHandle) -> Value {
    gpu_truth(&st(&app))
}

#[tauri::command]
pub fn apply_gpu_tuning_state(
    super_perf: Option<bool>,
    db_enabled: Option<bool>,
    db_watts: Option<u8>,
    offset_watts: Option<u8>,
    label: Option<String>,
    app: tauri::AppHandle,
) -> Result<Value, String> {
    let state = st(&app);
    let _ = (super_perf, db_enabled, offset_watts, label);
    if let Some(w) = db_watts {
        if w > 0 {
            gpu::set_power_limit(w as u32)?;
            state.invalidate_gpu();
        }
    }
    Ok(gpu_truth(&state))
}

#[tauri::command]
pub fn emergency_hard_unlock_gpu(app: tauri::AppHandle) -> Result<Value, String> {
    let state = st(&app);
    if let Some((_, max, _)) = gpu::power_limit_range() {
        let _ = gpu::set_power_limit(max);
    }
    state.invalidate_gpu();
    Ok(gpu_truth(&state))
}

#[tauri::command]
pub fn heal_gpu_power_contract(super_perf_enable: Option<bool>, target_db_watts: Option<u8>) -> Result<bool, String> {
    let _ = super_perf_enable;
    if let Some(w) = target_db_watts {
        gpu::set_power_limit(w as u32)?;
    }
    Ok(true)
}

#[tauri::command]
pub fn heal_cpu_power_contract(
    pl1: Option<u16>,
    pl2: Option<u16>,
    pl4: Option<u16>,
    temp_target_enabled: Option<bool>,
    temp_target: Option<u8>,
) -> Result<bool, String> {
    let _ = (pl4, temp_target_enabled, temp_target);
    let mut ok = false;
    if let Some(v) = pl1 {
        ok |= rapl_write(0, v);
    }
    if let Some(v) = pl2 {
        ok |= rapl_write(1, v);
    }
    Ok(ok)
}

// ───────────────────────── 屏幕校色 ─────────────────────────

fn default_preset() -> Value {
    json!({
        "id": "factory_default",
        "name": "原厂标准",
        "author": "OpenRevo",
        "brightness_pct": 100,
        "color_temp_k": 6500,
        "gain_r": 1.0, "gain_g": 1.0, "gain_b": 1.0,
        "saturation": 1.0, "contrast": 1.0, "gamma": 2.2,
        "is_builtin": true,
    })
}

#[tauri::command]
pub fn get_display_tuning_state(app: tauri::AppHandle) -> Value {
    let state = st(&app);
    let preset = state.get("display_preset").unwrap_or_else(default_preset);
    let preset_id = preset
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("factory_default")
        .to_string();
    json!({
        "enabled": state.get_bool("display_tuning_enabled", false),
        "active_preset_id": preset_id,
        "active_preset": preset,
        "presets": [default_preset()],
        "factory_presets": [default_preset()],
    })
}

#[tauri::command]
pub fn set_display_tuning_enabled(enable: bool, app: tauri::AppHandle) -> Result<(), String> {
    st(&app).set("display_tuning_enabled", Value::from(enable));
    Ok(())
}

#[tauri::command]
pub fn apply_display_color_preset(preset: Value, app: tauri::AppHandle) -> Result<(), String> {
    let state = st(&app);
    state.set("display_preset", preset);
    // Linux 下通过 colord / xrandr --gamma 应用近似
    let gamma = state
        .get("display_preset")
        .and_then(|p| p.get("gain_r").and_then(|v| v.as_f64()))
        .unwrap_or(1.0);
    let gamma_s = format!("{gamma}:{gamma}:{gamma}");
    let output = display::monitors()
        .first()
        .map(|m| m.device_name.clone())
        .unwrap_or_else(|| "eDP-1".to_string());
    let _ = std::process::Command::new("xrandr")
        .args(["--output", output.as_str(), "--gamma", gamma_s.as_str()])
        .status();
    Ok(())
}

#[tauri::command]
#[allow(unused_variables)]
pub fn import_color_preset_content(content: String, filename: Option<String>) -> Result<Value, String> {
    let v: Value = serde_json::from_str(&content).map_err(|e| e.to_string())?;
    Ok(v)
}

#[tauri::command]
pub fn reset_display_tuning(app: tauri::AppHandle) -> Result<Value, String> {
    let state = st(&app);
    state.set("display_preset", default_preset());
    state.set("display_tuning_enabled", Value::from(false));
    Ok(get_display_tuning_state(app))
}

#[tauri::command]
#[allow(unused_variables)]
pub fn reset_color_preset_to_default(preset_id: String, app: tauri::AppHandle) -> Result<Value, String> {
    Ok(get_display_tuning_state(app))
}

#[tauri::command]
pub fn get_color_calibration_state() -> Result<Value, String> {
    Ok(json!({
        "enabled": false,
        "active_profile_id": "",
        "active_profile_name": "",
        "profiles": [],
        "monitor_name": display::monitors().first().map(|m| m.friendly_name.clone()).unwrap_or_default(),
        "hdr_active": false,
        "current_device_name": display::monitors().first().map(|m| m.device_name.clone()).unwrap_or_default(),
        "monitors": display::monitors(),
    }))
}

#[tauri::command]
#[allow(unused_variables)]
pub fn apply_color_profile(profile_id: String, device_name: Option<String>) -> Result<Value, String> {
    get_color_calibration_state()
}

#[tauri::command]
#[allow(unused_variables)]
pub fn set_color_calibration_enabled(enable: bool, device_name: Option<String>) -> Result<Value, String> {
    get_color_calibration_state()
}

#[tauri::command]
#[allow(unused_variables)]
pub fn import_custom_color_profile(file_name: String, file_bytes: Vec<u8>, device_name: Option<String>) -> Result<Value, String> {
    Err("ICC 校色导入在 Linux 版请使用 colord / gnome-color-manager".into())
}

#[tauri::command]
#[allow(unused_variables)]
pub fn delete_custom_color_profile(profile_id: String, device_name: Option<String>) -> Result<Value, String> {
    get_color_calibration_state()
}

#[tauri::command]
pub fn get_gpu_oc_state() -> Result<Vec<i32>, String> {
    Ok(vec![0, 0])
}

#[tauri::command]
#[allow(unused_variables)]
pub fn set_gpu_clock_offsets(core_offset_mhz: i32, mem_offset_mhz: i32, app: tauri::AppHandle) -> Result<(), String> {
    let _ = st(&app);
    Err("Linux 下 NVIDIA 核心/显存偏移需 nvidia-settings（X11）或 NVML 写接口，当前版本未启用".into())
}

#[tauri::command]
pub fn reset_gpu_tuning(app: tauri::AppHandle) -> Result<(), String> {
    st(&app).invalidate_gpu();
    Ok(())
}

#[tauri::command]
pub fn get_gpu_tuning_info() -> Value {
    json!({ "supported": false, "core_offset_mhz": 0, "mem_offset_mhz": 0 })
}

#[tauri::command]
pub fn emit_profile_change(app: tauri::AppHandle, id: String) {
    emit_all(&app, "profile-changed", id);
}
