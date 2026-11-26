//! EC（嵌入式控制器）RAM 直读直写通道。
//!
//! Linux 下唯一稳定的通用入口是内核 `ec_sys` 模块：
//! ```text
//! sudo modprobe ec_sys write_support=1
//! # 之后出现 /sys/kernel/debug/ec/ec0/io（256 字节窗口）
//! ```
//!
//! 注意：Windows 版 OpenRevo 的寄存器表（`config/ec_registry.json`）使用 16 位
//! 「扩展 EC 地址」（如 `ADDR_PROJECT_ID = 1856 = 0x0740`）。这超出 ec_sys 的
//! 256 字节窗口，需要机型的 **bank 选择寄存器** 才能映射：
//!
//!   bank = addr >> 8 ; offset = addr & 0xFF
//!
//! 由于各模具 bank 寄存器位置不同，默认关闭。可通过环境变量显式开启：
//! ```text
//! OPENREVO_EC_BANK_REG=0x00   # 填入你机型实测的 bank 寄存器偏移
//! ```
//! 未配置时，扩展地址一律返回 None，命令层会降级到 sysfs / platform_profile，
//! 绝不会盲写未知寄存器。

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

const CANDIDATES: [&str; 3] = [
    "/sys/kernel/debug/ec/ec0/io",
    "/sys/kernel/debug/ec/ec_sys",
    "/dev/ec",
];

pub struct EcDev {
    path: Option<PathBuf>,
    file: Option<File>,
    writable: bool,
    bank_reg: Option<u8>,
    pub last_error: Option<String>,
}

impl EcDev {
    pub fn new() -> Self {
        let bank_reg = std::env::var("OPENREVO_EC_BANK_REG").ok().and_then(|s| {
            let t = s.trim().trim_start_matches("0x");
            u8::from_str_radix(t, 16).ok()
        });
        let mut dev = Self {
            path: None,
            file: None,
            writable: false,
            bank_reg,
            last_error: None,
        };
        dev.probe();
        dev
    }

    /// 探测并打开 EC 节点（读写优先，失败则只读）。
    pub fn probe(&mut self) {
        let mut last = None;
        for c in CANDIDATES {
            if !std::path::Path::new(c).exists() {
                continue;
            }
            match OpenOptions::new().read(true).write(true).open(c) {
                Ok(f) => {
                    self.path = Some(c.into());
                    self.file = Some(f);
                    self.writable = true;
                    self.last_error = None;
                    return;
                }
                Err(e) => {
                    if let Ok(f) = OpenOptions::new().read(true).open(c) {
                        self.path = Some(c.into());
                        self.file = Some(f);
                        self.writable = false;
                        self.last_error =
                            Some(format!("{c} 只读（需 write_support=1 与 root 权限）: {e}"));
                        return;
                    }
                    last = Some(format!("{c}: {e}"));
                }
            }
        }
        self.last_error = Some(last.unwrap_or_else(|| {
            "未找到 EC 节点，请执行: sudo modprobe ec_sys write_support=1".to_string()
        }));
    }

    pub fn available(&self) -> bool {
        self.file.is_some()
    }

    pub fn writable(&self) -> bool {
        self.writable
    }

    pub fn path(&self) -> Option<&PathBuf> {
        self.path.as_ref()
    }

    fn raw_read(&mut self, off: u8) -> Option<u8> {
        let f = self.file.as_mut()?;
        f.seek(SeekFrom::Start(off as u64)).ok()?;
        let mut b = [0u8; 1];
        f.read_exact(&mut b).ok()?;
        Some(b[0])
    }

    fn raw_write(&mut self, off: u8, val: u8) -> bool {
        if !self.writable {
            return false;
        }
        let Some(f) = self.file.as_mut() else {
            return false;
        };
        if f.seek(SeekFrom::Start(off as u64)).is_err() {
            return false;
        }
        f.write_all(&[val]).is_ok()
    }

    /// 读取寄存器（自动处理扩展地址 bank 映射）。
    pub fn read(&mut self, addr: u32) -> Option<u8> {
        if addr <= 0xFF {
            return self.raw_read(addr as u8);
        }
        let bank = ((addr >> 8) & 0xFF) as u8;
        let off = (addr & 0xFF) as u8;
        let reg = self.bank_reg?;
        self.raw_write(reg, bank);
        self.raw_read(off)
    }

    /// 写入寄存器。扩展地址在未配置 bank 寄存器时直接拒绝（安全第一）。
    pub fn write(&mut self, addr: u32, val: u8) -> bool {
        if addr <= 0xFF {
            return self.raw_write(addr as u8, val);
        }
        let bank = ((addr >> 8) & 0xFF) as u8;
        let off = (addr & 0xFF) as u8;
        let Some(reg) = self.bank_reg else {
            return false;
        };
        if !self.raw_write(reg, bank) {
            return false;
        }
        self.raw_write(off, val)
    }

    /// 读取 16 位小端寄存器对（PL1/PL2 等）。
    pub fn read_u16(&mut self, low: u32) -> Option<u16> {
        let lo = self.read(low)? as u16;
        let hi = self.read(low + 1)? as u16;
        Some(lo | (hi << 8))
    }

    pub fn write_u16(&mut self, low: u32, val: u16) -> bool {
        self.write(low, (val & 0xFF) as u8) && self.write(low + 1, (val >> 8) as u8)
    }
}
