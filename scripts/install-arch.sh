#!/usr/bin/env bash
# OpenRevo Linux 一键构建安装脚本（Arch Linux）
# 用法： ./scripts/install-arch.sh [--no-deps] [--no-mux] [--prefix /usr/local]
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PREFIX="/usr/local"
INSTALL_DEPS=1
INSTALL_MUX=1

while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-deps) INSTALL_DEPS=0; shift ;;
    --no-mux) INSTALL_MUX=0; shift ;;
    --prefix) PREFIX="$2"; shift 2 ;;
    -h|--help) sed -n '2,3p' "$0"; exit 0 ;;
    *) echo "未知参数: $1"; exit 1 ;;
  esac
done

if [[ ! -f /etc/arch-release ]]; then
  echo "警告：当前不是 Arch Linux，仍会尝试继续。"
fi

if [[ "$INSTALL_DEPS" == "1" ]]; then
  echo "==> 安装依赖（需要 sudo）"
  sudo pacman -S --needed --noconfirm \
    base-devel rust nodejs pnpm git \
    gtk3 webkit2gtk-4.1 libayatana-appindicator librsvg libxcb
fi

# 显卡 MUX（独显直连）切换工具：supergfxctl 为主，envycontrol 为备选。
# 失败不阻断主流程 —— 缺了它只是"显卡模式"页无法切换，其余功能照常。
if [[ "$INSTALL_MUX" == "1" ]]; then
  echo "==> 安装显卡 MUX 切换工具（supergfxctl / envycontrol）"
  if sudo bash "$ROOT/scripts/install-gpu-mux.sh" --yes; then
    echo "    MUX 工具就绪"
  else
    echo "    警告：MUX 工具未安装成功，显卡模式切换将不可用（不影响其他功能）"
    echo "    可稍后手动重试： sudo ./scripts/install-gpu-mux.sh"
  fi
fi

# AMD 平台的 CPU 功耗墙需要 ryzenadj（Intel 走 RAPL，无需额外工具）。
# 只装不报错：装不上时功耗墙命令会给出明确提示，其他功能不受影响。
if grep -qiE 'amd|ryzen' /proc/cpuinfo 2>/dev/null; then
  echo "==> 检测到 AMD CPU，尝试安装 ryzenadj（功耗墙）"
  if ! pacman -Qq ryzenadj >/dev/null 2>&1; then
    if sudo pacman -S --needed --noconfirm ryzenadj >/dev/null 2>&1; then
      echo "    ryzenadj 已从官方仓库安装"
    else
      for h in paru yay; do
        command -v "$h" >/dev/null 2>&1 || continue
        "$h" -S --needed --noconfirm ryzenadj >/dev/null 2>&1 && break
      done
    fi
  fi
  if command -v ryzenadj >/dev/null 2>&1; then
    echo "    ryzenadj 就绪（需要 ryzen_smu 内核模块，多数发行版首次调用会自动加载）"
  else
    echo "    未安装 ryzenadj：CPU 功耗墙将不可用，其余功能正常"
    echo "    手动安装： paru -S ryzenadj"
  fi
fi


echo "==> 安装前端依赖"
cd "$ROOT"
pnpm install

echo "==> 构建前端"
pnpm build

echo "==> 构建 Rust 后端（release）"
# --features custom-protocol 不能省：缺了它 tauri 判定为 dev 模式，
# 前端资源不嵌入二进制，装出来的程序窗口空白。
cargo build --release --features custom-protocol -p open-revo --manifest-path src-tauri/Cargo.toml
# Slint 挂件运行器（独立二进制）
cargo build --release -p openrevo-widget --manifest-path src-tauri/Cargo.toml

echo "==> 安装文件到 $PREFIX"
sudo install -Dm755 "$ROOT/src-tauri/target/release/open-revo" "$PREFIX/bin/open-revo"
sudo install -Dm755 "$ROOT/src-tauri/target/release/openrevo-widget" "$PREFIX/bin/openrevo-widget"
sudo install -Dm644 "$ROOT/packaging/open-revo.desktop" "$PREFIX/share/applications/open-revo.desktop"
sudo install -Dm644 "$ROOT/src-tauri/icons/128x128.png" "$PREFIX/share/pixmaps/open-revo.png"
sudo install -Dm644 "$ROOT/packaging/99-open-revo.rules" /etc/udev/rules.d/99-open-revo.rules
sudo install -Dm644 "$ROOT/packaging/open-revo-ec.conf" /etc/modprobe.d/open-revo-ec.conf
sudo install -Dm644 "$ROOT/packaging/open-revo-ec-perms.service" /etc/systemd/system/open-revo-ec-perms.service
sudo install -Dm755 "$ROOT/packaging/open-revo-perms.sh" /usr/lib/open-revo/open-revo-perms.sh

# 用户级 unit 必须放到 systemd 真正会搜索的目录（/usr/lib/systemd/user），
# 否则 `systemctl --user enable open-revo` 找不到它；ExecStart 再对齐实际安装路径。
sudo install -Dm644 "$ROOT/packaging/open-revo.service" /usr/lib/systemd/user/open-revo.service
sudo sed -i "s|^ExecStart=.*|ExecStart=$PREFIX/bin/open-revo|" /usr/lib/systemd/user/open-revo.service

echo "==> 配置权限组"
getent group open-revo >/dev/null || sudo groupadd -r open-revo
sudo usermod -aG open-revo,input "$USER" || true

echo "==> 加载 ec_sys 并放行 EC 节点"
sudo systemctl daemon-reload
sudo systemctl enable --now open-revo-ec-perms.service || true
sudo udevadm control --reload-rules || true
sudo udevadm trigger || true

cat <<'EOF'

安装完成。

  启动：  open-revo
  或：    systemctl --user enable --now open-revo.service

重要：
  * 首次使用前请重新登录（使 open-revo / input 组生效）。
  * 功耗模式切换建议安装 power-profiles-daemon：
        sudo pacman -S power-profiles-daemon && sudo systemctl enable --now power-profiles-daemon
  * 显卡 MUX 切换依赖 supergfxctl（已尝试自动安装）：
        ./scripts/install-gpu-mux.sh --status     # 检查现状
        supergfxctl -S                            # 本机固件支持哪些模式
        切换后必须重启才生效，期间请接电源
  * 详细能力与限制见 README.md / PORTING.md。
EOF
