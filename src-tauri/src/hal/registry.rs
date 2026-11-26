//! 机型硬件寄存器表（沿用上游 `config/ec_registry.json`）。
//!
//! 编译期嵌入，运行期解析成 `名字 -> 地址` 映射。这样社区提交的机型适配
//! （新增寄存器/掩码）在 Linux 版同样生效，无需改代码。

use std::collections::HashMap;
use std::sync::OnceLock;

const RAW: &str = include_str!("../../config/ec_registry.json");

fn table() -> &'static HashMap<String, u32> {
    static TABLE: OnceLock<HashMap<String, u32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut map = HashMap::new();
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(RAW) {
            if let Some(ec) = v.get("ec").and_then(|x| x.as_object()) {
                for (k, val) in ec {
                    if let Some(n) = val.as_u64() {
                        map.insert(k.clone(), n as u32);
                    }
                }
            }
        }
        map
    })
}

/// 按名字取寄存器地址，例如 `addr("ADDR_PL1_LOW")`。
pub fn addr(name: &str) -> Option<u32> {
    table().get(name).copied()
}

/// 全部寄存器（供 raw_ec 能力上报 / 诊断导出）。
pub fn all() -> &'static HashMap<String, u32> {
    table()
}

/// 掩码表（部分机型用掩码控制位）。
pub fn mask(name: &str) -> Option<u32> {
    static MASKS: OnceLock<HashMap<String, u32>> = OnceLock::new();
    let m = MASKS.get_or_init(|| {
        let mut map = HashMap::new();
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(RAW) {
            if let Some(obj) = v.get("mask").and_then(|x| x.as_object()) {
                for (k, val) in obj {
                    if let Some(n) = val.as_u64() {
                        map.insert(k.clone(), n as u32);
                    }
                }
            }
        }
        map
    });
    m.get(name).copied()
}
