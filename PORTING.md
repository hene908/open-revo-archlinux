# 移植技术说明（Windows → Linux）

本文记录 OpenRevo 从 Windows 迁移到 Arch Linux 的**决策、映射与边界**。
目标是可维护、可验证：每一处「能做什么 / 不能做什么 / 为什么」都有据可查。

---

## 1. 总体策略

上游是 `Tauri v2 + React 18 + Rust`，其中：

- **前端**（`src/`，约 2.5 万行 TS/TSX）只依赖 `@tauri-apps/api`，与平台无关 → **原样复用**。
- **后端**（`src-tauri/`）大量使用 `windows` crate（Win32 / WMI / COM / WinRT BLE）→ **重写**。

因此移植采取「**契约不变、实现重写**」：

1. 保留全部 Tauri 命令名、参数名（snake_case）、返回 JSON 结构；
2. 用 Linux 子系统重新实现每个命令；
3. 无法等价实现的能力返回明确错误，而不是伪造数据。

前端因此**零改动**即可运行。

---

## 2. 硬件通道映射

### 2.1 EC（嵌入式控制器）

| 项 | Windows | Linux |
| :--- | :--- | :--- |
| 入口 | `\\.\OpenRevoAcpi` 驱动 + `IOCTL_ECREAD/ECWRITE` | `/sys/kernel/debug/ec/ec0/io`（`ec_sys`） |
| 加载 | 安装 `.sys` 驱动 | `modprobe ec_sys write_support=1` |
| 地址 | 16 位扩展地址（如 `0x0740`） | 见 §2.2 |
| 批量 | `wmi_write_ec_batch` | 逐字节 `pwrite`（内核串行化，安全） |

**为什么保留 EC 通道？** 功耗墙、风扇表、RGB 原始寄存器、Win 键锁等能力，
Linux 内核并没有统一抽象，只有 EC 是通用底层。上游的 `ec_registry.json`
（机型寄存器表）因此在 Linux 上**依然有效**——这也是移植的最大资产。

### 2.2 EC 扩展地址与 bank 映射（关键）

`ec_sys` 只暴露 **256 字节**（`0x00..0xFF`），而上游寄存器表大量使用
`>= 0x100` 的「扩展地址」，例如：

```
ADDR_PROJECT_ID  = 1856 = 0x0740
ADDR_PL1_LOW     = 1923 = 0x0783
ADDR_RAMFAN_CPU_DUTY_BASE = 3840 = 0x0F00
```

这类地址需要机型的 **bank 选择寄存器**：

```
bank   = (addr >> 8) & 0xFF
offset = addr & 0xFF
先写 bank_reg <- bank，再读写 offset
```

由于 bank 寄存器位置**因模具而异**（不同 ITE 芯片/固件），默认**关闭**，避免盲写。
启用方式：

```bash
OPENREVO_EC_BANK_REG=0x?? open-revo
```

未配置时，`EcDev::read/write` 对扩展地址直接返回 `None/false`，
命令层自动降级到 sysfs / platform_profile / RAPL，**绝不乱写未知寄存器**。

> 如何找 bank 寄存器：在 Windows 下用 RW-Everything 对比上游驱动的读写日志，
> 或参考同方同代模具的 DSDT（`\_SB.PCI0.LPCB.EC0` 的 `ECRB/ECWB` 方法）。

### 2.3 功耗模式

优先级从高到低，任一成功即返回：

1. `powerprofilesctl set {power-saver|balanced|performance}` —— 普通用户可用的 D-Bus 通道；
2. `/sys/firmware/acpi/platform_profile` 写入 `low-power/balanced/performance`；
3. EC `ADDR_MODE_INDEX`（需 ec_sys + 机型适配）。

映射：模式 1→低功耗，2→均衡，3/4→性能。

### 2.4 CPU 功耗墙

