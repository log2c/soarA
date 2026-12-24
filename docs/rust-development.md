# Rust 开发与验证

## 环境

固定 Rust 1.100.0，edition 2024；默认 UI 使用 Ratatui/Crossterm，另有 `ui-gpui-kit` 可选 UI 变体。依赖由 `Cargo.lock` 锁定。`rust-toolchain.toml` 与 `Cargo.lock` 随项目提交。

Ratatui 支持 macOS arm64、Windows x86_64 与 Linux x86_64；GPUI Kit 支持 macOS arm64 与 Windows x86_64，不提供 Linux 包。macOS 需要 Command Line Tools；Windows 使用 Visual Studio 2022 C++ Build Tools、Windows SDK 和 MSVC Rust target。Ratatui 运行时需要支持 Unicode 与 ANSI 转义序列的交互式终端；Linux 系统打开链接/目录使用 `xdg-open`。GPUI Kit 使用平台原生窗口，不需要交互式终端。

Ratatui 终端版可通过 `F1`–`F10` 切换页面，GPUI Kit 使用独立原生窗口、窗口内导航按钮/输入控件、系统托盘菜单和全局热键；字体、字号、窗口大小、透明度和掩码行为由 GPUI Kit 界面与应用现有设置管理。GPUI Kit 的窗口协调器按 `WindowKind` 管理悬浮行情、大盘、设置、图表、悬停图表、成分股和更新窗口；托盘、全局热键、物理修饰键检测、隐私遮挡/临时窥视、截图和原生窗口行为放在 `crates/platform`，UI 不直接绕过 `UiBridge` 修改业务状态。Ratatui 需要终端设置启用鼠标捕获以支持点击操作。

## tdx 依赖

行情协议来自上游 `tdx` 协议库：<https://github.com/log2c/tdx> 的 `rust-rewrite` 分支（MIT），以 git 依赖引入。`Cargo.lock` 锁定到具体提交（`source = "git+https://github.com/log2c/tdx.git?branch=rust-rewrite#<sha>"`），因此 `--locked` 的构建与 CI 始终使用同一份代码，分支推进不会悄悄改变构建结果。`crates/tdx` 只保留应用侧内容：DTO、聚合、交易日历、`pool.rs` 连接池、统一代理/网卡拨号与 0x0547 推送；上游库不再以副本形式留在仓库里。

协议修补请直接提交到 `log2c/tdx` 的 `rust-rewrite` 分支，再用下面的步骤升级到这里，不要改成本地 fork。升级前先确认上游能离线测试：

```sh
# 在 tdx 仓库中
cargo test --all-features

# 在本仓库中，把锁定的提交移到 rust-rewrite 的最新提交
cargo update -p tdx
git diff Cargo.lock   # 只应出现 tdx 的 source 行
cargo build -p soara --locked
cargo test -p soara-tdx --locked
```

只想固定到某个提交而不跟随分支尖端时，用 `cargo update -p tdx --precise <sha>`。首次拉取需要访问 GitHub；之后 git 依赖缓存在 `$CARGO_HOME/git`，`--offline` 可复用该缓存。Cargo 不会自动刷新 git 依赖，换机器或清理缓存后才会重新 clone。

## 构建与运行

```sh
# Ratatui 为默认 UI
cargo build -p soara --locked
cargo run -p soara --locked
cargo run -p soara --locked -- --settings

# GPUI Kit
cargo build -p soara --no-default-features --features ui-gpui-kit --locked
cargo run -p soara --no-default-features --features ui-gpui-kit --locked
cargo run -p soara --no-default-features --features ui-gpui-kit --locked -- --settings
```

隔离目录不会读取真实 config.toml/watchlist.yaml，并禁用自动云同步与自动更新检查：

```sh
cargo run -p soara --locked -- --data-dir /tmp/soara-dev --offline --settings
cargo run -p soara --locked -- --data-dir /tmp/soara-dev --market --no-cloud-sync
cargo run -p soara --locked -- --data-dir /tmp/soara-dev --check
```

`--check --offline` 只验证配置和自选；在线 `--check` 验证真实行情链路，不打开交互界面。失败返回非零退出码。调试时不要把真实凭证复制到示例或日志。

