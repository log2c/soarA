//! Ratatui terminal adapter for the application snapshot and command bridge.

use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
        KeyboardEnhancementFlags, MouseButton, MouseEvent, MouseEventKind,
        PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState},
};
use serde_json::{Value, json};
use soara_application::ui::{
    AppSnapshot, ChartPeriod, FieldKind, PageShortcutModifier, QuoteRow, SettingField, SyncChoice,
    TerminalDisguiseMode, Tone, UiBridge, UiCommand, WatchMutation,
};
use std::{
    cell::RefCell,
    io,
    process::Command,
    time::{Duration, Instant},
};

mod market;
mod theme;
use theme::{Theme, ThemeEnvironment, ThemePreference};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Quotes,
    Market,
    Constituents,
    Settings,
    Watchlist,
    Indexes,
    Groups,
    Alerts,
    Sync,
    Update,
    Diagnostics,
    Chart,
}

/// 鼠标点击命中区域对应的动作，由各页面绘制时登记。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClickAction {
    Page(Page),
    Group(usize),
    QuoteRow(usize),
    ChartPeriod(ChartPeriod),
    ChartToggleMa,
    ChartZoom(bool),
    MarketLeftTab(usize),
    MarketRightTab(usize),
    MarketFocusLeft,
    MarketFocusRight,
    MarketFocusIndexes,
    MarketLeftRow(usize),
    MarketRightRow(usize),
    MarketIndex(usize),
    ConstituentRow(usize),
    SettingsRow(usize),
    SettingsOption(usize),
    WatchlistRow(usize),
    IndexRow(usize),
    GroupRow(usize),
    AlertRow(usize),
}

#[derive(Default)]
struct UiLocalState {
    chart_return: Option<Page>,
    sync_confirm: Option<SyncChoice>,
    disguise_override: Option<TerminalDisguiseMode>,
    disguise_remembered: Option<TerminalDisguiseMode>,
    cursor_hidden: bool,
    cost_edit_code: Option<String>,
    watch_add_mode: bool,
    watch_add_query: String,
    watch_result_focus: usize,
    watch_delete_confirm: Option<(String, String)>,
    quotes_selected: usize,
    update_visible: bool,
    pending_update_page: bool,
    click_targets: RefCell<Vec<(Rect, ClickAction)>>,
}

impl UiLocalState {
    fn effective_disguise(&self, snapshot: &AppSnapshot) -> TerminalDisguiseMode {
        self.disguise_override
            .unwrap_or(snapshot.terminal_style.disguise_mode)
    }

    fn toggle_disguise(&mut self, snapshot: &AppSnapshot) {
        let current = self.effective_disguise(snapshot);
        if current == TerminalDisguiseMode::Off {
            let next = self
                .disguise_remembered
                .filter(|mode| *mode != TerminalDisguiseMode::Off)
                .unwrap_or(TerminalDisguiseMode::Blank);
            self.disguise_override = Some(next);
        } else {
            self.disguise_remembered = Some(current);
            self.disguise_override = Some(TerminalDisguiseMode::Off);
        }
    }

    pub(crate) fn push_click(&self, rect: Rect, action: ClickAction) {
        if rect.width > 0 && rect.height > 0 {
            self.click_targets.borrow_mut().push((rect, action));
        }
    }
}

const CURSOR_IDLE_TIMEOUT: Duration = Duration::from_secs(3);

/// 去掉规范证券 ID 的 `tdx:main:...` 前缀，只显示股票代码。
pub(crate) fn short_code(code: &str) -> &str {
    code.rsplit(':').next().unwrap_or(code)
}

fn current_clock_text() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}

const SYNC_ACTIONS: [(&str, &str, SyncChoice); 4] = [
    ("检查远端状态", "i", SyncChoice::Inspect),
    ("上传本地 watchlist.yaml", "u", SyncChoice::Upload),
    ("下载并替换本地 watchlist.yaml", "p", SyncChoice::Download),
    ("忽略当前远端变化", "x", SyncChoice::Ignore),
];

fn sync_action_description(choice: SyncChoice) -> &'static str {
    match choice {
        SyncChoice::Inspect => "检查远端状态",
        SyncChoice::Upload => "上传本地 watchlist.yaml（需确认）",
        SyncChoice::Download => "下载远端并替换本地（需确认）",
        SyncChoice::Ignore => "忽略当前远端变化",
    }
}

fn selected_sync_action(
    snapshot: &AppSnapshot,
    section: usize,
    selected: usize,
) -> Option<SyncChoice> {
    let section = snapshot.settings.sections.get(section)?;
    if section.id != "sync" {
        return None;
    }
    let index = selected.checked_sub(section.fields.len())?;
    SYNC_ACTIONS.get(index).map(|(_, _, choice)| *choice)
}

fn is_update_action(snapshot: &AppSnapshot, section: usize, selected: usize) -> bool {
    snapshot
        .settings
        .sections
        .get(section)
        .is_some_and(|section| section.id == "update" && selected == section.fields.len())
}

fn reset_action_section(
    snapshot: &AppSnapshot,
    section: usize,
    selected: usize,
) -> Option<&'static str> {
    let section = snapshot.settings.sections.get(section)?;
    if selected != section.fields.len() {
        return None;
    }
    match section.id.as_str() {
        "ui" => Some("ui"),
        "style" => Some("style"),
        "list" => Some("list"),
        "chart" => Some("chart"),
        _ => None,
    }
}