| 上游 | 本移植 |
| :--- | :--- |
| EC `ADDR_PL1_LOW/HIGH`、`ADDR_PL2_*` | **Intel**：RAPL `constraint_0/1_power_limit_uw`；**AMD**：`ryzenadj`（SMU） |

这里有个必须说清的坑：**AMD 在 Linux 上不提供可写 RAPL**。
`/sys/class/powercap/intel-rapl:*` 在 AMD 机器上根本不存在，所以只写 RAPL 的实现在
AMD 笔记本上 100% 失效——而 `get_model_capabilities` 又会报 `cpu_tuning_type: "amd_smu"`，
UI 于是显示「可用」，用户点了才报错。

正确做法（`tuning.rs::cpu_power_write`）：

- `sysfs::is_amd()` → 调 `ryzenadj`：
  `--stapm-limit` / `--slow-limit` = PL1，`--fast-limit` = PL2（单位毫瓦，需 ×1000）
- 否则 → 写 RAPL `constraint_0/1_power_limit_uw`（单位微瓦，需 ×1_000_000）

`ryzenadj` 依赖 `ryzen_smu` 内核模块，装不上时命令层给出可操作的报错，
不会静默失败。安装脚本会检测 AMD CPU 并尝试自动安装。

RAPL 写入需要 root；`open-revo-ec-perms.service` 已把
`/sys/class/powercap/*rapl*/constraint_*_power_limit_uw` 组权限放行。

> GPU 功耗上限（`nvidia-smi -pl`）**始终需要 root**，NVIDIA 不提供用户态授权通道。

### 2.5 风扇

- **读取**：遍历 `/sys/class/hwmon/hwmon*/fan*_input`，取前两路作为 CPU/GPU 风扇。
- **强冷（Fan Boost）**：优先 EC `ADDR_FAN_BOOST_CLAMP` / `ADDR_TURBO_TRIGGER`；
  否则把 hwmon `pwm1` 拉满。
- **自定义曲线**：写入 EC RAM 风扇表（RamFan1p5），详见 §2.5.1。

#### 2.5.1 EC RAM 风扇表（`hal/fan.rs`）

同方模具的「自定义风扇曲线」不是简单写几个占空比，而是一张 **96 字节的六段表**
加一套锁存时序，位于扩展地址 `0x0F00`：

| 区域 | 地址 | 长度 | 说明 |
| :--- | :--- | :--- | :--- |
| CPU UpT | `0x0F00` | 16 | 升档温度阈值（°C），`255` = 表结束 |
| CPU DownT | `0x0F10` | 16 | 降档温度阈值，**必须 < UpT**（迟滞） |
| CPU Duty | `0x0F20` | 16 | 占空比，单位 **0.5%**（`200` = 100%） |
| GPU UpT | `0x0F30` | 16 | — |
| GPU DownT | `0x0F40` | 16 | — |
| GPU Duty | `0x0F50` | 13 | 只写 13 字节 |
| GPU MaxT1/T2 | `0x0F5D/F5E` | 各 1 | 同步为 `GPU Duty[15]` |
| Table Ctrl | `0x0F5F` | 1 | **绝不能写 0** |

下发时序（顺序不可交换）：

```
A. 预锁存脉冲   LATCH(0x7C6) = 0x04 → 0x00
B. 声明 AP 活跃  AP_OEM(0x741) |= 0x81
C. 顺序写 70 字节（6 段表）
D. 同步 MaxT1/T2 与 TABLE_CTRL（= max(GPU Duty[15], 160)）
E. 提交锁存     LATCH(0x7C6) = 0x04
F. 触发同步     TRIGGER(0x767) = (cur & 0x10) | 0x20
```

**三条会导致硬件异常的红线**（上游逆向结论，已在 `fan::validate` 中强制）：

1. `Step 0` 温度与占空比必须为 `0`（0 RPM 待机档）；
2. 温度阈值不能全为 0，否则 EC 认为任何温度都超过 Step 15 → **风扇 100% 锁死**；
3. `TABLE_CTRL` 绝不能写 `0`，否则 EC 看门狗复位 → **双风扇 5000+ RPM 锁死**。

