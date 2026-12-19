# Rust 开发与验证

## 环境

固定 Rust 1.100.0，edition 2024；终端界面使用 Ratatui/Crossterm，依赖由 `Cargo.lock` 锁定。`rust-toolchain.toml` 与 `Cargo.lock` 随项目提交。

macOS 需要 Command Line Tools；Windows 使用 Visual Studio 2022 C++ Build Tools、Windows SDK 和 MSVC Rust target。无需 GPU、Metal 或桌面 UI toolkit。运行时需要支持 Unicode 与 ANSI 转义序列的交互式终端；终端字体应覆盖中文与方框绘图字符。当前发布构建目标为 macOS arm64、Windows x86_64 与 Linux amd64（x86_64）；Linux 运行需要支持 Unicode 与 ANSI 转义序列的交互式终端，系统打开链接/目录使用 `xdg-open`。

全平台默认页面快捷键为 `F1`–`F10`，可在“样式 → 页面快捷键修饰键”中改用 `Alt+数字` 或 `Ctrl+Alt+数字`。终端或系统可能截获功能键，需要系统设置或 `Fn` 键配合；`Alt+数字` 在 Terminal.app 中依赖“设置 → 描述文件 → 键盘 → 将 Option 键用作 Meta 键”。字体、字号、窗口大小和透明度由终端设置控制。终端启用鼠标捕获以支持点击操作。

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
cargo build -p soara --locked
cargo run -p soara --locked
cargo run -p soara --locked -- --settings
```

隔离目录不会读取真实 config.toml/watchlist.yaml，并禁用自动云同步与自动更新检查：

```sh
cargo run -p soara --locked -- --data-dir /tmp/soara-dev --offline --settings
cargo run -p soara --locked -- --data-dir /tmp/soara-dev --market --no-cloud-sync
cargo run -p soara --locked -- --data-dir /tmp/soara-dev --check
```

`--check --offline` 只验证配置和自选；在线 `--check` 验证真实行情链路，不进入 TUI。失败返回非零退出码。调试时不要把真实凭证复制到示例或日志。

`--settings` 在同一个终端会话中直接进入设置页，`--market` 进入市场页；普通启动进入行情首页。程序日志写入文件，不混入 TUI 输出。隔离路径为 `<目录>/config/config.toml`、`<目录>/data/watchlist.yaml` 与 `<目录>/logs/`。

默认页面快捷键为 `F1` 行情、`F2` 设置、`F3` 市场、`F4` 自选、`F5` 分组、`F6` 提醒、`F7` 更新、`F8` 同步、`F9` 诊断、`F10` 指数。可在样式中改用 `Alt+数字` 或 `Ctrl+Alt+数字`。

其他常用操作：

- 首页普通 `1`–`9`/`0` 切换分组，方向键或 `j`/`k` 选择股票，Enter 打开图表，`i` 进入指数显示选择，`h` 开关摸鱼伪装；底部分组行右侧显示当前时间。
- 自选管理顶部“添加股票”入口进入添加模式：输入关键字 Enter 搜索、↑/↓ 选择结果、Enter/`a` 添加、Esc 返回；已添加列表 Enter/`e` 编辑成本（显示光标位置与当前成本，留空清除）、`Delete`/`Backspace` 弹出确认框后删除并同步清理分组归属、`s` 保存。操作说明位于“自选管理”下方。
- 分组页 `n` 新建、`x` 删除、`J`/`K`（或 `Shift+↑/↓`）调整普通分组顺序、`s` 保存，内置“其它”“所有”不可编辑且固定排在末尾；终端列顺序同样支持 `J`/`K`。
- 鼠标左键点击行/标签/按钮/菜单项/设置项执行操作，连续点击同一行打开图表或成分股；滚轮上下移动焦点。首页与大盘聚焦光标静止 3 秒后自动隐藏。
- 图表用 `t`/`5`/`d`/`w`/`m` 切换分时/五日/日K/周K/月K；K 线用 `+`/`-` 缩放、`←/→` 移动选中标识、`Shift+←/→` 平移，默认不显示均线（默认勾选 MA5/10/20）。图表头部统一为两行：名称/代码/周期；分时/五日显示合并后的价格与涨跌，K 线显示选中标识的开盘、收盘、涨跌额、涨跌幅（加粗并按涨跌着色）。分时成本在显示范围内时显示成本线；K 线显示最高/最低价标记，设置成本时右上角显示收益率或回本涨幅；5 日及日/周/月 K 成交量不显示 Y 轴数字。
- 设置页 `Tab`/`Shift-Tab` 切换类别，方向键选择字段，Enter 编辑或确认，Esc 取消；勾选/选择项也可用空格和左右键操作。“终端显示列与顺序”为单个列表，Space/Enter 切换显示，Shift+↑/↓ 调整列顺序。
- `r` 刷新，Esc 或 `q` 返回上一页/首页；在首页按 `q` 不退出以避免误触，使用 `Ctrl+q`/`Ctrl+c` 从任意页面退出。图表按 `a` 开关均线显示。

“摸鱼伪装 / 简洁模式”是单个选择器：关闭、空白、top/ps、简洁模式。新配置默认关闭，只遮蔽行情首页；首页按 `h` 开关伪装。首页按住空格可临时显示真实行情；支持松开事件的终端会立即恢复；传统终端通常不发送松开事件，会在最后一次空格输入后约 800 毫秒恢复，按住时由键盘重复输入续期。设置等其他页面不被遮蔽。终端默认深色主题、实体蜡烛图，默认显示“名称、价格、涨跌幅、涨跌额、涨速、成本收益”列；主题可选自动、浅色、深色或自定义，显示列可配置默认文字色或涨跌颜色。

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build -p soara --release --locked
```