`--settings` 在 Ratatui 版同一个终端会话中直接进入设置页，`--market` 进入市场页；GPUI Kit 版按应用快照分别打开悬浮行情、大盘和设置窗口，三个主窗口可并存。图表、悬停图表与成分股从主窗口打开为次级独立窗口，更新窗口在检查更新后显示；自选、指数、分组、提醒和 SoarA 当前设置分类位于设置窗口侧栏，同步和旧版导入等操作在对应页面/关于页。关闭任意一个窗口只移除/隐藏该窗口，不影响其他窗口，也不会退出后台进程；所有窗口关闭后应用驻留托盘，通过托盘“退出”或应用层 `Quit` 结束进程。普通 GPUI 启动按应用状态创建窗口，程序日志写入文件，不混入 Ratatui 输出。隔离路径为 `<目录>/config/config.toml`、`<目录>/data/watchlist.yaml` 与 `<目录>/logs/`。

每个 UI 变体只显示自己的设置内容。应用快照根据 `ApplicationOptions.settings_surface` 生成 `settings.sections`：“终端样式”页包含“界面样式 / 终端列表与显示 / 自选与分组”；“悬浮窗样式”页包含“悬浮窗外观 / 显示列与顺序 / 交互与快捷键 / 分组与自选 / 图表与悬停”。页面互不显示另一种 UI 的专属字段，刷新、网络、图表、同步、更新、日志分类保持原样。`SettingField.category` 仅控制页内分组，不写入配置文件。

悬浮列使用现有 `appearance.column_widths`（固定列宽）和 `appearance.column_max_widths`（最大宽度），单位为逻辑像素；默认 0 沿用 myStocks 的按内容自适应，不新增配置键。列宽约束在测宽缓存之后应用，缩小宽度立即生效；终端继续使用自己的 `terminal_column_widths`。悬浮窗默认不透明度为 50%，已有配置中的数值保持不变。悬停阅读同时过渡背景、文字和原生窗口透明度，达到完整不透明后停止动画；快速反向移动从当前帧继续过渡。已移除“启用大盘行情”和“阅读背景透明”两个界面开关，旧字段仍可读取且不会在恢复本页默认值时被覆盖。GPUI 设置中的全局快捷键字段为实时录制输入：聚焦后按下组合键立即校验并保存，分组前缀通过按下修饰键组合录制；录制期间临时注销全局热键，避免旧绑定截获按键，失焦或关闭设置窗口后恢复注册。

分组页的“其它”“所有”是系统分组，固定末尾且禁止重命名、删除、移动成员或重排；分组热键按当前可见分组顺序绑定。

Ratatui 终端版默认页面快捷键为 `F1` 行情、`F2` 设置、`F3` 市场、`F4` 自选、`F5` 分组、`F6` 提醒、`F7` 更新、`F8` 同步、`F9` 诊断、`F10` 指数。可在样式中改用 `Alt+数字` 或 `Ctrl+Alt+数字`。

其他常用操作：

- 首页普通 `1`–`9`/`0` 切换分组，方向键或 `j`/`k` 选择股票，Enter 打开图表，`i` 进入指数显示选择，`h` 开关摸鱼伪装；底部分组行右侧显示当前时间。
- 自选管理顶部“添加股票”入口进入添加模式：输入关键字 Enter 搜索、↑/↓ 选择结果、Enter/`a` 添加、Esc 返回；已添加列表 Enter/`e` 编辑成本（显示光标位置与当前成本，留空清除）、`Delete`/`Backspace` 弹出确认框后删除并同步清理分组归属、`s` 保存。操作说明位于“自选管理”下方。
- 分组页 `n` 新建、`x` 删除、`J`/`K`（或 `Shift+↑/↓`）调整普通分组顺序、`s` 保存，内置“其它”“所有”不可编辑且固定排在末尾；终端列顺序同样支持 `J`/`K`。
- 鼠标左键点击行/标签/按钮/菜单项/设置项执行操作，连续点击同一行打开图表或成分股；滚轮上下移动焦点。首页与大盘聚焦光标静止 3 秒后自动隐藏。
- 图表用 `t`/`5`/`d`/`w`/`m` 切换分时/五日/日K/周K/月K；K 线用 `+`/`-` 缩放、`←/→` 移动选中标识、`Shift+←/→` 平移，默认不显示均线（默认勾选 MA5/10/20）。图表头部统一为两行：名称/代码/周期；分时/五日显示合并后的价格与涨跌，K 线显示选中标识的开盘、收盘、涨跌额、涨跌幅（加粗并按涨跌着色）。分时成本在显示范围内时显示成本线；K 线显示最高/最低价标记，设置成本时右上角显示收益率或回本涨幅；5 日及日/周/月 K 成交量不显示 Y 轴数字。
- 设置页 `Tab`/`Shift-Tab` 切换类别，方向键选择字段，Enter 编辑或确认，Esc 取消；勾选/选择项也可用空格和左右键操作。终端样式页在单页内按“界面样式 / 终端列表与显示 / 自选与分组”类目分组；“终端显示列与顺序”为单个列表，Space/Enter 切换显示，Shift+↑/↓ 调整列顺序。
- `r` 刷新，Esc 或 `q` 返回上一页/首页；在首页按 `q` 不退出以避免误触，使用 `Ctrl+q`/`Ctrl+c` 从任意页面退出。图表按 `a` 开关均线显示。

