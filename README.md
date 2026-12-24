<div align="center">

<img src="assets/icons/icon.png" width="96" height="96" alt="soarA 应用图标" />

# soarA

**Rust 行情与投资组合管理工具**

<sub>所有代码纯 `AI` 驱动，完全没有牛马味儿</sub>

<img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-0f766e" alt="macOS, Windows, and Linux" />
<img src="https://img.shields.io/badge/Rust-1.100-CE422B?logo=rust&logoColor=white" alt="Rust 1.100" />
<img src="https://img.shields.io/badge/UI-Ratatui%20%7C%20GPUI%20Kit-4B8BBE" alt="Ratatui and GPUI Kit" />
<img src="https://img.shields.io/badge/%E8%A1%8C%E6%83%85-%E9%80%9A%E8%BE%BE%E4%BF%A1-dc2626" alt="通达信行情" />
<img src="https://img.shields.io/badge/license-Non--Commercial-orange" alt="license" />

<br />

[下载安装](https://github.com/log2c/soarA/releases) · [开发说明](docs/rust-development.md) · [架构](docs/architecture.md) · [旧数据导入](docs/migration.md)

</div>

soarA 提供两种 UI 变体：Ratatui 终端版支持 macOS arm64、Windows x86_64 与 Linux x86_64；GPUI Kit 原生界面版支持 macOS arm64 与 Windows x86_64（不提供 Linux 包）。GPUI Kit 沿用 myStocks 的多窗口布局与操作，提供悬浮行情、大盘、设置、图表、悬停图表、成分股、更新窗口，以及系统托盘和全局热键。

设置中的 UI 项集中在当前版本的“悬浮窗样式”或“终端样式”页，页内按类目分组，互不显示另一种 UI 的专属选项。悬浮窗支持逐列列宽与顺序、透明度（默认 50%）、悬停阅读、鼠标穿透和隐私遮挡；阅读增强触发后完全不透明，进入和离开均有平滑过渡。全局快捷键设置采用实时录制输入：点击输入框后直接按下组合键即可保存，分组快捷键前缀点击后按下修饰键组合即可。 “启用大盘行情”设置已移除，大盘仍可通过托盘、热键或悬浮窗入口打开。

配置文件格式和存储位置沿用 soarA：配置保存在平台配置目录的 `config.toml`，自选和分组保存在 `~/.soarA/watchlist.yaml`；已有配置中的透明度数值保持不变。

## 界面预览

截图来自 macOS Terminal.app 中的真实运行结果，使用隔离演示目录与公开证券，行情数据会随交易日和接口响应变化。

### 行情首页

![soarA Ratatui 终端行情首页，含指数与公开演示自选](docs/screenshots/terminal-home.png)

### 分时图

以两行头部展示名称/代码/周期与合并后的最新价、涨跌（加粗并随涨跌着色），图中显示均价、昨收、持仓成本与盈亏、交易时间轴，以及按涨跌着色的成交量。

![soarA Ratatui 终端贵州茅台分时图与成交量](docs/screenshots/terminal-timeline.png)

### 日 K 图

默认使用实体蜡烛图，不显示均线；显示 OHLC、成本参考线、成交量与可缩放平移的历史区间，按 `a` 可快速开关均线（默认勾选 MA5/10/20）。

![soarA Ratatui 终端贵州茅台日 K 图、均线与成交量](docs/screenshots/terminal-daily.png)

### 大盘行情

显示涨跌趋势、涨跌停池、热门概念榜、完整 7×2 指数卡片与成分股入口。

![soarA Ratatui 终端大盘行情页面](docs/screenshots/terminal-market.png)

## 快捷操作

以下键盘快捷键与终端交互说明适用于 Ratatui 版；GPUI Kit 版使用独立原生窗口、窗口内按钮/输入控件、托盘菜单和全局热键完成相同业务操作。

- `F1`–`F10`（全平台默认）：行情、设置、市场、自选、分组、提醒、更新、同步、诊断、指数；可在“样式”中改用 `Alt+数字` 或 `Ctrl+Alt+数字`。
- 方向键或 `j`/`k` 选择，Enter 打开/编辑；图表用 `t`/`5`/`d`/`w`/`m` 切换分时、五日、日 K、周 K、月 K，`+`/`-` 缩放，K 线 `←/→` 移动选中标识、`Shift+←/→` 平移，`a` 开关均线（K 线默认不显示均线，默认勾选 MA5/10/20），`Esc`/`q` 返回上一页。
- 分时/五日图在持仓成本位于显示范围内时绘制成本线；蜡烛图显示范围内最高/最低价标记，顶部显示选中 K 线的开盘、收盘、涨跌额、涨跌幅（按涨跌着色），设置成本时右上角显示收益率或回本涨幅；5 日及日/周/月 K 的成交量图不显示 Y 轴数字。
- 首页普通数字键切换分组，底部分组行右侧显示当前时间；离开首页或大盘行情页面后再返回会还原之前的光标选择位置；首页按 `q` 不退出以避免误触，`Ctrl+Q`/`Ctrl+C` 退出。
- 首页按 `h` 开关“摸鱼伪装 / 简洁模式”；伪装只作用于首页，按住空格临时显示真实行情。聚焦光标静止约 3 秒后自动隐藏，键盘或鼠标操作后恢复。
- 支持鼠标点击：行情行（先选中再点打开分时）、分组、底部页面菜单、图表周期/均线/缩放按钮、大盘标签/列表/指数卡片、设置项与各类列表；滚轮可上下移动焦点。
- 设置“终端样式 → 界面样式 / 终端列表与显示”在同一页内按类目分组展示；“终端显示列与顺序”为单个按当前顺序排列的列表：`Space`/`Enter` 显示或隐藏列，`J`/`K`（或 `Shift+↑/↓`）调整顺序。
- 设置“自选与分组行为”提供“显示‘其它’分组”和“显示‘所有’分组”开关（默认均开启）：前者仅显示未归类到任何分组的对象，后者显示全部对象；开启后均排在普通分组之后。
- 自选管理顶部提供“添加股票”入口：Enter/`n`/`/` 进入添加模式，输入代码或名称后 Enter 搜索，↑/↓ 选择结果，Enter/`a` 添加，`Esc` 返回；已添加列表选中后 Enter/`e` 编辑成本（显示光标位置与当前状态，留空清除），`Delete`/`Backspace` 删除并弹出确认框（同时从所有分组移除），操作说明显示在“自选管理”下方。
- 分组页面按 `n` 新建、`x` 删除、`J`/`K`（或 `Shift+↑/↓`）调整普通分组顺序、`s` 保存；“其它”“所有”固定排在末尾不可编辑。
- 设置“更新”页提供“检查更新”操作（Enter/Space/点击执行），应用启动时自动检查更新（测试版本自动接收测试版更新）。
- 设置“终端样式 → 全局字体大小（0 为终端默认）”可调整当前终端标签页字号：macOS Terminal.app 立即生效，0 恢复终端原有字号；其他终端请在终端设置中调整。终端样式页最下方“恢复默认”可将该页全部终端界面设置恢复为默认值（其他页面设置保持不变）。

GPUI Kit 版的具体操作：

- 窗口：悬浮行情固定在桌面且可按样式设置保持置顶；左键拖拽移动，滚轮不会滚动列表，双击行情打开图表，右键可隐藏悬浮窗（可在设置中关闭）；首列/市场排行/成分股悬停会按延迟弹出或切换悬停图表。大盘行情、设置、图表、成分股、更新窗口各自独立，关闭一个主窗口不会退出其他窗口；所有窗口关闭后应用仍驻留托盘，通过托盘“退出”或应用退出命令结束进程。
- 托盘：左键切换悬浮窗；右键菜单提供显示/隐藏悬浮窗、隐藏/恢复全部窗口、大盘详情、打开设置、重新加载数据、重置窗口位置、打开数据/日志/配置目录与退出。默认使用单色蜡烛图托盘图标（macOS 菜单栏模板图标随深浅模式自动变色），Windows 使用彩色应用图标；自定义托盘图标可在设置 `appearance.tray_icon_path` 填写 PNG/ICO/JPEG。托盘提示可在配置中启用，隐私模式遮挡时只显示应用名。
- 全局热键与隐私：默认 `Ctrl+Shift+H` 隐藏/恢复全部窗口，`Ctrl+Shift+Space` 在遮挡期间临时窥视；`interaction.hotkey`、`interaction.market_breadth_hotkey`、`interaction.group_switch_hotkey_prefix` 等现有配置可为悬浮窗、大盘与分组切换注册热键。分组热键按当前可见分组条目的顺序绑定 `F1`–`F10`，包括可选的“其它”“所有”分组。
- 悬浮交互：按住配置的鼠标穿透激活键（默认 Ctrl）可临时恢复交互；悬停阅读按配置延迟触发，触发后悬浮窗背景与原生窗口层完全不透明并平滑淡入，指针离开后恢复原透明度并平滑淡出；颜色、字体、透明度、置顶、悬停延迟等沿用现有配置。锁屏时自动隐藏悬浮窗，解锁后不自动恢复，需通过托盘或快捷键重新显示（“锁屏时隐藏悬浮窗”默认开启，可在设置中关闭）。终端专用的摸鱼伪装、终端主题与全局终端字号仍保留在 SoarA 设置中供 Ratatui 版使用，GPUI Kit 使用原生窗口样式。
- 设置：左侧导航先列出“自选股票、常用指数、自选分组、条件提醒”，随后是 SoarA 当前快照提供的各设置分类，最后是“关于 soarA”；字段、校验、默认值、保存与测速按钮均由应用快照和现有设置命令驱动。悬浮窗样式页在页内按“悬浮窗外观、显示列与顺序、交互与快捷键、分组与自选、图表与悬停”类目分组，包含透明度（默认 50%）、置顶、锁屏时隐藏悬浮窗、字体、颜色、列显隐/顺序/列宽/最大宽度（像素，默认 0 为自适应）、悬停阅读、鼠标穿透、全局热键、隐私/窥视热键、分组显示和悬浮图表开关等完整悬浮窗设置；不显示任何终端专用设置。快捷键字段点击后直接按下组合键录制并立即保存，Esc 取消，Backspace/Delete 清除，分组快捷键前缀通过按下修饰键组合录制。“其它”“所有”为系统分组，固定排在末尾，不能重命名、删除、移动成员或改变顺序。自选股票页支持调整个股顺序（置顶、上移、下移、置底，点击“保存自选”后写入）。“恢复本节默认值”恢复当前 UI 组或图表组默认值。设置窗口底部为状态栏，通知使用窗口内通知提示；关于页提供检查更新、打开数据/日志目录、导出诊断资料，以及通过系统文件选择对话框导入旧版 `data.yaml`；取消选择不会导入。

## 下载与运行

从 [GitHub Releases](https://github.com/log2c/soarA/releases) 下载与你的操作系统、CPU 架构和 UI 变体匹配的 ZIP 并解压。每个版本发布以下五个文件：

| 下载文件 | 支持平台 | 启动方式 |
|---|---|---|
| `SoarA-macos-ratatui-release-<tag>-arm64.zip` | macOS arm64 | 打开 `SoarA.app`，在 Terminal.app 中启动 TUI |
| `SoarA-macos-gpui-kit-release-<tag>-arm64.zip` | macOS arm64 | 打开 `SoarA.app`，直接启动原生界面，不打开 Terminal |
| `SoarA-windows-ratatui-release-<tag>-x86_64.zip` | Windows x86_64 | 在终端运行 `SoarA/SoarA.exe` |
| `SoarA-windows-gpui-kit-release-<tag>-x86_64.zip` | Windows x86_64 | 运行 `SoarA/SoarA.exe` |
| `SoarA-linux-ratatui-release-<tag>-x86_64.zip` | Linux x86_64 | 在交互式终端运行 `SoarA/soara` |

GPUI Kit 版启动时会按应用状态分别打开悬浮行情、大盘行情和设置窗口；三个主窗口可以并存，关闭其中一个不会关闭其他窗口。图表、悬停图表与成分股从行情窗口或大盘窗口打开为独立的次级窗口；更新窗口在检查更新后显示，同步、诊断与旧版导入等操作位于设置窗口侧栏或关于页。托盘菜单和全局热键在应用整个生命周期内保持可用；macOS 应用包以托盘应用方式启动（仅悬浮窗时不占用 Dock 图标，显示常规窗口时切换为常规激活策略）。Linux 目前仅发布 Ratatui 变体。内置“检查更新”和启动时自动更新检查会留在当前 UI 变体：Ratatui 只接收 Ratatui 更新，GPUI Kit 只接收 GPUI Kit 更新；更新不会切换 UI 变体。要切换变体，请手动下载并安装另一种变体的 ZIP。Ratatui 终端界面需要支持 Unicode 与 ANSI 转义序列的交互式终端。

### 应用内更新

启用自动更新后，两种版本都会检查、下载、安装并重启。检查只在有当前系统、架构和 UI 变体对应更新包的版本中选择，不会切换 UI 或降级。手动检查发现新版本时，可在更新界面选择直连或国内加速；下载可取消，安装失败时保留下载包。

| UI 变体 | 更新进度 | 更新后启动方式 |
|---|---|---|
| GPUI Kit | 独立原生更新窗口，显示 MB、百分比、速度和解压阶段 | Windows 直接启动原生窗口；macOS 通过应用包直接启动，无需终端 |
| Ratatui | 自动进入终端“更新”页；正在编辑时延后切换 | macOS 打开 Terminal.app；Windows 打开带有效输入输出的新控制台；Linux 通过可用终端模拟器重新打开 |

Linux 自动重启需要图形会话和 `alacritty`、`kitty`、`foot`、`xterm`、`gnome-terminal` 或 `konsole` 中的一种。缺少终端时应用会报告原因并保留现有安装与下载包，供手动更新。Windows 与 Linux 的自更新只覆盖安装目录中发布包携带的文件（如 `SoarA.exe`、`LICENSE`），不会重命名或删除该目录，也不改动目录中的其他文件，因此可直接解压到任意可写目录运行；macOS 更新会整体替换 `SoarA.app`。下载前会先检查当前目录能否安装更新，不满足时直接提示处理办法，不会先下载再失败。

### macOS / Linux 安装 `soara` 命令

`bash scripts/install.sh --from <本地 ZIP>` 可将手动下载的 macOS 或 Linux 包安装到默认目录并创建 `soara` 命令。远程安装默认获取 Ratatui 变体；macOS arm64 也可通过 `--variant gpui-kit` 获取 GPUI Kit 包。Linux 仅支持 Ratatui；Windows 请直接运行对应 ZIP 中的可执行文件。

```sh
bash scripts/install.sh --tag v0.0.3-beta.5 --variant ratatui
bash scripts/install.sh --tag v0.0.3-beta.5 --variant gpui-kit
bash scripts/install.sh --from SoarA-linux-ratatui-release-v0.0.3-beta.5-x86_64.zip
```

默认路径：macOS 应用位于 `~/Applications/SoarA.app`，Linux 位于 `~/.local/share/soarA/SoarA`；命令安装到 PATH 中第一个可写目录（如 `/opt/homebrew/bin` 或 `~/.local/bin`）。安装完成后在终端直接输入 `soara` 即可运行；GPUI Kit 应用也可从 macOS 应用包 / Windows 可执行文件启动以显示原生窗口。

全平台默认使用 `F1`–`F10` 切换页面；部分终端或系统可能截获功能键（需要 `Fn` 键配合），可在“终端样式 → 页面快捷键修饰键”改用 `Alt+数字` 或 `Ctrl+Alt+数字`。Terminal.app 使用 `Alt+数字` 需开启“设置 → 描述文件 → 键盘 → 将 Option 键用作 Meta 键”。

## 从源码构建

需要 Rust 1.100.0（由 `rust-toolchain.toml` 固定）和对应平台的 C 编译工具链。

```sh
# Ratatui 为默认 UI 变体
cargo build -p soara --locked
cargo run -p soara --locked
cargo build -p soara --release --locked

# GPUI Kit（macOS arm64 与 Windows x86_64）
cargo build -p soara --no-default-features --features ui-gpui-kit --locked
cargo run -p soara --no-default-features --features ui-gpui-kit --locked
cargo build -p soara --release --no-default-features --features ui-gpui-kit --locked

cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

打包命令会选择对应的 UI 变体；Linux 仅打包 Ratatui：

```sh
bash scripts/package-macos.sh arm64 ratatui
bash scripts/package-macos.sh arm64 gpui-kit
pwsh -File scripts/package-windows.ps1 -Variant ratatui
pwsh -File scripts/package-windows.ps1 -Variant gpui-kit
bash scripts/package-linux.sh x86_64
```

macOS Ratatui 也可在本机打包为 x86_64：`bash scripts/package-macos.sh x86_64 ratatui`，但 x86_64 macOS 不是发布目标。GPUI Kit macOS 仅支持 arm64。若要打包已用对应 feature 构建的二进制，macOS 脚本添加 `--no-build`，Windows 脚本添加 `-NoBuild`。ZIP 产物位于 `target/package/`。

## 数据与日志

- 用户配置：平台配置目录中的 `config.toml`，包含网络、TDX、界面、提醒、更新及 Gist 设置。
- 自选：`~/.soarA/watchlist.yaml`，包含自选、分组与成本。
- 日志：Windows `%LOCALAPPDATA%/soarA/logs`，macOS `~/Library/Logs/soarA`，Linux `~/.local/share/soarA/logs`。
- 隔离运行：`--data-dir <目录>` 下的 `config/config.toml`、`data/watchlist.yaml` 与 `logs/`。
- Gist 同步只传输 `watchlist.yaml`。上传时沿用已有远端文件名的大小写，不改动 Gist 中的其他文件；旧 `data.yaml` 通过 `--import-legacy` 显式导入，见 [旧数据导入](docs/migration.md)。

## 工程结构

| 路径 | 职责 |
|---|---|
| `apps/soara` | 两种 UI 的入口、服务组装和启动诊断 |
| `crates/domain` | 证券、配置、交易时段、报价合并、金融及图表计算 |
| `crates/application` | 业务端口、状态机、命令和 UI 快照 |
| `crates/tdx` | 行情适配、连接池、证券目录、报价推送及行情聚合 |
| `crates/infrastructure` | TOML/YAML、HTTP、Gist、更新、路径与日志 |
| `crates/platform` | 网卡、单实例、崩溃诊断、系统服务，以及原生窗口、托盘、全局热键、截图和隐私交互支持 |
| `crates/ui-ratatui` | 终端样式页面、表单、终端图表、主题与键盘输入 |
| `crates/ui-gpui` | 可选 GPUI Kit 多窗口协调器、悬浮/大盘/图表/设置窗口、托盘交互和桌面体验 |
| `assets/icons` | 应用图标与托盘图标源文件（`icon.svg`、`tray.svg`）及打包用的 PNG/ICO 派生资源 |

## 授权与鸣谢

项目采用 [仓库 LICENSE](LICENSE)，允许个人、学习和其他非商业用途，禁止商业用途。

- [ratatui/ratatui](https://github.com/ratatui/ratatui)：Rust 终端 UI。
- [log2c/tdx](https://github.com/log2c/tdx/tree/rust-rewrite)：行情协议 Rust 库（MIT）。
- [bensema/gotdx](https://github.com/bensema/gotdx)：协议字段与行情行为的参考实现。
- 通达信、同花顺与东方财富：行情及市场统计数据。

本项目与上述服务和品牌无官方关联。行情展示不构成投资建议，第三方接口可用性由对应服务决定。
