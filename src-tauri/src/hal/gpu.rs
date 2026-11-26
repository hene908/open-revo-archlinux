//! NVIDIA 显卡遥测与功耗控制（nvidia-smi 后端）。
//!
//! 上游文档指明 Linux 下走 `libnvidia-ml.so` / NVML。这里用 `nvidia-smi`
//! 的机器可读查询实现，零额外链接依赖、免驱动版本绑定；无法启动时优雅降级。

use std::process::Command;

#[derive(Clone, Default, Debug)]
pub struct GpuInfo {
    pub present: bool,
    pub name: String,
    pub temp: u8,
    pub util: u8,
    pub core_mhz: u32,
    pub mem_mhz: u32,
    pub vram_mb: u32,
    pub vram_used_mb: u32,
    pub power_w: f32,
    pub power_limit_w: f32,
}

fn run_smi(args: &[&str]) -> Option<String> {
    let out = Command::new("nvidia-smi").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

/// 查询一次完整显卡状态。失败时返回 present=false。
pub fn query() -> GpuInfo {
    let fields = "name,temperature.gpu,utilization.gpu,clocks.current.sm,clocks.current.memory,memory.total,memory.used,power.draw,power.limit";
    let raw = run_smi(&[
        &format!("--query-gpu={fields}"),
        "--format=csv,noheader,nounits",
    ]);
    let Some(raw) = raw else {
        return GpuInfo::default();
    };
    let line = raw.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        return GpuInfo::default();
    }
    let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
    let num = |i: usize| -> f32 {
        parts
            .get(i)
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
    };
    GpuInfo {
        present: true,
        name: parts.first().copied().unwrap_or("NVIDIA GPU").to_string(),
        temp: num(1).clamp(0.0, 150.0) as u8,
        util: num(2).clamp(0.0, 100.0) as u8,
        core_mhz: num(3) as u32,
        mem_mhz: num(4) as u32,
        vram_mb: num(5) as u32,
        vram_used_mb: num(6) as u32,
        power_w: num(7),
        power_limit_w: num(8),
    }
}

/// 是否检测到 NVIDIA 独显。
pub fn present() -> bool {
    dev_present()
}

fn dev_present() -> bool {
    std::path::Path::new("/dev/nvidia0").exists()
        || std::path::Path::new("/proc/driver/nvidia/version").exists()
}

/// 设置 GPU 功耗上限（W）。
///
/// 权限处理统一交给 `hal::elevate`：
/// - 已是 root 或配了免密 sudo → 直接写
/// - 否则 → 记录目标值，合并 1.2 秒后在**自建终端窗口**里完成 Y/n 确认 + 输密码，
///   执行完再读回 `power.limit` 校验是否真的生效
///
/// 注意：提权是异步的。返回 `Err` 只代表"本次调用没有当场完成"，
/// 不代表失败 —— 结果由前端 2 秒轮询自然反映到界面上。
pub fn set_power_limit(watts: u32) -> Result<(), String> {
    crate::hal::elevate::request_gpu_power_limit(watts)
}

/// 支持的功耗上限范围 (min, max, default)。
pub fn power_limit_range() -> Option<(u32, u32, u32)> {
    let raw = run_smi(&[
        "--query-gpu=power.min_limit,power.max_limit,power.default_limit",
        "--format=csv,noheader,nounits",
    ])?;
    let line = raw.lines().next()?;
    let v: Vec<f32> = line
        .split(',')
        .filter_map(|s| s.trim().parse::<f32>().ok())
        .collect();
    if v.len() >= 3 {
        Some((v[0] as u32, v[1] as u32, v[2] as u32))
    } else {
        None
    }
}

/// 是否处于 NVIDIA PRIME 渲染卸载 / 独显直连模式（简化判断）。
pub fn prime_mode() -> String {
    // nvidia-smi 能看到 GPU 且 /dev/dri 有 Intel/AMD 卡 → hybrid
    let has_igpu = std::fs::read_dir("/dev/dri")
        .map(|rd| {
            rd.flatten().any(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                n.starts_with("card") && !n.contains("render")
            })
        })
        .unwrap_or(false);
    if present() && has_igpu {
        "hybrid".into()
    } else if present() {
        "dgpu".into()
    } else {
        "igpu".into()
    }
}
