# 实机核查报告：机械革命 蛟龙 X6xR55xK-B2

> 本文不是「设计文档」，而是拿**真实机器的实测数据**逐条核对移植版每个功能是否可行。
>
> 核查依据（全部来自本机）：
> 1. 官方控制台 `open-revo-v0.9.8-beta2` 二进制（Slint 重写版，25 MB）
> 2. 它在本机留下的运行数据：`%APPDATA%\OpenRevo\{models.json, config.json, boot.log}`
> 3. 社区插件 `ec-config` 的 EC 映射表（`ec-schema.js`，标注为 Ghidra 反编译 + 实机双重确认）
> 4. 上游源码仓库 `open-revo`（Tauri + React 版）
> 5. 本项目 Linux 移植版源码

---

## 1. 硬件基线（本机实测）

| 项 | 值 |
| :--- | :--- |
| 厂商 / 型号 | MECHREVO / `JIAOLONG Series` |
| 主板 | `JIAOLONG Series-X6xR55xK-B2` |
| BIOS | `N.1.49MRO58` |
| CPU | AMD Ryzen 9 8945HX（Zen4，16C/32T） |
| 独显 | NVIDIA GeForce RTX 5070 Laptop GPU（8151 MB） |
| 核显 | AMD Radeon 610M |
| 机型库 project_id | `26`，bios_project_id `TRX1` |

**这一条决定了后面所有结论**：这是 **AMD + NVIDIA** 平台，不是 Intel。任何依赖 Intel RAPL、
Intel 核显的路径在这里天然失效。

---

## 2. 机型档案（`models.json` 中 `mine: true` 的条目）

| 项 | 值 | 说明 |
| :--- | :--- | :--- |
| office 档 | PL1/PL2/PL4 = **45/45/45 W**，温度墙 95 ℃ | |
| balanced 档 | **75/85/85 W**，95 ℃ | |
| turbo 档 | **145/145/174 W**，97 ℃ | |
| 默认 PL | 75 / 85 / 145 | |
| 基础 TGP / 最大 DB | 150 W / 25 W | |
| 风扇最大占空比 | 100% | EC 表 `max_duty` 分别为 110/160/180（0.5% 单位 → 55/80/90%） |
| 风扇温度档位 | **6** | 16 槽中实际使用 6~9 档，其余填 `255` |
| CPU/GPU 风扇独立控制 | **false** | 共用一张表 |
| 水冷 | **不支持** | |
| 键盘 | **SingleZone**，灯控后端 **EC** | 不是 hidraw！ |
| MUX 支持模式 | **dynamic / discrete / integrated** | 固件层三模，`forbid_igpu_only: false` |

风扇表实测样例（office 档，注意 `255` 是终止哨兵）：

```
cpu_upt   = [0,55,57,59,61,63,65,67,69,255,255,255,255,255,255,255]
cpu_downt = [48,58,60,62,64,66,68,70,255,255,255,255,255,255,255,255]
cpu_duty  = [0,60,60,60,60,70,70,90,110,110,...,110]   // 0.5% 单位
max_duty  = 110
```

---

## 3. EC 通道核查

### 3.1 两套地址表的关系

本机存在**两套**互不相同的 EC 地址视图，必须分清：

| 来源 | 地址范围 | 内容 |
| :--- | :--- | :--- |
| 上游 `ec_registry.json`（本项目内置） | `0x045B ~ 0x0F5F` | 功耗模式、PL、风扇表、灯条、电池门控…（100 项） |
| 社区 `ec-config` 插件 | `0xD00 ~ 0xD8F` + `0x770` | 机型标识、灯效支持位、适配器功率、音频、DDS… |

两者**不是同一块区域**，是 EC RAM 的不同分段。插件那套是「出厂配置区」，
注册表那套是「运行时控制区」。所以两边都要有，不冲突。

### 3.2 已确认的灯效寄存器（关键）