fn request_sync_action(choice: SyncChoice, bridge: &UiBridge, local: &mut UiLocalState) {
    match choice {
        SyncChoice::Upload | SyncChoice::Download => local.sync_confirm = Some(choice),
        _ => {
            let _ = bridge.send(UiCommand::Sync(choice));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CandleViewport {
    start: usize,
    count: usize,
    show_mas: bool,
    selected: Option<usize>,
}

impl Default for CandleViewport {
    fn default() -> Self {
        Self {
            start: usize::MAX,
            count: 60,
            show_mas: false,
            selected: None,
        }
    }
}

impl CandleViewport {
    fn range(self, total: usize) -> std::ops::Range<usize> {
        let count = self.count.max(1).min(total);
        let start = self.start.min(total.saturating_sub(count));
        start..start + count
    }

    fn zoom(&mut self, total: usize, zoom_in: bool) {
        let old = self.range(total);
        let next = if zoom_in {
            self.count.saturating_mul(4) / 5
        } else {
            self.count.saturating_mul(5).div_ceil(4)
        };
        self.count = next.clamp(5, total.max(5));
        if self.start != usize::MAX {
            self.start = old.end.saturating_sub(self.count);
        }
    }

    fn selection(&self, total: usize) -> Option<usize> {
        if total == 0 {
            return None;
        }
        let range = self.range(total);
        if range.is_empty() {
            return None;
        }
        let current = self.selected.unwrap_or(total - 1);
        Some(current.clamp(range.start, range.end - 1))
    }

    fn move_selection(&mut self, total: usize, delta: isize) {
        if total == 0 {
            return;
        }
        let current = self.selection(total).unwrap_or(0);
        let next = (current as isize + delta).clamp(0, total as isize - 1) as usize;
        self.selected = Some(next);
        let count = self.count.max(1).min(total);
        let mut start = self.range(total).start;
        if next < start {
            start = next;
        } else if next >= start + count {
            start = next + 1 - count;
        }
        let max_start = total - count;
        self.start = if start >= max_start {
            usize::MAX
        } else {
            start
        };
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct EditorBuffer {
    text: String,
    cursor: usize,
    error: Option<String>,
}

impl Default for EditorBuffer {
    fn default() -> Self {
        String::new().into()
    }
}

impl From<String> for EditorBuffer {
    fn from(text: String) -> Self {
        Self {
            cursor: text.len(),
            text,
            error: None,
        }
    }
}

impl From<&str> for EditorBuffer {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl EditorBuffer {
    fn insert(&mut self, character: char) {
        self.text.insert(self.cursor, character);
        self.cursor += character.len_utf8();
        self.error = None;
    }

    fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let previous = self.text[..self.cursor]
            .char_indices()
            .last()
            .map(|(index, _)| index)
            .unwrap_or(0);
        self.text.drain(previous..self.cursor);
        self.cursor = previous;
        self.error = None;
    }

    fn delete(&mut self) {
        if self.cursor >= self.text.len() {
            return;
        }
        let next = self.text[self.cursor..]
            .char_indices()
            .nth(1)
            .map(|(index, _)| self.cursor + index)
            .unwrap_or(self.text.len());
        self.text.drain(self.cursor..next);
        self.error = None;
    }

    fn move_left(&mut self) {
        if self.cursor > 0 {
            self.cursor = self.text[..self.cursor]
                .char_indices()
                .last()
                .map(|(index, _)| index)
                .unwrap_or(0);
        }
    }

    fn move_right(&mut self) {
        if self.cursor < self.text.len() {
            self.cursor += self.text[self.cursor..]
                .chars()
                .next()
                .map(char::len_utf8)
                .unwrap_or(0);
        }
    }
}

#[derive(Clone, Copy)]
struct FunctionMenuItem {
    key: &'static str,
    label: &'static str,
}

const FUNCTION_MENU: [FunctionMenuItem; 10] = [
    FunctionMenuItem {
        key: "1",
        label: "行情",
    },
    FunctionMenuItem {
        key: "2",
        label: "设置",
    },
    FunctionMenuItem {
        key: "3",
        label: "市场",
    },
    FunctionMenuItem {
        key: "4",
        label: "自选",
    },
    FunctionMenuItem {
        key: "5",
        label: "分组",
    },
    FunctionMenuItem {
        key: "6",
        label: "提醒",
    },
    FunctionMenuItem {
        key: "7",
        label: "更新",
    },
    FunctionMenuItem {
        key: "8",
        label: "同步",
    },
    FunctionMenuItem {
        key: "9",
        label: "诊断",
    },
    FunctionMenuItem {
        key: "0",
        label: "指数",
    },
];

#[derive(Default)]
struct HomePeek {
    until: Option<Instant>,
}

impl HomePeek {
    fn active(&mut self, page: Page, now: Instant) -> bool {
        if page != Page::Quotes || self.until.is_some_and(|until| now >= until) {
            self.until = None;
        }
        self.until.is_some()
    }

    fn key(&mut self, kind: KeyEventKind, now: Instant, reports_release: bool) {
        self.until = match kind {
            KeyEventKind::Release => None,
            KeyEventKind::Press | KeyEventKind::Repeat => Some(
                now + if reports_release {
                    Duration::from_secs(30)
                } else {
                    Duration::from_millis(800)
                },
            ),
        };
    }
}

struct TerminalSession {
    enhanced_keyboard: bool,
}

impl TerminalSession {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        if let Err(error) = execute!(io::stdout(), EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(error);
        }
        let enhanced_keyboard = crossterm::terminal::supports_keyboard_enhancement()
            .unwrap_or(false)
            && execute!(
                io::stdout(),
                PushKeyboardEnhancementFlags(
                    KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                        | KeyboardEnhancementFlags::REPORT_EVENT_TYPES
                        | KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
                )
            )
            .is_ok();
        let _ = execute!(io::stdout(), EnableMouseCapture);
        Ok(Self { enhanced_keyboard })
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), DisableMouseCapture);
        if self.enhanced_keyboard {
            let _ = execute!(io::stdout(), PopKeyboardEnhancementFlags);
        }
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
    }
}

pub fn run(mut bridge: UiBridge, initial_page: Page) -> io::Result<()> {
    let theme_environment = ThemeEnvironment::capture();
    let session = TerminalSession::enter()?;
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    let mut snapshot = bridge.take_snapshot();
    let mut theme = resolve_theme(theme_environment, &snapshot);
    let mut page = initial_page;
    let mut selected = 0usize;
    let mut section = 0usize;
    let mut editing: Option<EditorBuffer> = None;
    let mut option_focus = option_focus_for(&snapshot, page, section, selected);
    let mut peek = HomePeek::default();
    let mut process_lines = Vec::new();
    let mut next_process_refresh = Instant::now();
    let mut candle_view = CandleViewport::default();
    let mut market_state = market::MarketState::default();
    let mut constituent_state = market::ConstituentState::default();
    let menu_visible_until = Instant::now() + Duration::from_secs(8);
    let shell_prompt = disguise_prompt();
    let mut local_state = UiLocalState::default();
    let mut last_activity = Instant::now();
    let (font_tx, font_rx) = std::sync::mpsc::channel::<i32>();
    let _ = std::thread::Builder::new()
        .name("terminal-font".into())
        .spawn(move || {
            for size in font_rx {
                let _ = soara_platform::system::apply_terminal_font_size(size);
            }
        });
    let mut applied_font_size = snapshot.terminal_style.font_size;
    if applied_font_size > 0 {
        let _ = font_tx.send(applied_font_size);
    }

    loop {
        // Check deferred visibility every frame, including after an editor
        // closes without a new application snapshot arriving.
        if follow_update_visibility(
            snapshot.visibility.update,
            editing.is_some(),
            &bridge,
            &mut page,
            &mut selected,
            &mut local_state,
        ) {
            option_focus = option_focus_for(&snapshot, page, section, selected);
        }
        let now = Instant::now();
        let cursor_visible = now.duration_since(last_activity) < CURSOR_IDLE_TIMEOUT;
        local_state.cursor_hidden = !cursor_visible;
        market_state.cursor_hidden = !cursor_visible;
        constituent_state.cursor_hidden = !cursor_visible;
        let disguise_mode = local_state.effective_disguise(&snapshot);
        let reveal = peek.active(page, now);
        if page == Page::Quotes
            && disguise_mode == TerminalDisguiseMode::Processes
            && now >= next_process_refresh
        {
            process_lines = system_process_lines();
            next_process_refresh = now + Duration::from_secs(2);
        }
        terminal.draw(|frame| {
            if disguise_mode != TerminalDisguiseMode::Off && page == Page::Quotes && !reveal {
                local_state.click_targets.borrow_mut().clear();
                draw_disguise(
                    frame,
                    &snapshot,
                    &process_lines,
                    &shell_prompt,
                    disguise_mode,
                );
            } else {
                draw_with_theme(
                    frame,
                    &snapshot,
                    theme,
                    page,
                    selected,
                    section,
                    editing.as_ref(),
                    option_focus,
                    candle_view,
                    Instant::now() < menu_visible_until,
                    &mut market_state,
                    &mut constituent_state,
                    &local_state,
                )
            }
        })?;
        if event::poll(Duration::from_millis(100))? {
            match event::read()? {
                Event::Key(key)
                    if local_state.effective_disguise(&snapshot) != TerminalDisguiseMode::Off
                        && page == Page::Quotes
                        && key.code == KeyCode::Char(' ') =>
                {
                    last_activity = Instant::now();
                    peek.key(key.kind, Instant::now(), session.enhanced_keyboard);
                }
                Event::Key(key) => {
                    last_activity = Instant::now();
                    if key.kind == KeyEventKind::Press
                        && handle_key_state(
                            key.code,
                            key.modifiers,
                            &snapshot,
                            &bridge,
                            &mut page,
                            &mut selected,
                            &mut section,
                            &mut editing,
                            &mut option_focus,
                            &mut candle_view,
                            &mut market_state,
                            &mut constituent_state,
                            &mut local_state,
                        )
                    {
                        break;
                    }
                }
                Event::Mouse(mouse) => {
                    last_activity = Instant::now();
                    handle_mouse(
                        mouse,
                        &snapshot,
                        &bridge,
                        &mut page,
                        &mut selected,
                        &mut section,
                        &mut editing,
                        &mut option_focus,
                        &mut candle_view,
                        &mut market_state,
                        &mut constituent_state,
                        &mut local_state,
                    );
                }
                Event::FocusLost => peek.until = None,
                _ => {}
            }
        }
        if bridge.has_changed() {
            let next = bridge.take_snapshot();
            if next.chart.code != snapshot.chart.code || next.chart.period != snapshot.chart.period
            {
                candle_view = CandleViewport {
                    start: usize::MAX,
                    count: next.chart.style.default_count.max(5),
                    show_mas: candle_view.show_mas,
                    selected: None,
                };
            }
            let gained_sync_conflict =
                next.settings.sync_conflict && !snapshot.settings.sync_conflict;
            if next.terminal_style.disguise_mode != snapshot.terminal_style.disguise_mode {
                local_state.disguise_override = None;
                local_state.disguise_remembered = None;
            }
            if next.terminal_style.font_size != applied_font_size {
                applied_font_size = next.terminal_style.font_size;
                let _ = font_tx.send(applied_font_size);
            }
            snapshot = next;
            theme = resolve_theme(theme_environment, &snapshot);
            if gained_sync_conflict && editing.is_none() && page != Page::Sync {
                let current = page;
                switch_page_memory(
                    &bridge,
                    current,
                    Page::Sync,
                    &mut selected,
                    &mut local_state,
                );
                page = Page::Sync;
                local_state.chart_return = None;
                local_state.sync_confirm = None;
            }
            selected = selected.min(page_item_count(&snapshot, page, section).saturating_sub(1));
            let section_count = snapshot.settings.sections.len();
            section = section.min(section_count.saturating_sub(1));
        }
        if snapshot.quit {
            break;
        }
    }
    Ok(())
}

fn page_shortcut_target(
    key: KeyCode,
    modifiers: KeyModifiers,
    preference: PageShortcutModifier,
) -> Option<Page> {
    let page_number = match preference {
        PageShortcutModifier::Alt if modifiers == KeyModifiers::ALT => match key {
            KeyCode::Char(character @ '1'..='9') => character.to_digit(10)? as usize - 1,
            KeyCode::Char('0') => 9,
            _ => return None,
        },
        PageShortcutModifier::CtrlAlt
            if modifiers == (KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            match key {
                KeyCode::Char(character @ '1'..='9') => character.to_digit(10)? as usize - 1,
                KeyCode::Char('0') => 9,
                _ => return None,
            }
        }
        PageShortcutModifier::FunctionKeys if modifiers.is_empty() => match key {
            KeyCode::F(number @ 1..=9) => usize::from(number - 1),
            KeyCode::F(10) => 9,
            _ => return None,
        },
        _ => return None,
    };
    Some(match page_number {
        0 => Page::Quotes,
        1 => Page::Settings,
        2 => Page::Market,
        3 => Page::Watchlist,
        4 => Page::Groups,
        5 => Page::Alerts,
        6 => Page::Update,
        7 => Page::Sync,
        8 => Page::Diagnostics,
        _ => Page::Indexes,
    })
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn handle_key(
    key: KeyCode,
    modifiers: KeyModifiers,
    snapshot: &AppSnapshot,
    bridge: &UiBridge,
    page: &mut Page,
    selected: &mut usize,
    section: &mut usize,
    editing: &mut Option<EditorBuffer>,
    option_focus: &mut usize,
    candle_view: &mut CandleViewport,
    market_state: &mut market::MarketState,
    constituent_state: &mut market::ConstituentState,
) -> bool {
    handle_key_state(
        key,
        modifiers,
        snapshot,
        bridge,
        page,
        selected,
        section,
        editing,
        option_focus,
        candle_view,
        market_state,
        constituent_state,
        &mut UiLocalState::default(),
    )
}

#[allow(clippy::too_many_arguments)]
fn handle_key_state(
    key: KeyCode,
    modifiers: KeyModifiers,
    snapshot: &AppSnapshot,
    bridge: &UiBridge,
    page: &mut Page,
    selected: &mut usize,
    section: &mut usize,
    editing: &mut Option<EditorBuffer>,
    option_focus: &mut usize,
    candle_view: &mut CandleViewport,
    market_state: &mut market::MarketState,
    constituent_state: &mut market::ConstituentState,
    local: &mut UiLocalState,
) -> bool {
    if modifiers.contains(KeyModifiers::CONTROL) && matches!(key, KeyCode::Char('q' | 'c')) {
        let _ = bridge.send(UiCommand::Quit);
        return true;
    }
    if let Some((code, _name)) = local.watch_delete_confirm.clone() {
        match key {
            KeyCode::Esc | KeyCode::Char('n' | 'q') => local.watch_delete_confirm = None,
            KeyCode::Enter | KeyCode::Char('y') => {
                let _ = bridge.send(UiCommand::MutateWatchlist(WatchMutation::Remove(code)));
                local.watch_delete_confirm = None;
                *selected = (*selected).min(snapshot.settings.watchlist.len().saturating_sub(1));
            }
            _ => {}
        }
        return false;
    }
    if let Some(choice) = local.sync_confirm {
        match key {
            KeyCode::Esc | KeyCode::Char('n' | 'q') => local.sync_confirm = None,
            KeyCode::Enter | KeyCode::Char('y') => {
                let _ = bridge.send(UiCommand::Sync(choice));
                local.sync_confirm = None;
            }
            _ => {}
        }
        return false;
    }
    if let Some(next) = page_shortcut_target(
        key,
        modifiers,
        snapshot.terminal_style.page_shortcut_modifier,
    ) {
        if next == Page::Update {
            let _ = bridge.send(UiCommand::CheckUpdates);
        }
        if next != *page {
            local.chart_return = None;
            local.sync_confirm = None;
        }
        switch_page_memory(bridge, *page, next, selected, local);
        *page = next;
        *editing = None;
        reset_watch_edit_state(local);
        *option_focus = option_focus_for(snapshot, next, *section, *selected);
        return false;
    }
    if let Some(buffer) = editing.as_mut() {
        match key {
            KeyCode::Esc => {
                *editing = None;
                local.cost_edit_code = None;
            }
            KeyCode::Left => buffer.move_left(),
            KeyCode::Right => buffer.move_right(),
            KeyCode::Home => buffer.cursor = 0,
            KeyCode::End => buffer.cursor = buffer.text.len(),
            KeyCode::Delete => buffer.delete(),
            KeyCode::Backspace => buffer.backspace(),
            KeyCode::Enter => match *page {
                Page::Settings => {
                    if let Some(field) = snapshot
                        .settings
                        .sections
                        .get(*section)
                        .and_then(|s| s.fields.get(*selected))
                    {
                        match setting_value(field, &buffer.text) {
                            Ok(value) => {
                                if bridge
                                    .send(UiCommand::SetSetting {
                                        key: field.key.clone(),
                                        value,
                                    })
                                    .is_ok()
                                {
                                    *editing = None;
                                }
                            }
                            Err(error) => buffer.error = Some(error),
                        }
                    }
                }
                Page::Diagnostics => {
                    let path = buffer.text.trim().trim_matches('"');
                    if path.is_empty() {
                        return false;
                    }
                    if bridge
                        .send(UiCommand::ImportLegacyWatchlist { path: path.into() })
                        .is_err()
                    {
                        return false;
                    }
                    *editing = None;
                }
                Page::Watchlist => {
                    if let Some(code) = local.cost_edit_code.clone() {
                        let text = buffer.text.trim();
                        let cost = if text.is_empty() {
                            None
                        } else {
                            match text.parse::<f64>() {
                                Ok(value) if value.is_finite() && value > 0.0 => Some(value),
                                _ => {
                                    buffer.error = Some("成本必须为大于 0 的数字".into());
                                    return false;
                                }
                            }
                        };
                        let _ = bridge.send(UiCommand::MutateWatchlist(WatchMutation::SetCost {
                            code,
                            cost,
                        }));
                        local.cost_edit_code = None;
                        *editing = None;
                    } else if local.watch_add_mode {
                        let query = buffer.text.trim().to_owned();
                        if query.is_empty() {
                            buffer.error = Some("请输入代码或名称".into());
                            return false;
                        }
                        local.watch_add_query = query.clone();
                        local.watch_result_focus = 0;
                        *editing = None;
                        let _ = bridge.send(UiCommand::Search(query));
                    } else {
                        let _ = bridge.send(UiCommand::Search(buffer.text.clone()));
                        *editing = None;
                    }
                }
                Page::Groups => {
                    let mut groups = snapshot.settings.groups.clone();
                    groups.push(soara_application::ui::GroupView {
                        name: buffer.text.clone(),
                        ..Default::default()
                    });
                    let all_position = groups.iter().position(|group| group.is_all).unwrap_or(0);
                    let _ = bridge.send(UiCommand::MutateWatchlist(WatchMutation::SaveGroups {
                        groups,
                        all_position,
                        ungrouped_only: true,
                    }));
                    *editing = None;
                }
                _ => *editing = None,
            },
            KeyCode::Char(character)
                if !modifiers.intersects(
                    KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                ) =>
            {
                buffer.insert(character)
            }
            _ => {}
        }
        return false;
    }
    if matches!(key, KeyCode::Char('h' | 'H')) && modifiers.is_empty() {
        local.toggle_disguise(snapshot);
        return false;
    }
    if modifiers.intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
        || (modifiers.contains(KeyModifiers::CONTROL) && !matches!(key, KeyCode::Char('q' | 'c')))
    {
        return false;
    }
    if *page == Page::Market {
        if let Some(navigation) = market::handle_key(key, modifiers, snapshot, bridge, market_state)
        {
            *page = match navigation {
                market::Navigation::Chart => {
                    local.chart_return = Some(Page::Market);
                    Page::Chart
                }
                market::Navigation::Constituents => Page::Constituents,
            };
            *selected = 0;
            return false;
        }
        if matches!(key, KeyCode::Esc | KeyCode::Char('q')) {
            switch_page_memory(bridge, *page, Page::Quotes, selected, local);
            *page = Page::Quotes;
            return false;
        }
        if matches!(key, KeyCode::Char('1'..='9' | '0'))
            && modifiers.contains(KeyModifiers::CONTROL)
            || (modifiers.contains(KeyModifiers::CONTROL)
                && matches!(key, KeyCode::Char('q' | 'c')))
        {
            // Fall through to shared page switches or the global quit shortcut.
        } else {
            return false;
        }
    }
    if *page == Page::Constituents {
        if let Some(navigation) =
            market::handle_constituents_key(key, modifiers, snapshot, bridge, constituent_state)
        {
            if navigation == market::Navigation::Chart {
                local.chart_return = Some(Page::Constituents);
                *page = Page::Chart;
                *selected = 0;
            }
            return false;
        }
        if matches!(key, KeyCode::Esc | KeyCode::Char('q')) {
            switch_page_memory(bridge, Page::Constituents, Page::Market, selected, local);
            *page = Page::Market;
            *selected = 0;
            return false;
        }
        if !(matches!(key, KeyCode::Char('1'..='9' | '0'))
            && modifiers.contains(KeyModifiers::CONTROL)
            || (modifiers.contains(KeyModifiers::CONTROL)
                && matches!(key, KeyCode::Char('q' | 'c'))))
        {
            return false;
        }
    }
    let leave_chart =
        |bridge: &UiBridge, page: &mut Page, selected: &mut usize, local: &mut UiLocalState| {
            let previous = local.chart_return.take().unwrap_or(Page::Quotes);
            if previous == Page::Quotes {
                // Quotes selection was saved when opening the chart.
                switch_page(bridge, Page::Chart, previous, selected);
                *selected = local.quotes_selected;
            } else {
                switch_page(bridge, Page::Chart, previous, selected);
            }
            *page = previous;
        };
    match key {
        KeyCode::Char('q') | KeyCode::Char('c') if modifiers.contains(KeyModifiers::CONTROL) => {
            let _ = bridge.send(UiCommand::Quit);
            true
        }
        KeyCode::Esc if *page == Page::Chart => {
            leave_chart(bridge, page, selected, local);
            false
        }
        KeyCode::Char('q') if *page == Page::Chart => {
            leave_chart(bridge, page, selected, local);
            false
        }
        KeyCode::Esc if *page == Page::Watchlist && local.watch_add_mode => {
            exit_watch_add_mode(local, editing, bridge);
            false
        }
        KeyCode::Esc if *page != Page::Quotes => {
            let current = *page;
            switch_page_memory(bridge, current, Page::Quotes, selected, local);
            *page = Page::Quotes;
            false
        }
        KeyCode::Char('q') if *page != Page::Quotes => {
            let current = *page;
            switch_page_memory(bridge, current, Page::Quotes, selected, local);
            *page = Page::Quotes;
            false
        }
        KeyCode::Char('q') => false,
        KeyCode::Char('1'..='9') | KeyCode::Char('0') if *page == Page::Quotes => {
            let KeyCode::Char(character) = key else {
                unreachable!()
            };
            let index = if character == '0' {
                9
            } else {
                character.to_digit(10).unwrap_or_default() as usize - 1
            };
            if let Some(group) = snapshot.groups.get(index) {
                let _ = bridge.send(UiCommand::SelectGroup(group.name.clone()));
            }
            false
        }
        KeyCode::Char('+') | KeyCode::Char('=')
            if *page == Page::Chart && !snapshot.chart.period.is_timeline() =>
        {
            candle_view.zoom(snapshot.chart.candles.len(), true);
            false
        }
        KeyCode::Char('-') if *page == Page::Chart && !snapshot.chart.period.is_timeline() => {
            candle_view.zoom(snapshot.chart.candles.len(), false);
            false
        }
        KeyCode::Left
            if *page == Page::Chart
                && !snapshot.chart.period.is_timeline()
                && modifiers.contains(KeyModifiers::SHIFT) =>
        {
            pan_candles(candle_view, snapshot.chart.candles.len(), -1);
            false
        }
        KeyCode::Right
            if *page == Page::Chart
                && !snapshot.chart.period.is_timeline()
                && modifiers.contains(KeyModifiers::SHIFT) =>
        {
            pan_candles(candle_view, snapshot.chart.candles.len(), 1);
            false
        }
        KeyCode::Left if *page == Page::Chart && !snapshot.chart.period.is_timeline() => {
            candle_view.move_selection(snapshot.chart.candles.len(), -1);
            false
        }
        KeyCode::Right if *page == Page::Chart && !snapshot.chart.period.is_timeline() => {
            candle_view.move_selection(snapshot.chart.candles.len(), 1);
            false
        }
        KeyCode::Char('a') if *page == Page::Chart && !snapshot.chart.period.is_timeline() => {
            candle_view.show_mas = !candle_view.show_mas;
            false
        }
        KeyCode::Char('t') if *page == Page::Chart => set_period(bridge, ChartPeriod::Timeline),
        KeyCode::Char('5') if *page == Page::Chart => set_period(bridge, ChartPeriod::FiveDay),
        KeyCode::Char('d') if *page == Page::Chart => set_period(bridge, ChartPeriod::Day),
        KeyCode::Char('w') if *page == Page::Chart => set_period(bridge, ChartPeriod::Week),
        KeyCode::Char('m') if *page == Page::Chart => set_period(bridge, ChartPeriod::Month),
        KeyCode::Char('i') if *page == Page::Quotes => {
            switch_page_memory(bridge, *page, Page::Indexes, selected, local);
            *page = Page::Indexes;
            false
        }
        KeyCode::Char(' ') if *page == Page::Indexes => {
            toggle_index_selection(snapshot, *selected, bridge);
            false
        }
        KeyCode::Char('r') => {
            let _ = bridge.send(UiCommand::Refresh);
            false
        }
        KeyCode::Char('/') | KeyCode::Char('n') if *page == Page::Watchlist => {
            if local.watch_add_mode {
                local.cost_edit_code = None;
                *editing = Some(EditorBuffer::from(local.watch_add_query.clone()));
            } else {
                enter_watch_add_mode(local, editing, bridge);
            }
            false
        }
        KeyCode::Char('a') if *page == Page::Watchlist => {
            if local.watch_add_mode {
                if let Some(item) = snapshot
                    .settings
                    .search_results
                    .get(local.watch_result_focus)
                {
                    let _ =
                        bridge.send(UiCommand::MutateWatchlist(WatchMutation::Add(item.clone())));
                }
                let _ = bridge.send(UiCommand::Search(String::new()));
                local.watch_add_mode = false;
                local.watch_add_query.clear();
                local.watch_result_focus = 0;
            } else {
                enter_watch_add_mode(local, editing, bridge);
            }
            false
        }
        KeyCode::Char('e') if *page == Page::Watchlist && !local.watch_add_mode => {
            if *selected >= 1 {
                start_watch_cost_edit(snapshot, *selected - 1, editing, local);
            }
            false
        }
        KeyCode::Delete | KeyCode::Backspace
            if *page == Page::Watchlist && !local.watch_add_mode =>
        {
            if *selected >= 1
                && let Some(item) = snapshot.settings.watchlist.get(*selected - 1)
            {
                local.watch_delete_confirm = Some((item.code.clone(), item.name.clone()));
            }
            false
        }
        KeyCode::Char('n') if *page == Page::Groups => {
            *editing = Some(EditorBuffer::default());
            false
        }
        KeyCode::Char('x') if *page == Page::Groups => {
            let mut groups = snapshot.settings.groups.clone();
            let group_name = groups
                .get(*selected)
                .filter(|group| !group.is_all && !group.is_other)
                .map(|group| group.name.clone());
            if let Some(group_name) = group_name {
                groups.retain(|candidate| candidate.name != group_name);
            }
            let all_position = groups.iter().position(|group| group.is_all).unwrap_or(0);
            let _ = bridge.send(UiCommand::MutateWatchlist(WatchMutation::SaveGroups {
                groups,
                all_position,
                ungrouped_only: true,
            }));
            false
        }
        KeyCode::Char(' ') if *page == Page::Alerts => {
            if let Some(rule) = snapshot.settings.alert_rules.get(*selected) {
                let _ = bridge.send(UiCommand::MutateAlert(
                    soara_application::ui::AlertMutation::SetEnabled {
                        id: rule.id,
                        enabled: !rule.enabled,
                    },
                ));
            }
            false
        }
        KeyCode::Char('x') if *page == Page::Alerts => {
            if let Some(rule) = snapshot.settings.alert_rules.get(*selected) {
                let _ = bridge.send(UiCommand::MutateAlert(
                    soara_application::ui::AlertMutation::Remove(rule.id),
                ));
            }
            false
        }
        KeyCode::Char('i') if *page == Page::Sync => {
            let _ = bridge.send(UiCommand::Sync(soara_application::ui::SyncChoice::Inspect));
            false
        }
        KeyCode::Char('u') if *page == Page::Sync => {
            local.sync_confirm = Some(SyncChoice::Upload);
            false
        }
        KeyCode::Char('p') if *page == Page::Sync => {
            local.sync_confirm = Some(SyncChoice::Download);
            false
        }
        KeyCode::Char('x') if *page == Page::Sync => {
            let _ = bridge.send(UiCommand::Sync(soara_application::ui::SyncChoice::Ignore));
            false
        }
        KeyCode::Char('i') if *page == Page::Diagnostics => {
            *editing = Some(EditorBuffer::default());
            false
        }
        KeyCode::Char('e') if *page == Page::Diagnostics => {
            let _ = bridge.send(UiCommand::ExportDiagnostics);
            false
        }
        KeyCode::Char('l') if *page == Page::Diagnostics => {
            let _ = bridge.send(UiCommand::OpenDirectory("logs".into()));
            false
        }
        KeyCode::Char('d') if *page == Page::Diagnostics => {
            let _ = bridge.send(UiCommand::OpenDirectory("data".into()));
            false
        }
        KeyCode::Char('c') if *page == Page::Update => {
            let _ = bridge.send(UiCommand::CheckUpdates);
            false
        }
        KeyCode::Char('d') if *page == Page::Update => {
            let _ = bridge.send(UiCommand::DownloadUpdate { accelerated: false });
            false
        }
        KeyCode::Char('x') if *page == Page::Update => {
            let _ = bridge.send(UiCommand::CancelDownload);
            false
        }
        KeyCode::Char('o') if *page == Page::Update => {
            let _ = bridge.send(UiCommand::OpenDownload);
            false
        }
        KeyCode::Tab if *page == Page::Settings => {
            *section = (*section + 1) % snapshot.settings.sections.len().max(1);
            *selected = 0;
            *option_focus = option_focus_for(snapshot, *page, *section, *selected);
            false
        }
        KeyCode::BackTab if *page == Page::Settings => {
            *section = section
                .checked_sub(1)
                .unwrap_or_else(|| snapshot.settings.sections.len().saturating_sub(1));
            *selected = 0;
            *option_focus = option_focus_for(snapshot, *page, *section, *selected);
            false
        }
        KeyCode::Char('s') if *page == Page::Watchlist => {
            let _ = bridge.send(UiCommand::SaveWatchlist);
            false
        }
        KeyCode::Char('s') if *page == Page::Groups => {
            let groups = snapshot.settings.groups.clone();
            let all_position = groups.iter().position(|group| group.is_all).unwrap_or(0);
            let persisted: Vec<_> = groups
                .into_iter()
                .filter(|group| !group.is_all && !group.is_other)
                .collect();
            let _ = bridge.send(UiCommand::MutateWatchlist(WatchMutation::SaveGroups {
                groups: persisted,
                all_position,
                ungrouped_only: true,
            }));
            false
        }
        KeyCode::Char('c') if *page == Page::Alerts => {
            let _ = bridge.send(UiCommand::ClearAlertEvents);
            false
        }
        KeyCode::Char('+') | KeyCode::Char('=') if *page == Page::Settings => {
            adjust_selected_number(snapshot, bridge, *section, *selected, 1.0);
            false
        }
        KeyCode::Char('-') if *page == Page::Settings => {
            adjust_selected_number(snapshot, bridge, *section, *selected, -1.0);
            false
        }
        KeyCode::Left | KeyCode::Right if *page == Page::Settings => {
            if let Some(field) = snapshot
                .settings
                .sections
                .get(*section)
                .and_then(|s| s.fields.get(*selected))
                && field.enabled
            {
                match &field.kind {
                    FieldKind::MultiChoice { options } if !options.is_empty() => {
                        if key == KeyCode::Left {
                            *option_focus = option_focus.saturating_sub(1);
                        } else {
                            *option_focus = (*option_focus + 1).min(options.len() - 1);
                        }
                    }
                    FieldKind::Choice { options } if !options.is_empty() => {
                        if key == KeyCode::Left {
                            *option_focus = option_focus.saturating_sub(1);
                        } else {
                            *option_focus = (*option_focus + 1).min(options.len() - 1);
                        }
                    }
                    _ => {}
                }
            }
            false
        }
        KeyCode::Char(' ') if *page == Page::Settings => {
            if let Some(choice) = selected_sync_action(snapshot, *section, *selected) {
                request_sync_action(choice, bridge, local);
            } else if is_update_action(snapshot, *section, *selected) {
                let _ = bridge.send(UiCommand::CheckUpdates);
            } else if let Some(page) = reset_action_section(snapshot, *section, *selected) {
                let _ = bridge.send(UiCommand::ResetSettingsSection {
                    section: page.into(),
                });
            } else if let Some(field) = snapshot
                .settings
                .sections
                .get(*section)
                .and_then(|s| s.fields.get(*selected))
                && field.enabled
            {
                match &field.kind {
                    FieldKind::Bool => {
                        let _ = bridge.send(UiCommand::SetSetting {
                            key: field.key.clone(),
                            value: json!(!field.value.as_bool().unwrap_or(false)),
                        });
                    }
                    FieldKind::MultiChoice { .. } => {
                        toggle_multi_choice(field, *option_focus, bridge);
                    }
                    FieldKind::Choice { options } if !options.is_empty() => {
                        if let Some((value, _)) = options.get(*option_focus % options.len()) {
                            let _ = bridge.send(UiCommand::SetSetting {
                                key: field.key.clone(),
                                value: json!(value),
                            });
                        }
                    }
                    _ => {}
                }
            }
            false
        }
        KeyCode::Down | KeyCode::Char('j') if *page == Page::Watchlist && local.watch_add_mode => {
            let count = snapshot.settings.search_results.len();
            if count > 0 {
                local.watch_result_focus = (local.watch_result_focus + 1).min(count - 1);
            }
            false
        }
        KeyCode::Up | KeyCode::Char('k') if *page == Page::Watchlist && local.watch_add_mode => {
            local.watch_result_focus = local.watch_result_focus.saturating_sub(1);
            false
        }
        KeyCode::Up | KeyCode::Down
            if *page == Page::Settings && modifiers == KeyModifiers::SHIFT =>
        {
            move_terminal_column_choice(
                snapshot,
                bridge,
                *section,
                *selected,
                option_focus,
                key == KeyCode::Up,
            );
            false
        }
        KeyCode::Char('K') | KeyCode::Char('J') if *page == Page::Settings => {
            move_terminal_column_choice(
                snapshot,
                bridge,
                *section,
                *selected,
                option_focus,
                key == KeyCode::Char('K'),
            );
            false
        }
        KeyCode::Up | KeyCode::Down
            if *page == Page::Groups && modifiers == KeyModifiers::SHIFT =>
        {
            move_watch_group(snapshot, bridge, selected, key == KeyCode::Up);
            false
        }
        KeyCode::Char('K') | KeyCode::Char('J') if *page == Page::Groups => {
            move_watch_group(snapshot, bridge, selected, key == KeyCode::Char('K'));
            false
        }
        KeyCode::Down | KeyCode::Char('j') => {
            let count = page_item_count(snapshot, *page, *section);
            *selected = selected.saturating_add(1).min(count.saturating_sub(1));
            *option_focus = option_focus_for(snapshot, *page, *section, *selected);
            false
        }
        KeyCode::Up | KeyCode::Char('k') => {
            *selected = selected.saturating_sub(1);
            *option_focus = option_focus_for(snapshot, *page, *section, *selected);
            false
        }
        KeyCode::Char('t') if *page == Page::Chart => set_period(bridge, ChartPeriod::Timeline),
        KeyCode::Char('5') if *page == Page::Chart => set_period(bridge, ChartPeriod::FiveDay),
        KeyCode::Char('d') if *page == Page::Chart => set_period(bridge, ChartPeriod::Day),
        KeyCode::Char('w') if *page == Page::Chart => set_period(bridge, ChartPeriod::Week),
        KeyCode::Char('m') if *page == Page::Chart => set_period(bridge, ChartPeriod::Month),
        KeyCode::Enter => activate_selected(
            snapshot,
            bridge,
            page,
            selected,
            *section,
            editing,
            option_focus,
            local,
        ),
        _ => false,
    }
}

fn toggle_index_selection(snapshot: &AppSnapshot, index: usize, bridge: &UiBridge) {
    let mut codes: Vec<String> = snapshot
        .settings
        .indexes
        .iter()
        .map(|item| item.code.clone())
        .collect();
    if let Some(item) = snapshot.settings.available_indexes.get(index) {
        if codes.contains(&item.code) {
            codes.retain(|code| code != &item.code);
        } else {
            codes.push(item.code.clone());
        }
        let _ = bridge.send(UiCommand::MutateWatchlist(WatchMutation::SetIndexes(codes)));
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_mouse(
    mouse: MouseEvent,
    snapshot: &AppSnapshot,
    bridge: &UiBridge,
    page: &mut Page,
    selected: &mut usize,
    section: &mut usize,
    editing: &mut Option<EditorBuffer>,
    option_focus: &mut usize,
    candle_view: &mut CandleViewport,
    market_state: &mut market::MarketState,
    constituent_state: &mut market::ConstituentState,
    local: &mut UiLocalState,
) {
    if matches!(
        mouse.kind,
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
    ) {
        if editing.is_none() && local.sync_confirm.is_none() && local.watch_delete_confirm.is_none()
        {
            let key = if mouse.kind == MouseEventKind::ScrollUp {
                KeyCode::Up
            } else {
                KeyCode::Down
            };
            let _ = handle_key_state(
                key,
                KeyModifiers::NONE,
                snapshot,
                bridge,
                page,
                selected,
                section,
                editing,
                option_focus,
                candle_view,
                market_state,
                constituent_state,
                local,
            );
        }
        return;
    }
    if mouse.kind != MouseEventKind::Down(MouseButton::Left)
        || local.sync_confirm.is_some()
        || local.watch_delete_confirm.is_some()
    {
        return;
    }
    let position = ratatui::layout::Position::new(mouse.column, mouse.row);
    let action = local
        .click_targets
        .borrow()
        .iter()
        .rev()
        .find(|(rect, _)| rect.contains(position))
        .map(|(_, action)| *action);
    let Some(action) = action else {
        return;
    };
    match action {
        ClickAction::Page(next) => {
            if next == Page::Update {
                let _ = bridge.send(UiCommand::CheckUpdates);
            }
            if next != *page {
                local.chart_return = None;
                local.sync_confirm = None;
                reset_watch_edit_state(local);
            }
            switch_page_memory(bridge, *page, next, selected, local);
            *page = next;
            *editing = None;
            *option_focus = option_focus_for(snapshot, next, *section, *selected);
        }
        ClickAction::Group(index) => {
            if let Some(group) = snapshot.groups.get(index) {
                let _ = bridge.send(UiCommand::SelectGroup(group.name.clone()));
            }
        }
        ClickAction::QuoteRow(index) => {
            if index < snapshot.rows.len() {
                if *selected == index {
                    activate_selected(
                        snapshot,
                        bridge,
                        page,
                        selected,
                        *section,
                        editing,
                        option_focus,
                        local,
                    );
                } else {
                    *selected = index;
                }
            }
        }
        ClickAction::ChartPeriod(period) => {
            let _ = set_period(bridge, period);
        }
        ClickAction::ChartToggleMa => {
            if *page == Page::Chart && !snapshot.chart.period.is_timeline() {
                candle_view.show_mas = !candle_view.show_mas;
            }
        }
        ClickAction::ChartZoom(zoom_in) => {
            if *page == Page::Chart && !snapshot.chart.period.is_timeline() {
                candle_view.zoom(snapshot.chart.candles.len(), zoom_in);
            }
        }
        ClickAction::MarketLeftTab(_)
        | ClickAction::MarketRightTab(_)
        | ClickAction::MarketFocusLeft
        | ClickAction::MarketFocusRight
        | ClickAction::MarketFocusIndexes
        | ClickAction::MarketLeftRow(_)
        | ClickAction::MarketRightRow(_)
        | ClickAction::MarketIndex(_) => {
            if let Some(navigation) = market::handle_click(&action, snapshot, bridge, market_state)
            {
                match navigation {
                    market::Navigation::Chart => {
                        local.chart_return = Some(Page::Market);
                        *page = Page::Chart;
                    }
                    market::Navigation::Constituents => {
                        *page = Page::Constituents;
                    }
                }
                *selected = 0;
            }
        }
        ClickAction::ConstituentRow(index) => {
            if let Some(market::Navigation::Chart) =
                market::handle_constituent_click(index, snapshot, bridge, constituent_state)
            {
                local.chart_return = Some(Page::Constituents);
                *page = Page::Chart;
                *selected = 0;
            }
        }
        ClickAction::SettingsRow(index) => {
            let row_count = page_item_count(snapshot, Page::Settings, *section);
            if index < row_count {
                let was_selected = *selected == index;
                *selected = index;
                *option_focus = option_focus_for(snapshot, *page, *section, *selected);
                let direct = snapshot
                    .settings
                    .sections
                    .get(*section)
                    .and_then(|section| section.fields.get(index))
                    .is_some_and(|field| field.enabled && matches!(field.kind, FieldKind::Bool))
                    || selected_sync_action(snapshot, *section, index).is_some()
                    || is_update_action(snapshot, *section, index)
                    || reset_action_section(snapshot, *section, index).is_some();
                if was_selected || direct {
                    activate_selected(
                        snapshot,
                        bridge,
                        page,
                        selected,
                        *section,
                        editing,
                        option_focus,
                        local,
                    );
                }
            }
        }
        ClickAction::SettingsOption(index) => {
            if let Some(field) = snapshot
                .settings
                .sections
                .get(*section)
                .and_then(|section| section.fields.get(*selected))
            {
                match &field.kind {
                    FieldKind::Choice { options } if options.get(index).is_some() => {
                        *option_focus = index;
                        if let Some((value, _)) = options.get(index) {
                            let _ = bridge.send(UiCommand::SetSetting {
                                key: field.key.clone(),
                                value: json!(value),
                            });
                        }
                    }
                    FieldKind::MultiChoice { options } if options.get(index).is_some() => {
                        *option_focus = index;
                        toggle_multi_choice(field, index, bridge);
                    }
                    _ => {}
                }
            }
        }
        ClickAction::WatchlistRow(index) => {
            if local.watch_add_mode {
                let count = snapshot.settings.search_results.len();
                if index < count {
                    if local.watch_result_focus == index {
                        activate_selected(
                            snapshot,
                            bridge,
                            page,
                            selected,
                            *section,
                            editing,
                            option_focus,
                            local,
                        );
                    } else {
                        local.watch_result_focus = index;
                    }
                }
            } else if index < snapshot.settings.watchlist.len() + 1 {
                if *selected == index {
                    activate_selected(
                        snapshot,
                        bridge,
                        page,
                        selected,
                        *section,
                        editing,
                        option_focus,
                        local,
                    );
                } else {
                    *selected = index;
                }
            }
        }
        ClickAction::IndexRow(index) => {
            if index < snapshot.settings.available_indexes.len() {
                if *selected == index {
                    toggle_index_selection(snapshot, index, bridge);
                } else {
                    *selected = index;
                }
            }
        }
        ClickAction::GroupRow(index) => {
            if index < snapshot.settings.groups.len() {
                *selected = index;
            }
        }
        ClickAction::AlertRow(index) => {
            if index < snapshot.settings.alert_rules.len() {
                if *selected == index {
                    if let Some(rule) = snapshot.settings.alert_rules.get(index) {
                        let _ = bridge.send(UiCommand::MutateAlert(
                            soara_application::ui::AlertMutation::SetEnabled {
                                id: rule.id,
                                enabled: !rule.enabled,
                            },
                        ));
                    }
                } else {
                    *selected = index;
                }
            }
        }
    }
}

fn follow_update_visibility(
    visible: bool,
    editing: bool,
    bridge: &UiBridge,
    page: &mut Page,
    selected: &mut usize,
    local: &mut UiLocalState,
) -> bool {
    if visible && !local.update_visible {
        local.pending_update_page = true;
    } else if !visible {
        local.pending_update_page = false;
    }
    local.update_visible = visible;
    if !local.pending_update_page
        || editing
        || local.watch_add_mode
        || local.watch_delete_confirm.is_some()
        || local.sync_confirm.is_some()
    {
        return false;
    }
    local.pending_update_page = false;
    if *page == Page::Update {
        return false;
    }
    switch_page_memory(bridge, *page, Page::Update, selected, local);
    *page = Page::Update;
    local.chart_return = None;
    // Visibility means an existing automatic download/install needs to be
    // shown. Sending CheckUpdates here would start a redundant manual check.
    true
}

fn switch_page_memory(
    bridge: &UiBridge,
    current: Page,
    next: Page,
    selected: &mut usize,
    local: &mut UiLocalState,
) {
    if current == Page::Quotes && next != Page::Quotes {
        local.quotes_selected = *selected;
    }
    switch_page(bridge, current, next, selected);
    if next == Page::Quotes {
        *selected = local.quotes_selected;
    }
}

fn switch_page(bridge: &UiBridge, current: Page, next: Page, selected: &mut usize) {
    if current == next {
        return;
    }
    if current == Page::Chart && next != Page::Chart {
        let _ = bridge.send(UiCommand::CloseChart { hover: false });
    }
    for (window, visible) in [
        (
            soara_application::ui::WindowKind::Settings,
            next == Page::Settings,
        ),
        (
            soara_application::ui::WindowKind::Market,
            next == Page::Market,
        ),
        (
            soara_application::ui::WindowKind::Constituents,
            next == Page::Constituents,
        ),
    ] {
        let _ = bridge.send(UiCommand::SetWindowVisible { window, visible });
    }
    *selected = 0;
}

fn pan_candles(view: &mut CandleViewport, total: usize, direction: isize) {
    if total == 0 {
        view.start = 0;
        return;
    }
    let count = view.count.max(1).min(total);
    let current = view.range(total).start;
    let step = (count / 4).max(1) as isize;
    let next = (current as isize + direction * step).clamp(0, total.saturating_sub(count) as isize);
    view.start = if next as usize == total.saturating_sub(count) {
        usize::MAX
    } else {
        next as usize
    };
}

fn set_period(bridge: &UiBridge, period: ChartPeriod) -> bool {
    let _ = bridge.send(UiCommand::SetChartPeriod {
        period,
        hover: false,
    });
    false
}

fn page_item_count(snapshot: &AppSnapshot, page: Page, section: usize) -> usize {
    match page {
        Page::Quotes => snapshot.rows.len(),
        Page::Settings => snapshot
            .settings
            .sections
            .get(section)
            .map_or(0, |section| {
                section.fields.len()
                    + if section.id == "sync" {
                        SYNC_ACTIONS.len()
                    } else if section.id == "update"
                        || matches!(section.id.as_str(), "ui" | "style" | "list" | "chart")
                    {
                        1
                    } else {
                        0
                    }
            }),
        Page::Watchlist => snapshot.settings.watchlist.len() + 1,
        Page::Indexes => snapshot.settings.available_indexes.len(),
        Page::Groups => snapshot.settings.groups.len(),
        Page::Alerts => snapshot.settings.alert_rules.len(),
        Page::Market => 0,
        Page::Constituents => snapshot.constituents.rows.len(),
        Page::Update | Page::Diagnostics | Page::Sync | Page::Chart => 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn activate_selected(
    snapshot: &AppSnapshot,
    bridge: &UiBridge,
    page: &mut Page,
    selected: &usize,
    section: usize,
    editing: &mut Option<EditorBuffer>,
    option_focus: &mut usize,
    local: &mut UiLocalState,
) -> bool {
    match *page {
        Page::Quotes => {
            if let Some(row) = snapshot.rows.get(*selected) {
                let _ = bridge.send(UiCommand::OpenChart {
                    code: row.code.clone(),
                    name: row.name.clone(),
                    period: ChartPeriod::Timeline,
                    hover: false,
                });
                local.quotes_selected = *selected;
                local.chart_return = Some(Page::Quotes);
                *page = Page::Chart;
            }
        }
        Page::Watchlist => {
            if local.watch_add_mode {
                if let Some(item) = snapshot
                    .settings
                    .search_results
                    .get(local.watch_result_focus)
                {
                    let _ =
                        bridge.send(UiCommand::MutateWatchlist(WatchMutation::Add(item.clone())));
                }
                let _ = bridge.send(UiCommand::Search(String::new()));
                local.watch_add_mode = false;
                local.watch_add_query.clear();
                local.watch_result_focus = 0;
            } else if *selected == 0 {
                enter_watch_add_mode(local, editing, bridge);
            } else {
                start_watch_cost_edit(snapshot, *selected - 1, editing, local);
            }
        }
        Page::Settings => {
            if let Some(choice) = selected_sync_action(snapshot, section, *selected) {
                request_sync_action(choice, bridge, local);
                return false;
            }
            if is_update_action(snapshot, section, *selected) {
                let _ = bridge.send(UiCommand::CheckUpdates);
                return false;
            }
            if let Some(page) = reset_action_section(snapshot, section, *selected) {
                let _ = bridge.send(UiCommand::ResetSettingsSection {
                    section: page.into(),
                });
                return false;
            }
            if let Some(field) = snapshot
                .settings
                .sections
                .get(section)
                .and_then(|s| s.fields.get(*selected))
                && field.enabled
            {
                match &field.kind {
                    FieldKind::Bool => {
                        let _ = bridge.send(UiCommand::SetSetting {
                            key: field.key.clone(),
                            value: json!(!field.value.as_bool().unwrap_or(false)),
                        });
                    }
                    FieldKind::Choice { options } => {
                        if !options.is_empty() {
                            let value = options
                                .get(*option_focus % options.len())
                                .map(|(value, _)| value.clone())
                                .unwrap_or_default();
                            let _ = bridge.send(UiCommand::SetSetting {
                                key: field.key.clone(),
                                value: json!(value),
                            });
                        }
                    }
                    FieldKind::MultiChoice { options } => {
                        if let Some((value, _)) = options.get(*option_focus % options.len().max(1))
                        {
                            let mut values = field.value.as_array().cloned().unwrap_or_default();
                            let candidate = value
                                .parse::<i64>()
                                .map(|n| json!(n))
                                .unwrap_or_else(|_| json!(value));
                            if values.contains(&candidate) {
                                values.retain(|v| v != &candidate);
                            } else {
                                values.push(candidate);
                            }
                            let _ = bridge.send(UiCommand::SetSetting {
                                key: field.key.clone(),
                                value: Value::Array(values),
                            });
                        }
                    }
                    _ => {
                        let text = if matches!(field.kind, FieldKind::Color) {
                            color_hex(&field.value).unwrap_or_default()
                        } else {
                            field
                                .value
                                .as_str()
                                .map(str::to_owned)
                                .unwrap_or_else(|| field.value.to_string())
                        };
                        *editing = Some(text.into());
                    }
                }
            }
        }
        Page::Market | Page::Constituents => {}
        Page::Update => {
            let _ = bridge.send(UiCommand::DownloadUpdate { accelerated: false });
        }
        _ => {}
    }
    false
}

fn option_focus_for(snapshot: &AppSnapshot, page: Page, section: usize, selected: usize) -> usize {
    if page != Page::Settings {
        return 0;
    }
    let Some(field) = snapshot
        .settings
        .sections
        .get(section)
        .and_then(|section| section.fields.get(selected))
    else {
        return 0;
    };
    if let FieldKind::Choice { options } = &field.kind {
        let current = field.value.as_str().unwrap_or_default();
        return options
            .iter()
            .position(|(value, _)| value == current)
            .unwrap_or(0);
    }
    0
}

fn adjust_selected_number(
    snapshot: &AppSnapshot,
    bridge: &UiBridge,
    section: usize,
    selected: usize,
    direction: f64,
) {
    if let Some(field) = snapshot
        .settings
        .sections
        .get(section)
        .and_then(|section| section.fields.get(selected))
        && field.enabled
        && let FieldKind::Number { min, max, step } = &field.kind
        && let Some(current) = field.value.as_f64()
    {
        let value = (current + direction * step).clamp(*min, *max);
        let value = if field.value.is_i64() || field.value.is_u64() {
            json!(value.round() as i64)
        } else {
            json!(value)
        };
        let _ = bridge.send(UiCommand::SetSetting {
            key: field.key.clone(),
            value,
        });
    }
}

fn toggle_multi_choice(field: &SettingField, focus: usize, bridge: &UiBridge) {
    if let FieldKind::MultiChoice { options } = &field.kind
        && let Some((value, _)) = options.get(focus)
    {
        let mut values = field.value.as_array().cloned().unwrap_or_default();
        let candidate = value
            .parse::<i64>()
            .map(|n| json!(n))
            .unwrap_or_else(|_| json!(value));
        if values.contains(&candidate) {
            values.retain(|v| v != &candidate);
        } else {
            values.push(candidate);
        }
        let _ = bridge.send(UiCommand::SetSetting {
            key: field.key.clone(),
            value: Value::Array(values),
        });
    }
}

fn reset_watch_edit_state(local: &mut UiLocalState) {
    local.cost_edit_code = None;
    local.watch_add_mode = false;
    local.watch_add_query.clear();
    local.watch_result_focus = 0;
    local.watch_delete_confirm = None;
}

fn enter_watch_add_mode(
    local: &mut UiLocalState,
    editing: &mut Option<EditorBuffer>,
    bridge: &UiBridge,
) {
    local.cost_edit_code = None;
    local.watch_add_mode = true;
    local.watch_add_query.clear();
    local.watch_result_focus = 0;
    *editing = Some(EditorBuffer::default());
    let _ = bridge.send(UiCommand::Search(String::new()));
}

fn exit_watch_add_mode(
    local: &mut UiLocalState,
    editing: &mut Option<EditorBuffer>,
    bridge: &UiBridge,
) {
    local.watch_add_mode = false;
    local.watch_add_query.clear();
    local.watch_result_focus = 0;
    *editing = None;
    let _ = bridge.send(UiCommand::Search(String::new()));
}

fn start_watch_cost_edit(
    snapshot: &AppSnapshot,
    watchlist_index: usize,
    editing: &mut Option<EditorBuffer>,
    local: &mut UiLocalState,
) {
    if let Some(item) = snapshot.settings.watchlist.get(watchlist_index) {
        local.cost_edit_code = Some(item.code.clone());
        local.watch_add_mode = false;
        *editing = Some(
            item.cost
                .map(|value| format!("{value}"))
                .unwrap_or_default()
                .into(),
        );
    }
}

fn move_watch_group(snapshot: &AppSnapshot, bridge: &UiBridge, selected: &mut usize, up: bool) {
    let groups = &snapshot.settings.groups;
    let index = *selected;
    let Some(group) = groups.get(index) else {
        return;
    };
    if group.is_all || group.is_other {
        return;
    }
    let target = if up {
        match index.checked_sub(1) {
            Some(target) => target,
            None => return,
        }
    } else {
        index + 1
    };
    let Some(neighbor) = groups.get(target) else {
        return;
    };
    if neighbor.is_all || neighbor.is_other {
        return;
    }
    let mut reordered = groups.clone();
    reordered.swap(index, target);
    let all_position = reordered.iter().position(|group| group.is_all).unwrap_or(0);
    let _ = bridge.send(UiCommand::MutateWatchlist(WatchMutation::SaveGroups {
        groups: reordered,
        all_position,
        ungrouped_only: true,
    }));
    *selected = target;
}

fn move_terminal_column_choice(
    snapshot: &AppSnapshot,
    bridge: &UiBridge,
    section: usize,
    selected: usize,
    option_focus: &mut usize,
    up: bool,
) {
    let Some(field) = snapshot
        .settings
        .sections
        .get(section)
        .and_then(|section| section.fields.get(selected))
    else {
        return;
    };
    if field.key != "appearance.terminal_visible_columns" {
        return;
    }
    let FieldKind::MultiChoice { options } = &field.kind else {
        return;
    };
    let mut ids: Vec<i32> = options
        .iter()
        .filter_map(|(value, _)| value.parse::<i32>().ok())
        .collect();
    if ids.len() < 2 {
        return;
    }
    let index = (*option_focus).min(ids.len() - 1);
    let target = if up {
        match index.checked_sub(1) {
            Some(target) => target,
            None => return,
        }
    } else if index + 1 < ids.len() {
        index + 1
    } else {
        return;
    };
    ids.swap(index, target);
    *option_focus = target;
    let _ = bridge.send(UiCommand::SetSetting {
        key: "appearance.terminal_column_order".into(),
        value: json!(ids),
    });
}

fn strip_order_number(label: &str) -> &str {
    label
        .split_once(". ")
        .map(|(_, rest)| rest)
        .unwrap_or(label)
}

fn color_hex(value: &Value) -> Option<String> {
    let r = value.get("r")?.as_u64()?;
    let g = value.get("g")?.as_u64()?;
    let b = value.get("b")?.as_u64()?;
    Some(format!("#{r:02X}{g:02X}{b:02X}"))
}

fn setting_value(field: &SettingField, text: &str) -> Result<Value, String> {
    match &field.kind {
        FieldKind::Number { .. } => {
            if field.value.is_i64() || field.value.is_u64() {
                text.trim()
                    .parse::<i64>()
                    .map(|v| json!(v))
                    .map_err(|_| "请输入整数".into())
            } else {
                text.trim()
                    .parse::<f64>()
                    .map(|v| json!(v))
                    .map_err(|_| "请输入数字".into())
            }
        }
        FieldKind::Text | FieldKind::Secret => Ok(json!(text)),
        FieldKind::Color => Ok(json!(text)),
        _ => Err("此设置类型不能文本编辑".into()),
    }
}

fn resolve_theme(environment: ThemeEnvironment, snapshot: &AppSnapshot) -> Theme {
    let preference = match snapshot.terminal_style.theme {
        soara_application::ui::TerminalTheme::Auto => ThemePreference::Auto,
        soara_application::ui::TerminalTheme::Light => ThemePreference::Light,
        soara_application::ui::TerminalTheme::Dark => ThemePreference::Dark,
        soara_application::ui::TerminalTheme::Custom => ThemePreference::Custom,
    };
    environment.resolve(
        preference,
        snapshot.terminal_style.color_enabled,
        snapshot.terminal_style.bold,
        &snapshot.floating_style,
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn draw(
    frame: &mut Frame<'_>,
    snapshot: &AppSnapshot,
    page: Page,
    selected: usize,
    section: usize,
    editing: Option<&EditorBuffer>,
    option_focus: usize,
    candle_view: CandleViewport,
    show_function_menu: bool,
    market_state: &mut market::MarketState,
    constituent_state: &mut market::ConstituentState,
) {
    draw_with_theme(
        frame,
        snapshot,
        resolve_theme(ThemeEnvironment::default(), snapshot),
        page,
        selected,
        section,
        editing,
        option_focus,
        candle_view,
        show_function_menu,
        market_state,
        constituent_state,
        &UiLocalState::default(),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_with_theme(
    frame: &mut Frame<'_>,
    snapshot: &AppSnapshot,
    theme: Theme,
    page: Page,
    selected: usize,
    section: usize,
    editing: Option<&EditorBuffer>,
    option_focus: usize,
    candle_view: CandleViewport,
    show_function_menu: bool,
    market_state: &mut market::MarketState,
    constituent_state: &mut market::ConstituentState,
    local: &UiLocalState,
) {
    let area = frame.area();
    local.click_targets.borrow_mut().clear();
    frame.render_widget(Block::default().style(theme.base()), area);
    let show_function_menu = show_function_menu && area.height > 0;
    let content = Rect {
        height: area.height.saturating_sub(u16::from(show_function_menu)),
        ..area
    };
    match page {
        Page::Quotes => draw_quotes(frame, content, snapshot, selected, theme, local),
        Page::Chart => {
            charts::draw_chart_with_theme(frame, content, snapshot, candle_view, theme, local)
        }
        Page::Settings => draw_settings(
            frame,
            content,
            snapshot,
            selected,
            section,
            editing,
            option_focus,
            theme,
            local.sync_confirm,
            local,
        ),
        Page::Market => market::draw_with_styles(
            frame,
            content,
            snapshot,
            market_state,
            market_styles(theme),
            local,
        ),
        Page::Constituents => market::draw_constituents_with_styles(
            frame,
            content,
            snapshot,
            constituent_state,
            market_styles(theme),
            local,
        ),
        Page::Watchlist => {
            draw_watchlist(frame, content, snapshot, selected, editing, theme, local)
        }
        Page::Indexes => draw_indexes(frame, content, snapshot, selected, local),
        Page::Groups => draw_groups(frame, content, snapshot, selected, local),
        Page::Alerts => draw_alerts(frame, content, snapshot, selected, local),
        Page::Sync => draw_sync(frame, content, snapshot, local.sync_confirm, theme),
        Page::Update => draw_update(frame, content, snapshot),
        Page::Diagnostics => draw_diagnostics(frame, content, snapshot, editing),
    }
    if page == Page::Watchlist
        && let Some((code, name)) = local.watch_delete_confirm.as_ref()
    {
        draw_watch_delete_confirm(frame, content, name, code, theme);
    }
    if show_function_menu {
        draw_function_menu(
            frame,
            area,
            page,
            theme,
            snapshot.terminal_style.page_shortcut_modifier,
            local,
        );
    }
    if !snapshot.terminal_style.show_borders {
        remove_border_glyphs(frame);
    }
    // Enforce global controls even on widgets with their own default styles.
    for cell in &mut frame.buffer_mut().content {
        if cell.bg == Color::Reset {
            cell.set_bg(theme.color(theme.background));
        }
        if cell.fg == Color::Reset {
            cell.set_fg(theme.color(theme.foreground));
        }
        if !theme.enabled {
            cell.set_fg(Color::Reset).set_bg(Color::Reset);
        }
        if !theme.bold && page != Page::Chart {
            cell.modifier.remove(Modifier::BOLD);
        }
    }
}

fn remove_border_glyphs(frame: &mut Frame<'_>) {
    let border_symbols = ["┌", "┐", "└", "┘", "├", "┤", "┬", "┴", "┼", "│", "─"];
    for cell in &mut frame.buffer_mut().content {
        if border_symbols.contains(&cell.symbol()) {
            cell.set_symbol(" ");
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_settings(
    frame: &mut Frame<'_>,
    area: Rect,
    snapshot: &AppSnapshot,
    selected: usize,
    section_index: usize,
    editing: Option<&EditorBuffer>,
    option_focus: usize,
    theme: Theme,
    sync_confirm: Option<SyncChoice>,
    local: &UiLocalState,
) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(2),
            Constraint::Length(2),
        ])
        .split(area);
    let section = snapshot.settings.sections.get(section_index);
    let title = section.map_or("设置", |s| s.title.as_str());
    let tabs = snapshot
        .settings
        .sections
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let style = if index == section_index {
                theme.heading()
            } else {
                theme.text(theme.muted)
            };
            Span::styled(format!(" {}:{} ", index + 1, item.title), style)
        });
    frame.render_widget(
        Paragraph::new(Line::from_iter(tabs))
            .block(Block::default().title(title).borders(Borders::BOTTOM)),
        chunks[0],
    );
    let fields = section.map(|s| s.fields.as_slice()).unwrap_or_default();
    let is_sync = section.is_some_and(|section| section.id == "sync");
    let is_update = section.is_some_and(|section| section.id == "update");
    let is_style_reset = section
        .is_some_and(|section| matches!(section.id.as_str(), "ui" | "style" | "list" | "chart"));
    let mut rows: Vec<Row> = Vec::new();
    let mut row_targets: Vec<usize> = Vec::new();
    let mut selected_row = 0_usize;
    let mut last_category: Option<&str> = None;
    for (index, field) in fields.iter().enumerate() {
        if !field.category.is_empty() && last_category != Some(field.category.as_str()) {
            last_category = Some(field.category.as_str());
            rows.push(
                Row::new(vec![format!("── {} ──", field.category), String::new()])
                    .style(Style::default().add_modifier(Modifier::BOLD)),
            );
            row_targets.push(index);
        }
        if index == selected {
            selected_row = rows.len();
        }
        let marker = if index == selected { "›" } else { " " };
        let value = if index == selected {
            editing
                .map(|editor| editor_display(editor, field))
                .unwrap_or_else(|| setting_display_value(field, option_focus))
        } else {
            setting_display_value(field, 0)
        };
        let state = if index == selected {
            Style::default().add_modifier(Modifier::REVERSED)
        } else if !field.enabled {
            theme.text(theme.muted)
        } else {
            Style::default()
        };
        rows.push(Row::new(vec![format!("{marker} {}", field.label), value]).style(state));
        row_targets.push(index);
    }
    if is_style_reset {
        let index = fields.len();
        if index == selected {
            selected_row = rows.len();
        }
        let marker = if index == selected { "›" } else { " " };
        let state = if index == selected {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default()
        };
        rows.push(
            Row::new(vec![
                format!("{marker} 恢复默认"),
                "将本页全部设置恢复为默认值 · Enter/Space 执行".into(),
            ])
            .style(state),
        );
        row_targets.push(index);
    }
    if is_update {
        let index = fields.len();
        if index == selected {
            selected_row = rows.len();
        }
        let marker = if index == selected { "›" } else { " " };
        let state = if index == selected {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default()
        };
        rows.push(
            Row::new(vec![
                format!("{marker} 检查更新"),
                "立即检查 GitHub 发布版本 · Enter/Space 执行".into(),
            ])
            .style(state),
        );
        row_targets.push(index);
    }
    if is_sync {
        for (action_index, (label, key, choice)) in SYNC_ACTIONS.iter().enumerate() {
            let index = fields.len() + action_index;
            if index == selected {
                selected_row = rows.len();
            }
            let marker = if index == selected { "›" } else { " " };
            let state = if index == selected {
                Style::default().add_modifier(Modifier::REVERSED)
            } else {
                Style::default()
            };
            rows.push(
                Row::new(vec![
                    format!("{marker} {label}"),
                    format!(
                        "快捷键 {key} · Enter 执行 · {}",
                        sync_action_description(*choice)
                    ),
                ])
                .style(state),
            );
            row_targets.push(index);
        }
    }
    let row_count = rows.len();
    let table = Table::new(
        rows,
        [Constraint::Percentage(38), Constraint::Percentage(62)],
    )
    .header(Row::new(vec!["设置项", "当前值"]).style(Style::default().add_modifier(Modifier::BOLD)))
    .block(Block::default().borders(Borders::ALL));
    let mut table_state = TableState::default();
    if row_count > 0 {
        table_state.select(Some(selected_row.min(row_count - 1)));
    }
    let table_area = if let Some(field) = fields.get(selected)
        && matches!(
            field.kind,
            FieldKind::MultiChoice { .. } | FieldKind::Choice { .. }
        ) {
        let panes = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(48), Constraint::Percentage(52)])
            .split(chunks[1]);
        frame.render_stateful_widget(table, panes[0], &mut table_state);
        draw_choice_options(frame, panes[1], field, option_focus, local);
        panes[0]
    } else {
        frame.render_stateful_widget(table, chunks[1], &mut table_state);
        chunks[1]
    };
    record_table_rows(
        local,
        table_area,
        true,
        true,
        1,
        table_state.offset(),
        row_count,
        |row| ClickAction::SettingsRow(row_targets.get(row).copied().unwrap_or(0)),
    );
    let hint = if let Some(field) = fields.get(selected) {
        let control = if field.key == "appearance.terminal_visible_columns" {
            "←/→ 选择列  Space/Enter 显示/隐藏  J/K 调整顺序"
        } else {
            match &field.kind {
                FieldKind::Bool => "Enter/Space 勾选",
                FieldKind::MultiChoice { .. } | FieldKind::Choice { .. } => {
                    "←/→ 选择选项  Space/Enter 勾选"
                }
                _ => "Enter 编辑  ←/→ 移动光标",
            }
        };
        format!(
            "{control} · ↑/↓ 切换项目 · Tab/Shift-Tab 切换分类 · {} · {}",
            field.help, snapshot.settings.status
        )
    } else if let Some(choice) = selected_sync_action(snapshot, section_index, selected) {
        format!(
            "Enter/Space 执行 · ↑/↓ 切换项目 · Tab/Shift-Tab 切换分类 · {} · {}",
            sync_action_description(choice),
            snapshot.settings.status
        )
    } else if is_update_action(snapshot, section_index, selected) {
        format!(
            "Enter/Space 执行 · 立即检查更新 · ↑/↓ 切换项目 · Tab/Shift-Tab 切换分类 · {}",
            snapshot.settings.status
        )
    } else if reset_action_section(snapshot, section_index, selected).is_some() {
        format!(
            "Enter/Space 执行 · 恢复本页全部默认设置 · ↑/↓ 切换项目 · Tab/Shift-Tab 切换分类 · {}",
            snapshot.settings.status
        )
    } else {
        "↑/↓ 选择  Tab 切换分类  Esc 返回".into()
    };
    let footer_text = editing
        .and_then(|editor| editor.error.as_deref())
        .unwrap_or(&hint);
    frame.render_widget(
        Paragraph::new(footer_text).wrap(ratatui::widgets::Wrap { trim: true }),
        chunks[2],
    );
    if let Some(choice) = sync_confirm {
        draw_sync_confirm(frame, area, choice, theme);
    }
}

fn draw_choice_options(
    frame: &mut Frame<'_>,
    area: Rect,
    field: &SettingField,
    option_focus: usize,
    local: &UiLocalState,
) {
    let options: &[(String, String)] = match &field.kind {
        FieldKind::MultiChoice { options } | FieldKind::Choice { options } => options,
        _ => return,
    };
    let rows = options.iter().map(|(value, label)| {
        let checked = match &field.kind {
            FieldKind::MultiChoice { .. } => {
                let values = field.value.as_array().cloned().unwrap_or_default();
                let candidate = value
                    .parse::<i64>()
                    .map(|number| json!(number))
                    .unwrap_or_else(|_| json!(value));
                values.contains(&candidate)
            }
            FieldKind::Choice { .. } => field.value.as_str() == Some(value.as_str()),
            _ => false,
        };
        let marker = if checked { "[x]" } else { "[ ]" };
        Row::new(vec![marker, label.as_str()])
    });
    let table = Table::new(rows, [Constraint::Length(5), Constraint::Percentage(95)])
        .header(Row::new(vec!["", "选项"]).style(Style::default().add_modifier(Modifier::BOLD)))
        .block(
            Block::default()
                .title(field.label.as_str())
                .borders(Borders::ALL),
        )
        .row_highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    let mut state = TableState::default();
    if !options.is_empty() {
        state.select(Some(option_focus.min(options.len() - 1)));
    }
    let row_count = options.len();
    frame.render_stateful_widget(table, area, &mut state);
    record_table_rows(
        local,
        area,
        true,
        true,
        1,
        state.offset(),
        row_count,
        ClickAction::SettingsOption,
    );
}

fn editor_display(editor: &EditorBuffer, field: &SettingField) -> String {
    if matches!(field.kind, FieldKind::Secret) {
        return format!("{}|", "•".repeat(editor.text.chars().count()));
    }
    let before = &editor.text[..editor.cursor];
    let after = &editor.text[editor.cursor..];
    format!("{before}|{after}")
}

fn setting_display_value(field: &SettingField, _option_focus: usize) -> String {
    match &field.kind {
        FieldKind::Secret => {
            if field.value.as_str().is_some_and(|s| !s.is_empty()) {
                "••••••••".into()
            } else {
                "(空)".into()
            }
        }
        FieldKind::Bool => if field.value.as_bool().unwrap_or(false) {
            "[x]"
        } else {
            "[ ]"
        }
        .into(),
        FieldKind::MultiChoice { options } => {
            if field.key == "appearance.terminal_visible_columns" {
                let values = field.value.as_array().cloned().unwrap_or_default();
                let selected: Vec<&str> = options
                    .iter()
                    .filter(|(value, _)| {
                        let candidate = value
                            .parse::<i64>()
                            .map(|number| json!(number))
                            .unwrap_or_else(|_| json!(value));
                        values.contains(&candidate)
                    })
                    .map(|(_, label)| strip_order_number(label))
                    .collect();
                if selected.is_empty() {
                    "（无）".into()
                } else {
                    selected.join(" ")
                }
            } else {
                let count = field.value.as_array().map_or(0, Vec::len);
                format!("{count} 项已勾选")
            }
        }
        FieldKind::Choice { options } => {
            let current = field.value.as_str().unwrap_or_default();
            options
                .iter()
                .find(|(value, _)| value == current)
                .map(|(_, label)| label.clone())
                .unwrap_or_else(|| current.to_owned())
        }
        FieldKind::Color => color_hex(&field.value).unwrap_or_else(|| field.value.to_string()),
        _ => field
            .value
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| field.value.to_string()),
    }
}

fn market_styles(theme: Theme) -> market::MarketStyles {
    let accent = if theme.bold {
        theme.heading()
    } else {
        theme.text(theme.accent)
    };
    let selected = theme.selected();
    market::MarketStyles {
        base: theme.base(),
        muted: theme.text(theme.muted),
        up: theme.text(theme.up),
        down: theme.text(theme.down),
        flat: theme.text(theme.flat),
        limit_up: theme.text(theme.up),
        limit_down: theme.text(theme.down),
        accent,
        error: theme.text(theme.warning),
        selected,
    }
}

fn cursor_input_line(prefix: &str, editor: &EditorBuffer, theme: Theme) -> Line<'static> {
    let base = theme.base();
    let cursor_style = theme.selected();
    let cursor = editor.cursor.min(editor.text.len());
    let before = &editor.text[..cursor];
    let after = &editor.text[cursor..];
    let mut spans = vec![Span::styled(prefix.to_owned(), theme.text(theme.accent))];
    if !before.is_empty() {
        spans.push(Span::styled(before.to_owned(), base));
    }
    let mut chars = after.chars();
    if let Some(character) = chars.next() {
        spans.push(Span::styled(character.to_string(), cursor_style));
        let rest = chars.as_str();
        if !rest.is_empty() {
            spans.push(Span::styled(rest.to_owned(), base));
        }
    } else {
        spans.push(Span::styled(" ".to_owned(), cursor_style));
    }
    Line::from(spans)
}

fn draw_watch_delete_confirm(
    frame: &mut Frame<'_>,
    area: Rect,
    name: &str,
    code: &str,
    theme: Theme,
) {
    let width = area.width.clamp(24, 64);
    let height = area.height.clamp(5, 8);
    let rect = Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(format!("确认删除 {} ({})？", name, short_code(code))),
            Line::from("同时会从所有分组中移除该股票。"),
            Line::from(""),
            Line::from("Enter / y 确认 · Esc / n 取消"),
        ])
        .block(
            Block::default()
                .title("确认删除自选")
                .title_style(theme.heading())
                .border_style(theme.text(theme.warning))
                .borders(Borders::ALL),
        )
        .style(theme.base())
        .wrap(ratatui::widgets::Wrap { trim: true }),
        rect,
    );
}

fn draw_watchlist(
    frame: &mut Frame<'_>,
    area: Rect,
    snapshot: &AppSnapshot,
    selected: usize,
    editing: Option<&EditorBuffer>,
    theme: Theme,
    local: &UiLocalState,
) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(1),
        ])
        .split(area);
    let header_inner = chunks[0];
    let cost_item = local.cost_edit_code.as_deref().and_then(|code| {
        snapshot
            .settings
            .watchlist
            .iter()
            .find(|item| item.code == code)
    });
    let cursor_position = editing.map(|editor| {
        (
            editor.text[..editor.cursor.min(editor.text.len())]
                .chars()
                .count(),
            editor.text.chars().count(),
        )
    });
    let (line1, line2) = if let Some(code) = local.cost_edit_code.as_deref() {
        let name = cost_item.map(|item| item.name.as_str()).unwrap_or("");
        let cost = cost_item
            .and_then(|item| item.cost)
            .map(|value| format!("{value:.3}"))
            .unwrap_or_else(|| "未设置".into());
        let cursor = cursor_position
            .map(|(position, total)| format!(" · 光标 {position}/{total}"))
            .unwrap_or_default();
        (
            Line::styled(
                format!(
                    "编辑成本: {name} ({}) · 当前成本 {cost}{cursor}",
                    short_code(code)
                ),
                theme.heading(),
            ),
            editing
                .map(|editor| cursor_input_line("新成本: ", editor, theme))
                .unwrap_or_default(),
        )
    } else if local.watch_add_mode {
        let info = if editing.is_some() {
            let cursor = cursor_position
                .map(|(position, total)| format!(" · 光标 {position}/{total}"))
                .unwrap_or_default();
            format!("添加股票 · 输入代码或名称，Enter 搜索{cursor}")
        } else if snapshot.settings.search_loading {
            "添加股票 · 搜索中…".into()
        } else if !local.watch_add_query.is_empty() {
            format!(
                "添加股票 · 搜索“{}” · {} 条结果",
                local.watch_add_query,
                snapshot.settings.search_results.len()
            )
        } else {
            "添加股票 · 输入代码或名称搜索".into()
        };
        (
            Line::styled(info, theme.heading()),
            editing
                .map(|editor| cursor_input_line("搜索: ", editor, theme))
                .unwrap_or_default(),
        )
    } else {
        let add_style = if selected == 0 {
            theme.selected()
        } else {
            theme.heading()
        };
        local.push_click(
            Rect::new(header_inner.x, header_inner.y + 1, header_inner.width, 1),
            ClickAction::WatchlistRow(0),
        );
        (
            Line::styled(" ＋ 添加股票", add_style),
            Line::styled(
                format!("已添加 {} 只自选", snapshot.settings.watchlist.len()),
                theme.text(theme.muted),
            ),
        )
    };
    let page_title = if local.cost_edit_code.is_some() {
        "自选管理 · 编辑成本"
    } else if local.watch_add_mode {
        "自选管理 · 添加股票"
    } else {
        "自选管理"
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::styled(page_title, theme.heading()),
            line1,
            line2,
        ]),
        header_inner,
    );
    let help = if local.cost_edit_code.is_some() {
        "←/→ 移动光标 · Backspace/Delete 删除字符 · Enter 保存（留空清除成本） · Esc 取消"
    } else if local.watch_add_mode {
        "输入代码或名称后 Enter 搜索 · ↑/↓ 选择结果 · Enter/a 添加 · / 重新输入 · Esc 返回"
    } else {
        "↑/↓ 选择 · Enter 添加/编辑成本 · e 编辑成本 · Del/Backspace 删除（需确认） · s 保存 · Esc 返回"
    };
    frame.render_widget(
        Paragraph::new(help).style(theme.text(theme.muted)),
        chunks[1],
    );
    if local.watch_add_mode {
        let block = Block::default().title("搜索结果").borders(Borders::ALL);
        let inner = block.inner(chunks[2]);
        let results = &snapshot.settings.search_results;
        if results.is_empty() {
            frame.render_widget(block, chunks[2]);
            let message = if snapshot.settings.search_loading {
                "正在搜索…"
            } else if snapshot.settings.search_error.is_some() {
                ""
            } else if local.watch_add_query.is_empty() {
                "输入代码或名称后按 Enter 搜索"
            } else {
                "没有找到匹配结果"
            };
            if !message.is_empty() {
                frame.render_widget(
                    Paragraph::new(message).style(theme.text(theme.muted)),
                    inner,
                );
            }
        } else {
            let rows = results
                .iter()
                .map(|item| Row::new(vec![item.name.clone(), short_code(&item.code).to_owned()]));
            let table = Table::new(
                rows,
                [Constraint::Percentage(55), Constraint::Percentage(45)],
            )
            .header(Row::new(vec!["搜索结果", "代码"]))
            .block(block)
            .row_highlight_style(Style::default().add_modifier(Modifier::REVERSED));
            let mut state = TableState::default();
            state.select(Some(local.watch_result_focus.min(results.len() - 1)));
            frame.render_stateful_widget(table, chunks[2], &mut state);
            record_table_rows(
                local,
                chunks[2],
                true,
                true,
                1,
                state.offset(),
                results.len(),
                ClickAction::WatchlistRow,
            );
        }
    } else {
        let block = Block::default().title("已添加").borders(Borders::ALL);
        let inner = block.inner(chunks[2]);
        if snapshot.settings.watchlist.is_empty() {
            frame.render_widget(block, chunks[2]);
            frame.render_widget(
                Paragraph::new("尚未添加自选股票，选择上方“添加股票”搜索添加")
                    .style(theme.text(theme.muted)),
                inner,
            );
        } else {
            let entries = snapshot.settings.watchlist.iter().map(|item| {
                Row::new(vec![
                    item.name.clone(),
                    short_code(&item.code).to_owned(),
                    item.cost
                        .map(|value| format!("{value:.3}"))
                        .unwrap_or_default(),
                ])
            });
            let table = Table::new(
                entries,
                [
                    Constraint::Percentage(40),
                    Constraint::Percentage(35),
                    Constraint::Percentage(25),
                ],
            )
            .header(Row::new(vec!["自选", "代码", "成本"]))
            .block(block)
            .row_highlight_style(Style::default().add_modifier(Modifier::REVERSED));
            let mut state = TableState::default();
            if selected >= 1 {
                state.select(Some(
                    (selected - 1).min(snapshot.settings.watchlist.len() - 1),
                ));
            }
            frame.render_stateful_widget(table, chunks[2], &mut state);
            record_table_rows(
                local,
                chunks[2],
                true,
                true,
                1,
                state.offset(),
                snapshot.settings.watchlist.len(),
                |row| ClickAction::WatchlistRow(row + 1),
            );
        }
    }
    let status = snapshot
        .settings
        .search_error
        .as_deref()
        .or_else(|| editing.and_then(|editor| editor.error.as_deref()))
        .or_else(|| {
            (!snapshot.settings.status.is_empty()).then_some(snapshot.settings.status.as_str())
        })
        .unwrap_or("");
    let status_error = snapshot.settings.search_error.is_some()
        || editing.is_some_and(|editor| editor.error.is_some());
    frame.render_widget(
        Paragraph::new(status).style(theme.text(if status_error {
            theme.warning
        } else {
            theme.muted
        })),
        chunks[3],
    );
}

