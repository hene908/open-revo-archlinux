# 安装教程

> 本文是 [OpenRevo Arch Linux 移植版](README.md) 的安装指南。
> 单独成文是为了**以后更新安装步骤时不必改动 README**。
>
> **最后更新：2026-11-27** ｜ 对应版本 `v0.9.8`

---

## ⚠️ 开始之前请先读这段

**本项目尚未完成彻底验证。** 仅在单台 Windows 设备上做过构建与静态检查，
Linux 侧的功能全部没有在真机上跑过。安装前请确认：

- 你愿意承担**硬件层面的风险**（EC 寄存器写入、风扇曲线、功耗墙都可能出问题）
- 你**能接受它可能根本跑不起来**（Linux 专有路径零实测）
- 你**有回滚手段**（至少能进 TTY / Live USB 修系统）

详细的风险与验证范围见 [README 的 🧪 验证状态](README.md#-验证状态设备与已验证范围)。

---

## 1. 系统要求

| 项 | 要求 |
| :--- | :--- |
| 发行版 | **Arch Linux** 或基于 Arch 的发行版（Manjaro / EndeavourOS 等） |
| 内核 | ≥ 6.3（需要 `platform_profile` 与较新的 `ec_sys`） |
| 桌面 | X11 或 Wayland 均可（刷新率功能仅 X11 可用） |
| 架构 | x86_64 |
| 磁盘 | 约 1.5 GB（构建依赖 + 编译产物） |

> 非 Arch 系（Debian / Fedora）**没有测试过**。理论上可以手动装依赖后编译，
> 但 `PKGBUILD`、systemd 单元、udev 规则的路径都是 Arch 布局，需要自己改。

### 检查你的机器是否在机型库内

```bash
cat /sys/class/dmi/id/product_name
cat /sys/class/dmi/id/board_name
```

然后在 `src-tauri/config/models.json` 里搜一下。**能搜到** = 有出厂功耗/风扇/键盘参数，
功能完整度更高；**搜不到** = 能跑，但能力上报会是通用值，风扇曲线基本没法用。

---

## 2. 安装方式（三选一）

### 方式 A：一键脚本（推荐给普通用户）

```bash
git clone https://github.com/hene908/open-revo-archlinux.git
cd open-revo-archlinux
sudo ./scripts/install-arch.sh
```

脚本会依次完成：

1. 用 `pacman` 装构建依赖（`base-devel` / `rust` / `nodejs` / `pnpm` / GTK / WebKitGTK 等）
2. 构建前端（`pnpm build`）
3. 构建 Rust 后端（`cargo build --release --features custom-protocol`）
4. 安装到 `/usr/local`（**两个二进制**：`open-revo` 主程序 + `openrevo-widget` Slint 挂件运行器，
   以及 desktop 文件、图标、udev 规则、systemd 单元）
5. 启用 `open-revo-ec-perms.service` 权限服务
6. 检测到 AMD CPU 时尝试安装 `ryzenadj`

**装到 `/usr/local`，不归 pacman 管** —— 卸载要手动删，见 [§6](#6-升级与卸载)。

### 方式 B：打成 pacman 包（推荐给想被 pacman 管理的用户）

```bash
git clone https://github.com/hene908/open-revo-archlinux.git
cd open-revo-archlinux
cp packaging/PKGBUILD .
makepkg -si
```

优点：`pacman -Rns open-revo` 能干净卸载，升级也有记录。

> `makepkg` 不能以 root 运行。如果你之前用 `sudo` 跑过脚本，
> 先 `sudo chown -R $USER:$USER .` 把目录所有权改回来。

### 方式 C：手动编译（开发者 / 想改代码的人）

```bash
# 1) 依赖
sudo pacman -S --needed base-devel rust nodejs pnpm git \
  gtk3 webkit2gtk-4.1 libayatana-appindicator librsvg libxcb

# 2) 前端
pnpm install
pnpm build

# 3) 后端
cd src-tauri
cargo build --release --features custom-protocol
```

#### ⚠️ `--features custom-protocol` 绝对不能省

```bash
# ✅ 正确
cargo build --release --features custom-protocol

# ❌ 错误：能编译成功，但装出来的程序窗口一片空白
cargo build --release
```

**为什么**：`tauri-build` 通过 `DEP_TAURI_DEV` 判断 dev / 生产模式，而这个值取决于
`tauri` crate 有没有启用 `custom-protocol`。缺了它整个应用被当成 dev 模式 ——
前端资源不嵌入二进制，运行时去找 `localhost:1420` 的 dev server，
结果就是**窗口全白、前端一个 IPC 都不发**。

这个错误极其隐蔽：编译零错误、进程能起、窗口标题正常，只有界面是空的。
`tauri build`（CLI）会自动带上这个特性，所以走 CLI 不会踩。

开发调试则相反，用 `pnpm tauri dev` 就好，**不要**手动加这个特性。

---

## 3. 首次配置（装完必须做）

```bash
# 1) 放行 EC / 背光 / 电池阈值 / RAPL 节点（普通用户可读写）
sudo systemctl enable --now open-revo-ec-perms.service

# 2) 把当前用户加入权限组（重新登录后生效）
sudo usermod -aG open-revo,input "$USER"

# 3) 推荐：功耗模式走 power-profiles-daemon
sudo pacman -S power-profiles-daemon
```

### 打开 EC 写入支持（风扇曲线 / 键盘灯需要）

```bash
sudo modprobe ec_sys write_support=1

# 永久生效
echo "options ec_sys write_support=1" | sudo tee /etc/modprobe.d/open-revo-ec.conf
```

> 不做这步：遥测、亮度、刷新率照常可用，但**风扇曲线、EC 键盘灯、部分电池功能不可用**。

---

## 4. 功能相关的可选依赖

按需安装，不装只影响对应功能：

| 功能 | 需要 | 安装 |
| :--- | :--- | :--- |
| AMD CPU 功耗墙 | `ryzenadj` + `ryzen_smu` | `paru -S ryzenadj`，然后 `sudo modprobe ryzen_smu` |
| NVIDIA 遥测 / 功耗上限 | `nvidia-utils` | `sudo pacman -S nvidia-utils`（或 `nvidia-open`） |
| 显卡模式切换 | `envycontrol` | `paru -S envycontrol`（或 `./scripts/install-gpu-mux.sh`） |
| 刷新率 / 旋转 | `xorg-xrandr` | `sudo pacman -S xorg-xrandr`（仅 X11） |
| 关闭屏幕 | `xorg-xset` | `sudo pacman -S xorg-xset` |
| Wayland 剪贴板 | `wl-clipboard` | `sudo pacman -S wl-clipboard` |
| 外置水冷机 | `bluez-utils` | `sudo pacman -S bluez-utils` |

### GPU 功耗上限的授权说明

调 GPU 功耗上限需要 root。程序会**自己拉起一个终端窗口**让你确认并输密码，
不是 polkit 的图形授权框。每次调节都要授权一次（`sudo` 时间戳按终端记）。

如果经常调，可以加一条作用域很窄的免密规则：

```bash
echo "$USER ALL=(root) NOPASSWD: /usr/bin/nvidia-smi -i 0 -pl *" | sudo tee /etc/sudoers.d/open-revo-nvidia-smi
sudo chmod 440 /etc/sudoers.d/open-revo-nvidia-smi
```

---

## 5. 验证安装是否成功

### 5.1 看启动日志（最有效）

```bash
open-revo &
sleep 5
cat ~/.local/share/open-revo/boot.log
```

正常应该有三行：

```
[APP_START]      后端启动
[WINDOW_CREATED] 主窗口已创建
[FRONTEND_READY] 前端已挂载，IPC 可用，耗时 xxx ms
```

| 现象 | 含义 | 怎么办 |
| :--- | :--- | :--- |
| 文件不存在 | 进程没起来 | 直接命令行跑 `open-revo` 看报错 |
| 只有前两行 | 后端正常，前端没加载 | 八成是构建时漏了 `--features custom-protocol`，见 §2 |
| 三行齐全 | 完全正常 | 最后一行耗时即前端启动时间 |

### 5.2 看硬件是否被识别

```bash
# EC 是否可读
sudo ls /sys/kernel/debug/ec/ec0/io

# 温度 / 风扇
sensors
cat /sys/class/hwmon/hwmon*/fan1_input

# 机型是否在库内
grep -o '"display_name": *"[^"]*"' /usr/local/share/open-revo/models.json 2>/dev/null | head
```

界面里如果显示「安全仿真模式 / is_mock」，说明既没有 `platform_profile`
也没有可用的 EC 节点 —— 检查 `ec_sys` 是否加载、权限服务是否启动。

---

## 6. 升级与卸载

### 升级

```bash
cd open-revo-archlinux
git pull
sudo ./scripts/install-arch.sh     # 方式 A
# 或
makepkg -si                        # 方式 B
```

### 卸载

**方式 A（装到 `/usr/local`）**：

```bash
sudo rm -f /usr/local/bin/open-revo
sudo rm -f /usr/local/share/applications/open-revo.desktop
sudo rm -f /usr/local/share/pixmaps/open-revo.png
sudo rm -rf /usr/local/share/open-revo /usr/local/lib/open-revo
sudo rm -f /usr/local/lib/udev/rules.d/99-open-revo.rules
sudo rm -f /usr/local/lib/modprobe.d/open-revo-ec.conf
sudo systemctl disable --now open-revo-ec-perms.service
sudo rm -f /usr/local/lib/systemd/system/open-revo-ec-perms.service

# 用户数据（可选，删了就丢配置和日志）
rm -rf ~/.config/open-revo ~/.local/share/open-revo
```

**方式 B（pacman）**：

```bash
sudo pacman -Rns open-revo
rm -rf ~/.config/open-revo ~/.local/share/open-revo
```

---

## 7. 常见问题

### 窗口是空白的

构建时漏了 `--features custom-protocol`。重新按 §2 方式 C 编译，或者直接用方式 A/B。
用 §5.1 的 `boot.log` 确认。

### 报「EC 不可用」/ 风扇曲线存了没反应

```bash
sudo modprobe ec_sys write_support=1
sudo systemctl restart open-revo-ec-perms.service
```

风扇曲线还额外需要机型的 **EC bank 寄存器** 偏移（因为风扇表在 `0x0F00`，
超出 `ec_sys` 的 256 字节窗口）。未配置时程序会明确拒绝写入，不会瞎写。
探测方法见 [VERIFY.md](VERIFY.md) §5。

### 键盘灯不亮

分两种情况，程序会自动选通道：

- 有 hidraw 灯控设备（ITE 8291）→ 检查 `ls /dev/hidraw*` 和 udev 规则
- 没有 hidraw（机械革命/同方多数模具）→ 走 EC 寄存器，只需 `ec_sys` 可写

在界面里调 `get_keyboard_hardware_info` 能看到 `backend` 字段是 `EC` 还是 `HID`。

### 调 GPU 功耗上限没反应

需要 root。程序会弹终端让你输密码 —— 如果没弹出来，检查是否装了终端模拟器
（`xterm` / `alacritty` / `kitty` / `foot` 任一），或用 `OPENREVO_TERMINAL=xxx` 指定。

### 显卡模式切不了 / 切了没反应

先确认装没装工具：

```bash
paru -S envycontrol
envycontrol -q        # 看当前模式
```

三点注意：

1. **必须重启才生效** —— `envycontrol` 改的是 Xorg/PRIME 配置，不是热切换
2. **需要 root** —— 程序会弹一个终端窗口让你确认并输密码
3. **它不是真 MUX 直连** —— `envycontrol -s nvidia` 只是让独显渲染全部画面，
   输出通路仍由固件决定。真正的 MUX 开关只能进 BIOS 改

如果你想要的是"BIOS 里那个独显直连开关"，Linux 下没有任何工具能做到，
这不是本项目的缺陷。

### AMD 功耗墙报错

需要 `ryzenadj`：

```bash
paru -S ryzenadj
sudo modprobe ryzen_smu
ryzenadj -i     # 确认能读到 STAPM/FAST/SLOW
```

### 托盘图标不显示

```bash
sudo pacman -S libayatana-appindicator
# GNOME 还需
sudo pacman -S gnome-shell-extension-appindicator
```

---

## 8. 遇到问题怎么反馈

**先判断问题归属**：

| 问题类型 | 报到哪 |
| :--- | :--- |
| 界面显示错位、交互逻辑、插件机制、前端功能 | [上游仓库](https://github.com/faintonce/open-revo/issues) |
| Linux 上硬件不工作、构建失败、安装脚本报错 | [本仓库](https://github.com/hene908/open-revo-archlinux/issues) |

报问题时请附上：

```bash
cat /sys/class/dmi/id/product_name
cat /sys/class/dmi/id/board_name
uname -r
cat ~/.local/share/open-revo/boot.log
```

以及 `open-revo` 在终端里的输出。

---

[← 返回 README](README.md)