```
ADDR_BACKLIGHT_WHITE  0x78C   背光供电 + 亮度档（高 4 位）
ADDR_TRIGGER_BYTE     0x767   锁存位 bit5=0x20，彩虹位 bit7=0x80
ADDR_RGB_RED/GREEN/BLUE 0x769/0x76A/0x76B   取值 0..50（不是 0..255）
ADDR_RGB_CONTROL      0x7C5   == 注册表里的 ADDR_FAN_ISOLATED（同字节复用）
```

### 3.3 一个必须避开的地雷

注册表里 `ADDR_BATTERY_PLATFORM_OVERRIDE = 0x0770`，
而插件把 **`0x770` 当作 14 字节 EC ROM ID 的起点**。

一旦往 0x770 写电池平台覆盖值，**可能直接改坏 ROM ID**。
已核查：本项目代码**从未读写 0x770**（`grep ADDR_BATTERY_PLATFORM_OVERRIDE` 无结果），
这条路径目前是安全的。后续若有人要启用它，必须先实测确认 ROM ID 位置。

### 3.4 扩展地址（≥0x100）的限制

`ec_sys` 只暴露 256 字节窗口（`0x00~0xFF`）。风扇表在 `0x0F00`，超出窗口，
必须靠机型的 **bank 选择寄存器** 映射：

```
bank = addr >> 8 , offset = addr & 0xFF
```

本项目默认关闭扩展地址（`OPENREVO_EC_BANK_REG` 未设置时一律拒绝写入），
这是安全设计，但也意味着**风扇曲线在本机默认不可用**。

---

## 4. 逐功能可行性结论

图例：✅ 可行 ｜ ⚠️ 有条件 ｜ ❌ 本机不适用 / 不可行

| 功能 | 结论 | 依据与 Linux 实现路径 |
| :--- | :--- | :--- |
| 实时遥测（温度/频率/风扇） | ✅ | `k10temp` 出 CPU 温度、`amdgpu` 出核显、`nvidia-smi` 出独显、`hwmon` 出风扇 RPM。**需装 `nvidia-open` 驱动**，否则独显遥测全空 |
| CPU 功耗墙 PL1/PL2 | ✅ 已修 | 原本只走 `intel-rapl`，**本机 AMD 根本没有这个节点**。已新增 `ryzenadj` 通道（`--stapm/--slow/--fast`），并同步进安装脚本 |
| 功耗模式切换 | ✅ | `platform_profile`（内核 6.3+ 对 AMD 笔记本支持良好）或 `power-profiles-daemon` |
| 风扇转速 / 曲线 | ⚠️ | 读转速走 `hwmon` 没问题；**写曲线要 `0x0F00` 扩展地址**，本机未测出 bank 寄存器 → 默认不可用。见 §5 的探测方法 |
| 键盘 RGB（单区） | ✅ 已修 | 本机 `lighting.backend = "EC"`，**没有 hidraw 灯控设备**。原实现只做 hidraw → 灯效整块失效。已补 `hal/ec_rgb.rs`，时序照搬上游实机验证代码 |
| 四分区 / 逐键灯效 | ❌ | 机型库明确 `keyboard_type = SingleZone`，硬件不具备 |
| 灯条 / Logo / 转轴氛围灯 | ❌ | 机型库 `has_coastline/has_logo/has_air_vent` 全为 false |
| 电池充电阈值 | ⚠️ | 走 sysfs `charge_control_end_threshold`。同方模具通常暴露该节点，但需实机确认节点名（部分机型只有 `charge_stop_threshold`） |
| 屏幕亮度 / 刷新率 | ✅ | `backlight` + `xrandr`（X11）；Wayland 下刷新率不可用 |
| GPU 功耗上限 | ⚠️ | `nvidia-smi -pl`，**需要 root**，普通用户必失败（NVIDIA 不提供用户态授权通道） |
| GPU 核心/显存超频 | ❌ | 本版未实现（需 NVML 写接口，且 50 系风险高） |
| 显卡 MUX 切换 | ⚠️ 双后端 | 固件支持三模（dynamic/discrete/integrated），但 **Linux 无工具能切真 MUX**。已提供两条路径：`supergfxctl`（真 MUX，仅 ASUS 系有效）/ `envycontrol`（PRIME 主 GPU，需 root，走 pkexec）。可用 `set_gpu_mux_backend` 选择，`auto` 顺序为 supergfxctl → envycontrol |
| 外置水冷机 | ❌ | 机型库 `has_water_cooler = false`，硬件不具备 |
| 全局热键 | ✅ | evdev 直读 `/dev/input/event*`，需 `input` 组或 udev `uaccess` |
| 插件系统 | ✅ | 目录扫描 + iframe 承载，与上游同构 |
| BIOS 高级菜单 / NVRAM | ❌ | 明确不实现（直写 NVRAM 风险过高） |
| MiniLED 局域控光 | ❌ | 本机无此硬件，且需厂商私有 ACPI |
| ICC 校色 | ❌ | 未接入，建议用 `colord` |

