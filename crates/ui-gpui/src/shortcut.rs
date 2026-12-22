//! GPUI 设置中的实时快捷键录制、规范化与显示。
//!
//! 配置仍保存为平台热键解析器接受的字符串（如 `Ctrl+Shift+H`），
//! 本模块只负责把 GPUI 的键盘事件转换为该格式，并校验后再提交。
use gpui_kit::{Keystroke, Modifiers, OperatingSystem};
use soara_platform::hotkey::Shortcut;
use std::str::FromStr;

pub(crate) const PREFIX_KEY: &str = "interaction.group_switch_hotkey_prefix";
pub(crate) const SHORTCUT_KEYS: [&str; 5] = [
    "interaction.hotkey",
    "interaction.market_breadth_hotkey",
    PREFIX_KEY,
    "interaction.privacy_hotkey",
    "interaction.peek_hotkey",
];

pub(crate) fn is_shortcut_key(key: &str) -> bool {
    SHORTCUT_KEYS.contains(&key)
}

pub(crate) fn is_prefix_key(key: &str) -> bool {
    key == PREFIX_KEY
}

fn platform_modifier_label(os: OperatingSystem) -> &'static str {
    match os {
        OperatingSystem::Mac | OperatingSystem::Ios => "Command",
        OperatingSystem::Windows => "Win",
        _ => "Super",
    }
}

fn modifier_labels(modifiers: Modifiers, os: OperatingSystem) -> Vec<&'static str> {
    let mut labels = Vec::with_capacity(4);
    if modifiers.control {
        labels.push("Ctrl");
    }
    if modifiers.alt {
        labels.push("Alt");
    }
    if modifiers.shift {
        labels.push("Shift");
    }
    if modifiers.platform {
        labels.push(platform_modifier_label(os));
    }
    labels
}

pub(crate) fn modifiers_label(modifiers: Modifiers, os: OperatingSystem) -> String {
    modifier_labels(modifiers, os).join("+")
}

pub(crate) fn prefix_from_modifiers(
    modifiers: Modifiers,
    os: OperatingSystem,
) -> Result<Option<String>, String> {
    let label = modifiers_label(modifiers, os);
    if label.is_empty() {
        return Ok(None);
    }
    let parsed = Shortcut::from_str(&format!("{label}+F1"))
        .map_err(|_| "分组快捷键前缀只能包含修饰键（Ctrl/Alt/Shift/Command/Win）".to_owned())?;
    let prefix = parsed
        .as_str()
        .strip_suffix("+F1")
        .ok_or_else(|| "分组快捷键前缀只能包含修饰键".to_owned())?;
    Ok(Some(format_modifier_prefix(prefix, os)))
}

pub(crate) fn display_prefix(value: &str, os: OperatingSystem) -> String {
    let value = value.trim();
    if value.is_empty() {
        return String::new();
    }
    let Ok(parsed) = Shortcut::from_str(&format!("{value}+F1")) else {
        return value.to_owned();
    };
    let Some(prefix) = parsed.as_str().strip_suffix("+F1") else {
        return value.to_owned();
    };
    format_modifier_prefix(prefix, os)
}

pub(crate) fn display_shortcut(value: &str, os: OperatingSystem) -> String {
    let value = value.trim();
    if value.is_empty() {
        return String::new();
    }
    let Ok(parsed) = Shortcut::from_str(value) else {
        return value.to_owned();
    };
    let tokens: Vec<_> = parsed.as_str().split('+').collect();
    let Some((key, modifiers)) = tokens.split_last() else {
        return value.to_owned();
    };
    let mut parts = Vec::with_capacity(modifiers.len() + 1);
    for modifier in modifiers {
        match *modifier {
            "control" => parts.push("Ctrl".to_owned()),
            "alt" => parts.push("Alt".to_owned()),
            "shift" => parts.push("Shift".to_owned()),
            "meta" => parts.push(platform_modifier_label(os).to_owned()),
            _ => {}
        }
    }
    parts.push(display_key_token(key));
    parts.join("+")
}

fn format_modifier_prefix(prefix: &str, os: OperatingSystem) -> String {
    let mut parts = Vec::new();
    for token in prefix.split('+') {
        match token {
            "control" => parts.push("Ctrl".to_owned()),
            "alt" => parts.push("Alt".to_owned()),
            "shift" => parts.push("Shift".to_owned()),
            "meta" => parts.push(platform_modifier_label(os).to_owned()),
            _ => {}
        }
    }
    parts.join("+")
}

