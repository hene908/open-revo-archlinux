//! 显卡模式切换（MUX / PRIME）—— 多后端支持
//!
//! Windows 上游是通过 WMI/ACPI 直接给 EC 写 MUX 状态位；Linux 下这条路不存在，
//! 只能把切换交给用户态工具。这里支持**两条互相独立**的路径，可显式选择：
//!
//! | 后端 | 命令 | 模式名 | 是否真 MUX | 权限 |
//! | :--- | :--- | :--- | :--- | :--- |
//! | `supergfxctl` | `-m <mode>` | `Integrated`/`Hybrid`/`AsusMuxDgpu` | ✅ 真 MUX（仅 ASUS 系） | polkit + supergfxd 守护进程 |
//! | `envycontrol` | `-s <mode>` | `integrated`/`hybrid`/`nvidia` | ⚠️ 改 PRIME 配置，不动 MUX | **必须 root**（用 pkexec 提权） |
//!
//! ## 为什么要有第二条路径
//!
//! 机械革命 / 同方模具的 MUX 是厂商私有 EC 协议，`supergfxctl` 的 `AsusMuxDgpu`
//! 对它无效。这种情况下 `envycontrol` 至少能改 PRIME 主 GPU：
//! `nvidia` 模式让独显当主渲染器，比默认 hybrid 更接近「独显直连」的体验，
//! 但**输出通路仍由固件 MUX 决定**，不是真正的 MUX 切换。
//!
//! ## 选择顺序
//!
//! 1. 用户在配置里显式指定的后端（`gpu_mux_backend` / `OPENREVO_GPU_BACKEND`）
//! 2. 自动：`supergfxctl` → `envycontrol` → 无
//!
//! 指定的后端没装时**不会静默换人**，而是明确报错——避免用户以为切了 A 结果切了 B。

use std::process::Command;
use std::sync::atomic::{AtomicU8, Ordering};

use serde_json::{json, Value};

/// 应用层的三种模式，与前端 `GpuModeView` 的 `'dgpu' | 'hybrid' | 'igpu'` 对齐
pub const APP_MODES: [&str; 3] = ["dgpu", "hybrid", "igpu"];

/// 用户偏好的后端（进程内缓存，启动时从配置载入）
static PREFERRED: AtomicU8 = AtomicU8::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    SuperGfxCtl,
    EnvyControl,
}

impl Tool {
    pub fn bin(self) -> &'static str {
        match self {
            Tool::SuperGfxCtl => "supergfxctl",
            Tool::EnvyControl => "envycontrol",
        }
    }

    /// 该工具是否真的操作 MUX 硬件（否则只是 PRIME 渲染卸载）
    pub fn real_mux(self) -> bool {
        matches!(self, Tool::SuperGfxCtl)
    }

    /// 是否需要 root 才能切换
    pub fn needs_root(self) -> bool {
        matches!(self, Tool::EnvyControl)
    }

    pub fn from_name(s: &str) -> Option<Tool> {
        match s.trim().to_lowercase().as_str() {
            "supergfxctl" => Some(Tool::SuperGfxCtl),
            "envycontrol" => Some(Tool::EnvyControl),
            _ => None,
        }
    }

    fn code(self) -> u8 {
        match self {
            Tool::SuperGfxCtl => 1,
            Tool::EnvyControl => 2,
        }
    }

    fn from_code(c: u8) -> Option<Tool> {
        match c {
            1 => Some(Tool::SuperGfxCtl),
            2 => Some(Tool::EnvyControl),
            _ => None,
        }
    }
}

// ───────────────────────────── 偏好管理 ─────────────────────────────

/// 设置用户偏好的后端。`None` = 自动（supergfxctl 优先）。
pub fn set_preferred(t: Option<Tool>) {
    PREFERRED.store(t.map(|x| x.code()).unwrap_or(0), Ordering::Relaxed);
}

/// 读环境变量里的偏好（供启动时初始化）
pub fn preferred_from_env() -> Option<Tool> {
    std::env::var("OPENREVO_GPU_BACKEND")
        .ok()
        .and_then(|s| Tool::from_name(&s))
}

