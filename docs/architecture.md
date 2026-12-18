# soarA 架构

## 模块边界

```text
apps/soara ──组装──> application <──实现端口── infrastructure
       │                    │                        │
       ├── ui-ratatui ──────┘                        ├── tdx
       └── platform          └── domain
```

- `domain`：纯值和规则，不读取文件、网络、系统时钟或 UI。证券身份、交易时段、报价合并、配置规范化、盈亏、指标和图表视图均可离线测试。
- `application`：定义 `ports::AppServices` 和 `ui::UiBridge`，拥有启动、离线、刷新、保存、同步和更新的状态机。
- `tdx`：基于上游 `tdx` 协议库的行情适配、连接池、证券目录、0x0547 推送和聚合，只输出明确类型的 DTO。
- `infrastructure`：类型化 TOML/YAML 持久化、HTTP/同花顺/东方财富、Gist、更新下载、路径与日志。
- `platform`：单实例、网卡、原生崩溃记录和系统 URL/目录打开；不依赖图形框架。
- `ui-ratatui`：Ratatui 页面、设置表单、终端图表、主题和键盘输入，消费快照并发送命令。
- `apps/soara`：实现端口并组装服务、后台运行时和终端入口，提供诊断功能。

## 运行时

Tokio 多线程运行时持有网络、文件和应用状态机；UI 通过有界命令通道发送操作，watch 通道合并不可变 `Arc<AppSnapshot>`，慢界面不会堆积历史行情。图表请求使用 generation 与取消令牌，切换证券或周期时旧结果失效。

主行情与扩展行情分别使用小型 TDX 连接池，拨号统一走代理/网卡配置；推送使用独立 socket。日志在启动阶段初始化，经脱敏后写入有界队列；诊断导出只读取白名单日志的受限尾部。

## 数据语义

- `SecurityId` 保留 `tdx:main|ex:market:symbol`；`Option<f64>` 表示未知，未知与零不同。
- K 线加载 1049 根历史用于缩放、平移与 MA250 预热；分时使用交易时段映射压缩午休，量能柱按价格方向着色。
- 期货交易日历由内嵌压缩 SQLite 提供，用于还原夜盘自然日期；缺失交易日明确报错。
- 配置保存在平台配置目录的 `config.toml`，自选保存在 `~/.soarA/watchlist.yaml`。写入使用文件锁、临时文件原子替换与 `.bak` 备份；旧 `data.yaml` 只能通过 `--import-legacy` 显式导入。
- 普通设置与常用指数即时保存；自选与分组使用独立草稿和显式保存。Gist 只同步 `watchlist.yaml`。

## 测试

测试分为纯领域、应用状态机、协议固定报文与本地模拟服务、临时目录持久化和平台纯逻辑；真实行情与终端截图通过隔离数据目录独立验证。第三方协议参考与许可见上游 [`log2c/tdx`](https://github.com/log2c/tdx/tree/rust-rewrite) 与 `crates/tdx/LICENSE`；项目授权见根目录 `LICENSE`。