GPUI Kit 桌面操作：

- 悬浮窗左键拖动、滚轮不滚动、双击打开图表、右键按设置隐藏；首列/市场排行/成分股悬停按延迟打开或切换悬停图表。悬停阅读触发后悬浮窗背景和原生窗口层完全不透明，并以约 180ms 平滑淡入；离开后恢复配置透明度并平滑淡出。鼠标穿透按配置的激活键临时恢复交互；置顶和层级由原生窗口接口应用。
- 托盘左键切换悬浮窗；右键菜单包含显示/隐藏悬浮窗、隐藏/恢复全部窗口、大盘详情、打开设置、重新加载、重置窗口位置、打开数据/日志/配置目录、退出。关闭任意窗口只关闭该窗口且不退出进程，所有窗口关闭后仍驻留托盘；从托盘“退出”或应用层 `Quit` 结束进程。
- 默认隐私热键 `Ctrl+Shift+H` 隐藏/恢复全部窗口，`Ctrl+Shift+Space` 遮挡期间临时窥视。`interaction.hotkey`、`interaction.market_breadth_hotkey`、`interaction.group_switch_hotkey_prefix` 等已有配置可注册全局热键；分组热键按当前可见分组（含可选“其它”“所有”）顺序映射 `F1`–`F10`。
- 设置窗左侧导航来自应用快照：固定管理页、SoarA 当前 `SettingsSection` 列表和“关于 soarA”；普通字段/选项/多选/数字/颜色/密钥均按 schema 生成，应用层仍是校验和持久化的唯一入口。悬浮窗样式页在同一页内按“悬浮窗外观 / 显示列与顺序 / 交互与快捷键 / 分组与自选 / 图表与悬停”分组，包含完整悬浮窗外观（默认不透明度 50%）、显示列管理、交互与热键、分组显示行为和悬浮图表开关，不显示终端专用设置；快捷键字段点击后直接按下组合键录制并立即保存，Esc 取消，Backspace/Delete 清除，分组快捷键前缀通过按下修饰键组合录制。“恢复本节默认值”仅恢复当前 UI 组。自选股票页提供置顶/上移/下移/置底按钮，使用现有 `WatchMutation::Reorder` 调整自选顺序并点击“保存自选”写入。关于页提供检查更新、打开数据/日志目录、导出诊断和系统文件选择器导入旧版 `data.yaml`；选择器仅允许选一个文件，取消不发送导入命令，等待选择期间禁用重复打开。
- 从 Finder 打开 macOS GPUI Kit 包时，系统直接启动原生二进制，确保 AppKit 为状态栏图标分配空间。应用通过 `LSUIElement` 以托盘方式启动，展示大盘/设置/图表/更新等常规窗口时切换为 Regular 激活策略。macOS 使用打包的单色模板图标，Windows 使用彩色应用图标；自定义 `appearance.tray_icon_path` 仍按平台路径解析。Ratatui 保持原有终端应用方式，不创建系统托盘。