---

### 4.1 显卡切换的两条路径（本轮新增）

Windows 版直接写 EC 的 MUX 状态位，Linux 没这条通道。本项目因此实现**两个可切换的后端**：

| 后端 | 命令 | 模式 | 真 MUX | 权限 | 本机是否有效 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `supergfxctl` | `-m <mode>` | `Integrated`/`Hybrid`/`AsusMuxDgpu` | ✅ | polkit + `supergfxd` | ❌ 只认 ASUS 系固件 |
| `envycontrol` | `-s <mode>` | `integrated`/`hybrid`/`nvidia` | ❌ | **root**（pkexec） | ✅ 可改 PRIME 主 GPU |

选择方式（优先级从高到低）：

```bash
OPENREVO_GPU_BACKEND=envycontrol open-revo      # 环境变量
# ~/.config/open-revo/config.json: "gpu_mux_backend": "envycontrol"
invoke('set_gpu_mux_backend', { backend: 'envycontrol' })   # 应用内命令
```

`auto` 顺序为 `supergfxctl` → `envycontrol`，所以本机不需要手动指定就会落到 envycontrol。
**指定了但没装会报错而不是静默换人**，避免"以为切了 A 实际走了 B"。

`envycontrol -s nvidia` 的语义要理解准确：它让 NVIDIA 成为 PRIME 主 GPU（渲染全部走独显），
**但输出通路仍由固件 MUX 决定**。所以它比默认 hybrid 更接近"独显直连"的体验，
却不是真正的 MUX 切换 —— 真正的 MUX 只能进 BIOS 改。

---

## 5. 风扇曲线（EC 表）在本机的实测方法

目标：找出本机型的 **bank 选择寄存器**，让 `0x0F00` 能被访问。

```bash
# 1) 打开 ec_sys 写支持
sudo modprobe ec_sys write_support=1

# 2) 逐个候选偏移试探：先记录原值，写 bank 号，再读 0x00~0x10 看是否变成温度序列
#    合理结果形如 0,55,57,59,61,63,65,67,69（升序、含 255 哨兵）
sudo ./scripts/ec-dump.sh          # 只读快照，先看基线
```

判定标准：切 bank 后 `0x00` 起出现**严格递增、末尾 255** 的序列，且与机型库
`fan_tables.office.cpu_upt` 吻合，即可确认该偏移就是 bank 寄存器。

确认后：

```bash
OPENREVO_EC_BANK_REG=0x?? open-revo
```

界面里 `get_fan_table_status` 的 `bank_configured / table_accessible` 会变成 true。

> ⚠️ 三个会导致硬件异常的坑（`hal/fan.rs::validate` 已强制拦截）：
> 1. Step0 温度必须为 0
> 2. 温度阈值不可全为 0（否则风扇 100% 锁死）
> 3. `TABLE_CTRL` 不可写 0（EC 看门狗 → 5000+ RPM 锁死）

---

## 6. 本次核查修复的问题

