//! 外置水冷机命令（BLE）。未配置 GATT 时统一返回「未连接」遥测。

use serde_json::Value;

use super::st;
use crate::hal::cooler::{self, CoolerTelemetry};

fn telemetry(app: &tauri::AppHandle) -> Value {
    serde_json::to_value(st(app).cooler.lock().telemetry.clone()).unwrap_or(Value::Null)
}

fn default_telemetry() -> CoolerTelemetry {
    CoolerTelemetry::default()
}

#[tauri::command]
pub fn get_water_cooler_status(app: tauri::AppHandle) -> Value {
    telemetry(&app)
}

#[tauri::command]
pub fn get_water_cooler_enabled(app: tauri::AppHandle) -> bool {
    st(&app).get_bool("water_cooler_enabled", false)
}

#[tauri::command]
pub fn set_water_cooler_enabled(enabled: bool, app: tauri::AppHandle) -> Result<bool, String> {
    let state = st(&app);
    state.set("water_cooler_enabled", Value::from(enabled));
    state.cooler.lock().enabled = enabled;
    Ok(enabled)
}

#[tauri::command]
pub fn scan_water_cooler_devices() -> Result<Vec<Value>, String> {
    let devs = cooler::scan()?;
    Ok(devs
        .into_iter()
        .map(|d| serde_json::to_value(d).unwrap_or(Value::Null))
        .collect())
}

#[tauri::command]
pub fn pair_water_cooler() -> Result<Value, String> {
    Err("BLE GATT 配对需在 PORTING.md 中配置机型 UUID 后启用".into())
}

#[tauri::command]
pub fn select_water_cooler(mac: String, app: tauri::AppHandle) -> Result<Value, String> {
    let state = st(&app);
    let mut t = default_telemetry();
    t.mac_address = mac;
    state.cooler.lock().telemetry = t;
    Err("BLE GATT 通道未配置，仅记录 MAC 地址".into())
}

#[tauri::command]
pub fn reconnect_water_cooler(app: tauri::AppHandle) -> Value {
    telemetry(&app)
}

#[tauri::command]
#[allow(unused_variables)]
pub fn start_water_cooler(pump_v: Option<u8>, fan_d: Option<u8>, app: tauri::AppHandle) -> Value {
    telemetry(&app)
}

#[tauri::command]
pub fn stop_water_cooler(app: tauri::AppHandle) -> Value {
    telemetry(&app)
}

#[tauri::command]
pub fn reset_water_cooler(app: tauri::AppHandle) -> Value {
    telemetry(&app)
}

#[tauri::command]
pub fn fill_water_cooler(app: tauri::AppHandle) -> Result<(), String> {
    let _ = st(&app);
    Err("BLE GATT 通道未配置".into())
}

#[tauri::command]
#[allow(unused_variables)]
pub fn set_water_cooler_speed(pump_v: Option<u8>, fan_d: Option<u8>, app: tauri::AppHandle) -> Value {
    telemetry(&app)
}

#[tauri::command]
#[allow(unused_variables)]
pub fn set_water_cooler_strategy(strategy: String, curve: Option<Vec<Value>>, app: tauri::AppHandle) -> Value {
    let state = st(&app);
    state.cooler.lock().telemetry.strategy = strategy;
    telemetry(&app)
}

#[tauri::command]
pub fn set_water_cooler_pump_thresholds(start_temp: u8, turbo_temp: u8, app: tauri::AppHandle) -> Value {
    let state = st(&app);
    let mut c = state.cooler.lock();
    c.telemetry.pump_start_temp = start_temp;
    c.telemetry.pump_turbo_temp = turbo_temp;
    drop(c);
    telemetry(&app)
}

#[tauri::command]
pub fn set_water_cooler_led(on: bool, r: u8, g: u8, b: u8, mode: u8, app: tauri::AppHandle) -> Value {
    let state = st(&app);
    let mut c = state.cooler.lock();
    c.telemetry.led_on = on;
    c.telemetry.led_r = r;
    c.telemetry.led_g = g;
    c.telemetry.led_b = b;
    c.telemetry.led_mode = mode;
    drop(c);
    telemetry(&app)
}
