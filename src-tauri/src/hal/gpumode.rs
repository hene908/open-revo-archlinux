//! 显卡模式切换：**直接执行 `envycontrol` 命令**，不做 MUX 抽象。
//!
//! ## 为什么去掉了 MUX 切换
//!
//! 机械革命 / 同方模具的 MUX 是厂商私有 EC 协议，Linux 下没有任何工具能切：
//!
//! - `supergfxctl` 的 `AsusMuxDgpu` 只认 ASUS 固件，对本机无效
//! - `envycontrol` 根本不碰 MUX，只改 PRIME 主 GPU
//!
//! 之前保留「真 MUX / 假 MUX」两套说法、两个后端可切换，实际结果是：
//! 用户以为在切 MUX，其实只是改了 PRIME，而且多了 supergfxd 守护进程的依赖。
//! 现在只做一件事：**执行一条命令，改 PRIME 主 GPU，重启生效**。
//!
//! 想真正改固件 MUX，只能进 BIOS。
//!
//! ## 模式映射
//!
//! | 应用层 | envycontrol | 含义 |
//! | :--- | :--- | :--- |
//! | `igpu` | `integrated` | 只用核显，独显断电（省电） |
//! | `hybrid` | `hybrid` | 默认混合，按需调用独显 |
//! | `dgpu` | `nvidia` | 独显作为主 GPU（性能优先） |
//!
//! `nvidia` 模式**不是真 MUX 直连**：输出通路仍由固件决定，只是渲染全走独显。

use std::process::Command;

use serde_json::{json, Value};

/// 应用层模式，与前端 `GpuModeView` 的 `'dgpu' | 'hybrid' | 'igpu'` 对齐
pub const APP_MODES: [&str; 3] = ["dgpu", "hybrid", "igpu"];

const TOOL: &str = "envycontrol";

/// 在 PATH 里找可执行文件，不 fork。
fn which(bin: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
        .unwrap_or(false)
}

fn run(args: &[&str]) -> Option<String> {
    let out = Command::new(TOOL).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// `envycontrol` 是否已安装
pub fn tool_installed() -> bool {
    which(TOOL)
}

/// 应用模式 → envycontrol 参数
fn tool_arg(app_mode: &str) -> Result<&'static str, String> {
    match app_mode {
        "igpu" => Ok("integrated"),
        "hybrid" => Ok("hybrid"),
        "dgpu" => Ok("nvidia"),
        other => Err(format!("未知显卡模式: {other}（可选 dgpu / hybrid / igpu）")),
    }
}

/// 把 envycontrol 的口径统一成 `dgpu | hybrid | igpu`
fn normalize(raw: &str) -> String {
    match raw.trim().to_lowercase().as_str() {
        "integrated" | "igpu" => "igpu".into(),
        "nvidia" | "dgpu" | "discrete" => "dgpu".into(),
        "hybrid" => "hybrid".into(),
        other => other.to_string(),
    }
}

/// 当前模式（读 `envycontrol -q`）
pub fn current_mode() -> Option<String> {
    if !tool_installed() {
        return None;
    }
    let raw = run(&["-q"]).or_else(|| run(&["--query"]))?;
    let first = raw.lines().next().unwrap_or("").trim();
    if first.is_empty() {
        None
    } else {
        Some(normalize(first))
    }
}

/// 支持的模式：装了 envycontrol 就三种全支持（它没有"查询能力"的接口）
pub fn supported_app_modes() -> Vec<&'static str> {
    if tool_installed() {
        APP_MODES.to_vec()
    } else {
        Vec::new()
    }
}

/// 切换模式。
///
/// - 已是 root → 直接执行
/// - 否则 → 拉起自建终端，让用户在窗口里确认并输密码（见 `hal::elevate`）
///
/// 返回后模式**尚未生效**，必须重启（envycontrol 的机制）。
pub fn set_mode(app_mode: &str) -> Result<(), String> {
    let arg = tool_arg(app_mode)?;
    if !tool_installed() {
        return Err(format!(
            "未安装 {TOOL}，无法切换显卡模式。请运行：paru -S {TOOL}"
        ));
    }

    if crate::hal::elevate::is_root() {
        let out = Command::new(TOOL)
            .args(["-s", arg])
            .output()
            .map_err(|e| format!("调用 {TOOL} 失败: {e}"))?;
        if out.status.success() {
            return Ok(());
        }
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }

    // 非 root：走终端授权（会阻塞到用户输完密码、命令执行完）
    crate::hal::elevate::run_elevated(
        &format!("把显卡模式切换为 {app_mode}（envycontrol -s {arg}）"),
        &[TOOL, "-s", arg],
        std::time::Duration::from_secs(180),
    )
}

/// 供 `get_gpu_mode_info` 与诊断使用
pub fn status_json() -> Value {
    let installed = tool_installed();
    let current = current_mode();
    let hint = if installed {
        String::new()
    } else {
        format!("paru -S {TOOL}")
    };
    json!({
        "installed": installed,
        "tool": TOOL,
        "current_mode": current,
        "supported_app_modes": supported_app_modes(),
        "needs_root": true,
        // envycontrol 的机制决定：改完必须重启
        "restart_required": true,
        "install_hint": hint,
    })
}
