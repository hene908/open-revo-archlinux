//! 标准 sysfs 硬件接口封装：电池、AC、背光、platform_profile。
//!
//! 这一层完全不依赖 EC，在 Arch 上开箱即用，是移植后的「主力通道」。

use std::path::{Path, PathBuf};

pub fn read_str(p: &Path) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

pub fn write_str(p: &Path, s: &str) -> bool {
    std::fs::write(p, s).is_ok()
}

pub fn read_u64(p: &Path) -> Option<u64> {
    read_str(p)?.parse().ok()
}

fn list_dir(dir: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            out.push(e.path());
        }
    }
    out.sort();
    out
}

/// 找到第一个名字匹配前缀的 power_supply 节点。
fn power_supply(prefix: &str) -> Option<PathBuf> {
    list_dir("/sys/class/power_supply")
        .into_iter()
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with(prefix))
                .unwrap_or(false)
        })
}

pub fn battery_dir() -> Option<PathBuf> {
    power_supply("BAT")
}

pub fn ac_online() -> bool {
    power_supply("AC")
        .or_else(|| power_supply("ADP"))
        .and_then(|p| read_u64(&p.join("online")))
        .map(|v| v == 1)
        .unwrap_or(false)
}

pub fn battery_percent() -> u8 {
    battery_dir()
        .and_then(|p| read_u64(&p.join("capacity")))
        .unwrap_or(0) as u8
}

pub fn is_charging() -> bool {
    battery_dir()
        .and_then(|p| read_str(&p.join("status")))
        .map(|s| s.eq_ignore_ascii_case("Charging"))
        .unwrap_or(false)
}

pub fn battery_status() -> String {
    battery_dir()
        .and_then(|p| read_str(&p.join("status")))
        .unwrap_or_else(|| "Unknown".into())
}

/// 电池充电上限（%）——现代内核通用接口。
pub fn get_charge_threshold() -> Option<u8> {
    let p = battery_dir()?;
    for name in ["charge_control_end_threshold", "charge_stop_threshold"] {
        if let Some(v) = read_u64(&p.join(name)) {
            return Some(v as u8);
        }
    }
    None
}

pub fn set_charge_threshold(limit: u8) -> bool {
    let Some(p) = battery_dir() else {
        return false;
    };
    let limit = limit.clamp(20, 100);
    for name in ["charge_control_end_threshold", "charge_stop_threshold"] {
        let f = p.join(name);
        if f.exists() && write_str(&f, &limit.to_string()) {
            return true;
        }
    }
    false
}

/// 背光节点（优先 amdgpu_backlight / intel_backlight / acpi_video0）。
pub fn backlight_dir() -> Option<PathBuf> {
    let all = list_dir("/sys/class/backlight");
    for prefer in ["intel_backlight", "amdgpu_bl0", "amdgpu_bl1", "nvidia_0"] {
        if let Some(p) = all.iter().find(|p| p.file_name().and_then(|n| n.to_str()) == Some(prefer)) {
            return Some(p.clone());
        }
    }
    all.into_iter().next()
}

pub fn brightness_pct() -> u8 {
    let Some(d) = backlight_dir() else {
        return 0;
    };
    let cur = read_u64(&d.join("brightness")).unwrap_or(0);
    let max = read_u64(&d.join("max_brightness")).unwrap_or(0).max(1);
    ((cur * 100) / max).min(100) as u8
}

pub fn set_brightness_pct(pct: u8) -> bool {
    let Some(d) = backlight_dir() else {
        return false;
    };
    let max = read_u64(&d.join("max_brightness")).unwrap_or(0).max(1);
    let target = ((pct.min(100) as u64) * max) / 100;
    write_str(&d.join("brightness"), &target.to_string())
}

/// ACPI platform_profile（内核 5.18+，多数同方模具已导出）。
pub fn platform_profile_get() -> Option<String> {
    read_str(Path::new("/sys/firmware/acpi/platform_profile"))
}

pub fn platform_profile_options() -> Vec<String> {
    read_str(Path::new("/sys/firmware/acpi/platform_profile_choices"))
        .map(|s| s.split_whitespace().map(|x| x.to_string()).collect())
        .unwrap_or_default()
}

pub fn platform_profile_set(profile: &str) -> bool {
    write_str(Path::new("/sys/firmware/acpi/platform_profile"), profile)
}

/// CPU 型号名。
pub fn cpu_model() -> String {
    if let Ok(s) = std::fs::read_to_string("/proc/cpuinfo") {
        for line in s.lines() {
            if let Some(rest) = line.strip_prefix("model name") {
                if let Some(v) = rest.split(':').nth(1) {
                    return v.trim().to_string();
                }
            }
        }
    }
    "Unknown CPU".to_string()
}

/// 主板/机型名。
pub fn board_name() -> String {
    read_str(Path::new("/sys/class/dmi/id/board_name"))
        .or_else(|| read_str(Path::new("/sys/class/dmi/id/product_name")))
        .unwrap_or_else(|| "Unknown".into())
}

pub fn product_name() -> String {
    read_str(Path::new("/sys/class/dmi/id/product_name")).unwrap_or_default()
}

pub fn sys_vendor() -> String {
    read_str(Path::new("/sys/class/dmi/id/sys_vendor")).unwrap_or_default()
}

pub fn board_vendor() -> String {
    read_str(Path::new("/sys/class/dmi/id/board_vendor")).unwrap_or_default()
}

pub fn is_intel() -> bool {
    cpu_model().to_lowercase().contains("intel")
}

/// AMD 平台判定。用于决定功耗墙走 RAPL（Intel）还是 SMU（AMD）。
pub fn is_amd() -> bool {
    let m = cpu_model().to_lowercase();
    m.contains("amd") || m.contains("ryzen") || m.contains("athlon") || m.contains("epyc")
}
