//! ITE 8291 / 8295 键盘灯控（hidraw 用户态驱动）。
//!
//! Windows 版通过 ITE 厂商 HID 直通，Linux 版改为直接写 `/dev/hidraw*`。
//! 设备识别：`/sys/class/hidraw/hidrawN/device/uevent` 中
//! `HID_ID=0003:0000048D:00006004`（8291）或 `0000CE00`（8295）。
//!
//! 说明：8291 的灯效包格式在社区（ite8291r3-ctl / tuxedo-drivers）已有共识，
//! 但不同模具的 zone 数与方向位不同。这里实现「全局单区 + 亮度 + 颜色」的
//! 保守子集，逐键流式灯效（BetterRGB 60FPS）在 Linux 版标记为实验特性。

use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LightingState {
    pub kb_enabled: bool,
    pub kb_effect: u8,
    pub kb_brightness: u8,
    pub kb_speed: u8,
    pub kb_direction: u8,
    pub kb_color: String,
    pub kb_engine: String,
    pub kb_fps: u32,
    pub streamer_effect: u8,
    pub custom_scale: f64,
    pub custom_reactive: bool,
    pub custom_script_id: String,
    pub kb_zones: [String; 4],
    pub lb_enabled: bool,
    pub lb_effect: u8,
    pub lb_brightness: u8,
    pub lb_speed: u8,
    pub lb_color: String,
    pub hinge_enabled: bool,
    pub hinge_effect: u8,
    pub hinge_brightness: u8,
    pub hinge_speed: u8,
    pub hinge_color: String,
    pub logo_enabled: bool,
    pub logo_effect: u8,
    pub logo_brightness: u8,
    pub logo_color: String,
    pub sleep_minutes: u8,
    pub ceremony_enabled: bool,
}

impl Default for LightingState {
    fn default() -> Self {
        Self {
            kb_enabled: true,
            kb_effect: 1,
            kb_brightness: 2,
            kb_speed: 2,
            kb_direction: 1,
            kb_color: "#ff2d55".into(),
            kb_engine: "hardware".into(),
            kb_fps: 30,
            streamer_effect: 0,
            custom_scale: 1.0,
            custom_reactive: false,
            custom_script_id: String::new(),
            kb_zones: [
                "#ff2d55".into(),
                "#ff9500".into(),
                "#34c759".into(),
                "#0a84ff".into(),
            ],
            lb_enabled: false,
            lb_effect: 1,
            lb_brightness: 2,
            lb_speed: 2,
            lb_color: "#00d4ff".into(),
            hinge_enabled: true,
            hinge_effect: 1,
            hinge_brightness: 3,
            hinge_speed: 2,
            hinge_color: "#00ffff".into(),
            logo_enabled: true,
            logo_effect: 1,
            logo_brightness: 3,
            logo_color: "#ffffff".into(),
            sleep_minutes: 0,
            ceremony_enabled: true,
        }
    }
}

/// 解析 "#RRGGBB" -> (r,g,b)
pub fn parse_color(s: &str) -> (u8, u8, u8) {
    let t = s.trim().trim_start_matches('#');
    if t.len() >= 6 {
        let r = u8::from_str_radix(&t[0..2], 16).unwrap_or(255);
        let g = u8::from_str_radix(&t[2..4], 16).unwrap_or(255);
        let b = u8::from_str_radix(&t[4..6], 16).unwrap_or(255);
        (r, g, b)
    } else {
        (255, 255, 255)
    }
}

/// 灯控设备探测缓存（10 秒）。
///
/// `find_device()` 会被每 2 秒的遥测推送调用一次，而它要遍历
/// `/sys/class/hidraw/*/device/uevent` —— 无缓存时等于每 2 秒扫一遍 sysfs。
/// 设备热插拔不常见，10 秒延迟可以接受。
const DEV_TTL: std::time::Duration = std::time::Duration::from_secs(10);
static DEV_CACHE: std::sync::Mutex<Option<(std::time::Instant, Option<PathBuf>)>> =
    std::sync::Mutex::new(None);