另外 `DownT >= UpT` 会让迟滞失效，风扇转速剧烈震荡（hunting）。

**老模具保护**：10/20 系显卡（Legacy Pascal/Turing）由 EC 固件自带曲线，
写入 RAM 表会破坏其风扇状态机 —— `fan::is_legacy_gpu()` 会直接拒绝。

**Linux 上的唯一障碍**：`0x0F00` 是扩展地址，`ec_sys` 只能看 256 字节。
必须先找到机型的 bank 选择寄存器（见 §2.2），否则 `table_accessible()` 返回 false，
命令会返回明确错误而**不会盲写**。

诊断命令 `get_fan_table_status` 会返回：EC 是否可读写、bank 是否配置、
表是否可访问、是否老模具、以及当前表快照。

### 2.6 键盘 RGB

键盘灯有**两条完全不同的通道**，按机型走其中一条，不能只实现一条：

#### 2.6.1 hidraw 直连（`hal/rgb.rs`）

- 识别：`/sys/class/hidraw/*/device/uevent` 中 `HID_ID` 含 `048D:6004` / `048D:CE00`。
- 写入：8 字节 HID report（`write()` 到 `/dev/hidrawN`）。
- 已实现：初始化序列、单区颜色、亮度、方向、速度、四分区包。
- **实验性**：8291 的模式编号/zone 数在不同模具上有差异。若效果异常，
  调整 `hal/rgb.rs` 中的包常量即可，无需改其他层。
- 逐键 60FPS 流式（上游 BetterRGB）在 Linux 版为实验特性：Rhai 脚本引擎未移植，
  脚本会被保存但不执行。

#### 2.6.2 EC 寄存器通道（`hal/ec_rgb.rs`）

**机械革命 / 同方多数模具没有 hidraw 灯控设备**，灯控直接挂在 EC 上。
机型库的 `lighting.backend = "EC"` 就是在说这件事（蛟龙 X6xR55xK-B2 即如此）。
只实现 hidraw 会让灯效功能在这类机器上整块失效。

写入时序照搬上游 `openrevo-core/src/driver/lighting/mod.rs` 的实机验证实现：

| 寄存器 | 地址 | 作用 |
| :--- | :--- | :--- |
| `ADDR_BACKLIGHT_WHITE` | `0x78C` | bit1=0 开背光供电、bit0=0 走全彩；高 4 位是亮度档（1→0x30 / 2→0x50 / 3→0x70 / 其余→0x90） |
| `ADDR_TRIGGER_BYTE` | `0x767` | bit5(`0x20`) = 锁存刷新；bit7(`0x80`) = 彩虹标志 |
| `ADDR_RGB_RED/GREEN/BLUE` | `0x769/0x76A/0x76B` | **取值 0..50，不是 0..255** |
| `ADDR_RGB_CONTROL` | `0x7C5` | 低 3 位是单色呼吸锁，非 0 会锁住蓝色，需 `& 0xF8` 清掉 |

细节：

- 纯白 `#FFFFFF` 要用官方特调 `(50, 40, 40)`，直接按比例缩放出不来白。
- 彩虹模式必须先写基准种子色，否则部分 EC 因 RGB=0 彻底黑灯。
- 关灯要保留 `0x10` 基底使能位：`(cur & 0x0D) | 0x12`。

路由逻辑在 `commands/lighting.rs::apply_keyboard_lighting`：
有 hidraw 设备走 §2.6.1，否则走 §2.6.2。

### 2.6.3 机型库（`hal/modeldb.rs`）

`config/models.json` 是上游发行版的机型数据库（30 个模具），编译期 `include_str!` 嵌入。
用户可放一份到 `~/.config/open-revo/models.json` 覆盖（优先加载）。

