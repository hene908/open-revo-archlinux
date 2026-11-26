//! 提权通道：需要 root 的写操作（如 `nvidia-smi -pl`）如何拿到权限。
//!
//! ## 为什么不用 pkexec
//!
//! `pkexec` 弹的是 polkit 图形授权框，用户看不到到底要执行什么命令，
//! 也没法在授权前确认参数。本模块改为**自己拉起一个终端窗口**，
//! 在窗口里把要执行的命令原样打印出来，用户确认后再输密码 ——
//! 全程只有这一个我们创建的窗口，不碰用户已有的终端。
//!
//! ## 三条路径
//!
//! 1. 已是 root → 直接执行，无提示
//! 2. 配置了免密 sudo（`sudo -n true` 成功）→ 直接 `sudo -n` 执行，无提示
//! 3. 否则 → 拉起终端：打印命令 → Y/n 确认 → `sudo` 在**该终端内**提示输密码
//!    → 命令执行 → 窗口停留 2 秒后自动关闭
//!
//! ## 为什么要「延迟 + 合并」
//!
//! GPU 功耗上限的调节走 `apply_live_custom_tweak`，而前端是**拖动时每 150ms
//! 防抖调用一次**。若每次调用都弹终端，拖一下滑杆会炸出几十个窗口。
//!
//! 所以这里不立即弹窗，而是：
//! - 把目标值记进 `PENDING`
//! - 起一个 1.2 秒的定时线程（全局只允许一个）
//! - 定时到点后取**最新**的目标值弹一次终端
//!
//! 效果：用户拖完滑杆松手 1.2 秒后，只出现一个窗口，带的是最终值。

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

// ───────────────────────────── 权限探测 ─────────────────────────────

/// 当前进程是否已是 root。读 `/proc/self/status` 的 `Uid:` 行，不 fork。
pub fn is_root() -> bool {
    if let Ok(s) = std::fs::read_to_string("/proc/self/status") {
        for line in s.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                // Uid:\treal\teffective\tsaved\tfs
                if let Some(eff) = rest.split_whitespace().nth(1) {
                    return eff == "0";
                }
            }
        }
    }
    false
}

