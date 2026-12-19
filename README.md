<div align="center">

<img src="assets/icons/icon.png" width="96" height="96" alt="soarA 应用图标" />

# soarA

**Rust 终端行情与投资组合管理工具**

<sub>所有代码纯 `AI` 驱动，完全没有牛马味儿</sub>

<img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows-0f766e" alt="platform" />
<img src="https://img.shields.io/badge/Rust-1.100-CE422B?logo=rust&logoColor=white" alt="Rust 1.100" />
<img src="https://img.shields.io/badge/UI-Ratatui-4B8BBE" alt="Ratatui" />
<img src="https://img.shields.io/badge/%E8%A1%8C%E6%83%85-%E9%80%9A%E8%BE%BE%E4%BF%A1-dc2626" alt="通达信行情" />
<img src="https://img.shields.io/badge/license-Non--Commercial-orange" alt="license" />

<br />

[下载安装](https://github.com/log2c/soarA/releases) · [开发说明](docs/rust-development.md) · [架构](docs/architecture.md) · [旧数据导入](docs/migration.md)

</div>

soarA 是面向 macOS、Windows 和 Linux（amd64）的 Ratatui 终端看盘工具：自选行情、分组、大盘、分时与 K 线、提醒、Gist 同步和设置都在同一终端界面中完成。配置保存在平台配置目录的 `config.toml`，自选保存在 `~/.soarA/watchlist.yaml`。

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

- `F1`–`F10`（全平台默认）：行情、设置、市场、自选、分组、提醒、更新、同步、诊断、指数；可在“样式”中改用 `Alt+数字` 或 `Ctrl+Alt+数字`。
- 方向键或 `j`/`k` 选择，Enter 打开/编辑；图表用 `t`/`5`/`d`/`w`/`m` 切换分时、五日、日 K、周 K、月 K，`+`/`-` 缩放，K 线 `←/→` 移动选中标识、`Shift+←/→` 平移，`a` 开关均线（K 线默认不显示均线，默认勾选 MA5/10/20），`Esc`/`q` 返回上一页。
- 分时/五日图在持仓成本位于显示范围内时绘制成本线；蜡烛图显示范围内最高/最低价标记，顶部显示选中 K 线的开盘、收盘、涨跌额、涨跌幅（按涨跌着色），设置成本时右上角显示收益率或回本涨幅；5 日及日/周/月 K 的成交量图不显示 Y 轴数字。
- 首页普通数字键切换分组，底部分组行右侧显示当前时间；离开首页或大盘行情页面后再返回会还原之前的光标选择位置；首页按 `q` 不退出以避免误触，`Ctrl+Q`/`Ctrl+C` 退出。
- 首页按 `h` 开关“摸鱼伪装 / 简洁模式”；伪装只作用于首页，按住空格临时显示真实行情。聚焦光标静止约 3 秒后自动隐藏，键盘或鼠标操作后恢复。
- 支持鼠标点击：行情行（先选中再点打开分时）、分组、底部页面菜单、图表周期/均线/缩放按钮、大盘标签/列表/指数卡片、设置项与各类列表；滚轮可上下移动焦点。
- 设置“样式 → 终端显示列与顺序”为单个按当前顺序排列的列表：`Space`/`Enter` 显示或隐藏列，`J`/`K`（或 `Shift+↑/↓`）调整顺序。
- 设置“自选与分组行为”提供“显示‘其它’分组”和“显示‘所有’分组”开关（默认均开启）：前者仅显示未归类到任何分组的对象，后者显示全部对象；开启后均排在普通分组之后。
- 自选管理顶部提供“添加股票”入口：Enter/`n`/`/` 进入添加模式，输入代码或名称后 Enter 搜索，↑/↓ 选择结果，Enter/`a` 添加，`Esc` 返回；已添加列表选中后 Enter/`e` 编辑成本（显示光标位置与当前状态，留空清除），`Delete`/`Backspace` 删除并弹出确认框（同时从所有分组移除），操作说明显示在“自选管理”下方。
- 分组页面按 `n` 新建、`x` 删除、`J`/`K`（或 `Shift+↑/↓`）调整普通分组顺序、`s` 保存；“其它”“所有”固定排在末尾不可编辑。
- 设置“更新”页提供“检查更新”操作（Enter/Space/点击执行），应用启动时自动检查更新（测试版本自动接收测试版更新）。
- 设置“样式 → 全局字体大小（0 为终端默认）”可调整当前终端标签页字号：macOS Terminal.app 立即生效，0 恢复终端原有字号；其他终端请在终端设置中调整。样式页最下方“恢复默认”可将该页全部设置恢复为默认值（其他页面设置保持不变）。

## 下载与运行

从 [GitHub Releases](https://github.com/log2c/soarA/releases) 下载对应平台的压缩包并解压。终端中运行 `soara`（Windows 为 `soara.exe`）；macOS 的 `SoarA.app` 会在 Terminal.app 中启动 TUI。运行时需要支持 Unicode 与 ANSI 转义序列的交互式终端。

### macOS / Linux 安装 `soara` 命令

安装脚本会下载对应发布包，安装应用并把 `soara` 命令加入终端 PATH：

```sh
curl -fsSL https://raw.githubusercontent.com/log2c/soarA/dev/scripts/install.sh | bash
```

也可以使用本地发布包或指定版本：

```sh
bash scripts/install.sh --from SoarA-linux-release-v0.0.2-beta.4-x86_64.zip
bash scripts/install.sh --tag v0.0.2-beta.4
```

默认路径：macOS 应用位于 `~/Applications/SoarA.app`，Linux 位于 `~/.local/share/soarA/SoarA/`；命令安装到 PATH 中第一个可写目录（如 `/opt/homebrew/bin` 或 `~/.local/bin`）。安装完成后在终端直接输入 `soara` 即可运行。

全平台默认使用 `F1`–`F10` 切换页面；部分终端或系统可能截获功能键（需要 `Fn` 键配合），可在“样式 → 页面快捷键修饰键”改用 `Alt+数字` 或 `Ctrl+Alt+数字`。Terminal.app 使用 `Alt+数字` 需开启“设置 → 描述文件 → 键盘 → 将 Option 键用作 Meta 键”。

## 从源码构建

需要 Rust 1.100.0（由 `rust-toolchain.toml` 固定）和对应平台的 C 编译工具链。

```sh
cargo build -p soara --locked
cargo run -p soara --locked
```

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build -p soara --release --locked
bash scripts/package-macos.sh arm64
pwsh -File scripts/package-windows.ps1
bash scripts/package-linux.sh x86_64
```

打包产物位于 `target/package/`。

## 数据与日志

- 用户配置：平台配置目录中的 `config.toml`，包含网络、TDX、界面、提醒、更新及 Gist 设置。
- 自选：`~/.soarA/watchlist.yaml`，包含自选、分组与成本。
- 日志：Windows `%LOCALAPPDATA%/soarA/logs`，macOS `~/Library/Logs/soarA`，Linux `~/.local/share/soarA/logs`。
- 隔离运行：`--data-dir <目录>` 下的 `config/config.toml`、`data/watchlist.yaml` 与 `logs/`。
- Gist 同步只传输 `watchlist.yaml`；旧 `data.yaml` 通过 `--import-legacy` 显式导入，见 [旧数据导入](docs/migration.md)。

## 工程结构

| 路径 | 职责 |
|---|---|
| `apps/soara` | 终端入口、服务组装和启动诊断 |
| `crates/domain` | 证券、配置、交易时段、报价合并、金融及图表计算 |
| `crates/application` | 业务端口、状态机、命令和 UI 快照 |
| `crates/tdx` | 行情适配、连接池、证券目录、报价推送及行情聚合 |
| `crates/infrastructure` | TOML/YAML、HTTP、Gist、更新、路径与日志 |
| `crates/platform` | 网卡、单实例、崩溃诊断和系统服务 |
| `crates/ui-ratatui` | Ratatui 页面、表单、终端图表、主题与键盘输入 |

## 授权与鸣谢

项目采用 [仓库 LICENSE](LICENSE)，允许个人、学习和其他非商业用途，禁止商业用途。

- [ratatui/ratatui](https://github.com/ratatui/ratatui)：Rust 终端 UI。
- [log2c/tdx](https://github.com/log2c/tdx/tree/rust-rewrite)：行情协议 Rust 库（MIT）。
- [bensema/gotdx](https://github.com/bensema/gotdx)：协议字段与行情行为的参考实现。
- 通达信、同花顺与东方财富：行情及市场统计数据。

本项目与上述服务和品牌无官方关联。行情展示不构成投资建议，第三方接口可用性由对应服务决定。
