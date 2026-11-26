//! 机型库（`models.json`）查询。
//!
//! 上游把「每个模具的真实出厂参数」放在 `models.json` 里：各档功耗、风扇表、
//! 键盘灯后端、MUX 支持的模式、是否有水冷……这些都不是能靠探测猜出来的。
//! 没有它，能力上报只能填通用猜测值（比如把 145W 的 turbo 档报成 130W）。
//!
//! 数据来源：上游发行版的 `models.json`，随本项目一起分发（GPL-3.0-or-later）。
//! 用户也可以把它放到 `~/.config/open-revo/models.json` 覆盖内置版本，
//! 用于适配新机型而不用重新编译。
//!
//! 匹配顺序：
//!   1. DMI `product_name` 与 `display_name` 完全相同
//!   2. DMI `product_name` / `board_name` 包含 `display_name`（或反之）
//!   3. 用户覆盖文件里 `mine: true` 的条目
//!   4. 内置库里 `mine: true` 的条目（发行版作者自己的机器，通常是基准机型）

use std::sync::OnceLock;

use serde_json::Value;

const BUILTIN: &str = include_str!("../../config/models.json");

fn parse(text: &str) -> Vec<Value> {
    serde_json::from_str::<Vec<Value>>(text).unwrap_or_default()
}

fn db() -> &'static Vec<Value> {
    static DB: OnceLock<Vec<Value>> = OnceLock::new();
    DB.get_or_init(|| {
        // 用户覆盖优先；解析失败就退回内置库
        let p = crate::state::config_dir().join("models.json");
        if let Ok(text) = std::fs::read_to_string(&p) {
            let v = parse(&text);
            if !v.is_empty() {
                return v;
            }
        }
        parse(BUILTIN)
    })
}

fn field<'a>(m: &'a Value, key: &str) -> Option<&'a Value> {
    m.get(key)
}

fn num(m: &Value, path: &[&str]) -> Option<u64> {
    let mut cur = m;
    for p in path {
        cur = cur.get(*p)?;
    }
    cur.as_u64()
}

/// 找出本机对应的机型条目。
pub fn current() -> Option<&'static Value> {
    let entries = db();
    if entries.is_empty() {
        return None;
    }
    let product = crate::hal::sysfs::product_name().to_uppercase();
    let board = crate::hal::sysfs::board_name().to_uppercase();

    let name_of = |m: &Value| -> String {
        m.get("display_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_uppercase()
    };

    // 1. 完全匹配
    if let Some(m) = entries
        .iter()
        .find(|m| !name_of(m).is_empty() && (name_of(m) == product || name_of(m) == board))
    {
        return Some(m);
    }
    // 2. 互相包含（DMI 有时带后缀，如 "JIAOLONG Series-X6xR55xK-B2" vs "X6xR55xK"）
    if let Some(m) = entries.iter().find(|m| {
        let n = name_of(m);
        !n.is_empty() && (product.contains(&n) || board.contains(&n) || n.contains(&product) && product.len() > 6)
    }) {
        return Some(m);
    }
    // 3/4. mine 标记
    entries
        .iter()
        .find(|m| m.get("mine").and_then(|v| v.as_bool()).unwrap_or(false))
}

/// 机型名（用于诊断展示）
pub fn model_name() -> Option<String> {
    current()
        .and_then(|m| m.get("display_name"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// 各功耗档的实际瓦数，形如 `{"office":45,"balanced":75,"turbo":145}`
pub fn power_mode_watts() -> Option<Value> {
    let m = current()?;
    let spec = field(m, "factory_specs")?;
    let mut out = serde_json::Map::new();
    for (k, v) in spec.as_object()? {
        if k == "base_tgp" || k == "max_db" {
            continue;
        }
        if let Some(pl1) = v.get("pl1").and_then(|x| x.as_u64()) {
            out.insert(k.clone(), Value::from(pl1));
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(Value::Object(out))
    }
}

/// 默认 PL1 / PL2 / PL4
pub fn pl_defaults() -> (Option<u64>, Option<u64>, Option<u64>) {
    let Some(m) = current() else {
        return (None, None, None);
    };
    (
        num(m, &["pl1_default"]),
        num(m, &["pl2_default"]),
        num(m, &["pl4_default"]),
    )
}

/// 键盘灯类型：`SingleZone` / `FourZone` / `None`
pub fn keyboard_type() -> Option<String> {
    let m = current()?;
    m.get("keyboard_type")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            m.get("lighting")
                .and_then(|l| l.get("keyboard_type"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
}

/// 灯控后端：`EC` / `HID` 等
pub fn lighting_backend() -> Option<String> {
    current()?
        .get("lighting")?
        .get("backend")?
        .as_str()
        .map(|s| s.to_string())
}

/// 是否支持水冷
pub fn has_water_cooler() -> Option<bool> {
    current()?
        .get("has_water_cooler")?
        .as_bool()
}

/// MUX 支持的模式列表（`dynamic` / `discrete` / `integrated`）
pub fn gpu_mux_modes() -> Vec<String> {
    current()
        .and_then(|m| m.get("gpu_mux"))
        .and_then(|g| g.get("modes_supported"))
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// 风扇表的有效档位数（本机为 6；16 槽中其余用 255 填充）
pub fn temp_levels() -> Option<u64> {
    current()?.get("temp_levels")?.as_u64()
}

/// CPU 与 GPU 风扇是否独立控制。false = 共用一张表。
pub fn fan_control_respective() -> bool {
    current()
        .and_then(|m| m.get("fan_control_respective"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// 机型库条目总数（诊断用）
pub fn count() -> usize {
    db().len()
}
