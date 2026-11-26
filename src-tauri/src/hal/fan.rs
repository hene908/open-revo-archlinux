//! EC RAM 风扇曲线表（RamFan1p5）——完整协议实现。
//!
//! ## 表结构（共 96 字节，位于 EC 扩展地址 0x0F00 起）
//!
//! | 区域 | 起始地址 | 长度 | 含义 |
//! | :--- | :--- | :--- | :--- |
//! | CPU UpT    | `0x0F00` | 16 | CPU 升档温度阈值（°C，255 = 终止） |
//! | CPU DownT  | `0x0F10` | 16 | CPU 降档温度阈值（必须 < UpT） |
//! | CPU Duty   | `0x0F20` | 16 | CPU 占空比（单位 0.5%，200 = 100%） |
//! | GPU UpT    | `0x0F30` | 16 | GPU 升档阈值 |
//! | GPU DownT  | `0x0F40` | 16 | GPU 降档阈值 |
//! | GPU Duty   | `0x0F50` | 13 | GPU 占空比（只写 13 字节） |
//! | GPU MaxT1  | `0x0F5D` | 1  | = GPU Duty[15] |
//! | GPU MaxT2  | `0x0F5E` | 1  | = GPU Duty[15] |
//! | Table Ctrl | `0x0F5F` | 1  | **绝不能写 0** |
//!
//! ## 下发时序（顺序不可交换）
//!
//! ```text
//! A. 预锁存脉冲   LATCH(0x7C6) = 0x04 → 0x00
//! B. 声明 AP 活跃  AP_OEM(0x741) |= 0x81
//! C. 连续写 70 字节表项
//! D. 提交锁存     LATCH(0x7C6) = 0x04
//! E. 触发同步     TRIGGER(0x767) = (cur & 0x10) | 0x20
//! ```
//!
//! ## 三条致命安全规则（来自上游逆向结论）
//!
//! 1. **Step 0 必须为 0**（0 RPM 待机档），否则风扇常转；
//! 2. **温度阈值不能全 0**，否则 EC 认为任何温度都超过 Step 15 → 风扇 100% 锁死；
//! 3. **Table Ctrl 绝不能写 0**，0 会被 EC 视为控制器复位，看门狗直接把双风扇拉到 5000+ RPM。
//!
//! 另：`DownT >= UpT` 会导致迟滞失效 → 风扇转速剧烈震荡（hunting）。

use super::ec::EcDev;
use super::registry;

pub const STEPS: usize = 16;

#[derive(Debug, Clone)]
pub struct FanTable {
    pub cpu_upt: [u8; STEPS],
    pub cpu_downt: [u8; STEPS],
    pub cpu_duty: [u8; STEPS],
    pub gpu_upt: [u8; STEPS],
    pub gpu_downt: [u8; STEPS],
    pub gpu_duty: [u8; STEPS],
}

impl Default for FanTable {
    fn default() -> Self {
        // 与上游 FAN_TABLE_GAMING 等价的保守默认：40°C 起转，90°C 拉满
        build_from_curve(&[(40, 25), (55, 35), (70, 55), (85, 80), (95, 100)], &[])
            .expect("default fan curve is valid")
    }
}

/// 线性插值取某温度下的占空比百分比（0..100）。
fn interp(curve: &[(u8, u8)], temp: u8) -> u8 {
    if curve.is_empty() {
        return 0;
    }
    if temp <= curve[0].0 {
        return curve[0].1;
    }
    for w in curve.windows(2) {
        let (t0, d0) = w[0];
        let (t1, d1) = w[1];
        if temp >= t0 && temp <= t1 {
            if t1 == t0 {
                return d1;
            }
            let ratio = (temp - t0) as f32 / (t1 - t0) as f32;
            return (d0 as f32 + (d1 as f32 - d0 as f32) * ratio).round() as u8;
        }
    }
    curve[curve.len() - 1].1
}

