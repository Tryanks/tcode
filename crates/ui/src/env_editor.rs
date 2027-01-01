use crate::ui_prelude::*;
use std::collections::HashSet;
use std::rc::Rc;

use crate::scene::Focusable as _;
use crate::session::Subscription;

use crate::settings::EnvVar;
use crate::widgets::input::{Input, InputEvent, InputState};
use crate::widgets::switch::Switch;

pub(crate) type CommitEnv = Rc<dyn Fn(Vec<EnvVar>, Vec<(String, Option<String>)>, &mut ClientUi)>;

struct Row {
    key: u64,
    name: Model<InputState>,
    value: Model<InputState>,
    sensitive: bool,
    stored: bool,
    _subscriptions: [Subscription; 2],
}

impl Row {
    fn variable_name(&self, cx: &ClientUi) -> Option<String> {
        let name = self.name.read(cx).value().trim().to_owned();
        (!name.is_empty()).then_some(name)
    }
}

pub(crate) struct EnvEditor {
    id: SmolStr,
    rows: Vec<Row>,
    next_key: u64,
    stored: HashSet<String>,
    commit: CommitEnv,
}

impl EnvEditor {
    pub(crate) fn new(
        id: impl Into<SmolStr>,
        env: &[EnvVar],
        stored: HashSet<String>,
        commit: CommitEnv,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let mut editor = Self {
            id: id.into(),
            rows: Vec::new(),
            next_key: 0,
            stored: HashSet::new(),
            commit,
        };
        editor.seed(env, stored, window, cx);
        editor
    }

    pub(crate) fn seed(
        &mut self,
        env: &[EnvVar],
        stored: HashSet<String>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        self.rows = env
            .iter()
            .map(|var| {
                let value = if var.sensitive {
                    String::new()
                } else {
                    var.value.clone()
                };
                let stored = var.sensitive && stored.contains(&var.name);
                self.row(&var.name, &value, var.sensitive, stored, window, cx)
            })
            .collect();
        self.stored = stored;
        cx.changed();
    }

    pub(crate) fn shows(&self, env: &[EnvVar], cx: &ClientUi) -> bool {
        let mut vars = env.iter();
        self.rows.iter().all(|row| {
            let Some(name) = row.variable_name(cx) else {
                return true;
            };
            vars.next().is_some_and(|var| {
                name == var.name
                    && row.sensitive == var.sensitive
                    && (var.sensitive || row.value.read(cx).value() == var.value)
            })
        }) && vars.next().is_none()
    }

    pub(crate) fn focused(&self, window: &Surface, cx: &ClientUi) -> bool {
        self.rows.iter().any(|row| {
            row.name.read(cx).focus_handle(cx).is_focused(window)
                || row.value.read(cx).focus_handle(cx).is_focused(window)
        })
    }