fn display_key_token(token: &str) -> String {
    match token {
        "Escape" => "Esc".into(),
        "ArrowUp" => "Up".into(),
        "ArrowDown" => "Down".into(),
        "ArrowLeft" => "Left".into(),
        "ArrowRight" => "Right".into(),
        "Minus" => "-".into(),
        "Equal" => "=".into(),
        "Comma" => ",".into(),
        "Period" => ".".into(),
        "Slash" => "/".into(),
        "Semicolon" => ";".into(),
        "Quote" => "'".into(),
        "Backquote" => "`".into(),
        "Backslash" => "\\".into(),
        "BracketLeft" => "[".into(),
        "BracketRight" => "]".into(),
        _ => token.to_owned(),
    }
}

pub(crate) fn shortcut_from_keystroke(
    keystroke: &Keystroke,
    os: OperatingSystem,
) -> Result<String, String> {
    let (key, extra_shift) = shortcut_key_token(&keystroke.key)?;
    let mut modifiers = keystroke.modifiers;
    if extra_shift {
        modifiers.shift = true;
    }
    let prefix = modifiers_label(modifiers, os);
    if prefix.is_empty() && !is_function_key(&key) {
        return Err("快捷键至少需要一个修饰键（F1–F24 除外）".into());
    }
    let candidate = if prefix.is_empty() {
        key.clone()
    } else {
        format!("{prefix}+{key}")
    };
    Shortcut::from_str(&candidate).map_err(|_| "不支持该快捷键组合".to_owned())?;
    Ok(candidate)
}

fn is_function_key(key: &str) -> bool {
    key.strip_prefix('F')
        .and_then(|number| number.parse::<u8>().ok())
        .is_some_and(|number| (1..=24).contains(&number))
}

fn shortcut_key_token(raw: &str) -> Result<(String, bool), String> {
    let key = raw.trim();
    if key.is_empty() {
        return Err("未识别按键，请重试".into());
    }
    if key.chars().count() == 1 {
        let ch = key.chars().next().expect("one character");
        if ch.is_ascii_alphanumeric() {
            return Ok((ch.to_ascii_uppercase().to_string(), false));
        }
        if let Some((base, shift)) = shifted_punctuation(ch) {
            return Ok((base.to_owned(), shift));
        }
        if matches!(
            ch,
            '-' | '=' | ',' | '.' | '/' | ';' | '\'' | '`' | '\\' | '[' | ']'
        ) {
            return Ok((ch.to_string(), false));
        }
        return Err(format!("不支持的按键：{raw}"));
    }
    let lower = key.to_ascii_lowercase();
    let token = match lower.as_str() {
        "escape" | "esc" => "Escape".to_owned(),
        "enter" | "return" => "Enter".to_owned(),
        "space" => "Space".to_owned(),
        "tab" => "Tab".to_owned(),
        "backspace" => "Backspace".to_owned(),
        "delete" | "del" => "Delete".to_owned(),
        "insert" | "ins" => "Insert".to_owned(),
        "home" => "Home".to_owned(),
        "end" => "End".to_owned(),
        "pageup" | "pgup" => "PageUp".to_owned(),
        "pagedown" | "pgdn" => "PageDown".to_owned(),
        "up" | "arrowup" => "ArrowUp".to_owned(),
        "down" | "arrowdown" => "ArrowDown".to_owned(),
        "left" | "arrowleft" => "ArrowLeft".to_owned(),
        "right" | "arrowright" => "ArrowRight".to_owned(),
        "minus" => "Minus".to_owned(),
        "equal" => "Equal".to_owned(),
        "comma" => "Comma".to_owned(),
        "period" => "Period".to_owned(),
        "slash" => "Slash".to_owned(),
        "semicolon" => "Semicolon".to_owned(),
        "quote" => "Quote".to_owned(),
        "backquote" | "grave" => "Backquote".to_owned(),
        "backslash" => "Backslash".to_owned(),
        "bracketleft" => "BracketLeft".to_owned(),
        "bracketright" => "BracketRight".to_owned(),
        "numpadadd" | "numpadplus" | "add" => "NumpadAdd".to_owned(),
        "numpadsubtract" | "subtract" => "NumpadSubtract".to_owned(),
        "numpadmultiply" | "multiply" => "NumpadMultiply".to_owned(),
        "numpaddivid" | "numpaddivide" | "divide" => "NumpadDivide".to_owned(),
        "numpaddecimal" | "decimal" => "NumpadDecimal".to_owned(),
        "numpadenter" => "NumpadEnter".to_owned(),
        other => {
            if let Some(number) = other.strip_prefix('f').and_then(|s| s.parse::<u8>().ok())
                && (1..=24).contains(&number)
            {
                return Ok((format!("F{number}"), false));
            }
            if let Some(rest) = other.strip_prefix("numpad")
                && rest.len() == 1
                && rest.as_bytes()[0].is_ascii_digit()
            {
                return Ok((format!("Numpad{rest}"), false));
            }
            return Err(format!("不支持的按键：{raw}"));
        }
    };
    Ok((token, false))
}

