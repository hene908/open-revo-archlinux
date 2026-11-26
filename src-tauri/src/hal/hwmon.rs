//! hwmon 传感器聚合：CPU 温度、风扇转速、CPU 频率、RAPL 功耗。

use std::path::{Path, PathBuf};
use std::time::Instant;

fn hwmon_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/sys/class/hwmon") {
        for e in rd.flatten() {
            v.push(e.path());
        }
    }
    v.sort();
    v
}

fn name_of(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("name"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn read_num(p: &Path) -> Option<i64> {
    std::fs::read_to_string(p).ok()?.trim().parse().ok()
}

/// CPU 封装温度：优先 coretemp/k10temp/zenpower 的 temp1_input。
pub fn cpu_temp() -> u8 {
    let prefer = ["coretemp", "k10temp", "zenpower", "cpu_thermal", "acpitz"];
    let dirs = hwmon_dirs();
    for want in prefer {
        for d in &dirs {
            if name_of(d) == want {
                // coretemp: 优先 Package id 0
                for i in 1..=8 {
                    let label = std::fs::read_to_string(d.join(format!("temp{i}_label")))
                        .unwrap_or_default();
                    if label.to_lowercase().contains("package") {
                        if let Some(v) = read_num(&d.join(format!("temp{i}_input"))) {
                            return (v / 1000).clamp(0, 150) as u8;
                        }
                    }
                }
                if let Some(v) = read_num(&d.join("temp1_input")) {
                    return (v / 1000).clamp(0, 150) as u8;
                }
            }
        }
    }
    0
}

/// 所有风扇转速（RPM），按 hwmon 顺序返回。
pub fn fan_rpms() -> Vec<u32> {
    let mut out = Vec::new();
    for d in hwmon_dirs() {
        for i in 1..=6 {
            let p = d.join(format!("fan{i}_input"));
            if let Some(v) = read_num(&p) {
                out.push(v.max(0) as u32);
            }
        }
    }
    out
}

/// CPU 当前频率（MHz），取所有核心平均。
pub fn cpu_freq_mhz() -> u32 {
    let mut sum = 0u64;
    let mut n = 0u64;
    if let Ok(rd) = std::fs::read_dir("/sys/devices/system/cpu") {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.starts_with("cpu") || name == "cpufreq" || name == "cpuidle" {
                continue;
            }
            let p = e.path().join("cpufreq/scaling_cur_freq");
            if let Some(v) = read_num(&p) {
                sum += v as u64;
                n += 1;
            }
        }
    }
    if n > 0 {
        (sum / n / 1000) as u32
    } else {
        0
    }
}

/// CPU 频率上下限。
pub fn cpu_freq_range() -> (u32, u32) {
    let base = Path::new("/sys/devices/system/cpu/cpu0/cpufreq");
    let min = read_num(&base.join("cpuinfo_min_freq")).unwrap_or(0) as u32 / 1000;
    let max = read_num(&base.join("cpuinfo_max_freq")).unwrap_or(0) as u32 / 1000;
    (min, max)
}

/// CPU 占用率采样器（两次调用间求差分，需 >200ms 间隔才准确）。
pub struct CpuSampler {
    last_total: u64,
    last_idle: u64,
    last_uj: u64,
    last_t: Instant,
    pub usage: f32,
    pub watts: f32,
}

impl CpuSampler {
    pub fn new() -> Self {
        Self {
            last_total: 0,
            last_idle: 0,
            last_uj: 0,
            last_t: Instant::now(),
            usage: 0.0,
            watts: 0.0,
        }
    }

    /// 返回 (usage%, package watts)。
    pub fn sample(&mut self) -> (f32, f32) {
        if let Ok(s) = std::fs::read_to_string("/proc/stat") {
            if let Some(line) = s.lines().find(|l| l.starts_with("cpu ")) {
                let nums: Vec<u64> = line
                    .split_whitespace()
                    .skip(1)
                    .filter_map(|x| x.parse().ok())
                    .collect();
                if nums.len() >= 4 {
                    let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
                    let total: u64 = nums.iter().sum();
                    let dt = total.saturating_sub(self.last_total);
                    let di = idle.saturating_sub(self.last_idle);
                    if dt > 0 {
                        self.usage = ((dt - di) as f32 / dt as f32 * 100.0).clamp(0.0, 100.0);
                    }
                    self.last_total = total;
                    self.last_idle = idle;
                }
            }
        }

        // RAPL 封装功耗
        let uj_path = Path::new("/sys/class/powercap/intel-rapl:0/energy_uj");
        if let Some(uj) = read_num(uj_path) {
            let now = Instant::now();
            let dt = now.duration_since(self.last_t).as_secs_f64();
            if dt > 0.2 && self.last_uj > 0 && uj as u64 >= self.last_uj {
                let duj = (uj as u64 - self.last_uj) as f64;
                self.watts = (duj / 1_000_000.0 / dt) as f32;
                self.last_t = now;
                self.last_uj = uj as u64;
            } else if self.last_uj == 0 {
                self.last_uj = uj as u64;
                self.last_t = now;
            }
        }

        (self.usage, self.watts)
    }
}
