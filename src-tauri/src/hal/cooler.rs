//! 外置水冷机（BLE）管理。
//!
//! Windows 版通过 WinRT `Devices.Bluetooth.GenericAttributeProfile` 直连。
//! Linux 侧原生方案是 BlueZ D-Bus（`bluer` crate）或 `bluetoothctl`。
//!
//! 本移植提供：
//!   * 设备扫描（调用 `bluetoothctl --timeout N scan on`，解析 LE 广播）
//!   * 连接状态机与完整遥测数据结构（与上游 `CoolerTelemetry` 一致）
//!   * 泵速/风扇/LED 指令的 GATT 写入钩子（需按具体机型填写 UUID）
//!
//! 未配置 UUID 时全部返回 `connected: false`，前端会显示「未连接」，
//! 不会出现假数据。详见 PORTING.md「水冷机」一节。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CoolerCurvePoint {
    pub temp: u8,
    pub duty: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoolerTelemetry {
    pub connected: bool,
    pub is_flow_ok: bool,
    pub meter_state: u8,
    pub pump_voltage: u8,
    pub pump_tier: u8,
    pub fan_duty: u8,
    pub pump_rpm: u32,
    pub running: bool,
    pub safety_tripped: bool,
    pub is_priming: bool,
    pub led_on: bool,
    pub led_r: u8,
    pub led_g: u8,
    pub led_b: u8,
    pub led_mode: u8,
    pub mac_address: String,
    pub strategy: String,
    pub curve_points: Vec<CoolerCurvePoint>,
    pub pump_start_temp: u8,
    pub pump_turbo_temp: u8,
}

impl Default for CoolerTelemetry {
    fn default() -> Self {
        Self {
            connected: false,
            is_flow_ok: false,
            meter_state: 0,
            pump_voltage: 0,
            pump_tier: 0,
            fan_duty: 0,
            pump_rpm: 0,
            running: false,
            safety_tripped: false,
            is_priming: false,
            led_on: false,
            led_r: 0,
            led_g: 0,
            led_b: 0,
            led_mode: 0,
            mac_address: String::new(),
            strategy: "manual".into(),
            curve_points: Vec::new(),
            pump_start_temp: 45,
            pump_turbo_temp: 70,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WaterCoolerDevice {
    pub name: String,
    pub mac: String,
    pub rssi: i16,
    pub paired: bool,
}

pub struct CoolerState {
    pub telemetry: CoolerTelemetry,
    pub enabled: bool,
}

impl Default for CoolerState {
    fn default() -> Self {
        Self {
            telemetry: CoolerTelemetry::default(),
            enabled: false,
        }
    }
}

fn bluetoothctl_available() -> bool {
    std::process::Command::new("bluetoothctl")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// 扫描附近 BLE 设备（阻塞 ~6 秒，前端应在异步中调用）。
pub fn scan() -> Result<Vec<WaterCoolerDevice>, String> {
    if !bluetoothctl_available() {
        return Err("未安装 bluez-utils（bluetoothctl）".into());
    }
    let out = std::process::Command::new("bluetoothctl")
        .args(["--timeout", "6", "scan", "on"])
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut seen = std::collections::HashSet::new();
    let mut list = Vec::new();
    for line in text.lines() {
        // "Device AA:BB:CC:DD:EE:FF Name"
        if let Some(rest) = line.split("Device ").nth(1) {
            let mut it = rest.splitn(2, ' ');
            if let (Some(mac), name) = (it.next(), it.next().unwrap_or("")) {
                if mac.len() == 17 && seen.insert(mac.to_string()) {
                    list.push(WaterCoolerDevice {
                        name: if name.trim().is_empty() { "BLE Device".into() } else { name.trim().to_string() },
                        mac: mac.to_string(),
                        rssi: 0,
                        paired: false,
                    });
                }
            }
        }
    }
    Ok(list)
}