fn draw_indexes(
    frame: &mut Frame<'_>,
    area: Rect,
    snapshot: &AppSnapshot,
    selected: usize,
    local: &UiLocalState,
) {
    let selected_codes: std::collections::BTreeSet<_> = snapshot
        .settings
        .indexes
        .iter()
        .map(|item| item.code.as_str())
        .collect();
    let rows = snapshot.settings.available_indexes.iter().map(|item| {
        let checked = if selected_codes.contains(item.code.as_str()) {
            "[x]"
        } else {
            "[ ]"
        };
        Row::new(vec![
            checked.to_owned(),
            item.name.clone(),
            short_code(&item.code).to_owned(),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(5),
            Constraint::Percentage(35),
            Constraint::Percentage(60),
        ],
    )
    .header(Row::new(vec!["选中", "指数", "代码"]))
    .block(
        Block::default()
            .title("指数显示选择 · Space 勾选/取消 · Esc 返回")
            .borders(Borders::ALL),
    )
    .row_highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    let mut state = ratatui::widgets::TableState::default();
    if !snapshot.settings.available_indexes.is_empty() {
        state.select(Some(
            selected.min(snapshot.settings.available_indexes.len() - 1),
        ));
    }
    frame.render_stateful_widget(table, area, &mut state);
    record_table_rows(
        local,
        area,
        true,
        true,
        1,
        state.offset(),
        snapshot.settings.available_indexes.len(),
        ClickAction::IndexRow,
    );
}

fn draw_groups(
    frame: &mut Frame<'_>,
    area: Rect,
    snapshot: &AppSnapshot,
    selected: usize,
    local: &UiLocalState,
) {
    let rows = snapshot.settings.groups.iter().map(|group| {
        let codes: Vec<_> = group
            .codes
            .iter()
            .map(|code| short_code(code).to_owned())
            .collect();
        Row::new(vec![group.name.clone(), codes.join(", ")])
    });
    let table = Table::new(
        rows,
        [Constraint::Percentage(30), Constraint::Percentage(70)],
    )
    .header(Row::new(vec!["分组", "成员代码"]))
    .block(
        Block::default()
            .title("分组 · n 新建 · x 删除 · J/K 排序 · s 保存 · Esc 返回")
            .borders(Borders::ALL),
    )
    .row_highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    let mut state = ratatui::widgets::TableState::default();
    if !snapshot.settings.groups.is_empty() {
        state.select(Some(selected.min(snapshot.settings.groups.len() - 1)));
    }
    frame.render_stateful_widget(table, area, &mut state);
    record_table_rows(
        local,
        area,
        true,
        true,
        1,
        state.offset(),
        snapshot.settings.groups.len(),
        ClickAction::GroupRow,
    );
}

fn draw_alerts(
    frame: &mut Frame<'_>,
    area: Rect,
    snapshot: &AppSnapshot,
    selected: usize,
    local: &UiLocalState,
) {
    let rows = snapshot.settings.alert_rules.iter().map(|rule| {
        Row::new(vec![
            rule.id.to_string(),
            rule.security.symbol().to_owned(),
            format!("{:?}", rule.condition),
            rule.threshold.to_string(),
            if rule.enabled {
                "启用".into()
            } else {
                "暂停".into()
            },
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(6),
            Constraint::Length(12),
            Constraint::Percentage(30),
            Constraint::Length(12),
            Constraint::Length(8),
        ],
    )
    .header(Row::new(vec!["ID", "代码", "条件", "阈值", "状态"]))
    .block(
        Block::default()
            .title("提醒 · n 新建 · space 启停 · x 删除 · c 清历史 · Esc 返回")
            .borders(Borders::ALL),
    )
    .row_highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    let mut state = ratatui::widgets::TableState::default();
    if !snapshot.settings.alert_rules.is_empty() {
        state.select(Some(selected.min(snapshot.settings.alert_rules.len() - 1)));
    }
    frame.render_stateful_widget(table, area, &mut state);
    record_table_rows(
        local,
        area,
        true,
        true,
        1,
        state.offset(),
        snapshot.settings.alert_rules.len(),
        ClickAction::AlertRow,
    );
}

fn draw_sync(
    frame: &mut Frame<'_>,
    area: Rect,
    snapshot: &AppSnapshot,
    sync_confirm: Option<SyncChoice>,
    theme: Theme,
) {
    let mut lines = Vec::new();
    if snapshot.settings.sync_conflict {
        lines.push(Line::styled(
            "检测到远端冲突：请选择上传本地、下载远端或忽略。",
            theme.text(theme.warning),
        ));
    }
    lines.extend([
        Line::from("检查远端状态 (i)"),
        Line::from("上传本地 watchlist.yaml (u) · 将要求确认"),
        Line::from("下载并替换本地 watchlist.yaml (p) · 将要求确认"),
        Line::from("忽略当前远端变化 (x)"),
        Line::from(""),
        Line::from(snapshot.settings.status.as_str()),
        Line::from("Esc 返回"),
    ]);
    frame.render_widget(
        Paragraph::new(lines).block(Block::default().title("同步").borders(Borders::ALL)),
        area,
    );
    if let Some(choice) = sync_confirm {
        draw_sync_confirm(frame, area, choice, theme);
    }
}

fn draw_sync_confirm(frame: &mut Frame<'_>, area: Rect, choice: SyncChoice, theme: Theme) {
    let (title, question, detail) = match choice {
        SyncChoice::Upload => (
            "确认上传",
            "确认上传本地 watchlist.yaml 到 GitHub Gist？",
            "远端现有内容将被本地自选覆盖。",
        ),
        SyncChoice::Download => (
            "确认下载",
            "确认下载远端 watchlist.yaml 并替换本地？",
            "本地自选将被远端内容替换。",
        ),
        _ => return,
    };
    let width = area.width.clamp(20, 64);
    let height = area.height.clamp(4, 8);
    let rect = Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(question),
            Line::from(detail),
            Line::from(""),
            Line::from("Enter / y 确认 · Esc / n 取消"),
        ])
        .block(
            Block::default()
                .title(title)
                .title_style(theme.heading())
                .border_style(theme.text(theme.warning))
                .borders(Borders::ALL),
        )
        .style(theme.base())
        .wrap(ratatui::widgets::Wrap { trim: true }),
        rect,
    );
}

fn draw_diagnostics(
    frame: &mut Frame<'_>,
    area: Rect,
    snapshot: &AppSnapshot,
    editing: Option<&EditorBuffer>,
) {
    let notice = snapshot
        .settings
        .notice
        .as_ref()
        .map(|notice| notice.message.as_str())
        .unwrap_or_default();
    let lines = vec![
        Line::from("导入旧版 data.yaml (i) · 合并到当前自选，源文件保持不变"),
        Line::from(
            editing
                .map(|editor| format!("文件路径: {}|  [Enter 导入 / Esc 取消]", editor.text))
                .unwrap_or_default(),
        ),
        Line::from("导出诊断信息 (e)"),
        Line::from("打开日志目录 (l)"),
        Line::from("打开数据目录 (d)"),
        Line::from(snapshot.settings.status.as_str()),
        Line::from(notice),
        Line::from(snapshot.error.as_deref().unwrap_or("")),
        Line::from("Esc 返回"),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::default()
                    .title("导入、诊断与目录")
                    .borders(Borders::ALL),
            )
            .wrap(ratatui::widgets::Wrap { trim: false }),
        area,
    );
}