/// 由 UI 的「温度-占空比」折线生成 16 档 EC 表。
///
/// - 温度梯度固定为 30..100°C（每档 5°C），保证单调递增；
/// - `DownT` 留 5~8°C 迟滞，低负载区（≤55°C）用 8°C 防止起停震荡；
/// - 超过最后一个 UI 点的温度沿用最后占空比。
pub fn build_from_curve(cpu_curve: &[(u8, u8)], gpu_curve: &[(u8, u8)]) -> Result<FanTable, String> {
    if cpu_curve.is_empty() && gpu_curve.is_empty() {
        return Err("风扇曲线为空".into());
    }
    let cpu_src = if cpu_curve.is_empty() { gpu_curve } else { cpu_curve };
    let gpu_src = if gpu_curve.is_empty() { cpu_src } else { gpu_curve };

    let mut cpu_upt = [255u8; STEPS];
    let mut cpu_downt = [255u8; STEPS];
    let mut cpu_duty = [0u8; STEPS];
    let mut gpu_upt = [255u8; STEPS];
    let mut gpu_downt = [255u8; STEPS];
    let mut gpu_duty = [0u8; STEPS];

    // Step 0 = 0 RPM 待机
    cpu_upt[0] = 0;
    cpu_downt[0] = 0;
    gpu_upt[0] = 0;
    gpu_downt[0] = 0;

    for i in 1..STEPS {
        let temp = 30 + (i as u8 - 1) * 5; // 30,35,...,100
        let hyst = if temp <= 55 { 8 } else { 5 };
        cpu_upt[i] = temp;
        gpu_upt[i] = temp;
        cpu_downt[i] = temp.saturating_sub(hyst);
        gpu_downt[i] = temp.saturating_sub(hyst);
        cpu_duty[i] = interp(cpu_src, temp).min(100).saturating_mul(2);
        gpu_duty[i] = interp(gpu_src, temp).min(100).saturating_mul(2);
    }

    let table = FanTable {
        cpu_upt,
        cpu_downt,
        cpu_duty,
        gpu_upt,
        gpu_downt,
        gpu_duty,
    };
    validate(&table)?;
    Ok(table)
}

/// 校验表是否满足硬件安全约束。
pub fn validate(t: &FanTable) -> Result<(), String> {
    if t.cpu_upt[0] != 0 || t.gpu_upt[0] != 0 {
        return Err("Step 0 温度必须为 0（0 RPM 待机档）".into());
    }
    if t.cpu_duty[0] != 0 || t.gpu_duty[0] != 0 {
        return Err("Step 0 占空比必须为 0".into());
    }
    let mut any_temp = false;
    for i in 1..STEPS {
        if t.cpu_upt[i] != 255 {
            any_temp = true;
            if t.cpu_downt[i] >= t.cpu_upt[i] {
                return Err(format!(
                    "第 {i} 档 CPU DownT({}) 必须小于 UpT({})，否则风扇会震荡",
                    t.cpu_downt[i], t.cpu_upt[i]
                ));
            }
            if i > 1 && t.cpu_upt[i] <= t.cpu_upt[i - 1] {
                return Err(format!("第 {i} 档 CPU UpT 必须严格递增"));
            }
        }
    }
    if !any_temp {
        return Err("温度阈值不能全为空（会导致风扇 100% 锁死）".into());
    }
    Ok(())
}

/// 是否属于「必须让 EC 固件自己管风扇」的老模具（10/20 系显卡）。
/// 上游结论：Legacy Pascal/Turing 写入 RAM 表会破坏其风扇状态机。
pub fn is_legacy_gpu(gpu_name: &str) -> bool {
    let n = gpu_name.to_uppercase();
    n.contains("GTX 10") || n.contains("GTX 16") || n.contains("RTX 20")
}

fn addr(name: &str) -> Result<u32, String> {
    registry::addr(name).ok_or_else(|| format!("寄存器表缺少 {name}"))
}

/// 判断扩展地址表是否可读写（即 bank 寄存器是否配置且生效）。
pub fn table_accessible(ec: &mut EcDev) -> bool {
    if !ec.available() {
        return false;
    }
    match registry::addr("ADDR_RAMFAN_TABLE_CTRL") {
        Some(a) => ec.read(a).is_some(),
        None => false,
    }
}

/// 读取当前 EC 中的风扇表（用于备份 / 诊断）。
pub fn read_from_ec(ec: &mut EcDev) -> Result<FanTable, String> {
    if !ec.available() {
        return Err("EC 不可用".into());
    }
    if !table_accessible(ec) {
        return Err("无法访问 RAM 风扇表（需设置 OPENREVO_EC_BANK_REG）".into());
    }

    fn read16(ec: &mut EcDev, base: u32) -> [u8; STEPS] {
        let mut out = [255u8; STEPS];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = ec.read(base + i as u32).unwrap_or(255);
        }
        out
    }

    let b_cpu_upt = addr("ADDR_RAMFAN_CPU_UPT_BASE")?;
    let b_cpu_downt = addr("ADDR_RAMFAN_CPU_DOWNT_BASE")?;
    let b_cpu_duty = addr("ADDR_RAMFAN_CPU_DUTY_BASE")?;
    let b_gpu_upt = addr("ADDR_RAMFAN_GPU_UPT_BASE")?;
    let b_gpu_downt = addr("ADDR_RAMFAN_GPU_DOWNT_BASE")?;
    let b_gpu_duty = addr("ADDR_RAMFAN_GPU_DUTY_BASE")?;

    Ok(FanTable {
        cpu_upt: read16(ec, b_cpu_upt),
        cpu_downt: read16(ec, b_cpu_downt),
        cpu_duty: read16(ec, b_cpu_duty),
        gpu_upt: read16(ec, b_gpu_upt),
        gpu_downt: read16(ec, b_gpu_downt),
        gpu_duty: read16(ec, b_gpu_duty),
    })
}