fn explicit_preferred() -> Option<Tool> {
    Tool::from_code(PREFERRED.load(Ordering::Relaxed))
}

// ───────────────────────────── 探测 ─────────────────────────────

fn run(bin: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(bin).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn have(bin: &str) -> bool {
    Command::new(bin)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
        // 有些版本只认 -v / -V
        || Command::new(bin)
            .arg("-v")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
}

/// 单个后端是否安装
pub fn is_installed(t: Tool) -> bool {
    have(t.bin())
}

/// 所有已安装的后端，按自动优先级排序
pub fn detect_all() -> Vec<Tool> {
    [Tool::SuperGfxCtl, Tool::EnvyControl]
        .into_iter()
        .filter(|t| is_installed(*t))
        .collect()
}

/// 实际要用的后端：显式偏好（且已安装）> 自动优先级
pub fn active() -> Option<Tool> {
    let all = detect_all();
    if let Some(p) = explicit_preferred() {
        // 指定了但没装：返回 None，由调用方给出明确错误，不静默换人
        return if all.contains(&p) { Some(p) } else { None };
    }
    all.first().copied()
}

/// 兼容旧调用：探测可用工具
pub fn detect() -> Option<Tool> {
    active()
}

// ───────────────────────────── 模式能力 ─────────────────────────────

/// 某个后端支持的原始模式名
pub fn supported_raw_for(t: Tool) -> Vec<String> {
    match t {
        Tool::SuperGfxCtl => {
            // supergfxctl -S 输出形如 "Integrated Hybrid AsusMuxDgpu"（也可能多行）
            let raw = run("supergfxctl", &["-S"])
                .or_else(|| run("supergfxctl", &["--supported"]))
                .unwrap_or_default();
            raw.split(|c: char| c.is_whitespace() || c == ',')
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect()
        }
        // envycontrol 没有"查询支持"的接口，三种模式恒定可用
        Tool::EnvyControl => vec!["integrated".into(), "hybrid".into(), "nvidia".into()],
    }
}

/// 当前后端支持的原始模式名
pub fn supported_raw() -> Vec<String> {
    active().map(supported_raw_for).unwrap_or_default()
}

/// 所有已安装后端的能力并集（应用层口径）
pub fn supported_app_modes() -> Vec<&'static str> {
    let tools = detect_all();
    let mut out = Vec::new();
    for m in APP_MODES.iter() {
        let ok = tools.iter().any(|t| {
            let sup = supported_raw_for(*t);
            tool_mode(*t, m, &sup).is_ok()
        });
        if ok {
            out.push(*m);
        }
    }
    out
}

/// 把工具口径统一成 `dgpu | hybrid | igpu`
fn normalize(raw: &str) -> String {
    if raw.contains("integrated") || raw == "igpu" {
        "igpu".into()
    } else if raw.contains("mux") || raw == "nvidia" || raw == "dgpu" || raw.contains("dedicated") {
        "dgpu".into()
    } else if raw.contains("hybrid") {
        "hybrid".into()
    } else {
        raw.to_string()
    }
}

/// 查某个后端的当前模式
pub fn current_mode_of(t: Tool) -> Option<String> {
    let raw = match t {
        Tool::SuperGfxCtl => run("supergfxctl", &["-c"]).or_else(|| run("supergfxctl", &["--get"]))?,
        Tool::EnvyControl => {
            run("envycontrol", &["-q"]).or_else(|| run("envycontrol", &["--query"]))?
        }
    };
    let raw = raw.lines().next().unwrap_or("").trim().to_lowercase();
    if raw.is_empty() {
        return None;
    }
    Some(normalize(&raw))
}

/// 当前生效模式（应用层口径）：按后端优先级逐个问
pub fn current_mode() -> Option<String> {
    for t in detect_all() {
        if let Some(m) = current_mode_of(t) {
            return Some(m);
        }
    }
    None
}

// ───────────────────────────── 切换 ─────────────────────────────

