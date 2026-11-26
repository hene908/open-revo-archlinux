#!/usr/bin/env bash
# OpenRevo — EC 只读快照（用于机型适配 / 找 bank 寄存器）
# 只读，不写任何寄存器。需要 root（ec_sys）。
set -euo pipefail

EC=/sys/kernel/debug/ec/ec0/io
REG=${1:-}

if [[ ! -e "$EC" ]]; then
  echo "未找到 $EC"
  echo "请先执行： sudo modprobe ec_sys write_support=1"
  exit 1
fi

echo "== EC 原始快照（0x00 - 0xFF，只读）=="
xxd -g1 -c16 "$EC"

echo
echo "== 已知寄存器（地址 < 0x100 的部分）=="
if [[ -n "$REG" && -f "$REG" ]]; then
  python3 - "$REG" <<'PY'
import json,sys
reg=json.load(open(sys.argv[1],encoding='utf-8'))['ec']
for k,v in sorted(reg.items(), key=lambda kv: kv[1]):
    if v < 0x100:
        print(f"{k:38s} 0x{v:02X}")
PY
else
  echo "(传入 ec_registry.json 路径可显示寄存器名：$0 src-tauri/config/ec_registry.json)"
fi

cat <<'EOF'

== 关于风扇表（0x0F00 起）==
风扇表位于扩展地址 0x0F00-0x0F5F，超出 ec_sys 的 256 字节窗口，
需要机型专属的 bank 选择寄存器才能访问：
    bank = addr >> 8   (风扇表 bank = 0x0F)
    offset = addr & 0xFF

判断你的机器是否支持 platform_profile（很多情况下根本不需要动 EC 表）：
    cat /sys/firmware/acpi/platform_profile_choices

若输出包含 performance / low-power，直接用 power-profiles-daemon 即可，
无需写 EC 风扇表。
EOF