它提供的是**探测不出来的事实**：

| 字段 | 用途 |
| :--- | :--- |
| `factory_specs.{office,balanced,turbo}.pl1` | 真实出厂瓦数（本机 45 / 75 / 145，此前被硬编码成 45 / 75 / 130） |
| `keyboard_type` | `SingleZone` / `FourZone`，决定灯效面板显示 |
| `lighting.backend` | `EC` / `HID`，决定灯控走哪条通道 |
| `gpu_mux.modes_supported` | 固件层支持的 MUX 模式（**不代表 Linux 能切**） |
| `has_water_cooler` | 是否有水冷接口 |
| `temp_levels` / `fan_control_respective` | 风扇档位数 / CPU-GPU 是否独立 |

匹配顺序：DMI `product_name` 完全匹配 → 互相包含 → `mine: true` 条目。

### 2.7 GPU

- 遥测：`nvidia-smi --query-gpu=...`（1.2s 缓存，避免频繁 fork）。
- 功耗上限：`nvidia-smi -pl N`。
- 核心/显存超频：`nvidia-settings`（X11）或 NVML 写接口，本版未启用。

#### 2.7.1 MUX 切换（`hal/gpumux.rs`）

上游通过 WMI/ACPI 直接写 EC 的 MUX 状态位，Linux 无此通道，改为适配用户态工具：

| 工具 | 命令 | 模式名 | 是否真 MUX |
| :--- | :--- | :--- | :--- |
| `supergfxctl` | `supergfxctl -m <mode>` | `Integrated` / `Hybrid` / `AsusMuxDgpu` | ✅ 是 |
| `envycontrol` | `envycontrol -s <mode>` | `integrated` / `hybrid` / `nvidia` | ❌ 仅 PRIME |

映射关系（应用层口径 `dgpu/hybrid/igpu`）：

- `supergfxctl`：`igpu→Integrated`、`hybrid→Hybrid`、`dgpu→AsusMuxDgpu`（缺失即报错，不静默降级）
- `envycontrol`：`igpu→integrated`、`hybrid→hybrid`、`dgpu→nvidia`

能力探测不再用「有独显就算支持」，而是解析 `supergfxctl -S` 的真实输出；
`get_gpu_mode_info` 的 `capabilities.supports_*` 与 `reason_igpu_unsupported`
由此派生，前端卡片置灰逻辑才能给出正确原因。

`supergfxd` 守护进程未启动时 `supergfxctl -m` 会报 D-Bus 连接失败，
`set_mode()` 会识别该错误并追加 `systemctl enable --now supergfxd.service` 提示。

重启策略：`set_gpu_mode(mode, restart)` 的 `restart=true` 时执行 `sync` + `systemctl reboot`；
被 polkit 拒绝则返回错误（模式已写入，提示手动重启），不谎报成功。
`supports_hotswitch` 恒为 `false` —— MUX 是固件级开关，不存在热切换。

安装：`scripts/install-gpu-mux.sh` 三级回退（官方仓库 → AUR helper → 手动指引），
`install-arch.sh` 默认调用；PKGBUILD 中因 `supergfxctl` 属 AUR，只能列 `optdepends`，
脚本随包安装到 `/usr/lib/open-revo/install-gpu-mux.sh` 并在 `post_install` 中提示。

### 2.8 显示

- 亮度：`/sys/class/backlight/*/brightness`（优先 intel_backlight/amdgpu）。
- 刷新率 / 旋转：`xrandr`（X11）。Wayland 下返回明确错误。
- 色温/增益：记录预设，尽力通过 `xrandr --gamma` 近似。
- `platform_profile` 不在任何 udev 设备子系统下（无 uevent），
  改权限只能靠 `open-revo-ec-perms.service` 开机 chgrp/chmod，
  `99-open-revo.rules` 里不写这条（写了也不会触发）。

### 2.8.1 遥测推送（`hardware-state-updated`）