“摸鱼伪装 / 简洁模式”是单个选择器：关闭、空白、top/ps、简洁模式。新配置默认关闭，只遮蔽行情首页；首页按 `h` 开关伪装。首页按住空格可临时显示真实行情；支持松开事件的终端会立即恢复；传统终端通常不发送松开事件，会在最后一次空格输入后约 800 毫秒恢复，按住时由键盘重复输入续期。设置等其他页面不被遮蔽。终端默认深色主题、实体蜡烛图，默认显示“名称、价格、涨跌幅、涨跌额、涨速、成本收益”列；主题可选自动、浅色、深色或自定义，显示列可配置默认文字色或涨跌颜色。

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build -p soara --release --locked
cargo build -p soara --release --no-default-features --features ui-gpui-kit --locked
```

领域和网络服务可分别测试，不需要交互式终端：

```sh
cargo test -p soara-domain -p soara-application --locked
cargo test -p soara-tdx -p soara-infrastructure -p soara-platform --locked
```

测试使用本地模拟服务器、固定报文和临时目录，不要求真实 Gist 或行情服务器响应。真实行情连接诊断独立执行。

### 本地磁盘占用

`[profile.dev]` 关闭调试信息与增量编译，dev/test 产物不再包含符号和 `target/debug/incremental` 缓存；代价是改动后重编译略慢、panic 回溯无行号。需要时临时开启：

```sh
CARGO_PROFILE_DEV_DEBUG=line-tables-only CARGO_INCREMENTAL=1 cargo test -p soara-application --locked
```

Cargo 不会自动清理 `target/`，切换 UI 变体、release 构建和打包都会累积产物。定期回收（始终保留 `target/vscode` 隔离运行数据）：

```sh
bash scripts/clean-local.sh        # 保留 target/debug，删除 release/交叉目标/打包产物/incremental
bash scripts/clean-local.sh --all  # 连 target/debug 一起删除
```

尽量只构建当前所需的变体与 crate（如 `cargo test -p soara-domain`），避免频繁交替 `--workspace` 与不同 feature 组合导致依赖重复编译出多份产物。

## 自动更新与重启

服务组装层按编译 feature 选择 `UiVariant` 及 `UpdateLaunchMode`，前者限定发布资产，后者随 helper 元数据传递并控制重启。先按渠道、当前版本、系统、架构和 UI 变体筛选，再选择最高的可更新版本；仅接受发布流程提供的五种组合，以及与发布标签一致的 ZIP 文件名。稳定渠道只选稳定版；Beta 渠道也允许更新的稳定版。没有兼容包时不下载或切换 UI。打包脚本通过 `--write-build-variant <临时文件>` 校验实际编译变体，Windows GUI 构建也不依赖标准输出；`--no-build` 同样校验。

GPUI Kit 使用 myStocks 风格的独立更新窗口，显示下载 MB、百分比、速度、解压进度、取消和错误，安装后直接启动原生 UI。Ratatui 接收到更新可见状态时进入更新页，编辑未完成时延后切换且不会重复请求更新。macOS 两种包的重启入口都为 `Contents/MacOS/SoarA`：GPUI Kit 的入口是原生二进制，Ratatui 的入口是打开 Terminal.app 的脚本。Windows 终端版创建新控制台并在入口重新绑定 `CONIN$`/`CONOUT$`，GPUI 保持直接启动。Linux 终端版通过已知终端模拟器传递独立 argv，由终端建立 PTY 和前台会话；缺少图形会话或支持的模拟器时，在旧进程退出前报错并保留下载包。

安装和回滚重启共用同一启动路径。启动器短时间内失败会回滚；helper 失败原因写入安装目录旁的 `.soara-update-error.log`。600ms 早退检查仅用于捕获直接启动失败，不代表完整的 UI 就绪握手。macOS 安装以整个 `.app` 目录为单位替换；Windows 与 Linux 允许程序位于任意可写目录，安装时逐个替换发布包携带的文件（先备份旧文件），不重命名、不删除目录，也不会改动目录中的其他文件，启动失败时按原样回滚并保留 staging 与下载包。下载开始前会先用同一套校验确认当前目录可安装。

GPUI 运行时每 500ms 查询一次桌面会话锁屏状态（Windows `OpenInputDesktop`、macOS `CGSessionCopyCurrentDictionary`），变化时发送 `UiCommand::SetSessionLocked`。应用层在启用 `appearance.floating_window_hide_on_lock`（默认开启）时于锁屏隐藏悬浮窗；解锁后不做恢复操作，悬浮窗保持隐藏直到用户手动显示；锁屏期间托盘或快捷键的显示请求会被忽略。

## 打包

```sh
# Ratatui：本地 macOS arm64（或 x86_64）包
bash scripts/package-macos.sh arm64 ratatui
# GPUI Kit：仅 macOS arm64
bash scripts/package-macos.sh arm64 gpui-kit
```

```powershell
# Windows x86_64
pwsh -File scripts/package-windows.ps1 -Variant ratatui
pwsh -File scripts/package-windows.ps1 -Variant gpui-kit
```

Linux x86_64 仅提供 Ratatui：

```sh
bash scripts/package-linux.sh x86_64
```

打包脚本默认构建所选 UI 变体；若使用 macOS 的 `--no-build` 或 Windows 的 `-NoBuild`，请先用上面的 Cargo feature 命令构建相同变体。归档写入 `target/package/`，命名为 `SoarA-<platform>-<variant>-release-<tag>-<arch>.zip`。macOS Ratatui 应用会打开 Terminal.app 运行 TUI；GPUI Kit 应用直接启动二进制，其 `Info.plist` 额外设置 `LSUIElement`、`NSHighResolutionCapable` 与 `NSPrincipalClass=NSApplication` 以支持托盘式启动。两种变体均将 `icon-runtime.png` 作为应用图标、`tray-runtime.png` 作为托盘图标随包分发。默认签名为 ad-hoc 签名，不是 Developer ID 签名，也未经公证。Windows 用户需根据运行环境检查系统运行库要求。


## 发布

`release-build.yml` 同时接受 `v*` 标签推送和手动 `workflow_dispatch`。两者都先由 `scripts/release.sh resolve` 读取构建提交中的 workspace 版本，要求标签等于 `v<版本>`，并检查远端同名标签不存在或已指向同一提交，否则在构建前失败，绝不移动既有标签或覆盖既有附件。

推荐流程：提升版本后先推送分支，再用开发者账号推送 annotated 标签，由标签推送触发工作流（`resolve` 会校验标签与提交一致）。`create-release` 任务里的 `GITHUB_TOKEN` 属于 GitHub App，当构建提交不是分支最新提交且其后的提交改过 `.github/workflows/` 时，App 无法创建指向该提交的标签（会报 `refusing to allow a GitHub App to create or update workflow ... without workflows permission`）；因此不要依赖手动运行来补建标签，先推标签最稳妥。

`rust-ci.yml` 会在 macOS arm64 与 Windows x86_64 上分别构建 Ratatui 默认 feature 和 GPUI Kit 的 `--no-default-features --features ui-gpui-kit` 版本；Ratatui 业务与终端 UI 回归测试仍在原目标上执行。`release-build.yml` 对同一提交构建五个发布组合：Ratatui macOS arm64、Windows x86_64、Linux x86_64，以及 GPUI Kit macOS arm64、Windows x86_64。macOS arm64 等托管 runner 容量紧张、常出现排队后无法分配机器，因此每个平台只占用一个 job：macOS 与 Windows 在同一 job 里依次构建并打包 Ratatui 与 GPUI Kit（打包脚本自行构建并校验变体），Linux 只打包 Ratatui。若某个平台 job 仍因排队失败，可在该运行上 “Re-run failed jobs”，`create-release` 会在全部成功后继续发布。发布附件必须严格为以下五个名字（`<tag>` 例如 `v0.0.3-beta.5`）：

- `SoarA-linux-ratatui-release-<tag>-x86_64.zip`
- `SoarA-macos-ratatui-release-<tag>-arm64.zip`
- `SoarA-windows-ratatui-release-<tag>-x86_64.zip`
- `SoarA-macos-gpui-kit-release-<tag>-arm64.zip`
- `SoarA-windows-gpui-kit-release-<tag>-x86_64.zip`

Linux 不发布 GPUI Kit。`scripts/release.sh` 仅接受这五个非空 ZIP，已有 Release 上不属于这五个名字的附件会导致失败；同名附件只有 SHA-256 完全一致才可复用，否则失败，避免替换既有变体产物。应用内更新检查必须保持在当前 UI 变体，不能从 Ratatui 更新成 GPUI Kit 或反向切换；切换变体需手动下载对应资产。

发布新版本需先提升 `Cargo.toml` 版本（同步 `Cargo.lock`），在根目录 `CHANGELOG.md` 添加对应 `## <版本>` 小节，再推送分支和 annotated 标签。发布脚本只将当前版本小节作为 Release notes；缺少时使用 GitHub 自动生成 notes。已发布版本不能复用。

