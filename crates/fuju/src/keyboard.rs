//! Logical shortcuts and keyboard positions for application-defined controls.
mod parse;
use crate::{EditingConvention, Event, Modifiers};
pub use parse::ParseKeyError;

/// The key that caused a routed [Event::Key]. The text is a preview.
/// Committed text and IME updates arrive separately.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyInput {
    /// Logical key, such as "ArrowLeft", "Enter" or "é".
    pub key: String,
    /// Physical position in KeyboardEvent.code spelling, such as "KeyQ".
    /// Empty if the host cannot identify a position.
    pub code: String,
    /// The logical key without modifiers, where the platform supplies it.
    pub unmodified: Option<String>,
    pub text: Option<String>,
    /// Set on Enter events synthesized from an explicit input-method action.
    /// Such an event can run a shortcut but never inserts a newline.
    pub ime_action: Option<crate::ReturnKey>,
    pub modifiers: Modifiers,
    pub down: bool,
    pub repeat: bool,
}

impl KeyInput {
    pub fn press(key: impl Into<String>, modifiers: Modifiers) -> Self {
        Self {
            key: key.into(),
            modifiers,
            down: true,
            ..Self::default()
        }
    }

    pub(crate) fn event(&self) -> Event {
        Event::Key {
            key: self.key.clone(),
            modifiers: self.modifiers,
            repeat: self.repeat,
            down: self.down,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum KeyMatch {
    Logical(String),
    Physical(String),
    /// Fall back to the logical key when no unmodified key is available.
    Unmodified(String),
}

/// A key press on the path from the current focus to its enclosing window
/// or modal. Bindings ignore auto-repeat unless explicitly enabled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub key: KeyMatch,
    pub modifiers: Modifiers,
    /// Also require Command on Apple platforms, Control elsewhere.
    pub primary: bool,
    pub repeat: bool,
}

impl Shortcut {
    pub fn logical(key: impl Into<String>, modifiers: Modifiers) -> Self {
        Self {
            key: KeyMatch::Logical(key.into()),
            modifiers,
            primary: false,
            repeat: false,
        }
    }

    pub fn physical(code: impl Into<String>, modifiers: Modifiers) -> Self {
        Self {
            key: KeyMatch::Physical(code.into()),
            modifiers,
            primary: false,
            repeat: false,
        }
    }

    pub fn primary(key: impl Into<String>) -> Self {
        Self {
            primary: true,
            ..Self::logical(key, Modifiers::default())
        }
    }

    pub fn repeating(mut self) -> Self {
        self.repeat = true;
        self
    }

    pub fn resolved_modifiers(&self, convention: EditingConvention) -> Modifiers {
        let mut modifiers = self.modifiers;
        if self.primary {
            match convention {
                EditingConvention::Apple => modifiers.meta = true,
                EditingConvention::Standard => modifiers.ctrl = true,
            }
        }
        modifiers
    }

    pub fn matches(&self, key: &KeyInput, convention: EditingConvention) -> bool {
        (self.repeat || !key.repeat) && self.matches_press(key, convention)
    }

    pub(crate) fn matches_press(&self, key: &KeyInput, convention: EditingConvention) -> bool {
        if !key.down || self.resolved_modifiers(convention) != key.modifiers {
            return false;
        }
        fn same(a: &str, b: &str) -> bool {
            !a.is_empty()
                && (a.eq_ignore_ascii_case(b) || matches!((a, b), (" ", "Space") | ("Space", " ")))
        }
        match &self.key {
            KeyMatch::Logical(k) => same(k, &key.key),
            KeyMatch::Physical(c) => !c.is_empty() && *c == key.code,
            KeyMatch::Unmodified(k) => same(k, key.unmodified.as_deref().unwrap_or(&key.key)),
        }
    }
}