前端 `listen('hardware-state-updated')` 做实时刷新，而 `App.tsx` 另有 10s 轮询兜底。
Windows 版由驱动回调触发推送；Linux 没有事件源，改为 `lib.rs` 里一个 2s 间隔的
后台线程调用 `build_hardware_state` 后 `emit`。GPU 遥测本身有 1.2s 缓存，
不会每次推送都 fork `nvidia-smi`。

### 2.9 全局热键

Windows 用 `WH_KEYBOARD_LL` 全局钩子；Linux 用 **evdev 直接读**
`/dev/input/event*`，解析 24 字节 `input_event`：

```c
struct input_event { struct timeval time; __u16 type; __u16 code; __s32 value; }
```

默认监听 `KEY_F13..F16`、`KEY_PROG1..3`，命中后广播 `shortcut-triggered` 事件。
需要用户在 `input` 组或 udev `uaccess`。

### 2.10 自启动 / 托盘 / 单实例

| 项 | 实现 |
| :--- | :--- |
| 自启动 | 写 `~/.config/autostart/open-revo.desktop` |
| 托盘 | Tauri `tray-icon`（依赖 libayatana-appindicator） |
| 单实例 | `/tmp/open-revo.lock` + `flock(LOCK_EX\|LOCK_NB)` |
| 配置 | `~/.config/open-revo/config.json` |
| 数据 | `~/.local/share/open-revo/`（日志、灯效脚本、预设、诊断） |
| 用户服务 | 安装到 `/usr/lib/systemd/user/open-revo.service`（systemd 只搜这个目录，`/usr/local/lib/systemd/user` 不在搜索路径里），`ExecStart` 由安装脚本改写为实际前缀 |

> 单实例锁与 `hal/hotkeys.rs` 的 evdev ioctl 用到 `std::os::unix` 与 `libc`，
> 因此 **只能在 Linux 目标上编译**，不支持在 Windows 上 `cargo check`
> （校验时需临时把这两处打桩）。

### 2.11 提权通道（`hal/elevate.rs`）

需要 root 的写操作（目前只有 GPU 功耗上限 `nvidia-smi -pl`）统一走这个模块。

**为什么不用 pkexec**：polkit 的图形授权框不显示将要执行的命令，用户是在"盲授权"。
这里改为**自己拉起一个终端窗口**，把命令原样打印出来，用户确认后再输密码 ——
全程只有程序创建的那一个窗口，不借用用户已开的终端。

三条路径（按优先级）：

| 情况 | 行为 |
| :--- | :--- |
| 进程已是 root | 直接执行，无提示 |
| 配了免密 sudo（`sudo -n true` 成功） | `sudo -n` 直接执行，无提示 |
| 都没有 | 拉起终端 → 打印命令 → `Y/n` 确认 → `sudo` **在该终端内**提示密码 → 执行 → 停留 2 秒关闭 |

**关键设计：延迟 + 合并。**
GPU 功耗上限的调节走 `apply_live_custom_tweak`，而前端是**拖动时每 150ms 防抖调用一次**。
若每次调用都弹终端，拖一下滑杆会炸出几十个窗口。所以：

- 目标值先写进 `static PENDING_WATTS`
- 起一个 1.2 秒的定时线程（`static SCHEDULED: AtomicBool` 保证全局只有一个）
- 到点后取**最新**值弹一次窗口

用户拖完松手 1.2 秒后，只出现一个窗口，带的是最终值。

**执行后校验**：命令跑完再读一次 `nvidia-smi --query-gpu=power.limit`，
允许 ±1W 取整误差；不一致就明确报"可能被固件限制"，不谎报成功。

**终端适配**：按 `ptyxis → kgx → foot → alacritty → kitty → konsole → gnome-terminal
→ xfce4-terminal → terminator → tilix → urxvt → xterm` 的顺序找第一个存在的，
各自匹配 `--` / `-e` / `-x` / 直接接命令 四种参数约定；
可用 `OPENREVO_TERMINAL` 覆盖。脚本写成临时文件后以 `sh <路径>` 执行，
**不依赖可执行位**（从而避开 Unix 专属的 `chmod` API，保持可跨平台编译）。