| # | 问题 | 影响 | 修复 |
| :--- | :--- | :--- | :--- |
| 1 | CPU 功耗墙只走 Intel RAPL | 本机 AMD 上**完全失效**，且 UI 还显示「可用」 | 新增 `ryzenadj` 通道 + 平台自适应 + 明确报错文案 |
| 2 | 灯控只实现 hidraw | 本机 `backend=EC`，**灯效整块失效** | 新增 `hal/ec_rgb.rs`，照搬上游实机时序；hidraw/EC 自适应路由 |
| 3 | 键盘类型写死 `SingleZoneRgb` | 能力上报与实际不符 | 改为读机型库 `keyboard_type`，env 变量仅作强制覆盖 |
| 4 | 出厂功耗值写死 45/75/130 | 本机 turbo 实际 145W，上报错误 | 引入 `hal/modeldb.rs`，从 `models.json` 取真实值 |
| 5 | `water_cooling` 恒 false | 巧合正确，但无依据 | 改为读机型库 |
| 6 | MUX 能力宣称「依赖外部工具即可」 | **误导**：Linux 上根本没有能切本机 MUX 的工具 | 文档与能力上报改为「固件支持 ≠ Linux 可切」 |
| 7 | **构建缺少 `custom-protocol` 特性** | **装出来的程序窗口全白，完全不可用** | Cargo.toml 补 `[features]`；PKGBUILD 与安装脚本加 `--features custom-protocol` |

---

## 6.2 第 7 条：一个只有真跑起来才能发现的致命问题

这是本轮最重要的发现，也是「静态检查全绿 ≠ 程序能用」的最好例证。

### 现象

按原来的 `PKGBUILD` / `install-arch.sh` 构建（`cargo build --release`，不带任何 feature），
产物能编译、进程能启动、窗口标题正常显示 `OpenRevo` —— 但**窗口里一片空白**，
前端一个 IPC 都不会发。

### 根因

`tauri-build` 用 `DEP_TAURI_DEV` 判断 dev / 生产模式：

```rust
// tauri-build-2.7.6/src/lib.rs:619
pub fn is_dev() -> bool {
  env::var_os("DEP_TAURI_DEV").expect(...) == "true"
}
```

而这个值来自 `tauri` crate 是否启用了 `custom-protocol` 特性。我们的 `Cargo.toml`
**既没声明这个 feature，构建命令也没传它**，于是整个应用被判定为 dev 模式：

- 前端资源**不嵌入二进制**
- 运行时去找 `devUrl`（`localhost:1420`）
- 没有 dev server → 空白页 → React 不挂载 → 没有 IPC

`tauri build`（CLI）会自动带上这个特性，所以走 CLI 不会踩；**直接用 cargo 才会**。

### 证据链

| 步骤 | 观察 |
| :--- | :--- |
| 加启动追踪 | `boot.log` 只有 `[APP_START]` + `[WINDOW_CREATED]`，**没有** `[FRONTEND_READY]` |
| 检查二进制 | 找不到任何前端资源文件名（`index-BQJgZfRT.js` 等） |
| 起本地 1420 服务器 | 程序**一次请求都没发** → 不是 devUrl 问题，是资源缺失 |
| 查 tauri-build 源码 | 定位到 `is_dev()` 依赖 `custom-protocol` 特性 |
| 补上特性重编 | 二进制 4.25 MB → **4.63 MB**（+374 KB，正是压缩后的前端产物），资源文件名出现 |
| 再运行 | `boot.log` 出现 `[FRONTEND_READY] 前端已挂载，IPC 可用，耗时 2654 ms` ✅ |

### 修复

```toml
# src-tauri/Cargo.toml
[features]
custom-protocol = ["tauri/custom-protocol"]
```

```bash
# PKGBUILD / install-arch.sh
cargo build --release --features custom-protocol --manifest-path src-tauri/Cargo.toml
```

### 顺带加的诊断能力

`boot.log` 现在记录三个阶段，能区分三类故障：

| 日志内容 | 含义 |
| :--- | :--- |
| 什么都没有 | 进程没起来 |
| 只有 `[APP_START]` / `[WINDOW_CREATED]` | 后端正常，前端没加载（八成是特性没开） |
| 三行齐全 | 完全正常，最后一行的耗时即前端启动时间 |

---

## 6.1 资源占用实测与优化

### 测量方法

在 Windows 上把同一份 Rust 源码（仅把 `flock` / evdev 两处 Unix 专有实现打桩）
编译成 release 二进制并实际运行，用进程树统计内存、按 5 秒间隔采样 CPU。
硬件相关命令会因 `/sys` 不存在而走降级路径，但**窗口、托盘、前端、遥测线程这套骨架完整**，
而这正是资源占用的大头。

