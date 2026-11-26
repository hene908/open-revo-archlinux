//! EC 单区 RGB 灯控后端（Tongfang 原生通道）。
//!
//! 为什么需要它：机械革命 / 同方模具的键盘灯有两种驱动方式——
//!   * `hidraw` 直连 ITE 8291 控制器（独立 HID 设备）
//!   * **EC 寄存器**（`ADDR_RGB_RED/GREEN/BLUE` + `ADDR_BACKLIGHT_WHITE` + `ADDR_TRIGGER_BYTE`）
//!
//! 本机（蛟龙 X6xR55xK-B2，机型库 `lighting.backend = "EC"`、`keyboard_type = "SingleZone"`）
//! 走的是后者，`/dev/hidraw*` 里根本没有灯控设备。所以只实现 hidraw 会让灯效功能整块失效。
//!
//! 时序严格照搬上游 `openrevo-core/src/driver/lighting/mod.rs` 的实机验证实现，
//! 不是推测出来的：
//!
//! 1. `ADDR_BACKLIGHT_WHITE`：bit0=0 走全彩 RGB 模式、bit1=0 打开背光供电，
//!    高 4 位是亮度档（1→0x30 / 2→0x50 / 3→0x70 / 其余→0x90）
//! 2. `ADDR_TRIGGER_BYTE |= 0x20`：把 RAM 数据锁存进硬件 PWM
//! 3. `ADDR_RGB_CONTROL` 低 3 位是单色呼吸锁，非 0 会锁住蓝色，需清掉
//! 4. RGB 三通道取值 0..50（不是 0..255），纯白要用官方特调 (50,40,40)
//! 5. 彩虹模式额外置 `0x80`，并写基准种子色避免 EC 因 RGB=0 彻底黑灯

use crate::hal::ec::EcDev;
use crate::hal::registry;

/// RGB 通道刻度上限（实机确认，非 255）
const RGB_MAX: u32 = 50;

fn addr(name: &str) -> Result<u32, String> {
    registry::addr(name).ok_or_else(|| format!("寄存器表缺少 {name}"))
}

fn mask(name: &str) -> u8 {
    registry::mask(name).unwrap_or(0) as u8
}

/// 把 `#RRGGBB` 解析成 0..50 的通道值。
fn scale_channel(v: u8) -> u8 {
    if v == 0 {
        0
    } else {
        ((v as u32 * RGB_MAX) / 255).clamp(1, RGB_MAX) as u8
    }
}

fn parse_hex(color: &str) -> (u8, u8, u8) {
    let t = color.trim().trim_start_matches('#');
    if t.len() >= 6 {
        let r = u8::from_str_radix(&t[0..2], 16).unwrap_or(255);
        let g = u8::from_str_radix(&t[2..4], 16).unwrap_or(255);
        let b = u8::from_str_radix(&t[4..6], 16).unwrap_or(255);
        (r, g, b)
    } else {
        (255, 255, 255)
    }
}