fn draw_update(frame: &mut Frame<'_>, area: Rect, snapshot: &AppSnapshot) {
    let update = &snapshot.update;
    let lines = vec![
        Line::from(format!("版本: {}", update.version)),
        Line::from(if update.checking {
            "正在检查更新…"
        } else if update.available {
            "发现新版本"
        } else {
            "无可用更新"
        }),
        Line::from(update.notes.clone()),
        Line::from(format!(
            "下载: {} / {} bytes · {:.1} KB/s",
            update.downloaded,
            update.total.unwrap_or(0),
            update.speed_bytes_per_second as f64 / 1024.0
        )),
        Line::from(if update.installing {
            "正在安装"
        } else if update.downloading {
            "正在下载"
        } else {
            ""
        }),
        Line::from(update.error.as_deref().unwrap_or("")),
        Line::from("c 检查  d 下载  x 取消  o 打开下载 · Esc 返回"),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .block(Block::default().title("更新").borders(Borders::ALL))
            .wrap(ratatui::widgets::Wrap { trim: true }),
        area,
    );
}

fn draw_disguise(
    frame: &mut Frame<'_>,
    snapshot: &AppSnapshot,
    process_lines: &[String],
    prompt: &str,
    mode: TerminalDisguiseMode,
) {
    let area = frame.area();
    match mode {
        TerminalDisguiseMode::Blank => {
            frame.render_widget(Paragraph::new(prompt.to_owned()), area);
        }
        TerminalDisguiseMode::Processes => {
            let lines = process_lines
                .iter()
                .take(area.height as usize)
                .map(|line| Line::from(line.as_str()))
                .collect::<Vec<_>>();
            frame.render_widget(Paragraph::new(lines), area);
        }
        TerminalDisguiseMode::Simple => draw_plain_quotes(frame, area, snapshot),
        TerminalDisguiseMode::Off => frame.render_widget(Paragraph::new(""), area),
    }
}

