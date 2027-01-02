use crate::session::{ClientUi, Page, Surface};
use fuju::{KeyInput, KeyMatch, Modifiers, Ui, View};
use smol_str::SmolStr;
use std::{
    any::{Any, TypeId},
    rc::Rc,
};

impl dyn Action {
    pub fn as_any(&self) -> &dyn Any {
        self
    }
}

pub trait Action: Any {
    fn boxed_clone(&self) -> Box<dyn Action>;
    fn matches(&self, other: &dyn Action) -> bool;
}

impl<T: Clone + PartialEq + 'static> Action for T {
    fn boxed_clone(&self) -> Box<dyn Action> {
        Box::new(self.clone())
    }
    fn matches(&self, other: &dyn Action) -> bool {
        (other as &dyn Any).downcast_ref::<T>() == Some(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockKey;

pub struct Shortcut {
    pub key: fuju::Shortcut,
    pub area: Option<SmolStr>,
    pub action: Rc<dyn Action>,
}

pub fn key_name(name: &str) -> &str {
    match name {
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "space" => " ",
        "tab" => "Tab",
        "enter" => "Enter",
        "escape" => "Escape",
        "delete" => "Delete",
        "backspace" => "Backspace",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        name => name,
    }
}

pub fn stroke(description: &str) -> fuju::Shortcut {
    let mut value = description;
    let mut modifiers = Modifiers::default();
    let mut primary = false;
    while let Some((prefix, rest)) = value.split_once('-') {
        match prefix {
            "cmd" | "meta" => modifiers.meta = true,
            "secondary" => primary = true,
            "ctrl" => modifiers.ctrl = true,
            "shift" => modifiers.shift = true,
            "alt" | "option" => modifiers.alt = true,
            _ => break,
        }
        value = rest;
    }
    let key = key_name(value);
    let mut binding = fuju::Shortcut::logical(key, modifiers);
    binding.primary = primary;
    if key.len() == 1
        && (primary || modifiers.ctrl || modifiers.meta || modifiers.alt || modifiers.shift)
    {
        binding.key = KeyMatch::Unmodified(key.to_owned());
    }
    if key.starts_with("Arrow") || key == "Tab" || key == "Backspace" || key == "Delete" {
        binding.repeat = true;
    }
    binding
}

impl Shortcut {
    pub fn new(key: &str, action: impl Action, area: Option<&str>) -> Self {
        Self {
            key: stroke(key),
            area: area.map(Into::into),
            action: Rc::new(action),
        }
    }
    pub fn input(&self, convention: fuju::EditingConvention) -> KeyInput {
        let name = match &self.key.key {
            KeyMatch::Logical(n) | KeyMatch::Unmodified(n) | KeyMatch::Physical(n) => n,
        };
        KeyInput::press(name, self.key.resolved_modifiers(convention))
    }
}

pub(crate) type Connect = Box<dyn for<'a> FnOnce(&Page, View<'a>) -> View<'a>>;

#[derive(Default)]
pub(crate) struct Commands {
    pub(crate) bindings: Vec<Shortcut>,
    global: Vec<Connect>,
}

#[derive(Default)]
pub(crate) struct Propagation {
    pub(crate) handled: bool,
    pub(crate) prevent: bool,
    pub(crate) capture: bool,
}

impl ClientUi {
    pub fn apple_keys(&self) -> bool {
        self.convention == fuju::EditingConvention::Apple
    }

    pub fn primary_modifier(&self) -> Modifiers {
        Modifiers {
            meta: self.apple_keys(),
            ctrl: !self.apple_keys(),
            ..Default::default()
        }
    }

    pub fn key_for(&self, action: &dyn Action, area: Option<&str>) -> Option<KeyInput> {
        self.commands_ui
            .bindings
            .iter()
            .rev()
            .filter(|k| k.action.matches(action))
            .find(|k| area.is_none() || k.area.is_none() || k.area.as_deref() == area)
            .map(|k| k.input(self.convention))
    }

    pub fn bind_keys(&mut self, keys: impl IntoIterator<Item = Shortcut>) {
        self.commands_ui.bindings.extend(keys);
    }

    pub fn on_action<A: 'static>(&mut self, f: impl Fn(&A, &mut ClientUi) + 'static) {
        self.commands_ui
            .global
            .push(connect(false, move |action, _, cx| f(action, cx)));
    }

    pub fn stop_propagation(&mut self) {
        self.propagation.handled = true;
    }
    pub fn propagate(&mut self) {
        self.propagation.handled = false;
    }
    pub fn capture_pointer(&mut self) {
        self.propagation.capture = true;
    }
}

pub(super) fn connect<A: 'static>(
    capture: bool,
    f: impl Fn(&A, &mut Surface, &mut ClientUi) + 'static,
) -> Connect {
    Box::new(move |page, view| {
        let page = page.clone();
        let handle = move |cx: &mut fuju::Cx, action: &A| {
            page.route(cx, !capture, |window, client| f(action, window, client))
        };
        if capture {
            view.capture_action(handle)
        } else {
            view.on_action(handle)
        }
    })
}

impl Page {
    pub(crate) fn bind_commands(&self, ui: &mut Ui) {
        let global = self.update(|_, cx| std::mem::take(&mut cx.commands_ui.global));
        let mut view = ui.root();
        for register in global {
            view = register(self, view);
        }
        self.apply_keys(view, None);
    }
    pub(crate) fn apply_keys<'a>(&self, mut view: View<'a>, area: Option<&str>) -> View<'a> {
        self.inspect(|_, cx| {
            for shortcut in &cx.commands_ui.bindings {
                let matches = match (area, shortcut.area.as_deref()) {
                    (Some(area), Some(required)) => {
                        area == required
                            || area.split_ascii_whitespace().any(|part| part == required)
                    }
                    (None, None) => true,
                    _ => false,
                };
                if !matches {
                    continue;
                }
                let key = shortcut.key.clone();
                if shortcut.action.as_ref().type_id() == TypeId::of::<BlockKey>() {
                    view = view.block_shortcut(key);
                } else {
                    view = view.bind_command(key, shortcut.action.clone());
                }
            }
            view
        })
    }

    pub(crate) fn route(
        &self,
        cx: &mut fuju::Cx,
        handled: bool,
        action: impl FnOnce(&mut Surface, &mut ClientUi),
    ) -> bool {
        let prevented = cx.default_prevented();
        let propagation = self.event(cx, |window, client| {
            window.prevent = prevented;
            client.propagation.handled = handled;
            action(window, client);
            let mut propagation = std::mem::take(&mut client.propagation);
            propagation.prevent = std::mem::take(&mut window.prevent);
            propagation
        });
        if propagation.prevent {
            cx.prevent_default();
        }
        if propagation.capture {
            cx.capture_pointer();
        }
        propagation.handled
    }
}

impl Surface {
    pub fn dispatch_action(&mut self, action: Box<dyn Action>, cx: &mut ClientUi) {
        cx.request(move |window, cx| window.dispatch(cx, action));
    }
    pub fn prevent_default(&mut self) {
        self.prevent = true;
    }
}