/// 应用模式 → 工具实际参数
fn tool_mode(tool: Tool, app_mode: &str, supported: &[String]) -> Result<String, String> {
    let pick = |candidates: &[&str]| -> Option<String> {
        candidates
            .iter()
            .find(|c| supported.iter().any(|s| s.eq_ignore_ascii_case(c)))
            .map(|s| s.to_string())
    };
    match tool {
        Tool::SuperGfxCtl => match app_mode {
            "igpu" => {
                pick(&["Integrated"]).ok_or_else(|| "当前固件/工具不支持「核显模式」".to_string())
            }
            "hybrid" => {
                pick(&["Hybrid"]).ok_or_else(|| "当前固件/工具不支持「混合模式」".to_string())
            }
            "dgpu" => pick(&["AsusMuxDgpu", "dGPU", "MuxDgpu"]).ok_or_else(|| {
                format!(
                    "supergfxctl 未报告 MUX 直连通道（支持：{}）。\
                     本机固件的 MUX 是厂商私有协议时它无法切换，可改用 envycontrol 后端。",
                    if supported.is_empty() {
                        "未知".to_string()
                    } else {
                        supported.join(", ")
                    }
                )
            }),
            other => Err(format!("未知显卡模式: {other}")),
        },
        Tool::EnvyControl => match app_mode {
            "igpu" => Ok("integrated".into()),
            "hybrid" => Ok("hybrid".into()),
            "dgpu" => Ok("nvidia".into()),
            other => Err(format!("未知显卡模式: {other}")),
        },
    }
}

fn looks_like_permission_error(s: &str) -> bool {
    let l = s.to_lowercase();
    l.contains("permission denied")
        || l.contains("must be run as root")
        || l.contains("are you root")
        || l.contains("errno 13")
        || l.contains("operation not permitted")
        || l.contains("requires root")
}

fn stdout_of(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn stderr_of(out: &std::process::Output) -> String {
    let e = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if e.is_empty() {
        stdout_of(out)
    } else {
        e
    }
}

/// 执行需要特权的命令：先直接跑，权限不足再用 pkexec 弹授权框重试。
fn run_privileged(bin: &str, args: &[&str]) -> Result<(), String> {
    let out = Command::new(bin)
        .args(args)
        .output()
        .map_err(|e| format!("调用 {bin} 失败: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = stderr_of(&out);
    if !looks_like_permission_error(&err) {
        return Err(err);
    }
    // 提权重试：pkexec 会弹 polkit 授权对话框（GNOME/KDE 均自带 agent）
    let p = match Command::new("pkexec").arg(bin).args(args).output() {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!(
                "{err}\n需要 root 权限，但系统没有 pkexec。请在终端手动执行：\n  sudo {bin} {}",
                args.join(" ")
            ));
        }
        Err(e) => return Err(format!("pkexec 启动失败: {e}")),
    };
    if p.status.success() {
        Ok(())
    } else {
        let msg = stderr_of(&p);
        Err(if msg.is_empty() {
            "提权被取消或失败（polkit 授权未通过）".to_string()
        } else {
            msg
        })
    }
}

/// 用指定后端切换模式。成功返回 `(工具, 是否真 MUX)`。
pub fn set_mode_with(app_mode: &str, backend: Option<Tool>) -> Result<(Tool, bool), String> {
    let all = detect_all();

    // 显式指定了后端
    if let Some(t) = backend {
        if !all.contains(&t) {
            return Err(format!(
                "指定的后端 {} 未安装。请先安装，或改用 auto 让程序自动选择。",
                t.bin()
            ));
        }
        return apply(t, app_mode);
    }

    // 显式偏好但没装 → 明确报错，不静默换人
    if let Some(p) = explicit_preferred() {
        if !all.contains(&p) {
            return Err(format!(
                "已设置偏好后端 {}，但它未安装。请安装后重试，或把偏好改回 auto。",
                p.bin()
            ));
        }
        return apply(p, app_mode);
    }

    // 自动：按优先级逐个尝试，保留最后一个错误
    if all.is_empty() {
        return Err(
            "未安装 supergfxctl 或 envycontrol，无法切换显卡模式。\
             请运行 scripts/install-gpu-mux.sh 安装后重试。"
                .into(),
        );
    }
    let mut last_err = String::new();
    for t in &all {
        match apply(*t, app_mode) {
            Ok(v) => return Ok(v),
            Err(e) => last_err = format!("[{}] {e}", t.bin()),
        }
    }
    Err(last_err)
}

fn apply(t: Tool, app_mode: &str) -> Result<(Tool, bool), String> {
    let supported = supported_raw_for(t);
    let target = tool_mode(t, app_mode, &supported)?;

    if t.needs_root() {
        run_privileged(t.bin(), &["-s", target.as_str()])?;
    } else {
        let out = Command::new(t.bin())
            .args(["-m", target.as_str()])
            .output()
            .map_err(|e| format!("调用 {} 失败: {e}", t.bin()))?;
        if !out.status.success() {
            let msg = stderr_of(&out);
            // supergfxd 没起来时是最常见的失败原因
            if msg.contains("daemon") || msg.contains("connect") || msg.contains("DBus") {
                return Err(format!(
                    "{msg}\n提示：请先启动守护进程 —— sudo systemctl enable --now supergfxd.service"
                ));
            }
            return Err(if msg.is_empty() {
                format!("{} 返回非零退出码", t.bin())
            } else {
                msg
            });
        }
    }
    Ok((t, t.real_mux()))
}

/// 旧签名兼容：按偏好/自动切换
pub fn set_mode(app_mode: &str) -> Result<(Tool, bool), String> {
    set_mode_with(app_mode, None)
}

/// 守护进程是否在跑（仅 supergfxctl 需要）
pub fn daemon_active() -> Option<bool> {
    if !is_installed(Tool::SuperGfxCtl) {
        return None;
    }
    let out = Command::new("systemctl")
        .args(["is-active", "supergfxd.service"])
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim() == "active")
}

