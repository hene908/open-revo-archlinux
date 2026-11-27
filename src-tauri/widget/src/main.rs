//! Slint 原生挂件运行器。
//!
//! 一个独立的极轻量进程：运行时加载任意 `.slint` 文件并显示为窗口，
//! 通过 **stdin 的 JSON 行**接收遥测与控制指令。
//!
//! ## 为什么是独立进程
//!
//! Slint 的事件循环要独占主线程，而主控制台（Tauri）已经占着主线程，
//! 两者没法在同一个进程里跑。上游 `openrevo-widget` 也是这么做的：
//! 主程序 fork 出这个二进制，各跑各的事件循环，互不干扰。
//!
//! 顺带的好处：挂件崩了不会拖死主界面，关掉主界面也能级联清理。
//!
//! ## 协议
//!
//! 启动：`openrevo-widget <路径.slint> [--title 标题]`
//!
//! stdout（就一行，告知父进程窗口已就绪）：
//! ```json
//! {"ready":true,"path":"/path/to/widget.slint"}
//! ```
//!
//! stdin 每行一个 JSON：
//! ```json
//! {"cpu_temp":55,"cpu_fan_rpm":2400}      // 直接作为属性注入
//! {"action":"quit"}                        // 退出
//! ```
//!
//! 属性名会**同时**按 `snake_case` 和 `kebab-case` 注入，
//! 因为 Slint 里两种写法都合法（`cpu_temp` / `cpu-temp`），
//! 挂件作者不该被这个细节绊住。

// slint-interpreter 1.19 把 `ComponentCompiler` 标记为 deprecated，并建议改用
// `slint_interpreter::Compiler`。但那个 `Compiler` 是另一个精简结构，
// 没有 `build_from_path` / `diagnostics`，API 并不兼容（试过，编译不过）。
// 所以这里继续用 `ComponentCompiler`，只屏蔽这一条废弃警告。
#![allow(deprecated)]

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;

use slint_interpreter::{ComponentCompiler, ComponentHandle, Value};

fn main() {
    let mut path: Option<PathBuf> = None;
    let mut title: Option<String> = None;

    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--title" => title = it.next(),
            "--help" | "-h" => {
                eprintln!("用法: openrevo-widget <路径.slint> [--title 标题]");
                std::process::exit(0);
            }
            _ => path = Some(PathBuf::from(a)),
        }
    }

    let Some(path) = path else {
        eprintln!("用法: openrevo-widget <路径.slint> [--title 标题]");
        std::process::exit(2);
    };

    if !path.is_file() {
        eprintln!("[widget] 找不到 .slint 文件: {}", path.display());
        std::process::exit(2);
    }

    // ── 编译 .slint ──
    let mut compiler = ComponentCompiler::default();
    compiler.set_include_paths(vec![path.parent().unwrap_or(std::path::Path::new(".")).to_path_buf()]);
    let component = match spin_on::spin_on(compiler.build_from_path(&path)) {
        Some(c) => c,
        None => {
            for d in compiler.diagnostics() {
                eprintln!("[widget] 编译错误: {d}");
            }
            std::process::exit(1);
        }
    };

    let instance = match component.create() {
        Ok(i) => i,
        Err(e) => {
            eprintln!("[widget] 实例化失败: {e}");
            std::process::exit(1);
        }
    };

    if let Some(t) = title {
        let _ = instance.set_property("title", Value::String(t.into()));
    }

    let weak = instance.as_weak();

    // ── stdin 读取线程：遥测注入 / 退出 ──
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in BufReader::new(stdin).lines() {
            let Ok(line) = line else { break };
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };

            if val.get("action").and_then(|v| v.as_str()) == Some("quit") {
                let _ = slint::invoke_from_event_loop(|| {
                    let _ = slint::quit_event_loop();
                });
                break;
            }

            // 必须 clone 成 owned：invoke_from_event_loop 要求 'static 闭包
            let Some(obj) = val.as_object().cloned() else {
                continue;
            };
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(inst) = weak.upgrade() else { return };
                inject_props(&inst, &obj);
            });
        }
    });

    // ── 就绪通告 ──
    println!(
        "{}",
        serde_json::json!({ "ready": true, "path": path.display().to_string() })
    );
    let _ = std::io::stdout().flush();

    if let Err(e) = instance.run() {
        eprintln!("[widget] 事件循环异常: {e}");
        std::process::exit(1);
    }
}

/// 把一个 JSON 对象里的每个键值注入成挂件属性。
///
/// 同一个名字会注入两遍（`cpu_temp` 和 `cpu-temp`），
/// 挂件里写哪种都能生效 —— 失败静默忽略（挂件没声明这个属性很正常）。
fn inject_props(inst: &slint_interpreter::ComponentInstance, obj: &serde_json::Map<String, serde_json::Value>) {
    for (k, v) in obj {
        let value = match to_slint_value(v) {
            Some(x) => x,
            None => continue,
        };
        let _ = inst.set_property(k.as_str(), value.clone());
        if k.contains('_') {
            let _ = inst.set_property(&k.replace('_', "-"), value.clone());
        } else if k.contains('-') {
            let _ = inst.set_property(&k.replace('-', "_"), value);
        }
    }
    // 整包 JSON 也塞一份，方便挂件自己解析复杂结构
    let _ = inst.set_property(
        "telemetry_json",
        Value::String(serde_json::to_string(obj).unwrap_or_default().into()),
    );
}

fn to_slint_value(v: &serde_json::Value) -> Option<Value> {
    Some(match v {
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Number(i as f64)
            } else {
                Value::Number(n.as_f64()?)
            }
        }
        serde_json::Value::String(s) => Value::String(s.as_str().into()),
        _ => return None,
    })
}
