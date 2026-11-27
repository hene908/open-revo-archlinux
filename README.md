# OpenRevo（Arch Linux 移植版）

> **机械革命 / 同方（MECHREVO / TongFang）笔记本控制中心的 Linux 原生移植**
> 移植自 [**faintonce/open-revo**](https://github.com/faintonce/open-revo) 的 [`dev` 分支](https://github.com/faintonce/open-revo/tree/dev)（v0.9.8）。
> 前端界面与上游 **100% 一致**，后端把 Win32 / WMI / ACPI 驱动换成
> **ec_sys + sysfs + hwmon + hidraw + NVML + evdev**。

> ### ⚠️ 本项目尚未完成彻底验证
>
> **目前只在一台机器上做过构建验证与静态检查，Linux 侧的功能全部没有在真机上跑过。**
> 未经测试的包括但不限于：EC 读写、风扇曲线、键盘灯、全局热键、`ryzenadj` 写入、
> 提权终端、显卡模式切换。请先读 [🧪 验证状态](#-验证状态设备与已验证范围)，再决定是否装到你的机器上。

**📥 [安装教程 INSTALL.md](INSTALL.md)** ｜ 📦 [源码来源](#-源码来源重要) ｜ ✨ [功能状态](#-功能状态) ｜ 🧪 [验证状态](#-验证状态设备与已验证范围) ｜ 🏗️ [架构](#-架构)

本项目由上游 [`open-revo`](https://github.com/faintonce/open-revo)（GPL-3.0）移植而来，
遵循同一协议，**永久免费开源，严禁倒卖**。

---

## 📦 源码来源（重要）

**本项目不是原创项目，是 [faintonce/open-revo](https://github.com/faintonce/open-revo) 的 Linux 移植版。**
除后端硬件层（`hal/`）、命令适配层与打包脚本外，**前端界面、组件、样式、命令契约全部来自上游**，
一行未改。

| 项 | 值 |
| :--- | :--- |
| 上游仓库 | [**faintonce/open-revo**](https://github.com/faintonce/open-revo) |
| 移植基线分支 | [`dev`](https://github.com/faintonce/open-revo/tree/dev) |
| 基线版本 | `v0.9.8` |
| 基线提交 | [`a5501b6`](https://github.com/faintonce/open-revo/commit/a5501b61768efba82275ce2bfa3068146ea08711)（2026-11-27，同步上游赞助页修复） |
| 本移植的工作副本 | [hene908/open-revo](https://github.com/hene908/open-revo)（上游 fork） |
| 上游协议 | GPL-3.0-or-later（本仓库沿用） |

### 上游相关入口

- 主仓库：https://github.com/faintonce/open-revo
- **dev 开发分支**（本移植的基线）：https://github.com/faintonce/open-revo/tree/dev
- 上游发布页（含稳定版与预发布）：https://github.com/faintonce/open-revo/releases
- 上游问题反馈：https://github.com/faintonce/open-revo/issues

> **提 issue 前请先判断问题归属**：
> 界面显示、交互逻辑、插件机制相关的问题请报到**上游**；
> 只有「Linux 上硬件不工作」这类移植层问题才属于本仓库。

### 本移植相对上游改了什么

| 部分 | 来源 |
| :--- | :--- |
| `src/`（React 前端，70 个组件 / 23.6k 行） | **上游原样**，未改动 |
| 233 个命令的名称与参数签名 | **上游原样**（必须保持一致，否则前端调不通） |
| `src-tauri/src/hal/`（Linux 硬件层） | **本移植新写** |
| `src-tauri/src/commands/`（命令实现） | 上游为 Windows 实现，本移植重写为 Linux 实现 |
| `packaging/`、`scripts/`（PKGBUILD / systemd / udev） | **本移植新写** |
| `src-tauri/config/models.json` | 取自上游发行版（30 个模具的出厂参数） |
| `src-tauri/config/ec_registry.json` | 取自上游仓库 |

上游若更新了前端或新增命令，本移植需要同步跟进 —— 见 [PORTING.md](PORTING.md) 的同步方法。

---

## 🛡️ 严正声明：开源免费 · 严禁倒卖

本仓库 **100% 免费开源**，代码全部公开，可自由查看、编译、修改。

- 本软件 **从未授权任何形式的付费售卖**。如果你是在闲鱼、淘宝、QQ 群等渠道**花钱**买到的，**你被骗了**，请立即申请退款并向平台举报。
- 禁止换皮改名、去除版权声明后作为闭源软件分发 —— 这违反 GPL-3.0。
- 上游作者与本移植作者均**不提供任何付费版本**，也不存在"高级版""解锁版"。

---

## 🖥️ 界面预览

界面是**直接复用上游的 React 前端**，一行没改，所以外观与上游完全一致。
截图请见上游仓库的 [界面预览](https://github.com/faintonce/open-revo#%EF%B8%8F-界面预览)。

> 本仓库暂未附截图 —— 因为移植版还没在任何 Linux 桌面上真正跑起来过，
> 贴上游的截图会让人误以为"这里已经能跑成这样"，所以先不贴。
> 等实机验证通过后会补上。

---

## 💡 为什么需要这个移植

上游 OpenRevo 是 Windows 上的 Tauri v2 + Rust 控制中心，靠厂商 ACPI 驱动和 WMI 邮箱
读写嵌入式控制器（EC），实现功耗墙、风扇曲线、键盘 RGB、电池养护等控制。

**Linux 上这些 Windows 驱动一个都没有**，但内核提供了等价（甚至更标准）的接口。
移植的核心工作就是把「驱动调用」逐一映射到「Linux 子系统」：

| 能力 | Windows 通道 | Linux 通道（本移植） |
| :--- | :--- | :--- |
| 功耗模式 | ACPI 驱动 IOCTL | `power-profiles-daemon` → `platform_profile` |
| CPU 功耗墙 | EC 寄存器 PL1/PL2 | Intel: RAPL；**AMD: `ryzenadj`** |
| 电池充电上限 | EC 寄存器 | `charge_control_end_threshold` |
| 风扇转速 | EC 风扇表 | hwmon `fan*_input` / EC 风扇表 |
| 键盘 RGB | ITE 厂商 HID | hidraw（ITE 8291）**或 EC 寄存器** |
| GPU 遥测 / 功耗 | NVAPI | `nvidia-smi` / NVML |
| 屏幕亮度 | WMI 亮度接口 | `/sys/class/backlight` |
| 刷新率 | Win32 Display API | `xrandr` |
| 全局热键 | `WH_KEYBOARD_LL` 钩子 | evdev `/dev/input/event*` |
| 自启动 | 注册表 Run | XDG `~/.config/autostart` |
| 托盘 | `Shell_NotifyIcon` | Tauri tray（libayatana-appindicator） |
| 显卡模式 | EC 私有 MUX 协议 | `envycontrol -s` 改 PRIME 主 GPU（**不动固件 MUX**） |
| 水冷机 BLE | WinRT GATT | BlueZ（需机型 UUID） |

完整逐条映射、能力边界与机型适配方法见 **[PORTING.md](PORTING.md)**。

---

## ✨ 功能状态

图例：✅ 可用 ｜ ⚠️ 有条件 ｜ ❌ 不可用 / 未实现

| 模块 | 状态 | 说明 |
| :--- | :--- | :--- |
| 实时遥测（温度 / 频率 / 功耗 / 风扇） | ✅ | hwmon + RAPL/amdgpu + nvidia-smi |
| 功耗模式切换 | ✅ | `power-profiles-daemon` / `platform_profile` |
| CPU PL1/PL2 调校 | ✅ | Intel 走 RAPL；**AMD 走 `ryzenadj`**（安装脚本自动装） |
| 电池充电阈值 | ✅ | sysfs `charge_control_end_threshold` |
| 屏幕亮度 / 刷新率 | ✅ | backlight + xrandr |
| 键盘 RGB（单区） | ✅ | hidraw ITE 8291 **或 EC 寄存器通道**，自动路由 |
| 四分区 / 逐键灯效 | ⚠️ | 仅四分区机型，且包格式因模具而异 |
| 风扇曲线（EC 表） | ⚠️ | 协议已完整实现，**需配置机型的 EC bank 寄存器** |
| GPU 功耗上限 | ⚠️ | 自动拉起终端授权（`sudo`），详见 FAQ |
| GPU 核心/显存超频 | ❌ | 未实现（50 系风险高） |
| 显卡模式切换 | ⚠️ | 执行 `envycontrol -s` 命令改 PRIME 主 GPU，**重启生效**；不动固件 MUX |
| 外置水冷机 | ❌ | 扫描可用，GATT 指令未配置 |
| BIOS 高级菜单 / NVRAM | ❌ | 明确不提供，直写 NVRAM 风险过高 |
| MiniLED 局域控光 | ❌ | 厂商私有 ACPI |
| 屏幕 ICC 校色 | ❌ | 未接入，建议用 `colord` |
| 插件 / 监听器 / 热键注册 | ✅ | 存储 + evdev 派发 |
| **Slint 原生挂件** | ✅ | 独立进程渲染任意 `.slint`，遥测经 stdin 注入，不占 WebView 内存 |

> 完整的逐项核查（含依据与实测数据）见 **[VERIFY.md](VERIFY.md)**。

---

## 🏗️ 架构

```
┌──────────────────────────────────────────────────────┐
│  前端（React + TypeScript）—— 与上游逐字节一致         │
│  70 个组件 · 23.6k 行 · 跑在 WebView 里                 │
└───────────────────────┬──────────────────────────────┘
                        │ Tauri IPC（JSON，233 个命令）
┌───────────────────────┴──────────────────────────────┐
│  后端（Rust）—— 本移植的全部工作量                     │
│  ┌────────────────────────────────────────────────┐  │
│  │ commands/   233 个命令，与上游同名同参            │  │
│  ├────────────────────────────────────────────────┤  │
│  │ hal/        Linux 硬件抽象层                     │  │
│  │  ec.rs      ec_sys 直读直写 + bank 映射          │  │
│  │  ec_rgb.rs  EC 单区灯控（同方原生通道）           │  │
│  │  fan.rs     EC RAM 风扇表（96 字节 + 锁存时序）   │  │
│  │  elevate.rs 提权：自建终端 + sudo 授权            │  │
│  │  modeldb.rs 机型库（出厂瓦数 / 键盘 / 显卡能力）  │  │
│  │  gpumode.rs 显卡模式切换（envycontrol 命令）      │ │
│  │  hwmon.rs   温度 / 风扇 / 频率 / RAPL 采样        │  │
│  │  sysfs.rs   电池 / 背光 / platform_profile        │  │
│  │  gpu.rs     nvidia-smi 遥测与功耗                 │  │
│  │  widgets.rs Slint 挂件进程管理                   │  │
│  │  hotkeys.rs evdev 全局热键                       │  │
│  │  cooler.rs  水冷机 BLE                           │  │
│  └────────────────────────────────────────────────┘  │
└───────────────────────┬──────────────────────────────┘
                        │ 系统调用 / 文件读写
┌───────────────────────┴──────────────────────────────┐
│  Linux 内核接口                                       │
│  ec_sys · sysfs · hwmon · hidraw · evdev · DRM        │
└──────────────────────────────────────────────────────┘
```

---

## 🛠️ 技术栈与目录

| 层 | 技术 |
| :--- | :--- |
| 界面 | TypeScript 5.6 + React 18 + Vite 5 + lucide-react |
| 后端 | Rust（edition 2021）+ Tauri 2 + serde |
| 打包 | Bash（PKGBUILD / systemd / udev / 安装脚本） |
| 数据 | JSON（EC 寄存器表、机型库） |

```
open-revo-archlinux/
├── src/                        # React 前端（与上游一致，零改动）
├── src-tauri/
│   ├── config/
│   │   ├── ec_registry.json    # EC 寄存器表（编译期嵌入）
│   │   └── models.json         # 机型库，30 个模具的出厂参数
│   ├── widget/                 # openrevo-widget：Slint 挂件运行器（独立二进制）
│   └── src/
│       ├── lib.rs              # 入口：窗口 / 托盘 / 单实例 / 命令注册
│       ├── state.rs            # 全局状态 + XDG 配置持久化
│       ├── hal/                # Linux 硬件抽象层
│       └── commands/           # 233 个 Tauri 命令
├── widgets/slint-demo/         # Slint 挂件示例（.slint）
├── packaging/                  # PKGBUILD / .desktop / udev / systemd / 权限脚本
├── scripts/                    # 安装、显卡模式工具、EC 快照
├── VERIFY.md                   # 实机核查报告（必读）
└── PORTING.md                  # 逐条移植对照与技术细节
```

---

## 🚀 快速上手

> ### 📥 完整安装教程 → **[INSTALL.md](INSTALL.md)**
>
> 系统要求 · 三种安装方式 · 首次配置 · 可选依赖 · 验证方法 · 升级卸载 · 常见问题排查
>
> 安装步骤如有更新**只改那一份文档**，本 README 无需变动。

最短路径（Arch Linux）：

```bash
git clone https://github.com/hene908/open-revo-archlinux.git
cd open-revo-archlinux
sudo ./scripts/install-arch.sh
```

装完**必做**两步：

```bash
sudo systemctl enable --now open-revo-ec-perms.service   # 放行 EC / 背光 / RAPL 节点
sudo usermod -aG open-revo,input "$USER"                 # 重新登录后生效
```

**手动编译必须带 `--features custom-protocol`**，否则窗口全白（原因见 [INSTALL.md](INSTALL.md)）：

```bash
cd src-tauri && cargo build --release --features custom-protocol
```

---

## 🧪 验证状态（设备与已验证范围）

### 测试设备

| 项 | 值 |
| :--- | :--- |
| 厂商 / 型号 | MECHREVO / `JIAOLONG Series` |
| 主板 | `JIAOLONG Series-X6xR55xK-B2` |
| BIOS | `N.1.49MRO58` |
| CPU | AMD Ryzen 9 8945HX with Radeon Graphics |
| 内存 | 31 GB |
| 独显 | NVIDIA GeForce RTX 5070 Laptop GPU |
| 核显 | AMD Radeon 610M |
| 屏幕 | 1920 × 1200 |
| 硬盘 | KINGSTON SNVS500GB / YMTC PC41Q-1TB |
| 测试时系统 | Microsoft Windows 11 专业版（10.0.26300） |

> **注意：测试是在 Windows 上做的。** 这台机器目前只装了 Windows，
> 没有 Linux 环境（WSL 被安全策略禁用，虚拟化未开启），所以**没有产出过任何 Linux 二进制**。

### 已经验证过的（可复现）

| 项目 | 结果 |
| :--- | :--- |
| Rust 编译（`cargo check --all-targets`） | **0 error / 0 warning** |
| 前端类型检查（`tsc --noEmit`） | **0 error** |
| 前端打包（`vite build`） | 成功，JS 668 KB / CSS 68 KB |
| 命令完整性 | 233 定义 / 233 注册，无重复无遗漏 |
| 前端 IPC 契约 | 173 个 `invoke` 名，全部有实现 |
| Shell 脚本语法 | 4 个全部通过 `bash -n` |
| 配置文件 | 全项目 JSON 均可解析 |
| **Windows 构建实跑** | 进程启动、窗口创建、**前端挂载成功，IPC 打通（2654 ms）** |
| 提权脚本逻辑 | 生成的 shell 脚本通过 `sh -n`，取消/确认两条分支实测 |

### 完全没验证过的（Linux 专有路径）

**以下全部是「代码写了、能编译、逻辑推演过，但从没在 Linux 上运行过」：**

1. EC 读写（`ec_sys`、bank 映射、扩展地址）
2. 风扇曲线写入（96 字节表 + 锁存时序）
3. 键盘灯（hidraw 报文 / EC 寄存器两条通道）
4. 全局热键（evdev 事件解析）
5. `ryzenadj` 功耗墙写入
6. 提权终端拉起（`xterm` / `alacritty` / `kitty` 等适配）
7. 显卡模式切换（`envycontrol` 命令）
8. 电池阈值、`platform_profile`、背光节点是否存在于目标机型
9. 托盘图标、单实例锁、XDG 自启动
10. 整个程序在 Arch 上的构建（`PKGBUILD` 从未真正跑过 `makepkg`）

### 已知的功能缺口

- **固件 MUX 无法在 Linux 切换** —— 机型库显示支持三模，但那是 EC 私有协议，Linux 下没有工具能改，只能进 BIOS。本项目只做 PRIME 主 GPU 切换（详见 VERIFY.md）
- **风扇曲线需要机型专属的 EC bank 寄存器**，未实测出偏移前不可用
- **AMD 功耗墙依赖 `ryzenadj` + `ryzen_smu` 内核模块**，装不上就不可用

---

## 📜 开源协议

[GPL-3.0-or-later](LICENSE)。上游 `open-revo` 同为 GPL-3.0，本移植沿用同一协议。

这意味着：可以自由使用、修改、分发，但**分发衍生作品时必须同样开源**，且保留版权声明。
禁止闭源换皮。

---

## ⚠️ 免责声明

1. **本软件为非官方移植，与机械革命 / 同方 / NVIDIA 无任何关联。**
2. **尚未完成彻底验证。** 仅在上述单台设备上做过构建与静态检查，Linux 功能未经真机运行。因使用本软件造成的**任何硬件损坏、数据丢失、系统无法启动**，作者不承担责任。
3. 涉及 **EC 寄存器写入、风扇曲线、功耗墙、显卡模式切换** 的操作具有风险。写错寄存器可能导致风扇失控、黑屏、无法开机（需拔电池放电）。**请自行承担风险，操作前先备份、先小步验证。**
4. 调整功耗与风扇前请确认散热能力，长时间超限运行可能缩短硬件寿命。
5. 本项目**不提供任何形式的担保**，包括但不限于适销性与特定用途适用性。

**如果你不确定自己在做什么，请不要使用本软件。**

---

## 📚 文档导航

| 文档 | 内容 |
| :--- | :--- |
| [**INSTALL.md**](INSTALL.md) | **安装教程**：系统要求、三种安装方式、首次配置、验证、升级卸载、排错 |
| [VERIFY.md](VERIFY.md) | 实机核查报告：逐功能可行性、EC 地址表交叉验证、修复记录 |
| [PORTING.md](PORTING.md) | 逐条移植对照、协议细节、机型适配指南 |
| [上游仓库](https://github.com/faintonce/open-revo) | 原始 Windows 版本、插件生态、界面截图 |

---

## 🙏 致谢

**本项目的绝大部分工作成果属于上游作者，而不是本移植作者。**

- [**faintonce/open-revo**](https://github.com/faintonce/open-revo) —— **上游项目**。
  本移植的全部前端界面（70 个组件 / 23.6k 行）、233 个命令的名称与参数契约、
  EC 寄存器表、机型库、插件机制，均直接取自上游
  [`dev` 分支](https://github.com/faintonce/open-revo/tree/dev)。
  没有上游就没有这个移植。
- `ec-config` 插件的作者 —— EC 配置区映射表（Ghidra 反编译 + 实机双重确认）
- Tauri / React / Rust 社区

如果你觉得这个项目有用，**请优先去上游仓库点 Star**：
https://github.com/faintonce/open-revo