/// 应用单区 RGB。`effect`：2 = 彩虹循环，其余 = 单色常亮。
pub fn apply_single_zone(
    ec: &mut EcDev,
    enabled: bool,
    brightness_idx: u8,
    effect: u8,
    color_hex: &str,
) -> Result<(), String> {
    if !ec.available() {
        return Err("EC 不可用（需要 ec_sys 与 open-revo 组权限）".into());
    }
    if !ec.writable() {
        return Err("EC 只读（需要 modprobe ec_sys write_support=1 与 root/组权限）".into());
    }

    let a_bl = addr("ADDR_BACKLIGHT_WHITE")?;
    let a_trigger = addr("ADDR_TRIGGER_BYTE")?;
    // 上游 `ADDR_RGB_CONTROL` 就是 registry 里的 ADDR_FAN_ISOLATED（同一个字节复用）
    let a_rgb_ctrl = addr("ADDR_FAN_ISOLATED")?;
    let a_red = addr("ADDR_RGB_RED")?;
    let a_green = addr("ADDR_RGB_GREEN")?;
    let a_blue = addr("ADDR_RGB_BLUE")?;

    let bit_rgb = mask("TRIGGER_RGB_KB");
    let bit_rainbow = mask("TRIGGER_RGB_RAINBOW");
    // 两个 mask 任一缺失时退化为协议常量
    let bit_rgb = if bit_rgb == 0 { 0x20 } else { bit_rgb };
    let bit_rainbow = if bit_rainbow == 0 { 0x80 } else { bit_rainbow };

    let is_on = enabled && brightness_idx > 0;

    // ── 1. 背光供电 + 亮度档 ──
    let cur_bl = ec.read(a_bl).unwrap_or(0);
    let mut new_bl = cur_bl;
    if is_on {
        new_bl &= !0x03; // bit1=0 开供电；bit0=0 走全彩而非单白
        new_bl &= 0x0F; // 清掉旧亮度高 4 位
        let high_nibble = match brightness_idx {
            1 => 0x30,
            2 => 0x50,
            3 => 0x70,
            _ => 0x90,
        };
        new_bl |= high_nibble;
    } else {
        // 关灯：bit1 置 1 断供电，但 bit4(0x10) 基底使能位必须保留
        new_bl = (new_bl & 0x0D) | 0x12;
    }
    let mut fails = 0usize;
    if !ec.write(a_bl, new_bl) {
        fails += 1;
    }

    // ── 2. 锁存 ──
    if let Some(cur) = ec.read(a_trigger) {
        if !ec.write(a_trigger, cur | bit_rgb) {
            fails += 1;
        }
    }

    // ── 3. 解除单色呼吸锁 ──
    if let Some(cur) = ec.read(a_rgb_ctrl) {
        if (cur & 0x07) != 0 && !ec.write(a_rgb_ctrl, cur & 0xF8) {
            fails += 1;
        }
    }

    let cur_trigger = ec.read(a_trigger).unwrap_or(0);

    // ── 4. 写色彩并提交 ──
    if !is_on {
        for a in [a_red, a_green, a_blue] {
            if !ec.write(a, 0) {
                fails += 1;
            }
        }
        let next = (cur_trigger & !bit_rainbow) | bit_rgb;
        if !ec.write(a_trigger, next) {
            fails += 1;
        }
    } else if effect == 2 {
        // 彩虹循环：写基准种子色，避免 EC 因 RGB=0 黑灯
        let (r, g, b) = parse_hex(color_hex);
        let (rv, gv, bv) = if r == 0 && g == 0 && b == 0 {
            (50u8, 40u8, 40u8)
        } else {
            (scale_channel(r), scale_channel(g), scale_channel(b))
        };
        if !ec.write(a_red, rv) {
            fails += 1;
        }
        if !ec.write(a_green, gv) {
            fails += 1;
        }
        if !ec.write(a_blue, bv) {
            fails += 1;
        }
        let next = cur_trigger | bit_rainbow | bit_rgb;
        if !ec.write(a_trigger, next) {
            fails += 1;
        }
    } else {
        let (r, g, b) = parse_hex(color_hex);
        let (rv, gv, bv) = if r == 255 && g == 255 && b == 255 {
            (50u8, 40u8, 40u8) // 官方特制白光平衡
        } else {
            (scale_channel(r), scale_channel(g), scale_channel(b))
        };
        if !ec.write(a_red, rv) {
            fails += 1;
        }
        if !ec.write(a_green, gv) {
            fails += 1;
        }
        if !ec.write(a_blue, bv) {
            fails += 1;
        }
        let next = (cur_trigger & !bit_rainbow) | bit_rgb;
        if !ec.write(a_trigger, next) {
            fails += 1;
        }
    }

    if fails > 0 {
        return Err(format!("EC 灯控写入有 {fails} 个字节失败（权限或寄存器不可写）"));
    }
    Ok(())
}

/// 关灯（供退出/休眠使用）。
pub fn all_off(ec: &mut EcDev) -> Result<(), String> {
    apply_single_zone(ec, false, 0, 0, "#000000")
}
