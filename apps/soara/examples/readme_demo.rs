use chrono::{Datelike, Days, NaiveDate, Weekday};
use soara_application::ui::{
    AppSnapshot, BreadthPoint, Candle, Cell, ChartPeriod, ChartTradePeriod, ChartView, ColumnView,
    FloatingStyle, GroupView, MarketSummary, MarketView, QuoteRow, RankedRow, StartupState,
    TerminalStyle, TimelinePoint, Tone, UiBridge, Visibility, WindowRect,
};

const CODE: &str = "tdx:main:0:300308";
const NAME: &str = "中际旭创";
const COST: f64 = 319.50;

fn main() -> anyhow::Result<()> {
    let mode = std::env::args().nth(1);
    let (floating, market, chart, period) = match mode.as_deref() {
        None => (true, false, false, ChartPeriod::Timeline),
        Some("market") => (false, true, false, ChartPeriod::Timeline),
        Some("timeline") => (false, false, true, ChartPeriod::Timeline),
        Some("daily") => (false, false, true, ChartPeriod::Day),
        _ => anyhow::bail!(
            "可选页面：market（大盘）、timeline（分时）、daily（日 K）；不传参数查看自选"
        ),
    };
    let mut snapshot = demo_snapshot(period);
    snapshot.visibility = Visibility {
        floating,
        market,
        chart,
        ..Visibility::default()
    };
    run(snapshot)
}

#[cfg(feature = "ui-ratatui")]
fn run(snapshot: AppSnapshot) -> anyhow::Result<()> {
    use soara_ui_ratatui::Page;
    let initial = if snapshot.visibility.chart {
        Page::Chart
    } else if snapshot.visibility.market {
        Page::Market
    } else {
        Page::Quotes
    };
    let (bridge, _commands, _publisher) = UiBridge::channel(snapshot, 32);
    soara_ui_ratatui::run(bridge, initial)?;
    Ok(())
}

#[cfg(all(not(feature = "ui-ratatui"), feature = "ui-gpui-kit"))]
fn run(snapshot: AppSnapshot) -> anyhow::Result<()> {
    use soara_application::ui::UiCommand;
    let (bridge, mut commands, publisher) = UiBridge::channel(snapshot, 32);
    std::thread::spawn(move || {
        while let Some(command) = commands.blocking_recv() {
            if matches!(command, UiCommand::Quit) {
                publisher.send_modify(|current| std::sync::Arc::make_mut(current).quit = true);
                break;
            }
        }
    });
    soara_ui_gpui_kit::run(bridge)
}

#[cfg(not(any(feature = "ui-ratatui", feature = "ui-gpui-kit")))]
fn run(_: AppSnapshot) -> anyhow::Result<()> {
    anyhow::bail!("请选择终端版或桌面版特性")
}

