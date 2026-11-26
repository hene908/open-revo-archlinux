//! 应用全局状态与配置持久化。
//!
//! Windows 版把配置写到 `%APPDATA%\OpenRevo`，Linux 版遵循 XDG：
//!   * 配置：`$XDG_CONFIG_HOME/open-revo/config.json`（默认 `~/.config/open-revo`）
//!   * 数据：`$XDG_DATA_HOME/open-revo/`（日志、灯效脚本、插件）

use parking_lot::Mutex;
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::hal::{cooler::CoolerState, ec::EcDev, gpu::GpuInfo, hwmon::CpuSampler, rgb::LightingState};

pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("open-revo")
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("open-revo")
}

pub fn config_file() -> PathBuf {
    config_dir().join("config.json")
}

fn default_config() -> Map<String, Value> {
    let mut m = Map::new();
    let defaults = [
        ("power_mode", Value::from(2)),
        ("power_mode_ac", Value::from(2)),
        ("power_mode_battery", Value::from(1)),
        ("battery_limit", Value::from(100)),
        ("battery_hardware_limit_enabled", Value::from(false)),
        ("fan_boost", Value::from(false)),
        ("win_key_locked", Value::from(false)),
        ("autostart", Value::from(false)),
        ("unlock_battery_power_limit", Value::from(false)),
        ("auto_min_refresh_on_battery", Value::from(false)),
        ("update_channel", Value::from("stable")),
        ("use_classic_webview", Value::from(false)),
        ("mini_auto_hide", Value::from(true)),
        ("wake_window_mode", Value::from("mini")),
        ("keyboard_sleep_timeout", Value::from(60)),
        ("active_profile_id", Value::from("builtin_balanced")),
        ("water_cooler_enabled", Value::from(false)),
        ("lighting", Value::Object(Map::new())),
        ("osd", Value::Object(Map::new())),
        ("module_toggles", Value::Object(Map::new())),
    ];
    for (k, v) in defaults {
        m.insert(k.to_string(), v);
    }
    m
}

pub struct AppState {
    pub cfg: Mutex<Map<String, Value>>,
    pub ec: Mutex<EcDev>,
    pub lighting: Mutex<LightingState>,
    pub cpu: Mutex<CpuSampler>,
    pub gpu: Mutex<Option<(Instant, GpuInfo)>>,
    pub cooler: Mutex<CoolerState>,
    pub log_level: Mutex<u8>,
    pub log_filter: Mutex<Option<String>>,
    pub boot: Instant,
    pub active_profile: Mutex<String>,
    pub watchers: Mutex<Vec<Value>>,
    pub shortcuts: Mutex<Vec<Value>>,
    pub plugin_storage: Mutex<Map<String, Value>>,
    pub window_visible: Mutex<bool>,
    pub tray_hint_shown: Mutex<bool>,
}

impl AppState {
    pub fn new() -> Self {
        let cfg = load_config();
        let lighting = cfg
            .get("lighting")
            .and_then(|v| serde_json::from_value::<LightingState>(v.clone()).ok())
            .unwrap_or_default();
        Self {
            cfg: Mutex::new(cfg),
            ec: Mutex::new(EcDev::new()),
            lighting: Mutex::new(lighting),
            cpu: Mutex::new(CpuSampler::new()),
            gpu: Mutex::new(None),
            cooler: Mutex::new(CoolerState::default()),
            log_level: Mutex::new(3),
            log_filter: Mutex::new(None),
            boot: Instant::now(),
            active_profile: Mutex::new("builtin_balanced".into()),
            watchers: Mutex::new(Vec::new()),
            shortcuts: Mutex::new(Vec::new()),
            plugin_storage: Mutex::new(Map::new()),
            window_visible: Mutex::new(true),
            tray_hint_shown: Mutex::new(false),
        }
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        self.cfg.lock().get(key).cloned()
    }

    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        self.get(key).and_then(|v| v.as_bool()).unwrap_or(default)
    }

    pub fn get_u8(&self, key: &str, default: u8) -> u8 {
        self.get(key).and_then(|v| v.as_u64()).map(|v| v as u8).unwrap_or(default)
    }

    pub fn get_u16(&self, key: &str, default: u16) -> u16 {
        self.get(key).and_then(|v| v.as_u64()).map(|v| v as u16).unwrap_or(default)
    }

    pub fn get_i32(&self, key: &str, default: i32) -> i32 {
        self.get(key).and_then(|v| v.as_i64()).map(|v| v as i32).unwrap_or(default)
    }

    pub fn get_string(&self, key: &str, default: &str) -> String {
        self.get(key).and_then(|v| v.as_str().map(|s| s.to_string())).unwrap_or_else(|| default.to_string())
    }

    pub fn set(&self, key: &str, value: Value) {
        self.cfg.lock().insert(key.to_string(), value);
        self.persist();
    }

    pub fn persist(&self) {
        let _ = std::fs::create_dir_all(config_dir());
        let snapshot = Value::Object(self.cfg.lock().clone());
        if let Ok(text) = serde_json::to_string_pretty(&snapshot) {
            let _ = std::fs::write(config_file(), text);
        }
    }

    /// 带 TTL 的 GPU 缓存，避免每次轮询都 fork nvidia-smi。
    ///
    /// TTL 取 3 秒：遥测推送间隔是 2 秒，若 TTL 小于 2 秒则每次推送都会命中过期、
    /// 每 2 秒 fork 一次 nvidia-smi（约 30 次/分钟）。3 秒可以让相邻两次推送共用一次结果，
    /// 把 fork 降到约 20 次/分钟；显卡温度/功耗本来也不需要 2 秒级刷新。
    pub fn gpu_cached(&self) -> GpuInfo {
        let mut guard = self.gpu.lock();
        if let Some((t, info)) = guard.as_ref() {
            if t.elapsed() < Duration::from_millis(3000) {
                return info.clone();
            }
        }
        let fresh = crate::hal::gpu::query();
        *guard = Some((Instant::now(), fresh.clone()));
        fresh
    }

    pub fn invalidate_gpu(&self) {
        *self.gpu.lock() = None;
    }
}

pub fn now_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// 公历日期换算（Howard Hinnant 的 civil_from_days），避免为一个时间戳引入 chrono。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as i64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// UTC 时间的 ISO-8601 字符串，例如 `2026-11-25T04:12:33Z`
pub fn now_iso() -> String {
    let secs = (now_millis() / 1000) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let (hh, mm, ss) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

pub fn load_config() -> Map<String, Value> {
    if let Ok(text) = std::fs::read_to_string(config_file()) {
        if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&text) {
            let mut base = default_config();
            for (k, v) in m {
                base.insert(k, v);
            }
            return base;
        }
    }
    default_config()
}