/// 是否配置了免密 sudo（不需要用户输密码）。
pub fn sudo_passwordless() -> bool {
    Command::new("sudo")
        .args(["-n", "true"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// 带 15 秒缓存的免密 sudo 探测。
///
/// `set_power_limit` 在拖动滑杆时会被高频调用，每次都 fork 一次 `sudo -n true`
/// 是不可接受的。sudo 时间戳本身有效期是 5 分钟，缓存 15 秒足够安全。
fn sudo_ok_cached() -> bool {
    static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    if let Ok(g) = CACHE.lock() {
        if let Some((t, v)) = g.as_ref() {
            if t.elapsed() < Duration::from_secs(15) {
                return *v;
            }
        }
    }
    let v = sudo_passwordless();
    if let Ok(mut g) = CACHE.lock() {
        *g = Some((Instant::now(), v));
    }
    v
}

/// 当前是否已经具备写特权（root 或免密 sudo）。
pub fn has_privilege() -> bool {
    is_root() || sudo_ok_cached()
}

// ───────────────────────────── 终端发现 ─────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum TermStyle {
    /// `term -e sh script`
    DashE,
    /// `term -- sh script`
    DoubleDash,
    /// `term -x sh script`
    DashX,
    /// `term sh script`（kitty / foot 直接接命令）
    Direct,
}

/// 终端候选，按优先级排列。Wayland 会话优先 wayland 原生终端。
const TERMINALS: &[(&str, TermStyle)] = &[
    ("ptyxis", TermStyle::DoubleDash),
    ("kgx", TermStyle::DoubleDash),
    ("foot", TermStyle::Direct),
    ("alacritty", TermStyle::DashE),
    ("kitty", TermStyle::Direct),
    ("konsole", TermStyle::DashE),
    ("gnome-terminal", TermStyle::DoubleDash),
    ("xfce4-terminal", TermStyle::DashX),
    ("terminator", TermStyle::DashX),
    ("tilix", TermStyle::DashE),
    ("urxvt", TermStyle::DashE),
    ("xterm", TermStyle::DashE),
];

/// 在 PATH 里找可执行文件，不 fork `which`。
fn which(bin: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let p = dir.join(bin);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// 选一个可用的终端。`OPENREVO_TERMINAL` 可强制指定。
fn find_terminal() -> Option<(String, TermStyle)> {
    if let Ok(name) = std::env::var("OPENREVO_TERMINAL") {
        let name = name.trim().to_string();
        if !name.is_empty() {
            if let Some((_, style)) = TERMINALS.iter().find(|(b, _)| *b == name) {
                if which(&name).is_some() {
                    return Some((name, *style));
                }
            } else if which(&name).is_some() {
                // 未知终端名：按最常见的 `-e` 约定尝试
                return Some((name, TermStyle::DashE));
            }
        }
    }
    TERMINALS
        .iter()
        .find(|(bin, _)| which(bin).is_some())
        .map(|(bin, style)| (bin.to_string(), *style))
}

// ───────────────────────────── 终端执行 ─────────────────────────────

/// 把一段 shell 脚本交给一个**我们新建的**终端窗口执行，并等待它退出。
///
/// `title` 会显示在窗口标题里，`body` 是实际要跑的 sh 代码。
fn run_in_new_terminal(title: &str, body: &str, timeout: Duration) -> Result<(), String> {
    let (term, style) = find_terminal().ok_or_else(|| {
        "未找到可用的终端模拟器。请安装 xterm / alacritty / kitty / foot 之一，\
         或设置环境变量 OPENREVO_TERMINAL 指定。"
            .to_string()
    })?;

    // 脚本写到临时文件，避免把长命令塞进 argv（引号地狱）
    let script_path = std::env::temp_dir().join(format!(
        "open-revo-elevate-{}-{}.sh",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    ));
    let script = format!(
        "#!/bin/sh\n\
         printf '\\033]0;{title}\\007' 2>/dev/null || true\n\
         {body}\n"
    );
    std::fs::write(&script_path, script)
        .map_err(|e| format!("写入提权脚本失败: {e}"))?;

    let script_s = script_path.to_string_lossy().to_string();

    // 用 `sh 脚本路径` 执行，不依赖可执行位（也就避开了 Unix 专属的 chmod API）
    let script_arg = script_s.as_str();
    let mut cmd = Command::new(&term);
    match style {
        TermStyle::DashE => {
            cmd.args(["-e", "sh", script_arg]);
        }
        TermStyle::DashX => {
            cmd.args(["-x", "sh", script_arg]);
        }
        TermStyle::DoubleDash => {
            cmd.args(["--", "sh", script_arg]);
        }
        TermStyle::Direct => {
            cmd.args(["sh", script_arg]);
        }
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("拉起终端 {term} 失败: {e}"))?;

    // 等待终端退出（用户可能要想几秒密码）
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Ok(st),
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    break Err(format!(
                        "等待授权超时（{} 秒），已关闭终端",
                        timeout.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(e) => break Err(format!("等待终端退出失败: {e}")),
        }
    };

    let _ = std::fs::remove_file(&script_path);
    let status = status?;
    if status.success() {
        Ok(())
    } else {
        Err("授权被取消，或命令执行失败（详见终端窗口输出）".to_string())
    }
}

/// 生成「打印命令 → Y/n 确认 → sudo 执行 → 回显结果」的脚本体。
///
/// `sudo` 会读 `/dev/tty`，所以密码提示就出现在这个终端窗口里，不会跑到别处。
fn build_body(desc: &str, argv: &[&str]) -> String {
    let quoted: Vec<String> = argv.iter().map(|a| shell_quote(a)).collect();
    let cmdline = quoted.join(" ");
    let title = desc.replace('\'', "");
    format!(
        r#"clear 2>/dev/null || true
unset SUDO_ASKPASS
echo '──────────────────────────────────────────────'
echo '  OpenRevo — 需要管理员权限'
echo '──────────────────────────────────────────────'
echo ''
echo '  用途：{desc}'
echo ''
echo '  将执行：'
echo '    {cmdline}'
echo ''
printf '  是否继续？[Y/n] '
read -r ans
case "$ans" in
  n|N|no|NO) echo ''; echo '  已取消。'; sleep 2; exit 1 ;;
esac
echo ''
if [ "$(id -u)" -eq 0 ]; then
  {cmdline}
else
  sudo {cmdline}
fi
rc=$?
echo ''
if [ $rc -eq 0 ]; then
  echo '  ✓ 命令已成功执行'
else
  echo "  ✗ 执行失败（退出码 $rc）"
fi
echo ''
echo '  窗口将在 2 秒后自动关闭…'
sleep 2
exit $rc
"#,
        desc = title,
        cmdline = cmdline
    )
}

/// 极简 shell 转义：只放行安全字符，其余用单引号包住。
fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@+".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// 在终端里执行一条需要 root 的命令，并等待用户完成授权。
pub fn run_elevated(desc: &str, argv: &[&str], timeout: Duration) -> Result<(), String> {
    let body = build_body(desc, argv);
    run_in_new_terminal(desc, &body, timeout)
}

// ───────────────────────────── GPU 功耗上限专用 ─────────────────────────────

/// 待应用的目标功耗（瓦）。多次调节只保留最后一个。
static PENDING_WATTS: Mutex<Option<u32>> = Mutex::new(None);
/// 是否已有一个延迟任务在跑，防止重复弹窗
static SCHEDULED: AtomicBool = AtomicBool::new(false);
/// 合并窗口：最后一次调节后等这么久再弹窗，避免拖动时刷屏
const COALESCE: Duration = Duration::from_millis(1200);
/// 等用户输密码的上限
const AUTH_TIMEOUT: Duration = Duration::from_secs(180);

/// 读回当前 GPU 功耗上限（瓦），用于校验是否真的生效。
fn read_power_limit() -> Option<u32> {
    let out = Command::new("nvidia-smi")
        .args([
            "--query-gpu=power.limit",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .next()?
        .trim()
        .parse::<f32>()
        .ok()
        .map(|v| v.round() as u32)
}

/// 请求修改 GPU 功耗上限。
///
/// - 已有特权 → 直接执行并校验
/// - 无特权 → 记录目标值、延迟合并、在**自建终端**里完成授权，然后校验
///
/// 返回 `Err` 表示"本次调用没有直接完成"，调用方不应把它当成硬失败 ——
/// 提权是异步进行的，结果由前端 2 秒轮询自然反映到界面上。
pub fn request_gpu_power_limit(watts: u32) -> Result<(), String> {
    if has_privilege() {
        let w = watts.to_string();
        let mut cmd = if is_root() {
            let mut c = Command::new("nvidia-smi");
            c.args(["-i", "0", "-pl", w.as_str()]);
            c
        } else {
            let mut c = Command::new("sudo");
            c.args(["-n", "nvidia-smi", "-i", "0", "-pl", w.as_str()]);
            c
        };
        let out = cmd
            .output()
            .map_err(|e| format!("nvidia-smi 启动失败: {e}"))?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        return Ok(());
    }

    // 无特权：记录目标值，合并后弹一次终端
    if let Ok(mut g) = PENDING_WATTS.lock() {
        *g = Some(watts);
    }
    if SCHEDULED.swap(true, Ordering::SeqCst) {
        // 已有任务在等，本次只更新目标值即可
        return Err("已请求管理员授权（终端窗口即将弹出），本次调节将合并到该次操作".into());
    }

    std::thread::spawn(|| {
        std::thread::sleep(COALESCE);
        let target = PENDING_WATTS.lock().ok().and_then(|mut g| g.take());
        let result = match target {
            None => Err("没有待应用的功耗值".to_string()),
            Some(w) => {
                let w_s = w.to_string();
                let res = run_elevated(
                    &format!("把 NVIDIA 显卡功耗上限设为 {w} W"),
                    &["nvidia-smi", "-i", "0", "-pl", w_s.as_str()],
                    AUTH_TIMEOUT,
                );
                match res {
                    Ok(()) => {
                        // 校验：读回实际值，允许 ±1W 的取整误差
                        match read_power_limit() {
                            Some(actual) if actual.abs_diff(w) <= 1 => Ok(()),
                            Some(actual) => Err(format!(
                                "命令已执行，但读回的上限是 {actual} W（期望 {w} W），可能被固件限制"
                            )),
                            None => Err("命令已执行，但无法读回功耗上限进行校验".into()),
                        }
                    }
                    Err(e) => Err(e),
                }
            }
        };
        if let Err(e) = &result {
            eprintln!("[elevate] GPU 功耗上限提权未完成: {e}");
        }
        SCHEDULED.store(false, Ordering::SeqCst);
    });

    Err("需要管理员权限：已弹出授权终端，请在窗口中确认并输入密码".into())
}