### 实测结果

| 指标 | 数值 |
| :--- | ---: |
| 主进程工作集 | **28.5 MB** |
| 主进程私有内存 | 6.9 MB |
| 线程数 | 12 |
| WebView2 子进程 | 6 个 / 338.5 MB |
| 进程树合计 | **366.9 MB** |
| 空闲 CPU | ≈ 0%（6 次采样均值 0.007%） |
| 窗口创建 | ✅ 标题 `OpenRevo`，前端正常加载 |

产物大小：

| 项 | 大小 |
| :--- | ---: |
| release 二进制（strip 后） | 4.2 MB |
| 前端 JS | 668 KB（gzip 184 KB） |
| 前端 CSS | 68 KB（gzip 12 KB） |

> ⚠️ 这是 **Windows + WebView2** 的口径，Linux 用的是 WebKitGTK，数值会不同（通常更低）。
> 另外 `WorkingSetSize` 会把共享页重复计入每个进程，**实际独占内存低于 366 MB**。
> 官方 Slint 版没有 WebView，内存约 30–60 MB —— 这是「网页做界面」路线固有的代价。

### 优化：把每 2 秒的进程 fork 从 3 次降到不到 1 次

遥测推送每 2 秒跑一次 `build_hardware_state`，它原先会 fork 3 个外部进程：

| 调用 | 优化前 | 优化后 |
| :--- | :--- | :--- |
| `xrandr --version`（探活） | 每次 tick 都 fork | `OnceLock` 只探一次 → 0 |
| `xrandr --current`（取显示器） | 每次 tick 都 fork | 缓存 8 秒 → 每 4 tick 一次 |
| `nvidia-smi`（GPU 遥测） | TTL 1.2s < tick 2s，**每次都过期** | TTL 改 3s → 每 1.5 tick 一次 |
| `/sys/class/hidraw/*` 目录扫描 | 每次 tick 扫一遍 | 缓存 10 秒 |

合计：**约 90 次 fork/分钟 → 约 27 次/分钟（-69%）**，
sysfs 目录扫描从 30 次/分钟降到 6 次/分钟。

改动位置：

- `hal/display.rs`：`xrandr_available()` 用 `OnceLock`；`monitors()` 加 8 秒缓存；
  新增 `invalidate_monitors()`，切刷新率后立即失效（`switch_refresh_rate` /
  `set_display_monitor_refresh_rate` 已调用）
- `hal/rgb.rs`：`find_device()` 加 10 秒缓存
- `state.rs`：`gpu_cached()` TTL 1.2s → 3s

**这些路径在 Windows 上不存在，所以上面的 Windows 实测数字看不出差别** ——
省掉的是 Linux 上的 fork，必须到 Arch 上用 `strace -f -c` 或 `/proc/<pid>/stat` 复核。

### 已知但未改的两处

1. `hal/hotkeys.rs` 用 `sleep(30ms)` + 非阻塞读轮询，约 33 次/秒唤醒。
   CPU 占用可忽略，但会妨碍 CPU 进入深度空闲（影响续航）。正确做法是 `libc::poll()`
   阻塞等待；因为这段是 Linux 专有代码、无法在本机编译验证，暂不改，留作后续。
2. 前端有两个组件各自 `setInterval(fetchBrightness, 3000)`，若同时挂载会重复 IPC。
   属于上游共享代码，改动有 UI 回归风险，暂不动。

---

## 7. 仍需实机确认的项

以下几条**无法在 Windows 上验证**，必须在装好 Arch 后实测：

1. `charge_control_end_threshold` 节点是否存在于本机
2. `platform_profile` 是否暴露 `low-power/balanced/performance` 三档
3. `k10temp` 的 `Tctl` 读数是否合理（AMD 有 offset）
4. `ryzenadj` 是否能成功写入（依赖 `ryzen_smu` 模块）
5. EC 灯效写入后颜色是否正确（`0..50` 刻度的映射关系需目视校准）
6. bank 寄存器偏移（见 §5）
