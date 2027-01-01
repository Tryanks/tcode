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
    /// Register an action on the path from the focused element to the window.
    pub fn on_action<A: 'static>(self, handle: impl FnMut(&mut Cx, &A) -> bool + 'static) -> Self {
        self.register_action(false, handle)
    }
    /// Advertise and receive an action only while its handler is available.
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

    /// Handle system Back while this view is on the focus path and navigation
    /// is available. Register on [Ui::root] for application-wide navigation.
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

    /// Inspect a typed action on the way to the focused element. Return
    /// true to consume it before the element or its ancestors act.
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
    /// Take a key before a child editor's default behavior. During IME
    /// composition the platform keeps the press. The browser knows these
    /// reservations before keydown, so it can prevent a simultaneous edit.
    pub fn capture_shortcut(
        self,
        shortcut: Shortcut,
        handler: impl FnMut(&mut Cx) + 'static,
    ) -> Self {
        self.capture_shortcut_when(shortcut, true, handler)
    }

    /// A disabled capture passes the key to the child. A held key is
    /// consumed on repeats, but only repeating shortcuts call the handler again.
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

    /// Offer a typed action to the focused path when a key reaches this view.
    pub fn bind_key(self, shortcut: Shortcut, action: impl std::any::Any) -> Self {
        self.bind_key_when(shortcut, true, action)
    }
    /// Enable or disable a binding without remounting its children.
    pub fn bind_key_when(
        self,
        shortcut: Shortcut,
        enabled: impl Input<bool>,
        action: impl std::any::Any,
    ) -> Self {
        self.bind_command_when(shortcut, enabled, Rc::new(action))
    }
    /// Bind an existing command from a heterogeneous key map. Its concrete
    /// type is preserved for dispatch and shortcut discovery.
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
    /// Reserve this combination after local event handling. Ancestors and
    /// default focus traversal do not receive the matching press.
    pub fn block_shortcut(self, shortcut: Shortcut) -> Self {
        self.modify(|n| {
            n.shortcuts.push(Binding {
                shortcut,
                enabled: true,
                action: None,
            })
        })
    }

    /// Run a local callback, including on auto-repeat.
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
