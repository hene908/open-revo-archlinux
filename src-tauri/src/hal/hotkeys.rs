//! 全局热键（evdev 用户态监听，替代 Windows `WH_KEYBOARD_LL` 钩子）。
//!
//! 直接读 `/dev/input/event*`，无需 X11/Wayland 全局钩子，也不受 Wayland
//! 安全模型限制。需要用户加入 `input` 组或安装 udev 规则。
//!
//! 事件结构（x86_64 64 位）：
//!   struct input_event { timeval(16) ; u16 type ; u16 code ; i32 value }  = 24 字节

use std::fs::File;
use std::io::Read;
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const EV_KEY: u16 = 1;
const EV_SYN: u16 = 0;

/// 需要监听的按键码 -> 动作名。
fn code_to_action(code: u16) -> Option<&'static str> {
    Some(match code {
        183 => "toggle_osd",        // KEY_F13
        184 => "toggle_power_mode", // KEY_F14
        185 => "toggle_fan_boost",  // KEY_F15
        186 => "toggle_lighting",   // KEY_F16
        148 => "toggle_perf",       // KEY_PROG1
        149 => "toggle_office",     // KEY_PROG2
        202 => "toggle_gpu",        // KEY_PROG3
        _ => return None,
    })
}

fn find_keyboards() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir("/dev/input") else {
        return out;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with("event") {
            continue;
        }
        let path = e.path();
        // 通过 EVIOCGKEY 能力位判断是否为键盘（含 KEY_A）
        if is_keyboard(&path) {
            out.push(path);
        }
    }
    out
}

fn is_keyboard(path: &PathBuf) -> bool {
    use std::os::unix::io::AsRawFd;
    let Ok(f) = File::open(path) else {
        return false;
    };
    // EVIOCGBIT(0, 8) 查询支持的事件类型
    let mut evbits = [0u8; 8];
    let req = eviocgbit(0, 8);
    let ok = unsafe { libc::ioctl(f.as_raw_fd(), req, evbits.as_mut_ptr()) } >= 0;
    if !ok || (evbits[0] & 0x02) == 0 {
        // bit1 = EV_KEY
        return false;
    }
    // 查询按键位图，确认有字母键（KEY_A=30）
    let mut keybits = [0u8; 96];
    let req = eviocgbit(1, 96);
    let ok = unsafe { libc::ioctl(f.as_raw_fd(), req, keybits.as_mut_ptr()) } >= 0;
    ok && (keybits[30 / 8] & (1 << (30 % 8))) != 0
}

fn eviocgbit(ev: u8, len: usize) -> libc::c_ulong {
    // _IOC(_IOC_READ, 'E', 0x20 + ev, len)
    const IOC_READ: u32 = 2;
    const IOC_NRSHIFT: u32 = 0;
    const IOC_TYPESHIFT: u32 = 8;
    const IOC_SIZESHIFT: u32 = 16;
    const IOC_DIRSHIFT: u32 = 30;
    let nr = 0x20 + ev as u32;
    ((IOC_READ << IOC_DIRSHIFT)
        | ((b'E' as u32) << IOC_TYPESHIFT)
        | (nr << IOC_NRSHIFT)
        | ((len as u32) << IOC_SIZESHIFT)) as libc::c_ulong
}

/// 启动热键监听线程。命中时通过回调派发动作名。
pub fn spawn_listener<F>(stop: Arc<AtomicBool>, on_action: F)
where
    F: Fn(&str) + Send + 'static,
{
    std::thread::spawn(move || {
        let mut files: Vec<File> = Vec::new();
        for p in find_keyboards() {
            if let Ok(f) = File::open(&p) {
                files.push(f);
            }
        }
        if files.is_empty() {
            return;
        }
        // 简化为单线程轮询所有键盘（非阻塞读）
        for f in &files {
            let fd = f.as_raw_fd();
            unsafe {
                let flags = libc::fcntl(fd, libc::F_GETFL);
                libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
        }
        let mut bufs: Vec<Vec<u8>> = files.iter().map(|_| vec![0u8; 24 * 64]).collect();
        while !stop.load(Ordering::Relaxed) {
            for (i, f) in files.iter_mut().enumerate() {
                let n = match f.read(&mut bufs[i]) {
                    Ok(n) => n,
                    Err(_) => continue,
                };
                if n < 24 {
                    continue;
                }
                for chunk in bufs[i][..n].chunks_exact(24) {
                    let etype = u16::from_ne_bytes([chunk[16], chunk[17]]);
                    let code = u16::from_ne_bytes([chunk[18], chunk[19]]);
                    let value = i32::from_ne_bytes([chunk[20], chunk[21], chunk[22], chunk[23]]);
                    if etype == EV_KEY && value == 1 {
                        if let Some(action) = code_to_action(code) {
                            on_action(action);
                        }
                    }
                    let _ = EV_SYN;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    });
}