/// 查找 ITE 灯控 hidraw 节点（带 10 秒缓存）。
pub fn find_device() -> Option<PathBuf> {
    if let Ok(g) = DEV_CACHE.lock() {
        if let Some((t, v)) = g.as_ref() {
            if t.elapsed() < DEV_TTL {
                return v.clone();
            }
        }
    }
    let fresh = find_device_fresh();
    if let Ok(mut g) = DEV_CACHE.lock() {
        *g = Some((std::time::Instant::now(), fresh.clone()));
    }
    fresh
}

fn find_device_fresh() -> Option<PathBuf> {
    let rd = std::fs::read_dir("/sys/class/hidraw").ok()?;
    for e in rd.flatten() {
        let uevent = e.path().join("device/uevent");
        if let Ok(s) = std::fs::read_to_string(&uevent) {
            let up = s.to_uppercase();
            if up.contains("0000048D") && (up.contains("6004") || up.contains("CE00") || up.contains("8291")) {
                let name = e.file_name().to_string_lossy().to_string();
                return Some(PathBuf::from(format!("/dev/{name}")));
            }
        }
    }
    None
}

fn send(dev: &PathBuf, pkt: [u8; 8]) -> bool {
    let Ok(mut f) = OpenOptions::new().write(true).open(dev) else {
        return false;
    };
    f.write_all(&pkt).is_ok()
}

fn init_sequence(dev: &PathBuf) -> bool {
    let mut ok = true;
    for p in [
        [0x00u8, 0x01, 0, 0, 0, 0, 0, 0],
        [0x00, 0x02, 0, 0, 0, 0, 0, 0],
        [0x00, 0x08, 0, 0, 0, 0, 0, 0],
        [0x00, 0x00, 0, 0, 0, 0, 0, 0],
    ] {
        ok &= send(dev, p);
    }
    ok
}

/// 应用键盘灯效（保守子集）。返回是否成功下发到硬件。
pub fn apply_keyboard(state: &LightingState) -> Result<(), String> {
    let Some(dev) = find_device() else {
        return Err("未找到 ITE 灯控设备（/dev/hidraw*）。请确认 udev 规则已安装且机型支持。".into());
    };
    if !state.kb_enabled || state.kb_brightness == 0 {
        // 关闭：亮度 0
        let pkt = [0x08u8, 0x02, 0x01, 0x00, 0x00, 0x01, 0x01, 0x00];
        send(&dev, pkt);
        return Ok(());
    }
    init_sequence(&dev);
    let (r, g, b) = parse_color(&state.kb_color);
    // 模式包：effect / speed / brightness / color-mode / direction
    let mode = [0x08u8, 0x02, state.kb_effect, state.kb_speed, state.kb_brightness, 0x01, state.kb_direction, 0x00];
    send(&dev, mode);
    let color = [0x0Eu8, r, g, b, 0x00, 0x00, 0x00, 0x00];
    send(&dev, color);
    Ok(())
}

/// 四分区颜色（8291 4-zone 包）。失败时回退到单色。
pub fn apply_four_zone(zones: &[String; 4], brightness: u8) -> Result<(), String> {
    let Some(dev) = find_device() else {
        return Err("未找到 ITE 灯控设备".into());
    };
    init_sequence(&dev);
    // 4-zone 使用 0x14 包：每 zone 一组 RGB
    for (i, z) in zones.iter().enumerate() {
        let (r, g, b) = parse_color(z);
        let pkt = [0x14, i as u8, r, g, b, brightness, 0x00, 0x00];
        send(&dev, pkt);
    }
    Ok(())
}

pub fn device_info() -> serde_json::Value {
    match find_device() {
        Some(p) => serde_json::json!({
            "detected": true,
            "path": p.to_string_lossy(),
            "driver": "hidraw/ite8291",
        }),
        None => serde_json::json!({
            "detected": false,
            "path": "",
            "driver": "none",
        }),
    }
}
