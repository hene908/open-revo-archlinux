//! 显示控制：亮度（sysfs backlight）与刷新率（xrandr / DRM）。
//!
//! ## 为什么要缓存
//!
//! `build_hardware_state` 每 2 秒被调用一次（前端靠它做实时刷新），而它要取显示器列表。
//! 未缓存时每次调用会 fork 两次 `xrandr`（`--version` 探活 + `--current` 取列表），
//! 即 **每分钟 90 次进程创建**，纯属浪费。
//!
//! 现在：
//! - `xrandr_available()` 用 `OnceLock` 只探一次（`DISPLAY` 运行期不变）
//! - `monitors()` 结果缓存 8 秒（显示器/刷新率不会 2 秒一变）
//! - 用户主动切刷新率时调 `invalidate_monitors()` 立即失效

use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::sysfs;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct DisplayMonitor {
    pub device_name: String,
    pub friendly_name: String,
    pub is_primary: bool,
    pub is_internal: bool,
    pub width: u32,
    pub height: u32,
    pub current_hz: u32,
    pub supported_rates: Vec<u32>,
}

/// `xrandr` 是否可用：只探测一次，避免每次采集都 fork `xrandr --version`
fn xrandr_available() -> bool {
    static AVAIL: OnceLock<bool> = OnceLock::new();
    *AVAIL.get_or_init(|| {
        std::env::var_os("DISPLAY").is_some()
            && Command::new("xrandr")
                .arg("--version")
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
    })
}

/// 显示器列表缓存（8 秒）
const MON_TTL: Duration = Duration::from_secs(8);
static MON_CACHE: Mutex<Option<(Instant, Vec<DisplayMonitor>)>> = Mutex::new(None);

/// 强制下次 `monitors()` 重新采集（切换刷新率/热插拔后调用）
pub fn invalidate_monitors() {
    if let Ok(mut g) = MON_CACHE.lock() {
        *g = None;
    }
}

/// 通过 xrandr 枚举显示器与刷新率；无 X11 时退化为 sysfs/DRM 单屏信息。
/// 结果带 8 秒缓存，调用方可放心高频调用。
pub fn monitors() -> Vec<DisplayMonitor> {
    if let Ok(g) = MON_CACHE.lock() {
        if let Some((t, v)) = g.as_ref() {
            if t.elapsed() < MON_TTL {
                return v.clone();
            }
        }
    }
    let fresh = monitors_fresh();
    if let Ok(mut g) = MON_CACHE.lock() {
        *g = Some((Instant::now(), fresh.clone()));
    }
    fresh
}

fn monitors_fresh() -> Vec<DisplayMonitor> {
    if xrandr_available() {
        if let Ok(out) = Command::new("xrandr").arg("--current").output() {
            let text = String::from_utf8_lossy(&out.stdout);
            let mut list = Vec::new();
            let mut current: Option<DisplayMonitor> = None;
            for line in text.lines() {
                if line.starts_with(char::is_whitespace) || line.trim().is_empty() {
                    // 模式行： "   2560x1600     60.00*+ 240.00"
                    if let Some(m) = &mut current {
                        let t = line.trim();
                        let mut it = t.split_whitespace();
                        if let Some(res) = it.next() {
                            if let Some((w, h)) = res.split_once('x') {
                                let (w, h): (u32, u32) =
                                    (w.parse().unwrap_or(0), h.parse().unwrap_or(0));
                                for tok in it {
                                    let hz = tok
                                        .trim_end_matches(|c| c == '*' || c == '+')
                                        .trim_end_matches(|c| c == '*' || c == '+');
                                    if let Ok(v) = hz.parse::<f32>() {
                                        let hz = v.round() as u32;
                                        if hz > 0 && !m.supported_rates.contains(&hz) {
                                            m.supported_rates.push(hz);
                                        }
                                        if tok.contains('*') {
                                            m.current_hz = hz;
                                            m.width = w;
                                            m.height = h;
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if let Some((name, rest)) = line.split_once(' ') {
                    if let Some(m) = current.take() {
                        list.push(m);
                    }
                    let connected = rest.contains(" connected");
                    if !connected {
                        continue;
                    }
                    let primary = rest.contains(" primary");
                    current = Some(DisplayMonitor {
                        device_name: name.to_string(),
                        friendly_name: name.to_string(),
                        is_primary: primary,
                        is_internal: name.starts_with("eDP") || name.starts_with("LVDS"),
                        width: 0,
                        height: 0,
                        current_hz: 0,
                        supported_rates: Vec::new(),
                    });
                }
            }
            if let Some(m) = current.take() {
                list.push(m);
            }
            for m in &mut list {
                m.supported_rates.sort_unstable();
                m.supported_rates.dedup();
            }
            if !list.is_empty() {
                return list;
            }
        }
    }
    // 回退：DRM modes + 单屏
    if let Ok(rd) = std::fs::read_dir("/sys/class/drm") {
        for e in rd.flatten() {
            let modes = e.path().join("modes");
            if let Ok(s) = std::fs::read_to_string(&modes) {
                if let Some(first) = s.lines().next() {
                    if let Some((w, h)) = first.split_once('x') {
                        return vec![DisplayMonitor {
                            device_name: "card0-eDP-1".into(),
                            friendly_name: "内嵌屏".into(),
                            is_primary: true,
                            is_internal: true,
                            width: w.parse().unwrap_or(0),
                            height: h.parse().unwrap_or(0),
                            current_hz: 60,
                            supported_rates: vec![60],
                        }];
                    }
                }
            }
        }
    }
    Vec::new()
}

pub fn current_refresh_rate() -> u32 {
    let mons = monitors();
    mons.iter()
        .find(|m| m.is_primary)
        .or_else(|| mons.first())
        .map(|m| m.current_hz)
        .unwrap_or(0)
}

pub fn set_refresh_rate(hz: u32) -> Result<(), String> {
    if !xrandr_available() {
        return Err("Wayland 或未安装 xrandr，无法切换刷新率".into());
    }
    let mons = monitors();
    let Some(primary) = mons.iter().find(|m| m.is_primary).or_else(|| mons.first()) else {
        return Err("未检测到显示器".into());
    };
    if !primary.supported_rates.contains(&hz) {
        return Err(format!("当前显示器不支持 {}Hz", hz));
    }
    let hz_s = hz.to_string();
    let out = Command::new("xrandr")
        .args(["--output", primary.device_name.as_str(), "--rate", hz_s.as_str()])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn brightness() -> u8 {
    sysfs::brightness_pct()
}

pub fn set_brightness(pct: u8) -> Result<(), String> {
    if sysfs::set_brightness_pct(pct) {
        Ok(())
    } else {
        Err("无法写入背光节点（权限不足或机型使用 vendor 私有背光）".into())
    }
}
