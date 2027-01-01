//! Parse one press. Sequences and user-defined action names belong to the
//! application that owns the key map.
use super::*;
use std::{fmt, str::FromStr};
use unicode_segmentation::UnicodeSegmentation;

/// An error in a single key combination.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseKeyError {
    MissingKey,
    UnknownKey(String),
    UnknownModifier(String),
    RepeatedModifier(String),
    /// A platform-relative shortcut needs a window's editing convention.
    NeedsConvention,
}

impl fmt::Display for ParseKeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingKey => f.write_str("expected a key"),
            Self::UnknownKey(name) => write!(f, "unknown key {name:?}"),
            Self::UnknownModifier(name) => write!(f, "unknown modifier {name:?}"),
            Self::RepeatedModifier(name) => write!(f, "repeated modifier {name:?}"),
            Self::NeedsConvention => f.write_str("resolve Primary with an editing convention"),
        }
    }
}

impl std::error::Error for ParseKeyError {}

fn logical(s: &str) -> Result<String, ParseKeyError> {
    if s.is_empty() {
        return Err(ParseKeyError::MissingKey);
    }
    if s.graphemes(true).count() == 1 && !s.contains(char::is_control) {
        return Ok(s.into());
    }
    let lower = s.to_ascii_lowercase();
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok())
        && (1..=35).contains(&n)
    {
        return Ok(format!("F{n}"));
    }
    let name = match lower.as_str() {
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "esc" => "Escape",
        "return" => "Enter",
        _ => {
            const NAMES: &[&str] = &[
                "ArrowUp",
                "ArrowDown",
                "ArrowLeft",
                "ArrowRight",
                "Backspace",
                "BrowserBack",
                "BrowserForward",
                "CapsLock",
                "ContextMenu",
                "Copy",
                "Cut",
                "Delete",
                "End",
                "Enter",
                "Escape",
                "Home",
                "Insert",
                "PageDown",
                "PageUp",
                "Paste",
                "Pause",
                "PrintScreen",
                "ScrollLock",
                "Space",
                "Tab",
                "Undo",
                "Redo",
            ];
            NAMES
                .iter()
                .copied()
                .find(|name| name.eq_ignore_ascii_case(s))
                .ok_or_else(|| ParseKeyError::UnknownKey(s.into()))?
        }
    };
    Ok(name.into())
}

impl FromStr for Shortcut {
    type Err = ParseKeyError;

    /// Parse a logical key or a physical position in brackets. For example
    /// `Primary+Shift+P`, `Ctrl-Enter`, `Ctrl++`, or `Alt+[KeyQ]`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut rest = s.trim();
        let mut modifiers = Modifiers::default();
        let mut primary = false;
        while let Some(at) = rest.find(['+', '-']) {
            if rest.len() == 1 {
                break;
            }
            let name = rest[..at].trim();
            let flag = match name.to_ascii_lowercase().as_str() {
                "alt" | "option" => &mut modifiers.alt,
                "ctrl" | "control" => &mut modifiers.ctrl,
                "cmd" | "command" | "meta" => &mut modifiers.meta,
                "shift" => &mut modifiers.shift,
                "primary" => &mut primary,
                _ => return Err(ParseKeyError::UnknownModifier(name.into())),
            };
            if std::mem::replace(flag, true) {
                return Err(ParseKeyError::RepeatedModifier(name.into()));
            }
            rest = rest[at + 1..].trim_start();
        }
        let key = if let Some(code) = rest.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if code.is_empty() || !code.bytes().all(|c| c.is_ascii_alphanumeric()) {
                return Err(ParseKeyError::UnknownKey(rest.into()));
            }
            KeyMatch::Physical(code.into())
        } else {
            KeyMatch::Logical(logical(rest)?)
        };
        Ok(Shortcut {
            key,
            modifiers,
            primary,
            repeat: false,
        })
    }
}

impl Shortcut {
    /// Simulate a press, resolving Primary for the destination window.
    /// This supplies no committed text or input method activity.
    pub fn press(&self, convention: EditingConvention) -> KeyInput {
        let mut press = KeyInput::press("", self.resolved_modifiers(convention));
        match &self.key {
            KeyMatch::Logical(key) => press.key.clone_from(key),
            KeyMatch::Physical(code) => press.code.clone_from(code),
            KeyMatch::Unmodified(key) => {
                press.key.clone_from(key);
                press.unmodified = Some(key.clone());
            }
        }
        press
    }
}

impl FromStr for KeyInput {
    type Err = ParseKeyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let shortcut: Shortcut = s.parse()?;
        if shortcut.primary {
            return Err(ParseKeyError::NeedsConvention);
        }
        Ok(shortcut.press(EditingConvention::Standard))
    }
}
