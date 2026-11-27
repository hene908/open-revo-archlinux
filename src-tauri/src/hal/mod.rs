//! OpenRevo Linux HAL — 硬件抽象层
//!
//! Windows 版通过 Tongfang ACPI 驱动 / WMI 邮箱访问 EC，Linux 版改为：
//!   * `ec_sys` 内核模块（debugfs 节点）直读 EC RAM
//!   * 标准 sysfs（电池阈值 / 背光 / platform_profile / RAPL）
//!   * hwmon（风扇转速 / 温度）
//!   * NVIDIA NVML / nvidia-smi（显卡遥测与功耗）
//!   * hidraw（ITE 8291 键盘灯控）
//!   * evdev（全局热键）
//!
//! 每个子模块都遵循「能力探测 + 优雅降级」原则：接口不存在时返回 None/Err，
//! 命令层据此上报 unsupported，而不是 panic 或写坏硬件。

pub mod autostart;
pub mod cooler;
pub mod display;
pub mod ec;
pub mod ec_rgb;
pub mod elevate;
pub mod fan;
pub mod gpu;
pub mod gpumode;
pub mod hotkeys;
pub mod hwmon;
pub mod modeldb;
pub mod registry;
pub mod rgb;
pub mod sysfs;
pub mod widgets;
