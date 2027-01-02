use super::*;
use std::any::{Any, TypeId};

type Handler = Box<dyn FnMut(&mut Cx, &dyn Any) -> bool>;

pub(crate) struct NavigateBack;

pub(crate) struct ActionHandler {
    pub enabled: bool,
    pub ty: TypeId,
    pub capture: bool,
    pub handle: Handler,
}

pub(crate) struct CapturedKey {
    pub shortcut: Shortcut,
    pub enabled: bool,
    pub handler: Box<dyn FnMut(&mut Cx)>,
}

pub(crate) struct Binding {
    pub shortcut: Shortcut,
    pub action: Option<Rc<dyn std::any::Any>>,
    pub enabled: bool,
}
impl View<'_> {
    pub fn on_action<A: 'static>(self, handle: impl FnMut(&mut Cx, &A) -> bool + 'static) -> Self {
        self.register_action(false, handle)
    }
    pub fn on_action_when<A: 'static>(
        self,
        enabled: impl Input<bool>,
        handle: impl FnMut(&mut Cx, &A) -> bool + 'static,
    ) -> Self {
        let v = self.on_action(handle);
        let (tree, id) = (v.tree.clone(), v.id);
        let index = tree.borrow().nodes[id].actions.len() - 1;
        v.rt.bind(v.scope, enabled, move |enabled| {
            let mut t = tree.borrow_mut();
            if let Some(node) = t.nodes.get_mut(id)
                && node.actions[index].enabled != enabled
            {
                node.actions[index].enabled = enabled;
                t.changed = true;
            }
        });
        v
    }

    pub fn on_back(
        self,
        enabled: impl Input<bool>,
        mut back: impl FnMut(&mut Cx) + 'static,
    ) -> Self {
        self.on_action_when(enabled, move |cx, _: &NavigateBack| {
            back(cx);
            true
        })
    }

    pub fn capture_action<A: 'static>(
        self,
        handle: impl FnMut(&mut Cx, &A) -> bool + 'static,
    ) -> Self {
        self.register_action(true, handle)
    }
    fn register_action<A: 'static>(
        self,
        capture: bool,
        mut handle: impl FnMut(&mut Cx, &A) -> bool + 'static,
    ) -> Self {
        self.modify(|n| {
            n.actions.push(ActionHandler {
                enabled: true,
                ty: TypeId::of::<A>(),
                capture,
                handle: Box::new(move |cx, a| a.downcast_ref::<A>().is_some_and(|a| handle(cx, a))),
            })
        })
    }
    pub fn capture_shortcut(
        self,
        shortcut: Shortcut,
        handler: impl FnMut(&mut Cx) + 'static,
    ) -> Self {
        self.capture_shortcut_when(shortcut, true, handler)
    }

    pub fn capture_shortcut_when(
        self,
        shortcut: Shortcut,
        enabled: impl Input<bool>,
        handler: impl FnMut(&mut Cx) + 'static,
    ) -> Self {
        let (tree, id) = (self.tree.clone(), self.id);
        let index = {
            let mut tree = tree.borrow_mut();
            let keys = &mut tree.nodes[id].captured_keys;
            keys.push(CapturedKey {
                shortcut,
                enabled: false,
                handler: Box::new(handler),
            });
            keys.len() - 1
        };
        self.rt.bind(self.scope, enabled, move |enabled| {
            let mut t = tree.borrow_mut();
            if let Some(node) = t.nodes.get_mut(id)
                && node.captured_keys[index].enabled != enabled
            {
                node.captured_keys[index].enabled = enabled;
                t.shortcuts_changed();
                t.changed = true;
            }
        });
        self
    }

    pub fn bind_key(self, shortcut: Shortcut, action: impl std::any::Any) -> Self {
        self.bind_key_when(shortcut, true, action)
    }
    pub fn bind_key_when(
        self,
        shortcut: Shortcut,
        enabled: impl Input<bool>,
        action: impl std::any::Any,
    ) -> Self {
        self.bind_command_when(shortcut, enabled, Rc::new(action))
    }
    pub fn bind_command(self, shortcut: Shortcut, action: Rc<dyn std::any::Any>) -> Self {
        self.bind_command_when(shortcut, true, action)
    }
    fn bind_command_when(
        self,
        shortcut: Shortcut,
        enabled: impl Input<bool>,
        action: Rc<dyn std::any::Any>,
    ) -> Self {
        let (tree, id) = (self.tree.clone(), self.id);
        let index = {
            let mut tree = tree.borrow_mut();
            let bindings = &mut tree.nodes[id].shortcuts;
            bindings.push(Binding {
                shortcut,
                enabled: false,
                action: Some(action),
            });
            bindings.len() - 1
        };
        self.rt.bind(self.scope, enabled, move |enabled| {
            let mut tree = tree.borrow_mut();
            if let Some(node) = tree.nodes.get_mut(id)
                && node.shortcuts[index].enabled != enabled
            {
                node.shortcuts[index].enabled = enabled;
                tree.shortcuts_changed();
            }
        });
        self
    }
    pub fn block_shortcut(self, shortcut: Shortcut) -> Self {
        self.modify(|n| {
            n.shortcuts.push(Binding {
                shortcut,
                enabled: true,
                action: None,
            })
        })
    }

    pub fn on_shortcut(
        self,
        key: impl Into<String>,
        mods: Modifiers,
        mut f: impl FnMut(&mut Cx) + 'static,
    ) -> Self {
        let shortcut = Shortcut::logical(key, mods).repeating();
        self.on_event(move |cx, _| {
            if cx
                .key_input()
                .is_some_and(|k| shortcut.matches(k, EditingConvention::Standard))
            {
                f(cx);
                true
            } else {
                false
            }
        })
    }
}