    fn row(
        &mut self,
        name: &str,
        value: &str,
        sensitive: bool,
        stored: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Row {
        let input = |text: &str, masked: bool, window: &mut Surface, cx: &mut ModelCx<Self>| {
            cx.model(|cx| {
                let mut input = InputState::new(window, cx).masked(masked);
                input.set_value(text.to_owned(), window, cx);
                input
            })
        };
        let name = input(name, false, window, cx);
        let value = input(value, sensitive, window, cx);
        self.next_key += 1;
        Row {
            key: self.next_key,
            _subscriptions: [cx.subscribe(&name, leave), cx.subscribe(&value, leave)],
            name,
            value,
            sensitive,
            stored,
        }
    }

    pub(crate) fn commit(&mut self, cx: &mut ModelCx<Self>) {
        let mut env = Vec::new();
        let mut secrets = Vec::new();
        let mut sensitive = HashSet::new();
        for row in &mut self.rows {
            let Some(name) = row.variable_name(cx) else {
                continue;
            };
            let value = row.value.read(cx).value().to_string();
            if row.sensitive {
                if !value.is_empty() {
                    secrets.push((name.clone(), Some(value.clone())));
                    row.stored = true;
                }
                sensitive.insert(name.clone());
            }
            env.push(EnvVar {
                name,
                value: if row.sensitive { String::new() } else { value },
                sensitive: row.sensitive,
            });
        }
        secrets.extend(
            self.stored
                .iter()
                .filter(|name| !sensitive.contains(*name))
                .map(|name| (name.clone(), None)),
        );
        self.stored = self
            .rows
            .iter()
            .filter(|row| row.sensitive && row.stored)
            .filter_map(|row| row.variable_name(cx))
            .collect();
        (self.commit)(env, secrets, cx);
        cx.changed();
    }

    fn add(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let row = self.row("", "", true, false, window, cx);
        let name = row.name.clone();
        self.rows.push(row);
        name.update(cx, |input, cx| input.focus(window, cx));
        cx.changed();
    }

    fn remove(&mut self, key: u64, cx: &mut ModelCx<Self>) {
        self.rows.retain(|row| row.key != key);
        self.commit(cx);
    }

    fn toggle_sensitive(&mut self, key: u64, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(index) = self.rows.iter().position(|row| row.key == key) else {
            return;
        };
        let row = &self.rows[index];
        let name = row.name.read(cx).value().to_string();
        let value = row.value.read(cx).value().to_string();
        let sensitive = !row.sensitive;
        let replaced = self.row(&name, &value, sensitive, false, window, cx);
        self.rows[index] = Row { key, ..replaced };
        self.commit(cx);
    }
}

fn leave(
    editor: &mut EnvEditor,
    _: Model<InputState>,
    event: &InputEvent,
    cx: &mut ModelCx<EnvEditor>,
) {
    if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
        editor.commit(cx);
    }
}

impl Component for EnvEditor {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let id = self.id.clone();
        let rows: Vec<(SmolStr, Option<u64>)> = if self.rows.is_empty() {
            vec![("env-empty".into(), None)]
        } else {
            self.rows
                .iter()
                .map(|row| (ss!("env-{}", row.key), Some(row.key)))
                .collect()
        };
        let rows = crate::motion::keyed(ss!("{id}-rows"), rows, window, cx, |_, key, _, cx| {
            let Some(key) = *key else {
                return block()
                    .pad_top(8.0)
                    .text_secondary(false, cx)
                    .child(tr!("providers.env.empty"))
                    .widget();
            };
            let Some(row) = self.rows.iter().find(|row| row.key == key) else {
                return crate::empty();
            };
            let value_placeholder = if row.stored {
                tr!("providers.env.stored_secret")
            } else {
                tr!("providers.env.value_placeholder")
            };
            kids!(
                hstack().fill_width().pad_top(8.0).gap(8.0).items_center(),
                block().grow_min().dbg(format!("{id}-name-{key}")).child(
                    Input::new(&row.name).placeholder(tr!("providers.env.name_placeholder")),
                ),
                block()
                    .grow_min()
                    .child(Input::new(&row.value).placeholder(value_placeholder)),
                block().fixed().dbg(format!("{id}-sensitive-{key}")).child(
                    Switch::new(ss!("{id}-sensitive-{key}"))
                        .checked(row.sensitive)
                        .tooltip(tr!("providers.env.sensitive"))
                        .on_activate(cx.handler(move |this, _: &bool, window, cx| {
                            this.toggle_sensitive(key, window, cx)
                        }))
                ),
                Button::new(ss!("{id}-remove-{key}"))
                    .ghost_xs()
                    .icon(IconName::Delete)
                    .tooltip(tr!("providers.env.remove"))
                    .on_activate(cx.handler(move |this, _, _, cx| this.remove(key, cx)))
            )
            .widget()
        });
        let any_sensitive = self.rows.iter().any(|row| row.sensitive);
        kids!(
            vstack().fill_width(),
            rows.render(vstack().fill_width().margin_top(crate::scene::em(-0.5))),
            kids!(
                hstack().fill_width().pad_top(8.0).gap(8.0).items_center(),
                block()
                    .grow_min()
                    .text_secondary(false, cx)
                    .child_if(any_sensitive, || tr!("providers.env.security_help")),
                Button::new_dbg(ss!("{id}-add"))
                    .outline_xs()
                    .icon(IconName::Plus)
                    .label(tr!("providers.env.add"))
                    .on_activate(cx.handler(|this, _, window, cx| this.add(window, cx)))
            )
        )
    }
}
