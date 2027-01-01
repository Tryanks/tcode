//! A draft can outlive the field that currently displays it.
use super::*;
use std::{cell::RefCell, rc::Rc};

pub(crate) type SharedEditor = Rc<RefCell<Editor>>;

struct Document {
    editor: SharedEditor,
    mounted: Option<Attachment>,
    // Programmatic edits need to invalidate the current view. Input
    // already does so while routing the event.
    serial: u64,
    environment: Environment,
}

struct Attachment {
    view: NodeId,
    defaults: Environment,
    filter: Option<Filter>,
}

impl Document {
    fn new(editor: Editor) -> Self {
        Self {
            environment: (&editor).into(),
            editor: Rc::new(RefCell::new(editor)),
            mounted: None,
            serial: 0,
        }
    }

    fn attach(&mut self, view: NodeId) -> SharedEditor {
        // Structural bindings may mount the replacement before retiring
        // the old view. Validate uniqueness once the tree has settled.
        if self.mounted.is_some() {
            self.detach();
            let editor = self.editor.take();
            self.editor = Rc::new(RefCell::new(editor));
        }
        let editor = self.editor.borrow();
        self.mounted = Some(Attachment {
            view,
            defaults: (&*editor).into(),
            filter: editor.filter.clone(),
        });
        self.editor.clone()
    }

    fn detach(&mut self) {
        let Some(old) = self.mounted.take() else {
            return;
        };
        let mut e = self.editor.borrow_mut();
        e.history.end_group();
        e.cancel_mark();
        e.drag = None;
        e.goal = None;
        e.offset = Point::ZERO;
        e.viewport = Size::default();
        e.follow = true;
        e.filter = old.filter;
        e.options = old.defaults.options;
        e.multiline = old.defaults.multiline;
        e.convention = old.defaults.convention;
        self.environment = (&*e).into();
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
struct Environment {
    options: FieldOptions,
    convention: EditingConvention,
    viewport: Size,
    multiline: bool,
}

impl From<&Editor> for Environment {
    fn from(e: &Editor) -> Self {
        Self {
            options: e.options,
            convention: e.convention,
            viewport: e.viewport,
            multiline: e.multiline,
        }
    }
}

/// A scope-owned draft with one active view. Copying the handle does not
/// copy the document or prolong its lifetime. Keep it in a parent scope to
/// preserve selection and undo history while replacing the field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditBuffer(State<Document>);

impl Ui<'_> {
    /// A persistent draft owned by this scope.
    pub fn edit_buffer(&mut self, editor: Editor) -> EditBuffer {
        EditBuffer(self.state(Document::new(editor)))
    }
}

impl EntryScope<'_> {
    /// The draft lives as long as the keyed entry, including while the
    /// corresponding row is outside a virtual list's visible range.
    pub fn edit_buffer(&mut self, editor: Editor) -> EditBuffer {
        EditBuffer(self.state(Document::new(editor)))
    }
}

impl EditBuffer {
    /// Track the displayed and committed state of this draft.
    pub fn with<R>(self, rx: &Rx, read: impl FnOnce(&Editor) -> R) -> R {
        self.0.with(rx, |d| read(&d.editor.borrow()))
    }

    pub fn try_with<R>(self, rx: &Rx, read: impl FnOnce(&Editor) -> R) -> Result<R, Gone> {
        self.0.try_with(rx, |d| read(&d.editor.borrow()))
    }

    pub fn select<T, F>(self, f: F) -> Formula<T, impl Fn(&Rx) -> T + 'static>
    where
        F: Fn(&Editor) -> T + 'static,
    {
        bind(move |rx| self.with(rx, &f))
    }

    /// Change the document in place, including when no view is attached.
    #[track_caller]
    pub fn update<R>(self, tx: &mut Tx, edit: impl FnOnce(&mut Editor) -> R) -> R {
        self.try_update(tx, edit).expect("write to disposed editor")
    }

    pub fn try_update<R>(
        self,
        tx: &mut Tx,
        edit: impl FnOnce(&mut Editor) -> R,
    ) -> Result<R, Gone> {
        self.0.try_update(tx, |d| {
            d.serial = d.serial.wrapping_add(1);
            edit(&mut d.editor.borrow_mut())
        })
    }

    pub(crate) fn mount(self, view: &mut View) -> SharedEditor {
        let id = view.id();
        let editor = view
            .rt
            .run(view.scope, |cx| self.0.update(cx, |d| d.attach(id)));
        view.rt.on_detach(view.scope, move |tx| {
            let _ = self.0.try_update(tx, |d| {
                if d.mounted.as_ref().is_some_and(|m| m.view == id) {
                    d.detach();
                }
            });
        });
        let tree = view.tree.clone();
        let mut serial = None;
        view.rt.bind(
            view.scope,
            self.0.select(|d| d.serial),
            move |version: u64| {
                let mut t = tree.borrow_mut();
                let Some(n) = t.nodes.get_mut(id) else { return };
                let edited = serial.replace(version) != Some(version);
                let Some(e) = &n.editor else { return };
                let e = e.borrow();
                let changed = n.text.as_deref() != Some(e.text());
                if changed {
                    n.text = Some(e.text().into());
                }
                drop(e);
                if changed || edited {
                    t.change(id, true);
                }
            },
        );
        editor
    }

    pub(crate) fn input(self, tx: &mut Tx) {
        self.0.update(tx, |_| ());
    }

    pub(crate) fn placed(self, rt: &mut Runtime, scope: ScopeId, id: NodeId) -> bool {
        let changed = rt.peek(|rx| {
            self.0.with(rx, |d| {
                assert!(
                    d.mounted.as_ref().is_some_and(|m| m.view == id),
                    "a draft can be mounted in only one editor at a time"
                );
                d.environment != Environment::from(&*d.editor.borrow())
            })
        });
        if changed {
            rt.run(scope, |cx| {
                self.0
                    .update(cx, |d| d.environment = (&*d.editor.borrow()).into())
            });
        }
        changed
    }
}
