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

/// 风扇转速归类结果。
///
/// 之前是把所有 hwmon 的 fan*_input 按目录顺序拼成一个 Vec，
/// 再取 `[0]` 当 CPU、`[1]` 当 GPU —— 这个假设经常不成立：
/// hwmon0 可能是 acpitz（无风扇）、hwmon1 是 amdgpu（GPU 风扇），
/// 于是 CPU 风扇位置被 GPU 风扇占掉，两个数值全错。
#[derive(Debug, Clone, Copy, Default)]
pub struct FanReadings {
    pub cpu: u32,
    pub gpu: u32,
}

impl FanReadings {
    pub fn any(&self) -> bool {
        self.cpu > 0 || self.gpu > 0
    }
}

/// 这些 hwmon 的 fan*_input 属于显卡
const GPU_HWMON: &[&str] = &["amdgpu", "nouveau", "radeon", "i915", "xe"];

/// 这些 hwmon 只有温度、没有整机风扇，跳过
const NO_FAN_HWMON: &[&str] = &[
    "acpitz", "k10temp", "coretemp", "zenpower", "cpu_thermal", "nvme", "iwlwifi", "r8169",
];

/// 读某个 hwmon 的 fan1..fan6，**保持索引位置**。
///
/// 不能过滤 0 值：风扇停转时读到 0 是有效信息，过滤掉会让 fan2 顶到 fan1 的位置，
/// 把 GPU 风扇误判成 CPU 风扇。
fn fan_inputs(d: &Path) -> Vec<u32> {
    let mut v = Vec::new();
    for i in 1..=6 {
        match read_num(&d.join(format!("fan{i}_input"))) {
            Some(x) => v.push(x.max(0) as u32),
            None => break,
        }
    }
    v
}

/// 按来源归类读取 CPU / GPU 风扇转速。
///
/// 归类规则（按可靠性排序）：
/// 1. `amdgpu` / `nouveau` 等显卡 hwmon 的 fan1 → GPU
/// 2. 其余有风扇的 hwmon（EC / SuperIO，如 `nct6775`、`it87`、`asus`）：
///    fan1 → CPU，fan2 → GPU（笔记本独显风扇通常也由 EC 控制）
/// 3. EC 报了第二个风扇时优先用它，否则退回显卡自带的读数
pub fn fans() -> FanReadings {
    let mut out = FanReadings::default();
    let mut ec_seen = false;
    let mut gpu_from_ec: Option<u32> = None;

    for d in hwmon_dirs() {
        let name = name_of(&d);
        let vals = fan_inputs(&d);
        if vals.is_empty() {
            continue;
        }

        if GPU_HWMON.contains(&name.as_str()) {
            if out.gpu == 0 {
                out.gpu = vals[0];
            }
            continue;
        }
        if NO_FAN_HWMON.contains(&name.as_str()) {
            continue;
        }

        // 第一个 EC / SuperIO 设备就是整机风扇来源，后面的设备不再覆盖
        if !ec_seen {
            out.cpu = vals[0];
            if vals.len() > 1 {
                gpu_from_ec = Some(vals[1]);
            }
            ec_seen = true;
        }
    }

    if let Some(g) = gpu_from_ec {
        out.gpu = g;
    }
    out
}

/// 兼容旧调用：只关心「有没有风扇」的场景用这个
pub fn fan_rpms() -> Vec<u32> {
    let f = fans();
    let mut v = Vec::new();
    if f.cpu > 0 {
        v.push(f.cpu);
    }
    if f.gpu > 0 {
        v.push(f.gpu);
    }
    v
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

/// 读封装累计能耗（微焦耳），返回 (值, 来源)。
///
/// 依次尝试：
/// 1. Intel RAPL：`/sys/class/powercap/intel-rapl:0/energy_uj`
/// 2. AMD `amd_energy` 模块：hwmon `energy1_input`（µJ，需 `modprobe amd_energy`）
fn read_energy_uj() -> Option<(u64, &'static str)> {
    if let Some(v) = read_num(Path::new("/sys/class/powercap/intel-rapl:0/energy_uj")) {
        return Some((v.max(0) as u64, "intel-rapl"));
    }
    for d in hwmon_dirs() {
        if name_of(&d) == "amd_energy" {
            if let Some(v) = read_num(&d.join("energy1_input")) {
                return Some((v.max(0) as u64, "amd_energy"));
            }
        }
    }
    None
}

/// 直接读封装功率（微瓦）。
///
/// `zenpower` 与部分平台会暴露 `power1_input` / `power1_average`，单位 µW。
/// 这里只认 CPU 相关的 hwmon，避免把独显功耗当成 CPU 功耗。
fn read_power_uw() -> Option<u64> {
    const CPU_HWMON: &[&str] = &["zenpower", "k10temp", "amd_energy", "cpu_thermal", "coretemp"];
    for d in hwmon_dirs() {
        if !CPU_HWMON.contains(&name_of(&d).as_str()) {
            continue;
        }
        for f in ["power1_input", "power1_average"] {
            if let Some(v) = read_num(&d.join(f)) {
                if v > 0 {
                    return Some(v as u64);
                }
            }
        }
    }
    None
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

        // ── 封装功耗：多来源回退 ──
        //
        // 之前只读 /sys/class/powercap/intel-rapl:0/energy_uj —— 那是 Intel 专属路径。
        // 本机是 AMD Ryzen，这个文件不存在，于是 cpu_power_w 永远是 0。
        if let Some((uj, _src)) = read_energy_uj() {
            let now = Instant::now();
            let dt = now.duration_since(self.last_t).as_secs_f64();
            if uj < self.last_uj {
                // 计数器回绕或休眠后重置，重建基线
                self.last_uj = uj;
                self.last_t = now;
            } else if dt > 0.2 && self.last_uj > 0 {
                let duj = (uj - self.last_uj) as f64;
                self.watts = (duj / 1_000_000.0 / dt) as f32;
                self.last_t = now;
                self.last_uj = uj;
            } else if self.last_uj == 0 {
                self.last_uj = uj;
                self.last_t = now;
            }
        } else if let Some(uw) = read_power_uw() {
            // 没有能量计数器，但有直接功率读数（zenpower 等）
            self.watts = uw as f32 / 1_000_000.0;
        }

        (self.usage, self.watts)
    }
}