fn demo_snapshot(period: ChartPeriod) -> AppSnapshot {
    let date = NaiveDate::from_ymd_opt(2026, 6, 18).unwrap();
    let minutes: Vec<_> = (1..=240)
        .map(|minute| {
            china_time(
                date,
                9 * 60 + 30 + minute + if minute > 120 { 90 } else { 0 },
            )
        })
        .collect();
    let candles = candles(date);
    let last = candles.last().unwrap();
    let pre_close = last.pre_close;
    let mut total_volume = 0.0;
    let mut total_amount = 0.0;
    let timeline = minutes
        .iter()
        .enumerate()
        .map(|(i, &timestamp)| {
            let x = i as f64;
            let progress = x / 239.0;
            let swing = (x / 13.0).sin() * 4.0 + (x / 3.2).sin() * 1.3;
            let price = last.open
                + (last.close - last.open) * progress
                + swing * (std::f64::consts::PI * progress).sin();
            let volume = 350.0 + 1_800.0 * (x / 11.0).cos().powi(8) + 1_500.0 * (-x / 30.0).exp();
            total_volume += volume;
            total_amount += price * volume;
            TimelinePoint {
                timestamp,
                price,
                average: Some(total_amount / total_volume),
                volume,
                ..TimelinePoint::default()
            }
        })
        .collect();

    let market = market(&minutes);
    let rows = market.indexes[..3]
        .iter()
        .cloned()
        .chain([quote(
            CODE,
            NAME,
            last.close,
            last.pre_close.unwrap(),
            Some(COST),
            false,
        )])
        .chain(
            [
                ("tdx:main:1:688256", "寒武纪", 732.68, 711.30, 698.40),
                ("demo:—", "宇树科技", 89.60, 87.10, 84.50),
                ("tdx:main:0:300750", "宁德时代", 271.58, 273.10, 265.40),
                ("tdx:main:0:300274", "阳光电源", 126.31, 123.26, 122.50),
                ("tdx:main:1:601398", "工商银行", 7.12, 7.18, 6.85),
                ("tdx:main:0:002050", "三花智控", 31.09, 30.54, 30.70),
            ]
            .into_iter()
            .map(|(code, name, price, previous, cost)| {
                quote(code, name, price, previous, Some(cost), false)
            }),
        )
        .collect();

    let columns: Vec<_> = [
        (0, "代码", 76.),
        (1, "名称", 86.),
        (2, "价格", 72.),
        (3, "涨跌幅", 72.),
        (4, "涨跌额", 72.),
        (6, "成本", 72.),
        (7, "成本收益", 82.),
    ]
    .into_iter()
    .map(|(id, title, width)| ColumnView {
        id,
        title: title.into(),
        width,
        visible: true,
        tone_enabled: matches!(id, 3 | 4 | 7),
        ..ColumnView::default()
    })
    .collect();

    AppSnapshot {
        startup: StartupState::Ready,
        active_group: "自选".into(),
        groups: ["自选", "科技", "新能源", "其它", "所有"]
            .into_iter()
            .map(|name| GroupView {
                name: name.into(),
                is_all: name == "所有",
                is_other: name == "其它",
                ..GroupView::default()
            })
            .collect(),
        terminal_columns: columns.clone(),
        columns,
        terminal_style: TerminalStyle {
            show_borders: false,
            ..TerminalStyle::default()
        },
        floating_style: FloatingStyle {
            opacity: 1.0,
            background: 0x161a23ff,
            show_header: true,
            font_size: 15.,
            row_height: 30.,
            transparent: false,
            ..FloatingStyle::default()
        },
        market_rect: Some(WindowRect {
            x: 80.,
            y: 80.,
            width: 912.,
            height: 758.4,
        }),
        status: "离线演示 · 模拟行情与持仓".into(),
        chart: ChartView {
            code: CODE.into(),
            name: NAME.into(),
            period,
            candles,
            timeline,
            trade_periods: [(570, 690), (780, 900)]
                .into_iter()
                .map(|(begin, end)| ChartTradePeriod {
                    begin_ms: china_time(date, begin),
                    end_ms: china_time(date, end),
                })
                .collect(),
            pre_close,
            cost: Some(COST),
            ..ChartView::default()
        },
        rows,
        market,
        ..AppSnapshot::default()
    }
}

fn china_time(date: NaiveDate, minute: u32) -> i64 {
    date.and_hms_opt(minute / 60, minute % 60, 0)
        .unwrap()
        .and_utc()
        .timestamp_millis()
        - 8 * 60 * 60 * 1_000
}

fn candles(date: NaiveDate) -> Vec<Candle> {
    let dates: Vec<_> = (0..)
        .map(|day| date.checked_sub_days(Days::new(day)).unwrap())
        .filter(|date| !matches!(date.weekday(), Weekday::Sat | Weekday::Sun))
        .take(75)
        .collect();
    dates
        .into_iter()
        .rev()
        .enumerate()
        .scan(250.0_f64, |previous, (i, date)| {
            let x = i as f64;
            let jitter = |time: f64| (time * 1.71).sin() * 4.1 + (time * 2.37).cos() * 2.9;
            let open = *previous + jitter(x);
            let close = 250.0 + x * 0.8 + (x / 5.3).sin() * 12.0 + jitter(x + 2.0);
            let candle = Candle {
                timestamp: china_time(date, 900),
                label: date.format("%Y-%m-%d").to_string(),
                open,
                close,
                high: open.max(close) + 2.5 + jitter(x + 4.0).abs(),
                low: open.min(close) - 2.3 - jitter(x + 6.0).abs(),
                volume: 95_000.0 + 21_000.0 * (jitter(x).abs() + (open - close).abs()),
                pre_close: Some(*previous),
                ..Candle::default()
            };
            *previous = close;
            Some(candle)
        })
        .collect()
}

