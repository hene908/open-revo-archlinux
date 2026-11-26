#!/bin/sh
# OpenRevo — 开机放行硬件节点权限
#
# 由 open-revo-ec-perms.service 以 root 调用。做三件事：
#   1. 加载 ec_sys 并等 debugfs 节点就绪，交给 open-revo 组
#   2. 放行 ACPI platform_profile（该节点无 udev uevent，只能在这里改）
#   3. 放行 RAPL 功耗墙节点（CPU PL1/PL2），否则普通用户调不了功耗墙
#
# 全部操作 best-effort：任何一步失败都不让 unit 变红，
# 因为不同机型的节点名与可用性差异很大。

GROUP=open-revo

# 组不存在时先建（安装脚本正常会建，这里兜底）
getent group "$GROUP" >/dev/null 2>&1 || groupadd -r "$GROUP" 2>/dev/null || true

grant() {
    [ -e "$1" ] || return 0
    chgrp "$GROUP" "$1" 2>/dev/null || true
    chmod 0660 "$1" 2>/dev/null || true
}

# ── 1. ec_sys ────────────────────────────────────────────────
modprobe ec_sys write_support=1 2>/dev/null || true

# debugfs 节点可能比 unit 启动晚，最多等 3 秒
i=0
while [ "$i" -lt 30 ]; do
    [ -e /sys/kernel/debug/ec/ec0/io ] && break
    i=$((i + 1))
    sleep 0.1
done
grant /sys/kernel/debug/ec/ec0/io

# ── 2. ACPI platform_profile ─────────────────────────────────
grant /sys/firmware/acpi/platform_profile

# ── 3. RAPL 功耗墙（Intel / AMD 两种命名都覆盖）─────────────
for f in /sys/class/powercap/*rapl*/constraint_*_power_limit_uw; do
    grant "$f"
done

exit 0