fn disguise_prompt() -> String {
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "user".into());
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .or_else(computer_name_fallback)
        .unwrap_or_else(|| "localhost".into());
    format!("{user}@{host}:~$ ")
}

#[cfg(target_os = "macos")]
fn computer_name_fallback() -> Option<String> {
    Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|name| !name.is_empty())
}

#[cfg(not(target_os = "macos"))]
fn computer_name_fallback() -> Option<String> {
    None
}

fn system_process_lines() -> Vec<String> {
    #[cfg(unix)]
    let output = Command::new("ps")
        .args(["-axo", "pid,ppid,stat,%cpu,%mem,comm"])
        .output();
    #[cfg(windows)]
    let output = Command::new("tasklist")
        .args(["/FO", "TABLE", "/NH"])
        .output();
    #[cfg(not(any(unix, windows)))]
    let output: io::Result<std::process::Output> = Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "process listing is unsupported",
    ));

    output
        .ok()
        .filter(|output| output.status.success())
        .map(|output| {
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .take(40)
                .map(str::to_owned)
                .collect()
        })
        .filter(|lines: &Vec<String>| !lines.is_empty())
        .unwrap_or_else(|| {
            vec![
                "PID  PPID STAT %CPU %MEM COMMAND".into(),
                "  1     0 S     0.0  0.1 /sbin/launchd".into(),
                " 42     1 S     0.0  0.2 /usr/libexec/UserEventAgent".into(),
                "108     1 S     0.1  0.3 /System/Library/CoreServices".into(),
            ]
        })
}

fn draw_plain_quotes(frame: &mut Frame<'_>, area: Rect, snapshot: &AppSnapshot) {
    let visible: Vec<_> = snapshot
        .terminal_columns
        .iter()
        .filter(|column| column.visible)
        .collect();
    let header = visible
        .iter()
        .map(|column| column.title.clone())
        .collect::<Vec<_>>()
        .join("  ");
    let mut lines = vec![Line::from(header)];
    lines.extend(
        snapshot
            .rows
            .iter()
            .take(area.height.saturating_sub(1) as usize)
            .map(|row| {
                Line::from(
                    visible
                        .iter()
                        .map(|column| {
                            row.cells
                                .get(column.id)
                                .map_or("—", |cell| cell.text.as_str())
                        })
                        .collect::<Vec<_>>()
                        .join("  "),
                )
            }),
    );
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_function_menu(
    frame: &mut Frame<'_>,
    area: Rect,
    page: Page,
    theme: Theme,
    modifier: PageShortcutModifier,
    local: &UiLocalState,
) {
    if area.height == 0 {
        return;
    }
    let compact = area.width < 112;
    let active_index = match page {
        Page::Quotes | Page::Chart => 0,
        Page::Settings => 1,
        Page::Market | Page::Constituents => 2,
        Page::Watchlist => 3,
        Page::Groups => 4,
        Page::Alerts => 5,
        Page::Update => 6,
        Page::Sync => 7,
        Page::Diagnostics => 8,
        Page::Indexes => 9,
    };
    let pages = [
        Page::Quotes,
        Page::Settings,
        Page::Market,
        Page::Watchlist,
        Page::Groups,
        Page::Alerts,
        Page::Update,
        Page::Sync,
        Page::Diagnostics,
        Page::Indexes,
    ];
    let row = Rect {
        y: area.y + area.height - 1,
        height: 1,
        ..area
    };
    let mut x = area.x;
    let menu = FUNCTION_MENU
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let digit = item.key;
            let label = match modifier {
                PageShortcutModifier::Alt if compact => format!("A{digit}"),
                PageShortcutModifier::Alt => format!("Alt+{digit}"),
                PageShortcutModifier::CtrlAlt if compact => format!("CA{digit}"),
                PageShortcutModifier::CtrlAlt => format!("Ctrl+Alt+{digit}"),
                PageShortcutModifier::FunctionKeys if digit == "0" => "F10".to_owned(),
                PageShortcutModifier::FunctionKeys => format!("F{}", digit),
            };
            let style = if index == active_index {
                theme.heading()
            } else {
                theme.text(theme.muted)
            };
            let span = Span::styled(format!("{label}:{} ", item.label), style);
            let width = span.width() as u16;
            if x < row.right() && width > 0 {
                let clipped = width.min(row.right().saturating_sub(x));
                local.push_click(
                    Rect::new(x, row.y, clipped, 1),
                    ClickAction::Page(pages[index]),
                );
            }
            x = x.saturating_add(width);
            span
        })
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(Line::from_iter(menu)), row);
}

fn draw_quotes(
    frame: &mut Frame<'_>,
    area: Rect,
    snapshot: &AppSnapshot,
    selected: usize,
    theme: Theme,
    local: &UiLocalState,
) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(3),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(area);
    let groups = snapshot
        .groups
        .iter()
        .take(10)
        .enumerate()
        .map(|(index, group)| {
            let number = if index == 9 {
                '0'
            } else {
                char::from_digit((index + 1) as u32, 10).unwrap_or('?')
            };
            let active = if group.is_all {
                matches!(snapshot.active_group.as_str(), "所有" | "All")
            } else if group.is_other {
                matches!(snapshot.active_group.as_str(), "其它" | "Other")
            } else {
                group.name == snapshot.active_group
            };
            let style = if active {
                theme.heading().add_modifier(Modifier::UNDERLINED)
            } else {
                theme.text(theme.muted)
            };
            (
                index,
                Span::styled(format!(" {number}:{} ", group.name), style),
            )
        })
        .collect::<Vec<_>>();
    let (group_area, clock_area) = if chunks[1].width > 8 {
        let parts =
            Layout::horizontal([Constraint::Min(0), Constraint::Length(8)]).split(chunks[1]);
        (parts[0], Some(parts[1]))
    } else {
        (chunks[1], None)
    };
    let mut group_x = group_area.x;
    for (index, span) in &groups {
        let width = span.width() as u16;
        if group_x >= group_area.right() {
            break;
        }
        let clipped = width.min(group_area.right().saturating_sub(group_x));
        local.push_click(
            Rect::new(group_x, group_area.y, clipped, 1),
            ClickAction::Group(*index),
        );
        group_x = group_x.saturating_add(width);
    }
    let visible: Vec<_> = snapshot
        .terminal_columns
        .iter()
        .filter(|column| column.visible)
        .collect();
    let widths = terminal_column_widths(&visible, chunks[0].width);
    let header = Row::new(
        visible
            .iter()
            .map(|column| Cell::from(column.title.clone())),
    )
    .style(if snapshot.terminal_style.bold {
        Style::default().add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    });
    let rows = snapshot.rows.iter().flat_map(|row| {
        let rendered = quote_table_row_with_colors(row, &visible, theme);
        let separator = snapshot.terminal_style.show_grid.then(|| {
            Row::new(std::iter::repeat_n("─", visible.len())).style(theme.text(theme.grid))
        });
        std::iter::once(rendered).chain(separator)
    });
    let show_cursor = !local.cursor_hidden;
    let table = Table::new(rows, widths)
        .block(
            Block::default().borders(if snapshot.terminal_style.show_borders {
                Borders::ALL
            } else {
                Borders::NONE
            }),
        )
        .row_highlight_style(if show_cursor {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default()
        })
        .highlight_symbol(if show_cursor { "› " } else { "  " });
    let table = if snapshot.terminal_style.show_header {
        table.header(header)
    } else {
        table
    };
    let mut state = ratatui::widgets::TableState::default();
    if !snapshot.rows.is_empty() {
        let row_index = if snapshot.terminal_style.show_grid {
            selected.saturating_mul(2)
        } else {
            selected
        };
        state.select(Some(
            row_index.min(snapshot.rows.len().saturating_mul(2).saturating_sub(1)),
        ));
    }
    frame.render_stateful_widget(table, chunks[0], &mut state);
    let inner = inner_rect(chunks[0], snapshot.terminal_style.show_borders);
    let header_height = u16::from(snapshot.terminal_style.show_header);
    if inner.height > header_height {
        let visible_lines = usize::from(inner.height - header_height);
        let offset = state.offset();
        for line in 0..visible_lines {
            let item = offset + line;
            let logical = if snapshot.terminal_style.show_grid {
                item / 2
            } else {
                item
            };
            if logical >= snapshot.rows.len() {
                break;
            }
            local.push_click(
                Rect::new(
                    inner.x,
                    inner.y + header_height + line as u16,
                    inner.width,
                    1,
                ),
                ClickAction::QuoteRow(logical),
            );
        }
    }
    frame.render_widget(
        Paragraph::new(Line::from_iter(groups.into_iter().map(|(_, span)| span))),
        group_area,
    );
    if let Some(clock_area) = clock_area {
        frame.render_widget(
            Paragraph::new(current_clock_text())
                .alignment(Alignment::Right)
                .style(theme.text(theme.muted)),
            clock_area,
        );
    }
    let status = if snapshot.status.is_empty() {
        "↑/↓ 选择  Enter 分时图  h 摸鱼伪装  r 刷新  Ctrl+Q 退出"
    } else {
        &snapshot.status
    };
    frame.render_widget(Paragraph::new(status), chunks[2]);
}

fn inner_rect(area: Rect, borders: bool) -> Rect {
    if !borders {
        return area;
    }
    if area.width < 2 || area.height < 2 {
        return Rect::new(area.x, area.y, 0, 0);
    }
    Rect::new(area.x + 1, area.y + 1, area.width - 2, area.height - 2)
}

#[allow(clippy::too_many_arguments)]
fn record_table_rows(
    local: &UiLocalState,
    area: Rect,
    borders: bool,
    has_header: bool,
    row_height: u16,
    offset: usize,
    row_count: usize,
    action: impl Fn(usize) -> ClickAction,
) {
    let inner = inner_rect(area, borders);
    let header_height = u16::from(has_header);
    if row_height == 0 || inner.height <= header_height {
        return;
    }
    let visible = usize::from((inner.height - header_height) / row_height);
    for line in 0..visible {
        let row = offset + line;
        if row >= row_count {
            break;
        }
        local.push_click(
            Rect::new(
                inner.x,
                inner.y + header_height + line as u16 * row_height,
                inner.width,
                row_height,
            ),
            action(row),
        );
    }
}

fn default_column_width(id: usize) -> u16 {
    match id {
        0 => 10,
        1 => 16,
        2 => 12,
        3 => 10,
        4 => 10,
        5 => 10,
        6 => 10,
        7 => 12,
        8 => 12,
        9 => 10,
        _ => 10,
    }
}

fn terminal_column_widths(
    columns: &[&soara_application::ui::ColumnView],
    area_width: u16,
) -> Vec<Constraint> {
    if columns.is_empty() {
        return Vec::new();
    }
    let mut widths: Vec<u16> = columns
        .iter()
        .map(|column| {
            let preferred = if column.max_width > 0.0 {
                column.max_width.round() as u16
            } else {
                default_column_width(column.id)
            };
            preferred.clamp(4, 60)
        })
        .collect();
    let cell_overhead = 4u16.saturating_add((columns.len() as u16).saturating_mul(2));
    let budget = area_width.saturating_sub(cell_overhead);
    while widths.iter().map(|width| u32::from(*width)).sum::<u32>() > u32::from(budget) {
        let Some((index, _)) = widths
            .iter()
            .enumerate()
            .filter(|(_, width)| **width > 4)
            .max_by_key(|(_, width)| **width)
        else {
            break;
        };
        widths[index] -= 1;
    }
    widths.into_iter().map(Constraint::Length).collect()
}

fn quote_table_row_with_colors<'a>(
    row: &'a QuoteRow,
    columns: &[&soara_application::ui::ColumnView],
    theme: Theme,
) -> Row<'a> {
    Row::new(columns.iter().map(|column| {
        row.cells
            .get(column.id)
            .map(|cell| {
                let cell_style = column_style(column, cell.tone, theme);
                Cell::from(cell.text.clone()).style(cell_style)
            })
            .unwrap_or_else(|| Cell::from("—"))
    }))
}

fn column_style(column: &soara_application::ui::ColumnView, tone: Tone, theme: Theme) -> Style {
    if column.tone_enabled {
        theme.tone(tone)
    } else {
        theme.base()
    }
}