fn shifted_punctuation(ch: char) -> Option<(&'static str, bool)> {
    Some(match ch {
        '!' => ("1", true),
        '@' => ("2", true),
        '#' => ("3", true),
        '$' => ("4", true),
        '%' => ("5", true),
        '^' => ("6", true),
        '&' => ("7", true),
        '*' => ("8", true),
        '(' => ("9", true),
        ')' => ("0", true),
        '_' => ("-", true),
        '+' => ("=", true),
        '<' => (",", true),
        '>' => (".", true),
        '?' => ("/", true),
        ':' => (";", true),
        '"' => ("'", true),
        '~' => ("`", true),
        '|' => ("\\", true),
        '{' => ("[", true),
        '}' => ("]", true),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modifiers(control: bool, alt: bool, shift: bool, platform: bool) -> Modifiers {
        Modifiers {
            control,
            alt,
            shift,
            platform,
            function: false,
        }
    }

    fn keystroke(key: &str, modifiers: Modifiers) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.into(),
            key_char: None,
        }
    }

    #[test]
    fn captures_and_normalizes_common_shortcuts() {
        let value = shortcut_from_keystroke(
            &keystroke("h", modifiers(true, false, true, false)),
            OperatingSystem::Windows,
        )
        .unwrap();
        assert_eq!(value, "Ctrl+Shift+H");
        assert_eq!(
            Shortcut::from_str(&value).unwrap().as_str(),
            "control+shift+H"
        );

        let value = shortcut_from_keystroke(
            &keystroke("space", modifiers(true, false, true, false)),
            OperatingSystem::Windows,
        )
        .unwrap();
        assert_eq!(value, "Ctrl+Shift+Space");
    }

    #[test]
    fn captures_shifted_punctuation_as_base_key_with_shift() {
        let value = shortcut_from_keystroke(
            &keystroke("!", modifiers(true, false, false, false)),
            OperatingSystem::Windows,
        )
        .unwrap();
        assert_eq!(value, "Ctrl+Shift+1");
        assert_eq!(
            Shortcut::from_str(&value).unwrap().as_str(),
            "control+shift+1"
        );
    }

    #[test]
    fn captures_function_and_named_keys() {
        let value = shortcut_from_keystroke(
            &keystroke("f8", modifiers(true, false, false, false)),
            OperatingSystem::Mac,
        )
        .unwrap();
        assert_eq!(value, "Ctrl+F8");
        let value = shortcut_from_keystroke(
            &keystroke("pageup", modifiers(false, true, false, false)),
            OperatingSystem::Mac,
        )
        .unwrap();
        assert_eq!(value, "Alt+PageUp");
    }

    #[test]
    fn rejects_unsupported_keys_and_plain_typing() {
        let error = shortcut_from_keystroke(
            &keystroke("menu", modifiers(true, false, false, false)),
            OperatingSystem::Windows,
        )
        .unwrap_err();
        assert!(error.contains("不支持"));
        let error = shortcut_from_keystroke(
            &keystroke("a", Modifiers::default()),
            OperatingSystem::Windows,
        )
        .unwrap_err();
        assert!(error.contains("修饰键"));
        assert_eq!(
            shortcut_from_keystroke(&keystroke("f8", Modifiers::default()), OperatingSystem::Mac)
                .unwrap(),
            "F8"
        );
    }

    #[test]
    fn captures_modifier_only_prefix_and_validates_it() {
        assert_eq!(
            prefix_from_modifiers(
                modifiers(true, true, false, false),
                OperatingSystem::Windows
            )
            .unwrap(),
            Some("Ctrl+Alt".into())
        );
        assert_eq!(
            prefix_from_modifiers(Modifiers::default(), OperatingSystem::Windows).unwrap(),
            None
        );
        assert_eq!(
            prefix_from_modifiers(modifiers(false, false, false, true), OperatingSystem::Mac)
                .unwrap(),
            Some("Command".into())
        );
        assert!(Shortcut::from_str(&format!("{}+F1", "Ctrl+Alt")).is_ok());
    }

    #[test]
    fn displays_existing_config_values_pretty() {
        assert_eq!(
            display_shortcut("control+shift+h", OperatingSystem::Windows),
            "Ctrl+Shift+H"
        );
        assert_eq!(
            display_shortcut("Ctrl+Shift+Space", OperatingSystem::Mac),
            "Ctrl+Shift+Space"
        );
        assert_eq!(
            display_shortcut("meta+alt+1", OperatingSystem::Mac),
            "Alt+Command+1"
        );
        assert_eq!(
            display_prefix("ctrl_alt", OperatingSystem::Windows),
            "ctrl_alt"
        );
        assert_eq!(
            display_prefix("control+alt", OperatingSystem::Windows),
            "Ctrl+Alt"
        );
    }
}