/// 按官方时序把表提交进 EC 活动控制器。
pub fn apply_to_ec(ec: &mut EcDev, t: &FanTable) -> Result<(), String> {
    if !ec.available() {
        return Err("EC 不可用：请 sudo modprobe ec_sys write_support=1".into());
    }
    if !ec.writable() {
        return Err("EC 为只读：需要 write_support=1 且具备写权限".into());
    }
    if !table_accessible(ec) {
        return Err(
            "无法访问 RAM 风扇表 0x0F00。该区域属扩展地址，需要配置机型 bank 寄存器：\
             OPENREVO_EC_BANK_REG=0x??（见 PORTING.md）"
                .into(),
        );
    }
    validate(t)?;

    let latch = addr("ADDR_FAN_TABLE_LATCH")?;
    let ap_oem = addr("ADDR_AP_OEM_BYTE")?;
    let trigger = addr("ADDR_TRIGGER_BYTE")?;
    let ctrl = addr("ADDR_RAMFAN_TABLE_CTRL")?;

    let mut failed = 0usize;

    // A. 预锁存脉冲：复位锁存状态
    if !ec.write(latch, 0x04) {
        failed += 1;
    }
    if !ec.write(latch, 0x00) {
        failed += 1;
    }

    // B. 声明 AP 存在且活跃（否则 EC 可能忽略 RAM 表）
    if let Some(v) = ec.read(ap_oem) {
        if !ec.write(ap_oem, v | 0x81) {
            failed += 1;
        }
    }

    // C. 顺序写入 70 字节表项
    let bases = [
        ("ADDR_RAMFAN_CPU_UPT_BASE", &t.cpu_upt, 16usize),
        ("ADDR_RAMFAN_CPU_DOWNT_BASE", &t.cpu_downt, 16),
        ("ADDR_RAMFAN_CPU_DUTY_BASE", &t.cpu_duty, 16),
        ("ADDR_RAMFAN_GPU_UPT_BASE", &t.gpu_upt, 16),
        ("ADDR_RAMFAN_GPU_DOWNT_BASE", &t.gpu_downt, 16),
        ("ADDR_RAMFAN_GPU_DUTY_BASE", &t.gpu_duty, 13),
    ];
    for (name, arr, len) in bases {
        let base = addr(name)?;
        for i in 0..len {
            let v = if i == 0 { 0 } else { arr[i] };
            if !ec.write(base + i as u32, v) {
                failed += 1;
            }
        }
    }

    // D. 同步 Max 阈值与控制字（控制字绝不能为 0）
    let max_gpu = t.gpu_duty[15];
    let ctrl_val = if max_gpu > 0 { max_gpu.max(160) } else { 0xA0 };
    if let Ok(a) = addr("ADDR_RAMFAN_GPU_MAX_THRESHOLD1") {
        if !ec.write(a, max_gpu) {
            failed += 1;
        }
    }
    if let Ok(a) = addr("ADDR_RAMFAN_GPU_MAX_THRESHOLD2") {
        if !ec.write(a, max_gpu) {
            failed += 1;
        }
    }
    if !ec.write(ctrl, ctrl_val) {
        failed += 1;
    }

    // E. 提交锁存
    if !ec.write(latch, 0x04) {
        failed += 1;
    }

    // F. 触发同步
    if let Some(cur) = ec.read(trigger) {
        ec.write(trigger, (cur & 0x10) | 0x20);
    }

    if failed > 0 {
        return Err(format!(
            "{failed} 个寄存器写入失败：请确认已配置 OPENREVO_EC_BANK_REG 且具备 EC 写权限"
        ));
    }
    Ok(())
}

/// 释放锁存，交还 EC 固件默认（ROM）风扇曲线。
pub fn release(ec: &mut EcDev) -> Result<(), String> {
    let latch = addr("ADDR_FAN_TABLE_LATCH")?;
    if !ec.available() || !ec.writable() {
        return Err("EC 不可写".into());
    }
    if ec.write(latch, 0x00) {
        Ok(())
    } else {
        Err("释放风扇表锁存失败（扩展地址需 bank 配置）".into())
    }
}

/// 表快照（供诊断报告使用）。
pub fn snapshot_json(t: &FanTable) -> serde_json::Value {
    serde_json::json!({
        "cpu_upt": t.cpu_upt,
        "cpu_downt": t.cpu_downt,
        "cpu_duty_pct": t.cpu_duty.iter().map(|v| *v as f32 / 2.0).collect::<Vec<_>>(),
        "gpu_upt": t.gpu_upt,
        "gpu_downt": t.gpu_downt,
        "gpu_duty_pct": t.gpu_duty.iter().map(|v| *v as f32 / 2.0).collect::<Vec<_>>(),
        "max_duty_pct": t.gpu_duty[15] as f32 / 2.0,
    })
}