## 终端验收

在 macOS Terminal.app 与 Windows Terminal 中分别验证：

- 调整终端行列数，检查窄布局、中文对齐、设置列表滚动及图表缩放。
- 验证默认 `F1`–`F10`、可配置的 `Alt`/`Ctrl+Alt`、首页数字分组键，确保输入框不会误触页面切换。
- 验证“设置 → 更新”的检查更新操作，以及启动后自动检查更新（测试版本自动使用测试版通道）；检查当前变体只获取同一 UI 变体资产，不发生 Ratatui/GPUI Kit 互相切换。
- 分别验证 macOS Ratatui `.app` 在 Terminal.app 中启动 TUI、GPUI Kit `.app` 直接打开原生界面且不启动 Terminal；Windows 分别启动两个变体的可执行文件。
- 验证“终端样式 → 全局字体大小”（macOS Terminal.app 修改后立即生效，0 恢复终端原有字号）和“终端样式 → 恢复默认”（仅重置当前 UI 组设置，其余设置保持不变），并确认 终端样式页不出现任何悬浮窗字段。
- 验证主题、列显示/列宽、表头/边框/网格、普通设置即时保存，以及自选与分组显式保存。
- 新隔离目录启动应默认关闭伪装、深色主题、实体蜡烛图、指定默认列与 MA5/10/20；按 `h` 切换伪装，按住空格显示行情，切换至设置和图表后不遮蔽；关闭、空白、top/ps、简洁模式均可选。
- 验证鼠标点击选择/打开、分组/底部菜单/大盘标签与指数卡片、设置项与选项、图表周期与均线按钮，以及首页/大盘光标静止 3 秒后隐藏、操作后恢复。
- 验证“显示‘其它’分组”“显示‘所有’分组”开关：开启时分别显示未分组对象与全部对象，并始终排在普通分组之后；关闭后从首页移除并在当前分组不可用时回退到可用分组。
- 验证真实网络报价、分时/五日与日/周/月 K 线、量能、均线图例、成本线及无数据/断网提示。
- 验证返回与退出、退出后终端回显和光标恢复；`--settings`/`--market` 直接进入对应页面。