// ───────────────────────────── 状态上报 ─────────────────────────────

/// 单个后端的完整状态（供 UI 做「第二选择」的下拉/单选）
pub fn backend_json(t: Tool) -> serde_json::Value {
    let supported = supported_raw_for(t);
    let app_modes: Vec<&str> = APP_MODES
        .iter()
        .copied()
        .filter(|m| tool_mode(t, *m, &supported).is_ok())
        .collect();
    serde_json::json!({
        "name": t.bin(),
        "installed": is_installed(t),
        "real_mux": t.real_mux(),
        "needs_root": t.needs_root(),
        "supported_raw": supported,
        "supported_app_modes": app_modes,
        "current_mode": current_mode_of(t),
        "note": if t.real_mux() {
            "真 MUX 直连（仅 ASUS 系固件有效）"
        } else {
            "改 PRIME 主 GPU，不动固件 MUX"
        },
    })
}

/// 供前端/诊断使用的完整状态
pub fn status_json() -> Value {
    let tools = detect_all();
    let act = active();
    let pref = explicit_preferred();

    let install_hint = if tools.is_empty() {
        "sudo ./scripts/install-gpu-mux.sh".to_string()
    } else if daemon_active() == Some(false) {
        "sudo systemctl enable --now supergfxd.service".to_string()
    } else if let Some(p) = pref {
        if !tools.contains(&p) {
            format!("已选后端 {} 未安装", p.bin())
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    json!({
        "installed": !tools.is_empty(),
        "tool": act.map(|t| t.bin()),
        "real_mux": act.map(|t| t.real_mux()).unwrap_or(false),
        "needs_root": act.map(|t| t.needs_root()).unwrap_or(false),
        "daemon_active": daemon_active(),
        "supported_raw": act.map(supported_raw_for).unwrap_or_default(),
        "supported_app_modes": supported_app_modes(),
        "current_mode": current_mode(),
        "install_hint": install_hint,
        // 新增：可选后端列表，供「第二选择」使用
        "backends": tools.iter().map(|t| backend_json(*t)).collect::<Vec<_>>(),
        "preferred": pref.map(|t| t.bin()),
        "active": act.map(|t| t.bin()),
        "all_modes": APP_MODES,
    })
}
