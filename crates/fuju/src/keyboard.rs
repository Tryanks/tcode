mod parse;
use crate::{EditingConvention, Event, Modifiers};
pub use parse::ParseKeyError;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyInput {
    pub key: String,
    pub code: String,
    pub unmodified: Option<String>,
    pub text: Option<String>,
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
    Unmodified(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub key: KeyMatch,
    pub modifiers: Modifiers,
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
