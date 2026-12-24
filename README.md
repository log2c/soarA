<div align="center">

<img src="assets/icons/readme-logo.png" width="112" height="112" alt="soarA 标志">

# soarA

**面向 A 股的行情与自选管理工具**

**已经是最低谷了，怎么走都是向上📈📈📈**

[![Platform](https://img.shields.io/badge/Platform-macOS%20%7C%20Windows%20%7C%20Linux-0f766e?style=flat-square)](#-下载)
[![Rust 1.100](https://img.shields.io/badge/Rust-1.100-c4552d?style=flat-square&logo=rust&logoColor=white)](docs/rust-development.md)
[![UI](https://img.shields.io/badge/UI-Ratatui%20%7C%20GPUI%20Kit-4f46e5?style=flat-square)](#-界面预览)
[![Market Data](https://img.shields.io/badge/Market%20Data-TDX-b91c1c?style=flat-square)](#-功能)
[![License](https://img.shields.io/badge/License-Non--Commercial-b45309?style=flat-square)](LICENSE)

[功能](#-功能) · [下载](#-下载) · [界面预览](#-界面预览) · [文档](#-文档)

</div>

![GPUI Kit 大盘行情：市场涨跌趋势、行业排行和主要指数](docs/screenshots/gpui-market.png)

soarA 把自选股、持仓成本、个股图表和大盘走势放在一起。平时可以用桌面悬浮窗快速扫一眼行情，也可以在终端用键盘查自选、切图表，不必来回切换应用。

## ✨ 功能

| 功能 | 可以做什么 |
| --- | --- |
| 自选与持仓 | 按组追踪股票和常用指数，记录持仓成本，查看收益率或回本所需涨幅。 |
| 个股图表 | 查看分时、五日和日／周／月 K 线，切换均线并对照成交量和成本线。 |
| 大盘观察 | 查看上涨和下跌家数、成交额、涨跌停池、热门行业和概念，进一步查看板块成分股。 |
| 提醒与同步 | 给自选设置条件提醒；可选用 GitHub Gist 在多台设备间同步自选和分组。 |
| 界面设置 | 两种界面都可调整显示列；桌面版还支持悬浮窗置顶、透明度、托盘和全局快捷键。 |

## 📦 下载

前往[发布页](https://github.com/log2c/soarA/releases)，下载对应版本并解压运行。

| 版本 | 支持平台 |
| --- | --- |
| 终端版（Ratatui） | macOS（Apple 芯片）、Windows（x86_64）、Linux（x86_64） |
| 桌面版（GPUI Kit） | macOS（Apple 芯片）、Windows（x86_64） |

- **终端版**：按 `F1` 查看行情、`F3` 查看大盘，选中股票后按回车打开图表。
- **桌面版**：双击悬浮窗中的股票打开图表；从系统托盘打开大盘或设置。

## 📸 界面预览

### 🖥️ 桌面版（GPUI Kit）

![桌面悬浮行情：主要指数、自选股与持仓收益](docs/screenshots/gpui-quotes.png)

### ⌨️ 终端版（Ratatui）

![终端自选行情：主要指数、自选股与持仓收益](docs/screenshots/readme-quotes.png)

![终端大盘行情：市场趋势、热门板块和主要指数](docs/screenshots/readme-market.png)

<details>
<summary>查看分时图和日 K 图</summary>

![分时图：价格、均价、成交量和持仓成本](docs/screenshots/readme-intraday.png)

![日 K 图：蜡烛图、均线和成交量](docs/screenshots/readme-candles.png)

</details>

## 📚 文档

[构建与使用](docs/rust-development.md) · [旧数据导入](docs/migration.md) · [项目架构](docs/architecture.md)

本项目仅供个人、学习及其他非商业用途，详见[许可证](LICENSE)。行情展示不构成投资建议。
