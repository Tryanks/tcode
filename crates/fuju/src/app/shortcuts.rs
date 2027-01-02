use super::*;
use std::{any::Any, collections::HashSet};

#[derive(Clone, Debug)]
pub struct ActionBinding {
    pub view: NodeId,
    pub shortcut: Shortcut,
    action: Rc<dyn Any>,
}

impl ActionBinding {
    pub fn action<A: 'static>(&self) -> Option<&A> {
        self.action.downcast_ref()
    }
}

impl PartialEq for ActionBinding {
    fn eq(&self, other: &Self) -> bool {
        self.view == other.view
            && self.shortcut == other.shortcut
            && Rc::ptr_eq(&self.action, &other.action)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shortcuts {
    pub convention: EditingConvention,
    bindings: Rc<[ActionBinding]>,
}

impl Shortcuts {
    pub fn bindings(&self) -> &[ActionBinding] {
        &self.bindings
    }

    pub fn for_action<A: 'static + PartialEq>(&self, action: &A) -> Option<&Shortcut> {
        self.bindings.iter().find_map(|binding| {
            (binding.action::<A>() == Some(action)).then_some(&binding.shortcut)
        })
    }
}

pub(crate) struct ShortcutWatch {
    signal: State<Shortcuts>,
    target: Option<(NodeId, EditingConvention, bool)>,
}

impl Tree {
    pub(crate) fn shortcuts_changed(&mut self) {
        if let Some(watch) = &mut self.host.shortcuts {
            watch.target = None;
            self.changed = true;
        }
    }
}

impl Ui<'_> {
    pub fn shortcuts(&mut self) -> Read<Shortcuts> {
        let root = self.rt.root();
        self.tree
            .borrow_mut()
            .host
            .shortcuts
            .get_or_insert_with(|| ShortcutWatch {
                signal: self.rt.state(root, Shortcuts::default()),
                target: None,
            })
            .signal
            .read()
    }
}

impl App {
    pub fn shortcuts_at(&self, target: NodeId) -> Shortcuts {
        let convention = self.editing_convention();
        if !self.available(target) || !self.in_scope(target) {
            return Shortcuts {
                convention,
                ..Shortcuts::default()
            };
        }
        let path = self.path(Some(target));
        let tree = self.tree.borrow();
        let mut seen = HashSet::new();
        let mut reserve = |s: &Shortcut| {
            let key = |k: &str| {
                if k == " " {
                    "space".into()
                } else {
                    k.to_ascii_lowercase()
                }
            };
            let canonical = match &s.key {
                KeyMatch::Logical(k) => KeyMatch::Logical(key(k)),
                KeyMatch::Unmodified(k) => KeyMatch::Unmodified(key(k)),
                KeyMatch::Physical(c) => KeyMatch::Physical(c.clone()),
            };
            seen.insert((canonical, s.resolved_modifiers(convention)))
        };
        for id in &path {
            for capture in &tree.nodes[*id].captured_keys {
                if capture.enabled {
                    reserve(&capture.shortcut);
                }
            }
        }
        let mut bindings = Vec::new();
        for &view in &path {
            for binding in tree.nodes[view].shortcuts.iter().rev() {
                if binding.enabled
                    && reserve(&binding.shortcut)
                    && let Some(action) = &binding.action
                {
                    bindings.push(ActionBinding {
                        view,
                        shortcut: binding.shortcut.clone(),
                        action: action.clone(),
                    });
                }
            }
        }
        Shortcuts {
            convention,
            bindings: bindings.into(),
        }
    }

    pub fn shortcuts(&self) -> Shortcuts {
        self.shortcuts_at(self.action_target())
    }

    pub(super) fn publish_shortcuts(&mut self) -> bool {
        if self.tree.borrow().host.shortcuts.is_none() {
            return false;
        }
        let target = self.action_target();
        let key = (target, self.editing_convention(), self.available(target));
        let signal = {
            let mut tree = self.tree.borrow_mut();
            let watch = tree.host.shortcuts.as_mut().unwrap();
            if watch.target.replace(key) == Some(key) {
                return false;
            }
            watch.signal
        };
        let next = self.shortcuts_at(target);
        self.rt.run(self.rt.root(), |cx| signal.set(cx, next))
    }
}
