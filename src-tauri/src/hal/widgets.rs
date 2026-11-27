//! Slint 原生挂件进程管理。
//!
//! 主控制台负责三件事：拉起 `openrevo-widget` 子进程、把遥测写进它的 stdin、
//! 退出时级联清理。挂件自己只管渲染。
//!
//! ## 为什么用子进程而不是内嵌
//!
//! Slint 的事件循环要独占主线程，Tauri 也占着主线程，同进程跑不了。
//! 上游 `openrevo-widget` 同样是独立二进制。
//!
//! ## 遥测协议
//!
//! 每 2 秒（与 `hardware-state-updated` 同一节拍）向每个挂件的 stdin 写一行
//! `build_hardware_state` 的 JSON。挂件那边按属性名注入，多余字段会被忽略。

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;

use serde_json::{json, Value};

struct WidgetProc {
    child: Child,
    stdin: ChildStdin,
    path: String,
}

/// `None` 表示还没初始化过；用 Option 包一层是为了能放进 `Mutex::new(None)` 常量
static WIDGETS: Mutex<Option<HashMap<u32, WidgetProc>>> = Mutex::new(None);

fn with_map<T>(f: impl FnOnce(&mut HashMap<u32, WidgetProc>) -> T) -> T {
    let mut guard = WIDGETS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    f(map)
}

/// 找 `openrevo-widget` 可执行文件。
///
/// 顺序：与主程序同目录 → PATH → 开发时的 target 目录。
fn find_widget_bin() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "openrevo-widget.exe"
    } else {
        "openrevo-widget"
    };

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
            // 开发期：主程序在 target/release/，挂件也在同一目录
            let p2 = dir.join("deps").join(name);
            if p2.is_file() {
                return Some(p2);
            }
        }
    }

    if let Some(path) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&path) {
            let p = d.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }

    // 兜底：源码树里的 target 目录
    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent();
        while let Some(d) = cur {
            for sub in ["target/release", "target/debug"] {
                let p = d.join(sub).join(name);
                if p.is_file() {
                    return Some(p);
                }
            }
            cur = d.parent();
        }
    }
    None
}

/// 拉起一个 Slint 挂件，返回 PID。
pub fn launch(path: &str) -> Result<u32, String> {
    let p = PathBuf::from(path);
    if !p.is_file() {
        return Err(format!("找不到挂件文件: {path}"));
    }
    if p.extension().and_then(|e| e.to_str()) != Some("slint") {
        return Err(format!("不是 .slint 文件: {path}"));
    }

    let bin = find_widget_bin().ok_or_else(|| {
        "未找到 openrevo-widget 可执行文件。\
         请确认它已随主程序一起安装（`cargo build --release -p openrevo-widget`），\
         或把它的目录加进 PATH。"
            .to_string()
    })?;

    let mut child = Command::new(&bin)
        .arg(&p)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("拉起 openrevo-widget 失败: {e}"))?;

    let stdin = child.stdin.take().ok_or("无法接管挂件 stdin")?;
    let pid = child.id();

    with_map(|m| {
        m.insert(
            pid,
            WidgetProc {
                child,
                stdin,
                path: path.to_string(),
            },
        )
    });

    Ok(pid)
}

/// 关闭指定挂件。发 `quit` 让它优雅退出，1 秒后仍在就强杀。
pub fn close(pid: u32) -> bool {
    let mut proc = with_map(|m| m.remove(&pid));
    let Some(p) = proc.as_mut() else {
        return false;
    };
    let _ = writeln!(p.stdin, "{}", json!({ "action": "quit" }));
    let _ = p.stdin.flush();

    for _ in 0..10 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if matches!(p.child.try_wait(), Ok(Some(_))) {
            return true;
        }
    }
    let _ = p.child.kill();
    let _ = p.child.wait();
    true
}

/// 列出当前挂件，并顺手回收已退出的。
pub fn list() -> Vec<Value> {
    with_map(|m| {
        m.retain(|_, w| !matches!(w.child.try_wait(), Ok(Some(_))));
        m.iter()
            .map(|(pid, w)| json!({ "pid": pid, "path": w.path }))
            .collect()
    })
}

/// 把一帧遥测写给所有挂件。失败的（挂件已退出）顺手移除。
pub fn broadcast(state: &Value) {
    let Ok(line) = serde_json::to_string(state) else {
        return;
    };
    with_map(|m| {
        let mut dead = Vec::new();
        for (pid, w) in m.iter_mut() {
            if matches!(w.child.try_wait(), Ok(Some(_))) {
                dead.push(*pid);
                continue;
            }
            if writeln!(w.stdin, "{line}").and_then(|_| w.stdin.flush()).is_err() {
                dead.push(*pid);
            }
        }
        for pid in dead {
            m.remove(&pid);
        }
    });
}

/// 主程序退出时调用：把所有挂件一起收掉，避免留下孤儿进程。
pub fn close_all() {
    let pids: Vec<u32> = with_map(|m| m.keys().copied().collect());
    for pid in pids {
        close(pid);
    }
}