#[path = "charts.rs"]
mod charts;
#[cfg(test)]
use charts::{dense_line, padded_range, timeline_axis_labels, timeline_x, trade_axis_length};

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};
    use soara_application::ui::FloatingStyle;

    fn render_themed_page(
        snapshot: &AppSnapshot,
        page: Page,
        environment: ThemeEnvironment,
    ) -> ratatui::buffer::Buffer {
        let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
        let rendered = terminal
            .draw(|frame| {
                draw_with_theme(
                    frame,
                    snapshot,
                    resolve_theme(environment, snapshot),
                    page,
                    0,
                    0,
                    None,
                    0,
                    CandleViewport::default(),
                    true,
                    &mut market::MarketState::default(),
                    &mut market::ConstituentState::default(),
                    &UiLocalState::default(),
                );
            })
            .unwrap();
        rendered.buffer.clone()
    }

    #[test]
    fn terminal_palettes_apply_to_quotes_settings_market_and_function_menu() {
        use soara_application::ui::TerminalTheme;
        let mut snapshot = AppSnapshot::default();
        snapshot.terminal_style.bold = false;
        for page in [
            Page::Quotes,
            Page::Settings,
            Page::Market,
            Page::Constituents,
        ] {
            for (preference, background) in [
                (TerminalTheme::Auto, Color::Reset),
                (TerminalTheme::Light, Color::Rgb(250, 250, 250)),
                (TerminalTheme::Dark, Color::Rgb(18, 18, 18)),
            ] {
                snapshot.terminal_style.theme = preference;
                let theme = resolve_theme(ThemeEnvironment::default(), &snapshot);
                let buffer = render_themed_page(&snapshot, page, ThemeEnvironment::default());
                assert!(
                    buffer.content.iter().all(|cell| cell.bg == background),
                    "{page:?} {preference:?}"
                );
                assert!(buffer.content.iter().any(|cell| cell.fg == theme.accent));
                assert!(
                    buffer
                        .content
                        .iter()
                        .all(|cell| !cell.modifier.contains(Modifier::BOLD))
                );
            }
        }
        snapshot.terminal_style.theme = TerminalTheme::Custom;
        snapshot.floating_style.background = 0x203040ff;
        snapshot.floating_style.foreground = 0x102030ff;
        let buffer = render_themed_page(&snapshot, Page::Quotes, ThemeEnvironment::default());
        assert!(
            buffer
                .content
                .iter()
                .all(|cell| cell.bg == Color::Rgb(32, 48, 64))
        );
        assert!(
            buffer
                .content
                .iter()
                .any(|cell| cell.fg == Color::Rgb(16, 32, 48))
        );
    }

    #[test]
    fn no_color_and_color_toggle_clear_every_page_without_removing_selection() {
        use soara_application::ui::TerminalTheme;
        let mut snapshot = AppSnapshot::default();
        snapshot.terminal_style.theme = TerminalTheme::Custom;
        snapshot.chart.timeline = vec![soara_application::ui::TimelinePoint {
            price: 10.0,
            average: Some(9.5),
            volume: 100.0,
            ..Default::default()
        }];
        snapshot.terminal_columns = vec![soara_application::ui::ColumnView {
            id: 0,
            visible: true,
            tone_enabled: true,
            ..Default::default()
        }];
        snapshot.rows = vec![QuoteRow {
            cells: vec![soara_application::ui::Cell {
                text: "+1.0".into(),
                tone: Tone::Up,
                ..Default::default()
            }],
            ..Default::default()
        }];
        for environment in [
            ThemeEnvironment {
                no_color: true,
                background: None,
            },
            ThemeEnvironment::default(),
        ] {
            snapshot.terminal_style.color_enabled = environment.no_color;
            for page in [
                Page::Quotes,
                Page::Settings,
                Page::Market,
                Page::Constituents,
                Page::Chart,
                Page::Watchlist,
                Page::Indexes,
                Page::Groups,
                Page::Alerts,
                Page::Sync,
                Page::Update,
                Page::Diagnostics,
            ] {
                let buffer = render_themed_page(&snapshot, page, environment);
                assert!(
                    buffer
                        .content
                        .iter()
                        .all(|cell| cell.fg == Color::Reset && cell.bg == Color::Reset),
                    "{page:?}"
                );
                if page == Page::Quotes {
                    assert!(
                        buffer
                            .content
                            .iter()
                            .any(|cell| cell.modifier.contains(Modifier::REVERSED))
                    );
                }
            }
        }
    }

    #[test]
    fn navigation_matches_exact_configured_modifier_and_all_pages() {
        let expected = [
            Page::Quotes,
            Page::Settings,
            Page::Market,
            Page::Watchlist,
            Page::Groups,
            Page::Alerts,
            Page::Update,
            Page::Sync,
            Page::Diagnostics,
            Page::Indexes,
        ];
        for (index, page) in expected.into_iter().enumerate() {
            let digit = char::from_digit(((index + 1) % 10) as u32, 10).unwrap();
            assert_eq!(
                page_shortcut_target(
                    KeyCode::Char(digit),
                    KeyModifiers::ALT,
                    PageShortcutModifier::Alt
                ),
                Some(page)
            );
            assert_eq!(
                page_shortcut_target(
                    KeyCode::Char(digit),
                    KeyModifiers::CONTROL | KeyModifiers::ALT,
                    PageShortcutModifier::CtrlAlt
                ),
                Some(page)
            );
            assert_eq!(
                page_shortcut_target(
                    KeyCode::F((index + 1) as u8),
                    KeyModifiers::NONE,
                    PageShortcutModifier::FunctionKeys
                ),
                Some(page)
            );
            for modifiers in [
                KeyModifiers::NONE,
                KeyModifiers::CONTROL,
                KeyModifiers::ALT | KeyModifiers::SHIFT,
            ] {
                assert_eq!(
                    page_shortcut_target(
                        KeyCode::Char(digit),
                        modifiers,
                        PageShortcutModifier::Alt
                    ),
                    None
                );
            }
        }
    }

    #[test]
    fn alt_navigation_precedes_page_local_keys_and_discards_unsubmitted_editor() {
        for origin in [
            Page::Quotes,
            Page::Chart,
            Page::Market,
            Page::Constituents,
            Page::Settings,
        ] {
            let mut snapshot = AppSnapshot::default();
            snapshot.terminal_style.page_shortcut_modifier = PageShortcutModifier::Alt;
            let (bridge, mut commands, _) = UiBridge::channel(snapshot.clone(), 16);
            let mut page = origin;
            let mut editing = Some(EditorBuffer::from("unsubmitted"));
            let quit = handle_key(
                KeyCode::Char('5'),
                KeyModifiers::ALT,
                &snapshot,
                &bridge,
                &mut page,
                &mut 0,
                &mut 0,
                &mut editing,
                &mut 0,
                &mut CandleViewport::default(),
                &mut market::MarketState::default(),
                &mut market::ConstituentState::default(),
            );
            assert!(!quit);
            assert_eq!(page, Page::Groups);
            assert!(editing.is_none());
            while let Ok(command) = commands.try_recv() {
                assert!(!matches!(
                    command,
                    UiCommand::Quit
                        | UiCommand::SetChartPeriod { .. }
                        | UiCommand::SetSetting { .. }
                ));
            }
        }
    }

    #[test]
    fn home_peek_release_expiry_and_page_change_are_safe() {
        let now = Instant::now();
        let mut peek = HomePeek::default();
        peek.key(KeyEventKind::Press, now, true);
        assert!(peek.active(Page::Quotes, now));
        peek.key(KeyEventKind::Release, now, true);
        assert!(!peek.active(Page::Quotes, now));
        peek.key(KeyEventKind::Press, now, false);
        assert!(!peek.active(Page::Quotes, now + Duration::from_secs(1)));
        peek.key(KeyEventKind::Repeat, now, false);
        assert!(peek.active(Page::Quotes, now));
        assert!(!peek.active(Page::Settings, now));
        assert!(!peek.active(Page::Quotes, now));
    }

    #[test]
    fn editor_buffer_moves_and_edits_utf8_at_the_cursor() {
        let mut editor: EditorBuffer = "甲乙".into();
        editor.move_left();
        editor.insert('中');
        assert_eq!(editor.text, "甲中乙");
        editor.backspace();
        assert_eq!(editor.text, "甲乙");
        editor.cursor = 0;
        editor.delete();
        assert_eq!(editor.text, "乙");
    }

    #[test]
    fn terminal_widths_shrink_to_fit_narrow_areas() {
        let columns: Vec<_> = (0..5)
            .map(|id| soara_application::ui::ColumnView {
                id,
                visible: true,
                max_width: 16.0,
                ..Default::default()
            })
            .collect();
        let refs: Vec<_> = columns.iter().collect();
        let widths = terminal_column_widths(&refs, 40);
        let total: u16 = widths
            .iter()
            .map(|constraint| match constraint {
                Constraint::Length(width) => *width,
                _ => 0,
            })
            .sum();
        assert!(total + 4 + refs.len() as u16 * 2 <= 40);
        assert!(
            widths
                .iter()
                .all(|constraint| matches!(constraint, Constraint::Length(width) if *width >= 4))
        );
    }

    #[test]
    fn draws_intraday_price_and_volume_chart() {
        let mut snapshot = AppSnapshot::default();
        snapshot.chart.code = "600000".into();
        snapshot.chart.name = "浦发银行".into();
        snapshot.chart.pre_close = Some(10.0);
        snapshot.chart.timeline = vec![
            soara_application::ui::TimelinePoint {
                label: "09:30".into(),
                price: 10.1,
                average: Some(10.05),
                volume: 1200.0,
                ..Default::default()
            },
            soara_application::ui::TimelinePoint {
                label: "09:31".into(),
                price: 10.2,
                average: Some(10.1),
                volume: 2400.0,
                ..Default::default()
            },
        ];
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| {
                draw(
                    frame,
                    &snapshot,
                    Page::Chart,
                    0,
                    0,
                    None,
                    0,
                    CandleViewport::default(),
                    true,
                    &mut market::MarketState::default(),
                    &mut market::ConstituentState::default(),
                )
            })
            .unwrap();
    }

    #[test]
    fn enter_opens_selected_stock_chart() {
        let mut snapshot = AppSnapshot::default();
        snapshot.rows.push(QuoteRow {
            code: "600000".into(),
            name: "浦发银行".into(),
            ..Default::default()
        });
        let (bridge, mut commands, _) = UiBridge::channel(snapshot.clone(), 4);
        let mut page = Page::Quotes;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;

        assert!(!handle_key(
            KeyCode::Enter,
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut 0usize,
            &mut CandleViewport::default(),
            &mut market::MarketState::default(),
            &mut market::ConstituentState::default(),
        ));
        assert_eq!(page, Page::Chart);
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::OpenChart { code, period: ChartPeriod::Timeline, .. }) if code == "600000"
        ));
    }

    #[test]
    fn quote_row_uses_foreground_or_tone_color_per_column() {
        let columns = [
            soara_application::ui::ColumnView {
                id: 0,
                tone_enabled: false,
                ..Default::default()
            },
            soara_application::ui::ColumnView {
                id: 1,
                tone_enabled: true,
                ..Default::default()
            },
        ];
        let style = FloatingStyle {
            foreground: 0x112233ff,
            up: 0xff0000ff,
            down: 0x00ff00ff,
            ..Default::default()
        };
        let theme =
            ThemeEnvironment::default().resolve(ThemePreference::Custom, true, false, &style);
        let foreground = column_style(&columns[0], Tone::Up, theme);
        let tone = column_style(&columns[1], Tone::Down, theme);
        assert_eq!(foreground.fg, Some(Color::Rgb(0x11, 0x22, 0x33)));
        assert_eq!(tone.fg, Some(Color::Rgb(0x00, 0xff, 0x00)));
    }

    #[test]
    fn quote_page_has_no_brand_title_and_places_groups_below_table() {
        let snapshot = AppSnapshot {
            terminal_style: soara_application::ui::TerminalStyle {
                page_shortcut_modifier: PageShortcutModifier::Alt,
                ..Default::default()
            },
            groups: vec![soara_application::ui::GroupView {
                name: "科技".into(),
                ..Default::default()
            }],
            rows: vec![QuoteRow {
                code: "600000".into(),
                name: "浦发银行".into(),
                ..Default::default()
            }],
            terminal_columns: vec![soara_application::ui::ColumnView {
                id: 1,
                title: "名称".into(),
                visible: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
        terminal
            .draw(|frame| {
                draw(
                    frame,
                    &snapshot,
                    Page::Quotes,
                    0,
                    0,
                    None,
                    0,
                    CandleViewport::default(),
                    true,
                    &mut market::MarketState::default(),
                    &mut market::ConstituentState::default(),
                )
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let lines: Vec<String> = (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect()
            })
            .collect();
        let title = lines.join("\n");
        assert!(!title.contains("soarA 行情"));
        assert!(title.contains("A1:行"));
        let compact_lines: Vec<String> = lines
            .iter()
            .map(|line| {
                line.chars()
                    .filter(|character| !character.is_whitespace())
                    .collect()
            })
            .collect();
        let table_line = compact_lines
            .iter()
            .position(|line| line.contains("┌"))
            .unwrap();
        let group_line = compact_lines
            .iter()
            .position(|line| line.contains("1:科技"))
            .unwrap();
        assert!(group_line > table_line);
    }

    #[test]
    fn diagnostics_import_submits_path_and_supports_cancel() {
        let snapshot = AppSnapshot::default();
        let (bridge, mut commands, _) = UiBridge::channel(snapshot.clone(), 4);
        let mut page = Page::Diagnostics;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        let mut view = CandleViewport::default();
        for key in [KeyCode::Char('i'), KeyCode::Esc] {
            handle_key(
                key,
                KeyModifiers::NONE,
                &snapshot,
                &bridge,
                &mut page,
                &mut selected,
                &mut section,
                &mut editing,
                &mut 0usize,
                &mut view,
                &mut market::MarketState::default(),
                &mut market::ConstituentState::default(),
            );
        }
        assert!(commands.try_recv().is_err());
        editing = Some("\"C:\\old files\\data.yaml\"".into());
        handle_key(
            KeyCode::Enter,
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut 0usize,
            &mut view,
            &mut market::MarketState::default(),
            &mut market::ConstituentState::default(),
        );
        assert!(
            matches!(commands.try_recv(), Ok(UiCommand::ImportLegacyWatchlist { path }) if path == "C:\\old files\\data.yaml")
        );
        assert!(editing.is_none());
    }

    #[test]
    fn group_digit_selects_group_by_snapshot_order() {
        let snapshot = AppSnapshot {
            groups: vec![
                soara_application::ui::GroupView {
                    name: "所有".into(),
                    is_all: true,
                    ..Default::default()
                },
                soara_application::ui::GroupView {
                    name: "科技".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let (bridge, mut commands, _) = UiBridge::channel(snapshot.clone(), 4);
        let mut page = Page::Quotes;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        handle_key(
            KeyCode::Char('2'),
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut 0usize,
            &mut CandleViewport::default(),
            &mut market::MarketState::default(),
            &mut market::ConstituentState::default(),
        );
        assert!(matches!(commands.try_recv(), Ok(UiCommand::SelectGroup(name)) if name == "科技"));
    }

    #[test]
    fn chart_period_shortcut_sends_weekly_period() {
        let snapshot = AppSnapshot::default();
        let (bridge, mut commands, _) = UiBridge::channel(snapshot.clone(), 4);
        let mut page = Page::Chart;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        handle_key(
            KeyCode::Char('w'),
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut 0usize,
            &mut CandleViewport::default(),
            &mut market::MarketState::default(),
            &mut market::ConstituentState::default(),
        );
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::SetChartPeriod {
                period: ChartPeriod::Week,
                hover: false
            })
        ));
    }

    #[test]
    fn timeline_axis_covers_close_and_skips_lunch_break() {
        let first = soara_application::ui::ChartTradePeriod {
            begin_ms: 0,
            end_ms: 120 * 60_000,
        };
        let second = soara_application::ui::ChartTradePeriod {
            begin_ms: 210 * 60_000,
            end_ms: 330 * 60_000,
        };
        let periods = [first, second];
        assert_eq!(trade_axis_length(&periods), 240.0);
        assert_eq!(timeline_x(240 * 60_000, &periods), 150.0);
        assert_eq!(timeline_x(330 * 60_000, &periods), 240.0);
    }

    #[test]
    fn draws_daily_ohlc_candles_and_volume() {
        let mut snapshot = AppSnapshot::default();
        snapshot.chart.period = ChartPeriod::Day;
        snapshot.chart.candles = vec![
            soara_application::ui::Candle {
                label: "2026-12-16".into(),
                open: 10.0,
                high: 11.0,
                low: 9.5,
                close: 10.8,
                volume: 1200.0,
                ..Default::default()
            },
            soara_application::ui::Candle {
                label: "2026-12-17".into(),
                open: 10.8,
                high: 11.2,
                low: 10.1,
                close: 10.3,
                volume: 1800.0,
                ..Default::default()
            },
        ];
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| {
                draw(
                    frame,
                    &snapshot,
                    Page::Chart,
                    0,
                    0,
                    None,
                    0,
                    CandleViewport::default(),
                    true,
                    &mut market::MarketState::default(),
                    &mut market::ConstituentState::default(),
                )
            })
            .unwrap();
    }

    #[test]
    fn candle_zoom_pan_clamps_and_preserves_right_edge() {
        let mut view = CandleViewport::default();
        assert_eq!(view.range(200), 140..200);
        view.zoom(200, true);
        assert_eq!(view.range(200), 152..200);
        pan_candles(&mut view, 200, -1);
        assert_eq!(view.range(200), 140..188);
        view.zoom(200, false);
        assert_eq!(view.range(200), 128..188);
        for _ in 0..200 {
            pan_candles(&mut view, 200, -1);
        }
        assert_eq!(view.range(200).start, 0);
        for _ in 0..200 {
            pan_candles(&mut view, 200, 1);
        }
        assert_eq!(view.range(200).end, 200);
        assert_eq!(view.range(0), 0..0);
        assert_eq!(view.range(2), 0..2);
    }

    #[test]
    fn candle_keys_zoom_and_pan_without_application_commands() {
        let mut snapshot = AppSnapshot::default();
        snapshot.chart.period = ChartPeriod::Day;
        snapshot.chart.candles = vec![soara_application::ui::Candle::default(); 200];
        let (bridge, mut commands, _) = UiBridge::channel(snapshot.clone(), 4);
        let mut page = Page::Chart;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        let mut view = CandleViewport::default();
        for (key, modifiers) in [
            (KeyCode::Char('+'), KeyModifiers::NONE),
            (KeyCode::Left, KeyModifiers::SHIFT),
            (KeyCode::Char('-'), KeyModifiers::NONE),
            (KeyCode::Right, KeyModifiers::SHIFT),
        ] {
            assert!(!handle_key(
                key,
                modifiers,
                &snapshot,
                &bridge,
                &mut page,
                &mut selected,
                &mut section,
                &mut editing,
                &mut 0usize,
                &mut view,
                &mut market::MarketState::default(),
                &mut market::ConstituentState::default(),
            ));
        }
        assert_eq!(view.range(200), 140..200);
        // 普通左右键移动选中标识，不再平移视口。
        for (key, expected) in [
            (KeyCode::Left, Some(198)),
            (KeyCode::Left, Some(197)),
            (KeyCode::Right, Some(198)),
        ] {
            handle_key(
                key,
                KeyModifiers::NONE,
                &snapshot,
                &bridge,
                &mut page,
                &mut selected,
                &mut section,
                &mut editing,
                &mut 0usize,
                &mut view,
                &mut market::MarketState::default(),
                &mut market::ConstituentState::default(),
            );
            assert_eq!(view.selected, expected);
            assert_eq!(view.range(200), 140..200);
        }
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn intraday_interpolation_refines_only_between_actual_samples() {
        let actual = [(0.0, 10.0), (3.0, 13.0)];
        let refined = dense_line(&actual, 4);
        assert_eq!(refined.len(), 5);
        assert_eq!(refined.first(), Some(&actual[0]));
        assert_eq!(refined.last(), Some(&actual[1]));
        assert_eq!(refined[1], (0.75, 10.75));
        assert_eq!(refined[3], (2.25, 12.25));
        assert_eq!(dense_line(&actual[..1], 4), vec![actual[0]]);
    }

    #[test]
    fn intraday_axis_labels_cover_full_session_and_lunch_boundary() {
        let labels: Vec<_> = timeline_axis_labels()
            .into_iter()
            .map(|span| span.content.to_string())
            .collect();
        assert_eq!(
            labels,
            ["09:30", "10:30", "11:30 / 13:00", "14:00", "15:00"]
        );
    }

    #[test]
    fn chart_range_has_room_for_flat_series() {
        let (low, high) = padded_range(10.0, 10.0);
        assert!(low < 10.0 && high > 10.0);
    }

    #[test]
    fn settings_choice_options_are_selected_not_typed() {
        let snapshot = AppSnapshot {
            settings: soara_application::ui::SettingsView {
                sections: vec![soara_application::ui::SettingsSection {
                    id: "network".into(),
                    title: "网络".into(),
                    fields: vec![SettingField {
                        key: "network.network_interface".into(),
                        label: "绑定网卡".into(),
                        help: String::new(),
                        value: json!("en0"),
                        kind: FieldKind::Choice {
                            options: vec![
                                (String::new(), "系统默认".into()),
                                ("en0".into(), "en0".into()),
                                ("en1".into(), "en1".into()),
                            ],
                        },
                        enabled: true,
                        category: String::new(),
                    }],
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        let (bridge, mut commands, _) = UiBridge::channel(snapshot.clone(), 4);
        let mut page = Page::Settings;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        for key in [KeyCode::Right, KeyCode::Right, KeyCode::Enter] {
            handle_key(
                key,
                KeyModifiers::NONE,
                &snapshot,
                &bridge,
                &mut page,
                &mut selected,
                &mut section,
                &mut editing,
                &mut option_focus,
                &mut CandleViewport::default(),
                &mut market::MarketState::default(),
                &mut market::ConstituentState::default(),
            );
        }
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::SetSetting { key, value }) if key == "network.network_interface" && value == json!("en1")
        ));
    }

    #[test]
    fn watchlist_page_adds_search_results_and_confirms_deletion() {
        let snapshot = AppSnapshot {
            settings: soara_application::ui::SettingsView {
                search_results: vec![soara_application::ui::WatchEntry {
                    code: "tdx:main:1:600519".into(),
                    name: "贵州茅台".into(),
                    cost: None,
                }],
                watchlist: vec![soara_application::ui::WatchEntry {
                    code: "tdx:main:1:600000".into(),
                    name: "浦发银行".into(),
                    cost: None,
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        let (bridge, mut commands, _publisher) = UiBridge::channel(snapshot.clone(), 16);
        let mut page = Page::Watchlist;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        let mut view = CandleViewport::default();
        let mut market_state = market::MarketState::default();
        let mut constituent_state = market::ConstituentState::default();
        let mut local = UiLocalState::default();
        let mut press = |key: KeyCode,
                         selected: &mut usize,
                         editing: &mut Option<EditorBuffer>,
                         local: &mut UiLocalState| {
            handle_key_state(
                key,
                KeyModifiers::NONE,
                &snapshot,
                &bridge,
                &mut page,
                selected,
                &mut section,
                editing,
                &mut option_focus,
                &mut view,
                &mut market_state,
                &mut constituent_state,
                local,
            )
        };
        // 顶部“添加股票”入口进入添加模式，并清空旧搜索结果。
        press(KeyCode::Enter, &mut selected, &mut editing, &mut local);
        assert!(local.watch_add_mode);
        assert!(editing.is_some());
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::Search(query)) if query.is_empty()
        ));
        // 输入关键字并搜索。
        editing = Some("贵州茅台".into());
        press(KeyCode::Enter, &mut selected, &mut editing, &mut local);
        assert!(!local.watch_add_mode || editing.is_none());
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::Search(query)) if query == "贵州茅台"
        ));
        // 选择搜索结果并添加，随后退出添加模式。
        local.watch_result_focus = 0;
        press(KeyCode::Enter, &mut selected, &mut editing, &mut local);
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::MutateWatchlist(WatchMutation::Add(entry)))
                if entry.code == "tdx:main:1:600519"
        ));
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::Search(query)) if query.is_empty()
        ));
        assert!(!local.watch_add_mode);
        // 选中已添加列表中的股票，Delete 打开确认框，未确认前不发送删除。
        selected = 1;
        press(KeyCode::Delete, &mut selected, &mut editing, &mut local);
        assert_eq!(
            local
                .watch_delete_confirm
                .as_ref()
                .map(|(code, _)| code.as_str()),
            Some("tdx:main:1:600000")
        );
        assert!(commands.try_recv().is_err());
        press(KeyCode::Esc, &mut selected, &mut editing, &mut local);
        assert!(local.watch_delete_confirm.is_none());
        assert!(commands.try_recv().is_err());
        press(KeyCode::Backspace, &mut selected, &mut editing, &mut local);
        assert!(local.watch_delete_confirm.is_some());
        press(KeyCode::Enter, &mut selected, &mut editing, &mut local);
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::MutateWatchlist(WatchMutation::Remove(code)))
                if code == "tdx:main:1:600000"
        ));
        assert!(local.watch_delete_confirm.is_none());
    }

    #[test]
    fn watchlist_page_renders_cursor_context_and_operation_help() {
        let snapshot = AppSnapshot {
            settings: soara_application::ui::SettingsView {
                watchlist: vec![soara_application::ui::WatchEntry {
                    code: "tdx:main:1:600000".into(),
                    name: "浦发银行".into(),
                    cost: Some(12.5),
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        let local = UiLocalState {
            cost_edit_code: Some("tdx:main:1:600000".into()),
            ..Default::default()
        };
        let editor = EditorBuffer {
            text: "12.5".into(),
            cursor: 2,
            error: None,
        };
        let mut terminal = Terminal::new(TestBackend::new(120, 20)).unwrap();
        terminal
            .draw(|frame| {
                draw_with_theme(
                    frame,
                    &snapshot,
                    resolve_theme(ThemeEnvironment::default(), &snapshot),
                    Page::Watchlist,
                    1,
                    0,
                    Some(&editor),
                    0,
                    CandleViewport::default(),
                    false,
                    &mut market::MarketState::default(),
                    &mut market::ConstituentState::default(),
                    &local,
                );
            })
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        for expected in [
            "编辑成本",
            "浦发银行",
            "当前成本12.500",
            "光标2/4",
            "新成本",
            "←/→移动光标",
        ] {
            assert!(compact.contains(expected), "missing {expected}: {compact}");
        }
        assert!(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .any(|cell| cell.modifier.contains(Modifier::REVERSED))
        );
    }

    #[test]
    fn indexes_page_toggles_selected_index_codes() {
        let snapshot = AppSnapshot {
            settings: soara_application::ui::SettingsView {
                available_indexes: vec![
                    soara_application::ui::WatchEntry {
                        code: "tdx:main:1:000001".into(),
                        name: "上证指数".into(),
                        cost: None,
                    },
                    soara_application::ui::WatchEntry {
                        code: "tdx:main:0:399006".into(),
                        name: "创业板指".into(),
                        cost: None,
                    },
                ],
                indexes: vec![soara_application::ui::WatchEntry {
                    code: "tdx:main:1:000001".into(),
                    name: "上证指数".into(),
                    cost: None,
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        let (bridge, mut commands, _) = UiBridge::channel(snapshot.clone(), 4);
        let mut page = Page::Indexes;
        let mut selected = 1;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        handle_key(
            KeyCode::Char(' '),
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut CandleViewport::default(),
            &mut market::MarketState::default(),
            &mut market::ConstituentState::default(),
        );
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::MutateWatchlist(WatchMutation::SetIndexes(codes)))
                if codes == vec!["tdx:main:1:000001".to_owned(), "tdx:main:0:399006".to_owned()]
        ));
    }

    #[test]
    fn disguise_modes_render_plain_content_and_menu_can_be_hidden() {
        let mut snapshot = AppSnapshot::default();
        snapshot.terminal_style.disguise_mode = TerminalDisguiseMode::Blank;
        let mut terminal = Terminal::new(TestBackend::new(60, 8)).unwrap();
        terminal
            .draw(|frame| {
                draw_disguise(
                    frame,
                    &snapshot,
                    &[],
                    "chenshu@host:~$ ",
                    snapshot.terminal_style.disguise_mode,
                )
            })
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(text.contains("chenshu@host"));

        snapshot.terminal_style.disguise_mode = TerminalDisguiseMode::Simple;
        snapshot.terminal_columns = vec![soara_application::ui::ColumnView {
            id: 1,
            title: "名称".into(),
            visible: true,
            ..Default::default()
        }];
        snapshot.rows = vec![QuoteRow {
            name: "浦发银行".into(),
            cells: vec![
                soara_application::ui::Cell::default(),
                soara_application::ui::Cell {
                    text: "浦发银行".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }];
        terminal
            .draw(|frame| {
                draw_disguise(
                    frame,
                    &snapshot,
                    &[],
                    "chenshu@host:~$ ",
                    snapshot.terminal_style.disguise_mode,
                )
            })
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .filter(|symbol| !symbol.chars().all(char::is_whitespace))
            .collect();
        assert!(text.contains("浦发银行"));
        assert!(!text.contains('┌'));

        terminal
            .draw(|frame| {
                draw(
                    frame,
                    &snapshot,
                    Page::Quotes,
                    0,
                    0,
                    None,
                    0,
                    CandleViewport::default(),
                    false,
                    &mut market::MarketState::default(),
                    &mut market::ConstituentState::default(),
                )
            })
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(!text.contains("F1:"));
    }

    #[test]
    fn home_q_is_noop_and_ctrl_q_still_quits() {
        let snapshot = AppSnapshot::default();
        let (bridge, mut commands, _) = UiBridge::channel(snapshot.clone(), 4);
        let mut page = Page::Quotes;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        let mut view = CandleViewport::default();
        let mut market_state = market::MarketState::default();
        let mut constituent_state = market::ConstituentState::default();
        let mut local = UiLocalState::default();
        let quit = handle_key_state(
            KeyCode::Char('q'),
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert!(!quit);
        assert_eq!(page, Page::Quotes);
        assert!(commands.try_recv().is_err());
        let quit = handle_key_state(
            KeyCode::Char('q'),
            KeyModifiers::CONTROL,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert!(quit);
        assert!(matches!(commands.try_recv(), Ok(UiCommand::Quit)));
    }

    #[test]
    fn chart_q_and_esc_return_to_origin_page() {
        for origin in [Page::Market, Page::Constituents, Page::Quotes] {
            for key in [KeyCode::Char('q'), KeyCode::Esc] {
                let snapshot = AppSnapshot::default();
                let (bridge, mut commands, _) = UiBridge::channel(snapshot.clone(), 8);
                let mut page = Page::Chart;
                let mut selected = 0;
                let mut section = 0;
                let mut editing = None;
                let mut option_focus = 0;
                let mut view = CandleViewport::default();
                let mut market_state = market::MarketState::default();
                let mut constituent_state = market::ConstituentState::default();
                let mut local = UiLocalState {
                    chart_return: Some(origin),
                    ..Default::default()
                };
                assert!(!handle_key_state(
                    key,
                    KeyModifiers::NONE,
                    &snapshot,
                    &bridge,
                    &mut page,
                    &mut selected,
                    &mut section,
                    &mut editing,
                    &mut option_focus,
                    &mut view,
                    &mut market_state,
                    &mut constituent_state,
                    &mut local,
                ));
                assert_eq!(page, origin);
                assert!(local.chart_return.is_none());
                let mut closed = false;
                while let Ok(command) = commands.try_recv() {
                    if matches!(command, UiCommand::CloseChart { hover: false }) {
                        closed = true;
                    }
                }
                assert!(closed, "{origin:?} {key:?}");
            }
        }
    }

    #[test]
    fn opening_chart_from_quotes_returns_to_quotes() {
        let mut snapshot = AppSnapshot::default();
        snapshot.rows.push(QuoteRow {
            code: "600000".into(),
            name: "浦发银行".into(),
            ..Default::default()
        });
        let (bridge, _commands, _) = UiBridge::channel(snapshot.clone(), 8);
        let mut page = Page::Quotes;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        let mut view = CandleViewport::default();
        let mut market_state = market::MarketState::default();
        let mut constituent_state = market::ConstituentState::default();
        let mut local = UiLocalState::default();
        assert!(!handle_key_state(
            KeyCode::Enter,
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        ));
        assert_eq!(page, Page::Chart);
        assert_eq!(local.chart_return, Some(Page::Quotes));
        handle_key_state(
            KeyCode::Char('q'),
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert_eq!(page, Page::Quotes);
    }

    #[test]
    fn gist_settings_actions_require_confirmation_and_conflict_is_visible() {
        let mut snapshot = AppSnapshot::default();
        snapshot.settings.sync_conflict = true;
        snapshot.settings.status = "远端自选已变化".into();
        snapshot.settings.sections = vec![soara_application::ui::SettingsSection {
            id: "sync".into(),
            title: "GitHub Gist 同步".into(),
            fields: vec![SettingField {
                key: "sync.gist_id".into(),
                label: "Gist ID".into(),
                help: String::new(),
                value: json!(""),
                kind: FieldKind::Text,
                enabled: true,
                category: String::new(),
            }],
        }];
        let (bridge, mut commands, _) = UiBridge::channel(snapshot.clone(), 8);
        let mut page = Page::Settings;
        let mut selected = 1 + 1; // fields[0] then Upload action
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        let mut view = CandleViewport::default();
        let mut market_state = market::MarketState::default();
        let mut constituent_state = market::ConstituentState::default();
        let mut local = UiLocalState::default();
        macro_rules! press {
            ($key:expr, $local:expr) => {
                handle_key_state(
                    $key,
                    KeyModifiers::NONE,
                    &snapshot,
                    &bridge,
                    &mut page,
                    &mut selected,
                    &mut section,
                    &mut editing,
                    &mut option_focus,
                    &mut view,
                    &mut market_state,
                    &mut constituent_state,
                    $local,
                )
            };
        }
        assert_eq!(
            selected_sync_action(&snapshot, 0, selected),
            Some(SyncChoice::Upload)
        );
        press!(KeyCode::Enter, &mut local);
        assert_eq!(local.sync_confirm, Some(SyncChoice::Upload));
        assert!(commands.try_recv().is_err());
        press!(KeyCode::Enter, &mut local);
        assert!(local.sync_confirm.is_none());
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::Sync(SyncChoice::Upload))
        ));

        // Sync page uses the same confirmation flow for upload and download.
        page = Page::Sync;
        local.sync_confirm = None;
        press!(KeyCode::Char('p'), &mut local);
        assert_eq!(local.sync_confirm, Some(SyncChoice::Download));
        assert!(commands.try_recv().is_err());
        press!(KeyCode::Esc, &mut local);
        assert!(local.sync_confirm.is_none());
        assert!(commands.try_recv().is_err());
        press!(KeyCode::Char('p'), &mut local);
        press!(KeyCode::Enter, &mut local);
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::Sync(SyncChoice::Download))
        ));

        // Render settings and sync page with the conflict banner and prompt.
        let mut local = UiLocalState::default();
        let mut terminal = Terminal::new(TestBackend::new(110, 30)).unwrap();
        terminal
            .draw(|frame| {
                draw_with_theme(
                    frame,
                    &snapshot,
                    resolve_theme(ThemeEnvironment::default(), &snapshot),
                    Page::Settings,
                    0,
                    0,
                    None,
                    0,
                    CandleViewport::default(),
                    false,
                    &mut market::MarketState::default(),
                    &mut market::ConstituentState::default(),
                    &local,
                )
            })
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(compact.contains("上传本地watchlist.yaml"));
        assert!(compact.contains("下载并替换本地watchlist.yaml"));
        local.sync_confirm = Some(SyncChoice::Upload);
        let mut terminal = Terminal::new(TestBackend::new(110, 30)).unwrap();
        terminal
            .draw(|frame| {
                draw_with_theme(
                    frame,
                    &snapshot,
                    resolve_theme(ThemeEnvironment::default(), &snapshot),
                    Page::Sync,
                    0,
                    0,
                    None,
                    0,
                    CandleViewport::default(),
                    false,
                    &mut market::MarketState::default(),
                    &mut market::ConstituentState::default(),
                    &local,
                )
            })
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(compact.contains("检测到远端冲突"));
        assert!(compact.contains("确认上传"));
        assert!(compact.contains("Enter/y确认"));
    }

    #[test]
    fn candle_a_toggles_moving_average_display() {
        let mut snapshot = AppSnapshot::default();
        snapshot.chart.period = ChartPeriod::Day;
        snapshot.chart.style.ma_periods = vec![5];
        snapshot.chart.candles = (0..20)
            .map(|index| soara_application::ui::Candle {
                timestamp: i64::from(index),
                label: format!("D{index}"),
                open: 10.0 + f64::from(index),
                high: 11.0 + f64::from(index),
                low: 9.0 + f64::from(index),
                close: 10.5 + f64::from(index),
                volume: 100.0,
                ..Default::default()
            })
            .collect();
        let (bridge, mut commands, _) = UiBridge::channel(snapshot.clone(), 8);
        let mut page = Page::Chart;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        let mut view = CandleViewport::default();
        let mut market_state = market::MarketState::default();
        let mut constituent_state = market::ConstituentState::default();
        let mut local = UiLocalState::default();
        assert!(!view.show_mas);
        for expected in [true, false] {
            handle_key_state(
                KeyCode::Char('a'),
                KeyModifiers::NONE,
                &snapshot,
                &bridge,
                &mut page,
                &mut selected,
                &mut section,
                &mut editing,
                &mut option_focus,
                &mut view,
                &mut market_state,
                &mut constituent_state,
                &mut local,
            );
            assert_eq!(view.show_mas, expected);
        }
        assert!(commands.try_recv().is_err());
        for (show_mas, hides_ma) in [(false, true), (true, false)] {
            view.show_mas = show_mas;
            let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
            terminal
                .draw(|frame| {
                    draw(
                        frame,
                        &snapshot,
                        Page::Chart,
                        0,
                        0,
                        None,
                        0,
                        view,
                        false,
                        &mut market::MarketState::default(),
                        &mut market::ConstituentState::default(),
                    )
                })
                .unwrap();
            let text: String = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
            assert_eq!(!compact.contains("MA5"), hides_ma);
            assert!(compact.contains(if show_mas {
                "a均线:开"
            } else {
                "a均线:关"
            }));
        }
    }

    #[test]
    fn draws_empty_quote_snapshot() {
        let backend = TestBackend::new(60, 12);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| {
                draw(
                    frame,
                    &AppSnapshot::default(),
                    Page::Quotes,
                    0,
                    0,
                    None,
                    0,
                    CandleViewport::default(),
                    true,
                    &mut market::MarketState::default(),
                    &mut market::ConstituentState::default(),
                )
            })
            .unwrap();
    }

    #[test]
    fn quote_page_clock_is_right_aligned_and_cursor_hides_when_idle() {
        let snapshot = AppSnapshot {
            terminal_style: soara_application::ui::TerminalStyle {
                page_shortcut_modifier: PageShortcutModifier::Alt,
                ..Default::default()
            },
            groups: vec![soara_application::ui::GroupView {
                name: "科技".into(),
                ..Default::default()
            }],
            rows: vec![QuoteRow {
                code: "tdx:main:1:600000".into(),
                name: "浦发银行".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut local = UiLocalState::default();
        let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
        terminal
            .draw(|frame| {
                draw_with_theme(
                    frame,
                    &snapshot,
                    resolve_theme(ThemeEnvironment::default(), &snapshot),
                    Page::Quotes,
                    0,
                    0,
                    None,
                    0,
                    CandleViewport::default(),
                    true,
                    &mut market::MarketState::default(),
                    &mut market::ConstituentState::default(),
                    &local,
                );
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let clock: String = (52..60).map(|x| buffer[(x, 9)].symbol()).collect();
        assert_eq!(clock.len(), 8);
        let parts: Vec<_> = clock.split(':').collect();
        assert_eq!(parts.len(), 3, "{clock:?}");
        assert!(
            parts
                .iter()
                .all(|part| part.len() == 2 && part.chars().all(|c| c.is_ascii_digit()))
        );
        assert!(buffer.content.iter().any(|cell| cell.symbol() == "›"));
        assert!(
            buffer
                .content
                .iter()
                .any(|cell| cell.modifier.contains(Modifier::REVERSED))
        );

        local.cursor_hidden = true;
        terminal
            .draw(|frame| {
                draw_with_theme(
                    frame,
                    &snapshot,
                    resolve_theme(ThemeEnvironment::default(), &snapshot),
                    Page::Quotes,
                    0,
                    0,
                    None,
                    0,
                    CandleViewport::default(),
                    true,
                    &mut market::MarketState::default(),
                    &mut market::ConstituentState::default(),
                    &local,
                );
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        assert!(!buffer.content.iter().any(|cell| cell.symbol() == "›"));
        assert!(
            !buffer
                .content
                .iter()
                .any(|cell| cell.modifier.contains(Modifier::REVERSED))
        );
    }

    #[test]
    fn h_shortcut_toggles_disguise_and_remembers_previous_mode() {
        let mut snapshot = AppSnapshot::default();
        snapshot.terminal_style.disguise_mode = TerminalDisguiseMode::Off;
        let (bridge, _commands, _publisher) = UiBridge::channel(snapshot.clone(), 4);
        let mut local = UiLocalState::default();
        let mut page = Page::Quotes;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        let mut view = CandleViewport::default();
        let mut market_state = market::MarketState::default();
        let mut constituent_state = market::ConstituentState::default();
        for _ in 0..2 {
            handle_key_state(
                KeyCode::Char('h'),
                KeyModifiers::NONE,
                &snapshot,
                &bridge,
                &mut page,
                &mut selected,
                &mut section,
                &mut editing,
                &mut option_focus,
                &mut view,
                &mut market_state,
                &mut constituent_state,
                &mut local,
            );
        }
        assert_eq!(
            local.effective_disguise(&snapshot),
            TerminalDisguiseMode::Off
        );
        handle_key_state(
            KeyCode::Char('h'),
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert_eq!(
            local.effective_disguise(&snapshot),
            TerminalDisguiseMode::Blank
        );
        snapshot.terminal_style.disguise_mode = TerminalDisguiseMode::Processes;
        local.disguise_override = None;
        handle_key_state(
            KeyCode::Char('h'),
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert_eq!(
            local.effective_disguise(&snapshot),
            TerminalDisguiseMode::Off
        );
        handle_key_state(
            KeyCode::Char('h'),
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert_eq!(
            local.effective_disguise(&snapshot),
            TerminalDisguiseMode::Processes
        );
    }

    #[test]
    fn code_displays_omit_tdx_prefix_across_pages() {
        let mut snapshot = AppSnapshot::default();
        snapshot.terminal_style.page_shortcut_modifier = PageShortcutModifier::Alt;
        snapshot.chart.name = "浦发银行".into();
        snapshot.chart.code = "tdx:main:1:600000".into();
        snapshot.chart.timeline = vec![soara_application::ui::TimelinePoint {
            price: 10.0,
            ..Default::default()
        }];
        snapshot.settings.watchlist = vec![soara_application::ui::WatchEntry {
            code: "tdx:main:1:600000".into(),
            name: "浦发银行".into(),
            cost: None,
        }];
        snapshot.settings.available_indexes = vec![soara_application::ui::WatchEntry {
            code: "tdx:main:1:000001".into(),
            name: "上证指数".into(),
            cost: None,
        }];
        snapshot.settings.groups = vec![soara_application::ui::GroupView {
            name: "科技".into(),
            codes: vec!["tdx:main:1:600000".into()],
            is_all: false,
            is_other: false,
        }];
        for page in [
            Page::Chart,
            Page::Watchlist,
            Page::Indexes,
            Page::Groups,
            Page::Alerts,
        ] {
            let buffer = render_themed_page(&snapshot, page, ThemeEnvironment::default());
            let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
            assert!(!text.contains("tdx:main"), "{page:?}: {text}");
        }
        let buffer = render_themed_page(&snapshot, Page::Chart, ThemeEnvironment::default());
        let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert!(text.contains("600000"));
    }

    #[test]
    fn mouse_clicks_select_rows_open_charts_groups_and_menu_pages() {
        let snapshot = AppSnapshot {
            terminal_style: soara_application::ui::TerminalStyle {
                page_shortcut_modifier: PageShortcutModifier::Alt,
                ..Default::default()
            },
            groups: vec![
                soara_application::ui::GroupView {
                    name: "所有".into(),
                    is_all: true,
                    ..Default::default()
                },
                soara_application::ui::GroupView {
                    name: "科技".into(),
                    ..Default::default()
                },
            ],
            rows: vec![
                QuoteRow {
                    code: "tdx:main:1:600000".into(),
                    name: "浦发银行".into(),
                    ..Default::default()
                },
                QuoteRow {
                    code: "tdx:main:0:000001".into(),
                    name: "平安银行".into(),
                    ..Default::default()
                },
            ],
            terminal_columns: vec![soara_application::ui::ColumnView {
                id: 1,
                title: "名称".into(),
                visible: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        let (bridge, mut commands, _publisher) = UiBridge::channel(snapshot.clone(), 16);
        let mut page = Page::Quotes;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        let mut view = CandleViewport::default();
        let mut market_state = market::MarketState::default();
        let mut constituent_state = market::ConstituentState::default();
        let mut local = UiLocalState::default();
        let mut terminal = Terminal::new(TestBackend::new(90, 20)).unwrap();
        terminal
            .draw(|frame| {
                draw_with_theme(
                    frame,
                    &snapshot,
                    resolve_theme(ThemeEnvironment::default(), &snapshot),
                    Page::Quotes,
                    selected,
                    section,
                    None,
                    option_focus,
                    view,
                    true,
                    &mut market_state,
                    &mut constituent_state,
                    &local,
                );
            })
            .unwrap();
        let click_at = |local: &UiLocalState, action: ClickAction| {
            let targets = local.click_targets.borrow();
            let rect = targets
                .iter()
                .rev()
                .find(|(_, candidate)| *candidate == action)
                .map(|(rect, _)| *rect)
                .unwrap_or_else(|| panic!("missing click target {action:?}"));
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: rect.x,
                row: rect.y,
                modifiers: KeyModifiers::NONE,
            }
        };
        let row_click = click_at(&local, ClickAction::QuoteRow(1));
        handle_mouse(
            row_click,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert_eq!(selected, 1);
        handle_mouse(
            row_click,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert_eq!(page, Page::Chart);
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::OpenChart { code, .. }) if code == "tdx:main:0:000001"
        ));
        // 返回首页并点击分组与底部菜单。
        page = Page::Quotes;
        let group_click = click_at(&local, ClickAction::Group(1));
        handle_mouse(
            group_click,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::SelectGroup(name)) if name == "科技"
        ));
        let menu_click = click_at(&local, ClickAction::Page(Page::Market));
        handle_mouse(
            menu_click,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert_eq!(page, Page::Market);
    }

    #[test]
    fn mouse_click_chart_period_button_sends_period_command() {
        let snapshot = AppSnapshot::default();
        let (bridge, mut commands, _publisher) = UiBridge::channel(snapshot.clone(), 8);
        let mut local = UiLocalState::default();
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal
            .draw(|frame| {
                draw_with_theme(
                    frame,
                    &snapshot,
                    resolve_theme(ThemeEnvironment::default(), &snapshot),
                    Page::Chart,
                    0,
                    0,
                    None,
                    0,
                    CandleViewport::default(),
                    false,
                    &mut market::MarketState::default(),
                    &mut market::ConstituentState::default(),
                    &local,
                );
            })
            .unwrap();
        let rect = local
            .click_targets
            .borrow()
            .iter()
            .find(|(_, action)| *action == ClickAction::ChartPeriod(ChartPeriod::Week))
            .map(|(rect, _)| *rect)
            .unwrap();
        let mut page = Page::Chart;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        let mut view = CandleViewport::default();
        let mut market_state = market::MarketState::default();
        let mut constituent_state = market::ConstituentState::default();
        handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: rect.x,
                row: rect.y,
                modifiers: KeyModifiers::NONE,
            },
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::SetChartPeriod {
                period: ChartPeriod::Week,
                hover: false
            })
        ));
    }

    #[test]
    fn terminal_column_setting_toggles_visibility_and_reorders_without_separate_field() {
        use soara_application::ui::{SettingField, SettingsSection};
        let options = [
            ("1", "1. 名称"),
            ("2", "2. 价格"),
            ("3", "3. 涨跌幅"),
            ("4", "4. 涨跌额"),
            ("9", "5. 涨速"),
            ("7", "6. 成本收益"),
            ("0", "7. 代码"),
            ("5", "8. 指标"),
            ("6", "9. 成本"),
            ("8", "10. 回本涨幅"),
        ]
        .into_iter()
        .map(|(value, label)| (value.to_owned(), label.to_owned()))
        .collect();
        let mut snapshot = AppSnapshot::default();
        snapshot.settings.sections = vec![SettingsSection {
            id: "style".into(),
            title: "样式".into(),
            fields: vec![SettingField {
                key: "appearance.terminal_visible_columns".into(),
                label: "终端显示列与顺序".into(),
                help: "Space/Enter 显示或隐藏，Shift+↑/↓ 调整顺序".into(),
                value: json!([1, 2, 3, 4, 9, 7]),
                kind: FieldKind::MultiChoice { options },
                enabled: true,
                category: String::new(),
            }],
        }];
        let (bridge, mut commands, _publisher) = UiBridge::channel(snapshot.clone(), 8);
        let mut page = Page::Settings;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        let mut view = CandleViewport::default();
        let mut market_state = market::MarketState::default();
        let mut constituent_state = market::ConstituentState::default();
        let mut local = UiLocalState::default();
        handle_key_state(
            KeyCode::Down,
            KeyModifiers::SHIFT,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert_eq!(option_focus, 1);
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::SetSetting { key, value })
                if key == "appearance.terminal_column_order"
                    && value == json!([2, 1, 3, 4, 9, 7, 0, 5, 6, 8])
        ));
        handle_key_state(
            KeyCode::Up,
            KeyModifiers::SHIFT,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert_eq!(option_focus, 0);
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::SetSetting { key, value })
                if key == "appearance.terminal_column_order"
                    && value == json!([2, 1, 3, 4, 9, 7, 0, 5, 6, 8])
        ));
        // 大写 J/K 与 Shift+↑/↓ 等价，避免终端拦截 Shift+方向键。
        handle_key_state(
            KeyCode::Char('J'),
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert_eq!(option_focus, 1);
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::SetSetting { key, value })
                if key == "appearance.terminal_column_order"
                    && value == json!([2, 1, 3, 4, 9, 7, 0, 5, 6, 8])
        ));
        option_focus = 1;
        handle_key_state(
            KeyCode::Char(' '),
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::SetSetting { key, value })
                if key == "appearance.terminal_visible_columns"
                    && value == json!([1, 3, 4, 9, 7])
        ));
        let field = &snapshot.settings.sections[0].fields[0];
        assert_eq!(
            setting_display_value(field, 0),
            "名称 价格 涨跌幅 涨跌额 涨速 成本收益"
        );
    }

    #[test]
    fn watchlist_page_edits_and_clears_cost_and_rejects_invalid_cost() {
        let snapshot = AppSnapshot {
            settings: soara_application::ui::SettingsView {
                watchlist: vec![soara_application::ui::WatchEntry {
                    code: "tdx:main:1:600000".into(),
                    name: "浦发银行".into(),
                    cost: Some(12.5),
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        let (bridge, mut commands, _publisher) = UiBridge::channel(snapshot.clone(), 8);
        let mut page = Page::Watchlist;
        let mut selected = 1;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        let mut view = CandleViewport::default();
        let mut market_state = market::MarketState::default();
        let mut constituent_state = market::ConstituentState::default();
        let mut local = UiLocalState::default();
        let mut press = |key,
                         snapshot: &AppSnapshot,
                         bridge: &UiBridge,
                         page: &mut Page,
                         selected: &mut usize,
                         editing: &mut Option<EditorBuffer>,
                         local: &mut UiLocalState| {
            handle_key_state(
                key,
                KeyModifiers::NONE,
                snapshot,
                bridge,
                page,
                selected,
                &mut section,
                editing,
                &mut option_focus,
                &mut view,
                &mut market_state,
                &mut constituent_state,
                local,
            )
        };
        press(
            KeyCode::Enter,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut editing,
            &mut local,
        );
        assert_eq!(local.cost_edit_code.as_deref(), Some("tdx:main:1:600000"));
        assert_eq!(editing.as_ref().map(|e| e.text.as_str()), Some("12.5"));
        editing = Some("20.5".into());
        press(
            KeyCode::Enter,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut editing,
            &mut local,
        );
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::MutateWatchlist(WatchMutation::SetCost { code, cost: Some(value) }))
                if code == "tdx:main:1:600000" && (value - 20.5).abs() < 1e-9
        ));
        assert!(editing.is_none());
        assert!(local.cost_edit_code.is_none());

        press(
            KeyCode::Char('e'),
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut editing,
            &mut local,
        );
        editing = Some("bad".into());
        press(
            KeyCode::Enter,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut editing,
            &mut local,
        );
        assert!(commands.try_recv().is_err());
        assert!(editing.as_ref().and_then(|e| e.error.as_deref()).is_some());

        editing = Some("  ".into());
        press(
            KeyCode::Enter,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut editing,
            &mut local,
        );
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::MutateWatchlist(WatchMutation::SetCost { code, cost: None }))
                if code == "tdx:main:1:600000"
        ));
    }

    #[test]
    fn groups_page_reorders_normal_groups_but_keeps_pseudo_groups_last() {
        let snapshot = AppSnapshot {
            settings: soara_application::ui::SettingsView {
                groups: vec![
                    soara_application::ui::GroupView {
                        name: "A".into(),
                        codes: vec!["tdx:main:1:600519".into()],
                        is_all: false,
                        is_other: false,
                    },
                    soara_application::ui::GroupView {
                        name: "B".into(),
                        codes: vec![],
                        is_all: false,
                        is_other: false,
                    },
                    soara_application::ui::GroupView {
                        name: "其它".into(),
                        codes: vec![],
                        is_all: false,
                        is_other: true,
                    },
                    soara_application::ui::GroupView {
                        name: "所有".into(),
                        codes: vec![],
                        is_all: true,
                        is_other: false,
                    },
                ],
                ..Default::default()
            },
            ..Default::default()
        };
        let (bridge, mut commands, _publisher) = UiBridge::channel(snapshot.clone(), 8);
        let mut page = Page::Groups;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        let mut view = CandleViewport::default();
        let mut market_state = market::MarketState::default();
        let mut constituent_state = market::ConstituentState::default();
        let mut local = UiLocalState::default();
        handle_key_state(
            KeyCode::Down,
            KeyModifiers::SHIFT,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert_eq!(selected, 1);
        match commands.try_recv() {
            Ok(UiCommand::MutateWatchlist(WatchMutation::SaveGroups {
                groups,
                all_position,
                ..
            })) => {
                assert_eq!(
                    groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(),
                    ["B", "A", "其它", "所有"]
                );
                assert_eq!(all_position, 3);
            }
            other => panic!("unexpected command: {other:?}"),
        }
        let mut reordered = snapshot.clone();
        reordered.settings.groups.swap(0, 1);
        selected = 1;
        handle_key_state(
            KeyCode::Char('K'),
            KeyModifiers::NONE,
            &reordered,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert_eq!(selected, 0);
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::MutateWatchlist(WatchMutation::SaveGroups { groups, .. }))
                if groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>()
                    == ["A", "B", "其它", "所有"]
        ));
        selected = 1;
        handle_key_state(
            KeyCode::Down,
            KeyModifiers::SHIFT,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert_eq!(selected, 1);
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn automatic_update_visibility_opens_progress_without_checking_again_and_remembers_quotes() {
        let snapshot = AppSnapshot::default();
        let (bridge, mut commands, _publisher) = UiBridge::channel(snapshot, 32);
        let mut page = Page::Quotes;
        let mut selected = 7;
        let mut local = UiLocalState::default();
        assert!(!follow_update_visibility(
            false,
            false,
            &bridge,
            &mut page,
            &mut selected,
            &mut local
        ));
        assert!(follow_update_visibility(
            true,
            false,
            &bridge,
            &mut page,
            &mut selected,
            &mut local
        ));
        assert_eq!(page, Page::Update);
        assert_eq!(selected, 0);
        assert_eq!(local.quotes_selected, 7);
        while let Ok(command) = commands.try_recv() {
            assert!(matches!(command, UiCommand::SetWindowVisible { .. }));
        }
        switch_page_memory(&bridge, page, Page::Quotes, &mut selected, &mut local);
        page = Page::Quotes;
        assert_eq!(selected, 7);
        // Later download/progress snapshots must not steal the page again.
        assert!(!follow_update_visibility(
            true,
            false,
            &bridge,
            &mut page,
            &mut selected,
            &mut local
        ));
        assert_eq!(page, Page::Quotes);
        assert!(!follow_update_visibility(
            false,
            false,
            &bridge,
            &mut page,
            &mut selected,
            &mut local
        ));
        assert!(follow_update_visibility(
            true,
            false,
            &bridge,
            &mut page,
            &mut selected,
            &mut local
        ));
    }

    #[test]
    fn automatic_update_visibility_waits_for_editor_even_without_another_snapshot() {
        let snapshot = AppSnapshot::default();
        let (bridge, mut commands, _publisher) = UiBridge::channel(snapshot.clone(), 32);
        let mut page = Page::Settings;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = Some(EditorBuffer::from("unfinished setting"));
        let original = editing.clone();
        let mut local = UiLocalState::default();
        assert!(!follow_update_visibility(
            true,
            editing.is_some(),
            &bridge,
            &mut page,
            &mut selected,
            &mut local
        ));
        assert_eq!(page, Page::Settings);
        assert_eq!(editing, original);
        assert!(commands.try_recv().is_err());
        handle_key_state(
            KeyCode::Esc,
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut 0,
            &mut CandleViewport::default(),
            &mut market::MarketState::default(),
            &mut market::ConstituentState::default(),
            &mut local,
        );
        assert!(editing.is_none());
        assert!(follow_update_visibility(
            true,
            editing.is_some(),
            &bridge,
            &mut page,
            &mut selected,
            &mut local
        ));
        assert_eq!(page, Page::Update);
        while let Ok(command) = commands.try_recv() {
            assert!(matches!(command, UiCommand::SetWindowVisible { .. }));
        }
    }

    #[test]
    fn hidden_update_cancels_deferred_navigation() {
        let (bridge, mut commands, _publisher) = UiBridge::channel(AppSnapshot::default(), 8);
        let mut page = Page::Settings;
        let mut selected = 2;
        let mut local = UiLocalState::default();
        assert!(!follow_update_visibility(
            true,
            true,
            &bridge,
            &mut page,
            &mut selected,
            &mut local
        ));
        assert!(!follow_update_visibility(
            false,
            false,
            &bridge,
            &mut page,
            &mut selected,
            &mut local
        ));
        assert_eq!(page, Page::Settings);
        assert_eq!(selected, 2);
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn settings_update_section_exposes_check_update_action() {
        use soara_application::ui::{SettingField, SettingsSection};
        let mut snapshot = AppSnapshot::default();
        snapshot.settings.sections = vec![SettingsSection {
            id: "update".into(),
            title: "更新".into(),
            fields: vec![
                SettingField {
                    key: "update.accept_beta_updates".into(),
                    label: "接收测试版更新".into(),
                    help: String::new(),
                    value: json!(false),
                    kind: FieldKind::Bool,
                    enabled: true,
                    category: String::new(),
                },
                SettingField {
                    key: "update.auto_check_updates".into(),
                    label: "自动检查并安装更新".into(),
                    help: String::new(),
                    value: json!(true),
                    kind: FieldKind::Bool,
                    enabled: true,
                    category: String::new(),
                },
            ],
        }];
        let (bridge, mut commands, _publisher) = UiBridge::channel(snapshot.clone(), 8);
        let mut page = Page::Settings;
        let mut selected = 2;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        let mut view = CandleViewport::default();
        let mut market_state = market::MarketState::default();
        let mut constituent_state = market::ConstituentState::default();
        let mut local = UiLocalState::default();
        assert_eq!(page_item_count(&snapshot, Page::Settings, 0), 3);
        handle_key_state(
            KeyCode::Enter,
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert!(matches!(commands.try_recv(), Ok(UiCommand::CheckUpdates)));
        handle_key_state(
            KeyCode::Char(' '),
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert!(matches!(commands.try_recv(), Ok(UiCommand::CheckUpdates)));
    }

    #[test]
    fn settings_style_section_exposes_reset_defaults_action() {
        use soara_application::ui::{SettingField, SettingsSection};
        let mut snapshot = AppSnapshot::default();
        snapshot.settings.sections = vec![SettingsSection {
            id: "style".into(),
            title: "样式".into(),
            fields: vec![SettingField {
                key: "appearance.terminal_font_size".into(),
                label: "全局字体大小（0 为终端默认）".into(),
                help: String::new(),
                value: json!(16),
                kind: FieldKind::Number {
                    min: 0.,
                    max: 72.,
                    step: 1.,
                },
                enabled: true,
                category: String::new(),
            }],
        }];
        let (bridge, mut commands, _publisher) = UiBridge::channel(snapshot.clone(), 8);
        let mut page = Page::Settings;
        let mut selected = 1;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        let mut view = CandleViewport::default();
        let mut market_state = market::MarketState::default();
        let mut constituent_state = market::ConstituentState::default();
        let mut local = UiLocalState::default();
        assert_eq!(page_item_count(&snapshot, Page::Settings, 0), 2);
        handle_key_state(
            KeyCode::Enter,
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::ResetSettingsSection { section })
                if section == "style"
        ));
        handle_key_state(
            KeyCode::Char(' '),
            KeyModifiers::NONE,
            &snapshot,
            &bridge,
            &mut page,
            &mut selected,
            &mut section,
            &mut editing,
            &mut option_focus,
            &mut view,
            &mut market_state,
            &mut constituent_state,
            &mut local,
        );
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::ResetSettingsSection { section })
                if section == "style"
        ));
    }

    #[test]
    fn quotes_selection_survives_page_switches_and_chart_roundtrip() {
        let snapshot = AppSnapshot {
            rows: vec![
                QuoteRow {
                    code: "tdx:main:1:600001".into(),
                    name: "A".into(),
                    ..Default::default()
                },
                QuoteRow {
                    code: "tdx:main:1:600002".into(),
                    name: "B".into(),
                    ..Default::default()
                },
                QuoteRow {
                    code: "tdx:main:1:600003".into(),
                    name: "C".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let (bridge, mut commands, _publisher) = UiBridge::channel(snapshot.clone(), 32);
        let mut page = Page::Quotes;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        let mut view = CandleViewport::default();
        let mut market_state = market::MarketState::default();
        let mut constituent_state = market::ConstituentState::default();
        let mut local = UiLocalState::default();
        let mut press = |key: KeyCode, page: &mut Page, selected: &mut usize| {
            handle_key_state(
                key,
                KeyModifiers::NONE,
                &snapshot,
                &bridge,
                page,
                selected,
                &mut section,
                &mut editing,
                &mut option_focus,
                &mut view,
                &mut market_state,
                &mut constituent_state,
                &mut local,
            )
        };
        press(KeyCode::Down, &mut page, &mut selected);
        press(KeyCode::Down, &mut page, &mut selected);
        assert_eq!(selected, 2);
        press(KeyCode::F(2), &mut page, &mut selected);
        assert_eq!(page, Page::Settings);
        press(KeyCode::F(1), &mut page, &mut selected);
        assert_eq!(page, Page::Quotes);
        assert_eq!(selected, 2);

        press(KeyCode::Enter, &mut page, &mut selected);
        assert_eq!(page, Page::Chart);
        press(KeyCode::Esc, &mut page, &mut selected);
        assert_eq!(page, Page::Quotes);
        assert_eq!(selected, 2);
        let mut opened = None;
        while let Ok(command) = commands.try_recv() {
            if let UiCommand::OpenChart { code, .. } = command {
                opened = Some(code);
            }
        }
        assert_eq!(opened.as_deref(), Some("tdx:main:1:600003"));
    }

    #[test]
    fn market_selection_survives_page_switch() {
        use soara_application::ui::{MarketView, RankedRow};
        let snapshot = AppSnapshot {
            market: MarketView {
                sectors: vec![
                    RankedRow {
                        code: "tdx:main:1:600001".into(),
                        name: "A".into(),
                        pct: Some(2.0),
                        ..Default::default()
                    },
                    RankedRow {
                        code: "tdx:main:1:600002".into(),
                        name: "B".into(),
                        pct: Some(1.0),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            ..Default::default()
        };
        let (bridge, mut commands, _publisher) = UiBridge::channel(snapshot.clone(), 32);
        let mut page = Page::Market;
        let mut selected = 0;
        let mut section = 0;
        let mut editing = None;
        let mut option_focus = 0;
        let mut view = CandleViewport::default();
        let mut market_state = market::MarketState::default();
        let mut constituent_state = market::ConstituentState::default();
        let mut local = UiLocalState::default();
        let mut press = |key: KeyCode, page: &mut Page| {
            handle_key_state(
                key,
                KeyModifiers::NONE,
                &snapshot,
                &bridge,
                page,
                &mut selected,
                &mut section,
                &mut editing,
                &mut option_focus,
                &mut view,
                &mut market_state,
                &mut constituent_state,
                &mut local,
            )
        };
        press(KeyCode::Tab, &mut page);
        press(KeyCode::Down, &mut page);
        press(KeyCode::F(1), &mut page);
        assert_eq!(page, Page::Quotes);
        press(KeyCode::F(3), &mut page);
        assert_eq!(page, Page::Market);
        press(KeyCode::Enter, &mut page);
        assert_eq!(page, Page::Chart);
        let mut opened = None;
        while let Ok(command) = commands.try_recv() {
            if let UiCommand::OpenChart { code, .. } = command {
                opened = Some(code);
            }
        }
        assert_eq!(opened.as_deref(), Some("tdx:main:1:600002"));
    }
}