**语义提醒**：`set_power_limit` 在提权路径上返回 `Err`，含义是"本次调用没有当场完成"，
而不是失败 —— 真正的结果由前端 2 秒轮询自然反映。`apply_live_custom_tweak`
会把这条错误优先透出（否则会被"RAPL 均不可写"的通用文案盖掉）。

**已知代价**：`sudo` 的时间戳按 tty 记，所以**每次调节都要重新授权**。
频繁调节的用户可以加一条作用域很窄的 sudoers 规则（见 README FAQ）。

---

## 3. 未实现 / 明确不支持

| 功能 | 原因 |
| :--- | :--- |
| BIOS 高级菜单 / NVRAM 直写 | 直接改 UEFI 变量极易变砖，Linux 版不提供 |
| 宝龙达 WMI 邮箱（`BldWmiMailbox`） | WMI 是 Windows 专有；其寄存器地址 >0xFFFF，ec_sys 无法覆盖 |
| MiniLED 局域控光 | 厂商私有 ACPI 方法，无公开文档 |
| 屏幕 ICC 校色 | 建议用 colord / gnome-color-manager |
| 水冷机 GATT 指令 | 需要具体机型的 service/characteristic UUID |
| 应用内自动更新 | Arch 由 pacman/AUR 管理，自更新会破坏包一致性 |
| 逐键 BetterRGB 脚本 | Rhai 引擎与空间投影算法未移植 |

上述能力对应命令均**保留且返回结构化错误**，前端会以提示形式展示，不会崩溃。

---

## 4. 机型适配指南（贡献 PR）

1. 确认机型走同方 EC：
   ```bash
   sudo dmidecode -s baseboard-product-name
   grep -i "ec0" /proc/acpi/... # 或看 dmesg | grep -i ec
   ```
2. 打开 EC 读权限后，用内置诊断导出当前寄存器快照：
   ```
   设置 → 系统 → 导出诊断报告 → ~/.local/share/open-revo/diagnostic.json
   ```
3. 用 `raw_ec_read` 命令（或 `dev/ec_probe` 思路）对比已知值：
   - 电池阈值：切换 60/80/100 观察哪个寄存器变化；
   - 风扇：强冷前后对比 RPM 寄存器；
   - 功耗模式：三种模式各读一遍 PL 寄存器。
4. 找到 bank 寄存器后，把 `OPENREVO_EC_BANK_REG` 与实测偏移写进
   `src-tauri/config/ec_registry.json`，向上游提交 PR（上游同样受益）。

---

## 5. 已知风险

- **EC 写入是物理操作**。写错寄存器可能导致风扇失控、无法充电、甚至不开机。
  本移植因此默认关闭扩展地址写入，所有写操作前都有 `available()/writable()` 检查。
- **RAPL 与 EC 同时控制功耗墙可能冲突**。建议只用一条通道（默认 RAPL）。
- **hidraw 灯控包格式因模具而异**。错误的包通常只是灯效异常，不会损坏硬件，
  但仍建议先在低亮度下测试。

---

## 6. 与上游的差异清单（代码级）

