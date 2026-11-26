#!/usr/bin/env bash
# OpenRevo — 显卡 MUX（独显直连）切换工具安装器
#
# 为什么需要它：
#   Windows 上游通过 WMI/ACPI 直接写 EC 的 MUX 状态位；Linux 没有这条通道，
#   官方方案是把切换交给用户态工具：
#     supergfxctl  —— 真正操作 MUX 硬件（Integrated / Hybrid / AsusMuxDgpu）
#     envycontrol  —— 只改 PRIME 配置，输出仍走核显，不是真 MUX
#   所以本脚本优先装 supergfxctl，envycontrol 作为无 MUX 机型的备选。
#
# 用法：
#   sudo ./scripts/install-gpu-mux.sh            # 交互（默认）
#   sudo ./scripts/install-gpu-mux.sh --yes      # 无提示
#   ./scripts/install-gpu-mux.sh --status        # 只检查现状，不改系统
set -euo pipefail

ASSUME_YES=0
STATUS_ONLY=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    -y|--yes) ASSUME_YES=1; shift ;;
    --status) STATUS_ONLY=1; shift ;;
    -h|--help) sed -n '2,16p' "$0"; exit 0 ;;
    *) echo "未知参数: $1"; exit 1 ;;
  esac
done

c_reset=$'\033[0m'; c_dim=$'\033[2m'; c_ok=$'\033[32m'; c_warn=$'\033[33m'; c_err=$'\033[31m'
ok()   { printf '%s✔%s %s\n' "$c_ok" "$c_reset" "$*"; }
warn() { printf '%s!%s %s\n' "$c_warn" "$c_reset" "$*"; }
err()  { printf '%s✘%s %s\n' "$c_err" "$c_reset" "$*"; }
dim()  { printf '%s  %s%s\n' "$c_dim" "$*" "$c_reset"; }

have() { command -v "$1" >/dev/null 2>&1; }

# ── 现状检查 ──────────────────────────────────────────────────────────────────
print_status() {
  echo "── MUX 工具现状 ────────────────────────────────"
  local any=0
  if have supergfxctl; then
    any=1
    ok "supergfxctl $(supergfxctl --version 2>/dev/null | head -n1)"
    if systemctl is-active --quiet supergfxd.service 2>/dev/null; then
      ok "supergfxd.service 运行中"
    else
      warn "supergfxd.service 未运行 —— 切换会失败，请启用它"
    fi
    local cur sup
    cur="$(supergfxctl -c 2>/dev/null | head -n1 || true)"
    sup="$(supergfxctl -S 2>/dev/null | tr '\n' ' ' || true)"
    [[ -n "$cur" ]] && dim "当前模式: $cur"
    [[ -n "$sup" ]] && dim "支持模式: $sup"
  else
    warn "未安装 supergfxctl（真 MUX 切换需要它）"
  fi
  if have envycontrol; then
    any=1
    ok "envycontrol $(envycontrol --version 2>/dev/null | head -n1)"
    dim "当前模式: $(envycontrol -q 2>/dev/null | head -n1 || echo '?')"
    dim "注意：envycontrol 只改 PRIME 配置，不是真 MUX 直连"
  else
    dim "未安装 envycontrol（备选，仅 PRIME 卸载）"
  fi
  [[ "$any" == "0" ]] && warn "两个工具都没有安装"
  echo "───────────────────────────────────────────────"
}

print_status
[[ "$STATUS_ONLY" == "1" ]] && exit 0

if [[ "$EUID" -ne 0 ]]; then
  err "需要 root 权限（pacman / systemctl）"
  dim "请用： sudo $0 $*"
  exit 1
fi

# ── 安装函数 ──────────────────────────────────────────────────────────────────
# Arch 官方仓库与 AUR 的可用性随发行版变动，所以按 官方仓库 → AUR helper → 手动 三级回退
pkg_installed() { pacman -Qq "$1" >/dev/null 2>&1; }

try_pacman() {
  local pkg="$1"
  pkg_installed "$pkg" && return 0
  pacman -S --needed --noconfirm "$pkg" >/dev/null 2>&1
}

try_aur() {
  local pkg="$1" helper=""
  for h in paru yay; do
    have "$h" && { helper="$h"; break; }
  done
  [[ -z "$helper" ]] && return 1
  # AUR helper 不能以 root 运行，交给原调用者
  if [[ -n "${SUDO_USER:-}" ]]; then
    sudo -u "$SUDO_USER" "$helper" -S --needed --noconfirm "$pkg" >/dev/null 2>&1
  else
    warn "检测到 AUR helper ($helper)，但当前无法确定普通用户，跳过自动安装"
    return 1
  fi
}

install_pkg() {
  local pkg="$1"
  pkg_installed "$pkg" && { ok "$pkg 已安装"; return 0; }
  printf '  → 尝试从官方仓库安装 %s ... ' "$pkg"
  if try_pacman "$pkg"; then ok "完成"; return 0; fi
  printf '不在官方仓库，尝试 AUR ... '
  if try_aur "$pkg"; then ok "完成"; return 0; fi
  echo
  err "$pkg 安装失败（官方仓库无此包，且无可用 AUR helper）"
  return 1
}

echo
echo "==> 安装 MUX 切换工具"

MUX_OK=0
if install_pkg supergfxctl; then
  MUX_OK=1
  echo "==> 启用 supergfxd 守护进程"
  systemctl enable --now supergfxd.service 2>/dev/null \
    && ok "supergfxd.service 已启动" \
    || warn "supergfxd.service 启动失败，请手动检查：journalctl -u supergfxd -n 50"

  # supergfxctl 的查询不需要特权，但"切换"要经过 polkit 授权
  if [[ -n "${SUDO_USER:-}" ]]; then
    dim "提示：切换模式需要 polkit 授权，桌面环境下会弹窗确认"
  fi
fi

# envycontrol 是独立可选的第二后端：改 PRIME 主 GPU，不需要守护进程，
# 但每次切换都要 root（应用内用 pkexec 弹授权框）。
# 对同方/机械革命这类 supergfxctl 无效的机型，它是唯一能用的路径，所以总是尝试安装。
warn "安装第二后端 envycontrol（PRIME 主 GPU，supergfxctl 无效时的兜底）"
install_pkg envycontrol || true

echo
print_status

if [[ "$MUX_OK" == "0" ]] && ! have envycontrol; then
  cat <<'EOF'

自动安装失败。请手动任选其一：

  AUR helper（推荐）：
      paru -S supergfxctl && sudo systemctl enable --now supergfxd.service

  手动构建：
      git clone https://aur.archlinux.org/supergfxctl.git /tmp/supergfxctl
      cd /tmp/supergfxctl && makepkg -si
      sudo systemctl enable --now supergfxd.service

  只想切 PRIME（非真 MUX）：
      paru -S envycontrol
EOF
  exit 1
fi

cat <<'EOF'

下一步：
  1) 打开 OpenRevo → 显卡模式页，应能看到三个模式卡片的可用状态
  2) 切换后必须重启才生效（MUX 是固件级开关，不支持热切换）
  3) 切换期间请接上电源，断电可能导致黑屏

排查：
  supergfxctl -S                 # 本机固件支持哪些模式
  supergfxctl -c                 # 当前模式
  sudo systemctl status supergfxd
  journalctl -u supergfxd -n 50
EOF