fn quote(
    code: &str,
    name: &str,
    price: f64,
    previous: f64,
    cost: Option<f64>,
    is_index: bool,
) -> QuoteRow {
    let amount = price - previous;
    let text = |text| Cell {
        text,
        ..Cell::default()
    };
    let tone = |change: f64| {
        if change > 0.0 {
            Tone::Up
        } else if change < 0.0 {
            Tone::Down
        } else {
            Tone::Neutral
        }
    };
    let number = |value, text, tone| Cell {
        text,
        tone,
        value: Some(value),
    };
    let percent = |value: f64| number(value, format!("{value:+.2}%"), tone(value));
    let optional = |cell: Option<Cell>| cell.unwrap_or_else(|| text("—".into()));
    QuoteRow {
        code: code.into(),
        name: name.into(),
        cells: vec![
            text(code.rsplit(':').next().unwrap_or(code).into()),
            text(name.into()),
            number(price, format!("{price:.2}"), tone(amount)),
            percent(amount / previous * 100.0),
            number(amount, format!("{amount:+.2}"), tone(amount)),
            Cell::default(),
            optional(cost.map(|value| number(value, format!("{value:.2}"), tone(price - value)))),
            optional(cost.map(|value| percent((price / value - 1.0) * 100.0))),
        ],
        is_index,
        ..QuoteRow::default()
    }
}

fn market(minutes: &[i64]) -> MarketView {
    let timeline: Vec<_> = minutes
        .iter()
        .enumerate()
        .map(|(i, &timestamp)| {
            let x = i as f64;
            let up = (2_380.0 + 3.9 * x + 250.0 * (x / 32.0).sin() + 74.0 * (x / 8.0).sin()) as u32;
            BreadthPoint {
                timestamp,
                up: Some(up),
                flat: Some(156),
                down: Some(5_220 - up),
                limit_up: Some(32 + i as u32 / 5),
                limit_down: Some(9 + i as u32 / 47),
            }
        })
        .collect();
    let last = timeline.last().unwrap();
    MarketView {
        summary: MarketSummary {
            up: last.up,
            flat: last.flat,
            down: last.down,
            limit_up: last.limit_up,
            limit_down: last.limit_down,
            turnover: Some(1.48e12),
            previous_turnover: Some(1.39e12),
            updated_at: "15:00:00 · 模拟".into(),
            ..MarketSummary::default()
        },
        timeline,
        indexes: [
            ("tdx:main:1:000001", "上证指数", 3_651.28, 0.87),
            ("tdx:main:0:399006", "创业板指", 2_408.91, -0.46),
            ("tdx:main:1:000688", "科创50", 1_164.26, 1.56),
            ("tdx:main:0:399001", "深证成指", 11_487.36, 1.14),
            ("tdx:main:1:000680", "科创综指", 1_392.57, 1.23),
            ("tdx:ex:27:HSI", "恒生指数", 24_176.25, 0.63),
            ("tdx:ex:27:HZ5017", "恒生科技", 5_278.47, 1.36),
            ("tdx:ex:10:USDCNH", "美元/人民币", 7.12, -0.12),
            ("tdx:ex:12:A_IXIC", "纳斯达克综合", 19_471.68, 0.35),
            ("tdx:ex:74:DJIA", "道琼斯BuyWrite", 207.36, -0.17),
            ("tdx:main:1:880003", "平均股价", 22.15, 0.74),
            ("tdx:ex:30:AUL8", "黄金主连", 798.62, 0.28),
            ("tdx:ex:12:CNY0", "富时A50期指连续", 13_824.12, 0.52),
            ("tdx:ex:17:BZ00W", "布油金融主连", 76.34, -0.81),
        ]
        .into_iter()
        .map(|(code, name, price, pct)| {
            quote(code, name, price, price / (1.0 + pct / 100.0), None, true)
        })
        .collect(),
        sectors: [
            ("半导体", 3.82, 45.28, 18.61),
            ("电网设备", 2.76, 19.43, 12.08),
            ("软件服务", 2.31, 24.61, 8.56),
            ("自动化设备", 1.93, 10.77, 14.19),
            ("通信设备", 1.68, 14.29, 11.24),
            ("电池", 1.41, 12.64, 15.73),
            ("汽车零部件", 1.18, 8.67, 9.51),
            ("医疗器械", 1.05, 6.33, -2.80),
            ("家用电器", 0.87, 3.81, 6.42),
            ("光伏设备", 0.64, 8.72, 10.36),
            ("银行", 0.39, 2.18, 3.06),
            ("证券", 0.22, 1.91, 4.68),
            ("食品饮料", -0.15, -2.23, -3.72),
            ("港口航运", -0.34, -1.05, 1.29),
            ("化学原料", -0.51, -3.64, -1.85),
            ("钢铁", -0.69, -5.12, -3.07),
            ("煤炭开采", -0.92, -7.19, -4.92),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (name, pct, inflow, year))| RankedRow {
            code: format!("demo:{i}"),
            name: name.into(),
            pct: Some(pct),
            net_inflow: Some(inflow * 1.0e8),
            year_pct: Some(year),
            board: true,
            ..RankedRow::default()
        })
        .collect(),
        ..MarketView::default()
    }
}