| 上游文件 | 本移植 | 说明 |
| :--- | :--- | :--- |
| `crates/openrevo-core/*`（约 3MB） | `src/hal/*`（约 1.2k 行） | 仅保留 Linux 可达路径 |
| `src/commands/*`（237 命令） | `src/commands/*`（同名 200+） | 参数/返回契约一致 |
| `driver/wmi_ec.rs` | `hal/ec.rs` + `hal/registry.rs` | 驱动 IOCTL → ec_sys |
| `driver/ite_lighting.rs`（7.6 万行） | `hal/rgb.rs` | 仅保留单区/四区子集 |
| `driver/ble_cooler.rs`（8.4 万行） | `hal/cooler.rs` | 扫描 + 遥测骨架 |
| `driver/nvapi.rs` / `nvml.rs` | `hal/gpu.rs` | nvidia-smi |
| `system/shortcuts`（Win32 钩子） | `hal/hotkeys.rs` | evdev |
| `system/autostart.rs`（注册表） | `hal/autostart.rs` | XDG |
| `system/osd_window.rs`（独立进程） | `commands/system.rs` 事件广播 | 简化为事件 |
| `src-tauri/crates/openrevo-main/ui/assets/sponsor/*` | `src/assets/sponsor/*` | 上游把二维码挪到 Slint/React 共享目录；本移植只有 React 一套 UI，保留在 `src/assets/` 下更简单 |
| `latest.json` / `preview.json`（更新清单） | 不引入 | 本移植走 AUR / 包管理器分发，内置更新器是刻意的空实现（`check_for_updates_cmd` 恒返回 `has_update: false`），避免覆盖 pacman 管理的文件 |

---

## 7. 构建依赖

```
rust (stable)  nodejs  pnpm
gtk3  webkit2gtk-4.1  libayatana-appindicator  librsvg  libxcb
```

运行期可选：`power-profiles-daemon`、`bluez-utils`、`xorg-xrandr`、`xset`、
`wl-clipboard`/`xclip`。

运行期「强烈建议」（由 `scripts/install-gpu-mux.sh` 自动安装）：
`supergfxctl` + `supergfxd.service`（真 MUX 切换）、`envycontrol`（备选，仅 PRIME）。
二者在 Arch 均属 AUR，因此 PKGBUILD 只列为 `optdepends`，不阻断 `makepkg`。

---

## 8. 如何同步上游更新

上游在 `dev` 分支持续迭代。同步流程如下（本移植按此做过一次，见 CHANGELOG 记录）。

### 1) 拉取并看清范围

```bash
cd ~/Documents/GitHub/open-revo        # 上游克隆（fork）
git fetch origin
git log --oneline <基线commit>..origin/dev        # 有哪些新提交
git diff --stat  <基线commit>..origin/dev         # 改了哪些文件
```

### 2) 按类型分流

| 改动位置 | 处理方式 |
| :--- | :--- |
| `src/**`（React 前端） | **可以直接搬**，本移植未改动前端 |
| `src-tauri/config/*.json` | 可以直接搬（寄存器表 / 机型库） |
| `crates/**`（Rust 后端） | **不能直接搬**，需按 §2 的映射表重写为 Linux 实现 |
| `README*` / `CHANGELOG` | 不搬（本移植有自己的文档） |
| `latest.json` / `preview.json` | 不搬（见 §6 差异清单） |
| `*.slint`（Slint UI） | 不搬（本移植用 React） |

### 3) 前端改动落地

```bash
# 逐文件确认差异后再覆盖，不要整目录 cp
git diff <基线commit>..origin/dev -- src/components/SomeView.tsx
cp <上游>/src/components/SomeView.tsx src/components/
```

注意上游可能把资源文件挪了位置（例如二维码从 `src/assets/` 挪到
`crates/openrevo-main/ui/assets/`）。**本移植不跟随这类目录重构** ——
保持 `src/assets/` 下的扁平结构，只取内容，见 §6。

### 4) 验证（缺一不可）

```bash
npx tsc --noEmit            # 前端类型
npx vite build              # 前端打包（能抓出资源路径错误）

# 只有改了 Rust 才需要
cd src-tauri && cargo check --all-targets --features custom-protocol
```

### 5) 更新基线记录

同步完成后，把 README「📦 源码来源」表里的**基线提交**改成新的 commit，
并在提交信息里写明同步到哪个版本，方便以后追溯。

```bash
git log -1 --format=%H origin/dev    # 新基线
```