领域和网络服务可分别测试，不需要交互式终端：

```sh
cargo test -p soara-domain -p soara-application --locked
cargo test -p soara-tdx -p soara-infrastructure -p soara-platform --locked
```

测试使用本地模拟服务器、固定报文和临时目录，不要求真实 Gist 或行情服务器响应。真实行情连接诊断独立执行。

## 打包

```sh
bash scripts/package-macos.sh arm64
bash scripts/package-macos.sh x86_64
```

```powershell
pwsh -File scripts/package-windows.ps1
```

Linux amd64 包在 Linux 上构建：

```sh
bash scripts/package-linux.sh x86_64
```

脚本只生成本地产物，未运行发布或上传。Linux 包解压后为 `SoarA/soara`，ZIP 同时支持应用内自动更新。macOS/Linux 可用 `scripts/install.sh` 安装并在终端直接运行 `soara`，安装脚本默认把 macOS 应用放到 `~/Applications/SoarA.app`、Linux 安装到 `~/.local/share/soarA/SoarA/`，并在 PATH 可写目录创建 `soara` 软链接。macOS `.app` 使用启动器在 Terminal.app 中运行 TUI，不打开原生桌面窗口；默认 ad-hoc 签名，不代表 Developer ID 签名或公证。Windows 需要按实际运行环境检查系统运行库。发布资产保留 macos/windows 关键字，同时标识 CPU，避免下载错误架构。

## 发布

`release-build.yml` 同时接受 `v*` 标签推送和手动 `workflow_dispatch`。两者都先由 `scripts/release.sh resolve` 读取构建提交中的 workspace 版本，要求标签等于 `v<版本>`，并检查远端同名标签不存在或已指向同一提交，否则在构建前失败，绝不移动既有标签或覆盖既有附件。

推荐流程：提升版本后先推送分支，再用开发者账号推送 annotated 标签，由标签推送触发工作流（`resolve` 会校验标签与提交一致）。`create-release` 任务里的 `GITHUB_TOKEN` 属于 GitHub App，当构建提交不是分支最新提交且其后的提交改过 `.github/workflows/` 时，App 无法创建指向该提交的标签（会报 `refusing to allow a GitHub App to create or update workflow ... without workflows permission`）；因此不要依赖手动运行来补建标签，先推标签最稳妥。

三个平台（macOS arm64、Windows x86_64、Linux amd64）固定构建该提交；发布前再次检查标签，缺失时创建 annotated 标签，然后创建 Release 并上传三个 ZIP。附件同名且 SHA-256 相同则视为成功，内容不同则失败；Release 先以 draft 创建，确认资产齐全后公开。发布新版本需先提升 `Cargo.toml` 版本（同步 `Cargo.lock`），在根目录 `CHANGELOG.md` 添加对应 `## <版本>` 小节，再推送分支和 annotated 标签。发布脚本只将当前版本小节作为 Release notes；缺少时使用 GitHub 自动生成 notes。已发布版本不能复用。

## 终端验收

在 macOS Terminal.app 与 Windows Terminal 中分别验证：

- 调整终端行列数，检查窄布局、中文对齐、设置列表滚动及图表缩放。
- 验证默认 `F1`–`F10`、可配置的 `Alt`/`Ctrl+Alt`、首页数字分组键，确保输入框不会误触页面切换。
- 验证“设置 → 更新”的检查更新操作，以及启动后自动检查更新（测试版本自动使用测试版通道）。
- 验证“样式 → 全局字体大小”（macOS Terminal.app 修改后立即生效，0 恢复终端原有字号）和“样式 → 恢复默认”（仅重置样式页设置，其余设置保持不变）。
- 验证主题、列显示/列宽、表头/边框/网格、普通设置即时保存，以及自选与分组显式保存。
- 新隔离目录启动应默认关闭伪装、深色主题、实体蜡烛图、指定默认列与 MA5/10/20；按 `h` 切换伪装，按住空格显示行情，切换至设置和图表后不遮蔽；关闭、空白、top/ps、简洁模式均可选。
- 验证鼠标点击选择/打开、分组/底部菜单/大盘标签与指数卡片、设置项与选项、图表周期与均线按钮，以及首页/大盘光标静止 3 秒后隐藏、操作后恢复。
- 验证“显示‘其它’分组”“显示‘所有’分组”开关：开启时分别显示未分组对象与全部对象，并始终排在普通分组之后；关闭后从首页移除并在当前分组不可用时回退到可用分组。
- 验证真实网络报价、分时/五日与日/周/月 K 线、量能、均线图例、成本线及无数据/断网提示。
- 验证返回与退出、退出后终端回显和光标恢复；`--settings`/`--market` 直接进入对应页面。

截图必须来自当前构建在真实终端内的运行结果，使用 `--data-dir` 隔离配置与公开证券演示自选，在线获取报价和图表；不要使用用户凭据、私有持仓或人工填充行情。终端截图以 `docs/screenshots/terminal-*.png` 命名。