README 截图使用同一个离线示例运行 Ratatui 或 GPUI Kit，使用指定标的和固定模拟行情，不访问网络、用户配置或自选文件。它不替代上面的真实行情验收。

```sh
# 终端版：不传页面参数查看自选；也可指定 market、timeline 或 daily。
cargo run -p soara --example readme_demo --locked
cargo run -p soara --example readme_demo --locked -- market

# 桌面版同样支持这些页面参数。
cargo run -p soara --example readme_demo --locked --no-default-features --features ui-gpui-kit
cargo run -p soara --example readme_demo --locked --no-default-features --features ui-gpui-kit -- market
```

终端示例关闭边框，截取内容区域即可；大盘建议至少 128 列、36 行。终端日 K 可按 `a` 显示均线，按 `Ctrl+Q` 退出；桌面版从托盘退出。将图片保存到 `docs/screenshots/`，并检查 README 的图片链接。

## GPUI Kit 桌面验收

在 macOS arm64 与 Windows x86_64 上分别验证 GPUI Kit 包（`--data-dir` 隔离目录，离线/在线各启动一次）：

- 启动时只显示悬浮窗，托盘图标和右键菜单完整；macOS 仅悬浮窗时不占用 Dock 图标，打开大盘/设置/图表后切换为常规应用，关闭它们后恢复托盘状态。
- 独立打开悬浮行情、大盘行情、设置，确认关闭任意窗口只关闭对应窗口且不退出进程；图表、悬停图表、成分股、更新窗口各自打开和关闭；所有窗口关闭后仍可操作托盘，托盘“退出”能正常结束进程。
- 悬浮窗拖动、双击打开图表、右键隐藏、悬停预览、悬停阅读提亮与离开恢复、鼠标穿透激活键、置顶/透明度/原生透明背景正常；窗口位置与大小在多显示器和重启后恢复。
- 大盘行情趋势/涨跌分布/涨停池/跌停池标签、7×2 固定指数卡片、热门板块/概念/1h/24h 排行、排序、自选增删、成分股窗口与错误提示正常；刷新图标在加载期间旋转，悬停/离开时预览不残留。
- 设置侧栏顺序与 SoarA 当前快照一致；悬浮窗样式页按“悬浮窗外观 / 显示列与顺序 / 交互与快捷键 / 分组与自选 / 图表与悬停”分组且不出现任何终端字段；普通字段即时保存，自选个股置顶/上移/下移/置底与保存、指数/分组/提醒操作与保存按钮正常；“其它”“所有”不可编辑且固定末尾；测速按钮、同步操作、检查更新、打开目录、导出诊断、导入旧版 `data.yaml` 正常。
- 托盘隐私菜单、`Ctrl+Shift+H` 遮挡/恢复、`Ctrl+Shift+Space` 临时窥视、可选全局热键（含“其它”“所有”分组顺序）和托盘提示遮挡脱敏正常；遮挡期间不激活后台窗口。
- 验证 Ratatui 包与 GPUI Kit 包互不混用更新资产，macOS GPUI `.app` 不打开 Terminal，Windows 两变体可执行文件都能启动。
