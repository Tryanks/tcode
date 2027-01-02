use super::{HostEditor, mark, slug};
use crate::session::Subscription;
use crate::ui_prelude::*;
use crate::{
    overlay::DialogActions, store::WorkspaceStore, widgets::input::Input,
    widgets::input::InputEvent, widgets::input::InputState,
};

use tcode_core::pull_request::{HostKind, HostRefusal};

fn prefill(kind: HostKind) -> &'static str {
    if kind.organizations() {
        ""
    } else {
        kind.public_host()
    }
}

struct AddHost {
    store: Model<WorkspaceStore>,
    listed: Vec<String>,
    kind: HostKind,
    input: Model<InputState>,
    error: Option<String>,
    connecting: Option<Model<HostEditor>>,
    _subscription: Subscription,
}

impl AddHost {
    fn add(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let typed = self.input.read(cx).value().to_string();
        let name = self.kind.terms().name;
        let organizations = self.kind.organizations();
        let host = match self.kind.authority(&typed) {
            Ok(host) => host,
            Err(refusal) => {
                self.error = Some(
                    match refusal {
                        HostRefusal::Blank if organizations => {
                            tr!("source_control.error_blank_organization")
                        }
                        HostRefusal::Invalid if organizations => {
                            tr!("source_control.error_invalid_organization")
                        }
                        HostRefusal::Blank => tr!("source_control.error_blank"),
                        HostRefusal::Invalid => tr!("source_control.error_invalid"),
                        HostRefusal::PortOrPath => {
                            tr!("source_control.error_port_path", kind = name)
                        }
                        HostRefusal::Path => tr!("source_control.error_path", kind = name),
                        HostRefusal::Fixed => tr!(
                            "source_control.error_fixed",
                            kind = name,
                            host = self.kind.public_host()
                        ),
                    }
                    .into_owned(),
                );
                return cx.changed();
            }
        };
        if self.listed.contains(&host) {
            self.error = Some(tr_s!("source_control.error_exists", host = &host));
            return cx.changed();
        }
        let kind = self.kind;
        self.store.update(cx, |store, _| {
            store.patch_source_control_host(host.clone(), kind, Some(true), None)
        });
        let store = self.store.clone();
        let editor =
            cx.model(|cx| HostEditor::new(store, host, true, false, window, cx).chosen(kind));
        editor.update(cx, |editor, cx| editor.focus_token(window, cx));
        self.connecting = Some(editor);
        cx.changed();
    }

    fn choose(&mut self, kind: HostKind, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let typed = self.input.read(cx).value().trim().to_ascii_lowercase();
        let previous = self.kind;
        self.kind = kind;
        self.error = None;
        self.input.update(cx, |input, cx| {
            input.set_placeholder(
                tr_s!(&format!("source_control.host_placeholder_{}", slug(kind))),
                window,
                cx,
            );
            if typed.is_empty() || typed == previous.public_host() || kind.fixed_host().is_some() {
                input.set_value(prefill(kind), window, cx);
            }
            input.focus(window, cx);
        });
        cx.changed();
    }

    fn tile(&self, index: usize, kind: HostKind, cx: &mut ModelCx<Self>) -> Widget {
        let theme = cx.theme().clone();
        let checked = kind == self.kind;
        let id = ss!("source-control-kind-{}", slug(kind));
        let selector = id.to_string();
        kids!(
            block()
                .role(fuju::Role::RadioButton)
                .id(id)
                .dbg(selector)
                .checked(checked)
                .set_position(index + 1, HostKind::ALL.len())
                .aria_label(kind.terms().name)
                .vertical()
                .gap(2.0)
                .pad(8.0)
                .round(crate::material::radius_input(cx))
                .border(1.)
                .border_color(if checked { theme.primary } else { theme.border })
                .when(checked, |tile| tile.background(theme.primary.opacity(0.1)))
                .pointer()
                .on_activate({
                    let add = cx.owner().downgrade();
                    move |_, window, cx| {
                        let _ = add.update(cx, |add, cx| add.choose(kind, window, cx));
                    }
                }),
            kids!(
                hstack().gap(6.0).items_center().text_body(false, cx),
                mark(kind).fixed(),
                fade_text(kind.terms().name)
            ),
            crate::typography::secondary(
                tr!(&format!("source_control.cover_{}", slug(kind))),
                false,
                cx,
            )
        )
        .widget()
    }
}

impl Component for AddHost {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        if let Some(editor) = &self.connecting {
            return block().fill_width().child(editor.clone());
        }
        let compact = crate::window_seam::window_is_compact(window, cx);
        let error =
            crate::motion::shown("source-control-add-error", self.error.clone(), window, cx);
        let theme = cx.theme().clone();
        let kind = self.kind;
        let tiles: Vec<_> = HostKind::ALL
            .into_iter()
            .enumerate()
            .map(|(index, kind)| self.tile(index, kind, cx))
            .collect();
        let label = |text: SmolStr| crate::typography::caption(fade_text(text), cx);
        block().fill_width().child(kids!(
            vstack().gap(8.0),
            label(tr!("source_control.kind_label").into()),
            vstack()
                .id("source-control-kinds")
                .role(fuju::Role::RadioGroup)
                .aria_label(tr!("source_control.kind_label"))
                .grid()
                .grid_cols(if compact { 2 } else { 3 })
                .gap(8.0)
                .children(tiles),
            block().pad_top(4.0).child(label(
                if kind.organizations() {
                    tr!("source_control.organization_label")
                } else {
                    tr!("source_control.host_label")
                }
                .into_owned()
                .into(),
            )),
            block()
                .dbg("source-control-address")
                .child(Input::new(&self.input).disabled(kind.fixed_host().is_some())),
            block()
                .text_secondary(compact, cx)
                .horizontal()
                .flex_wrap()
                .children(
                    tr!(&format!("source_control.note_{}", slug(kind)))
                        .split_inclusive([' ', '。'])
                        .map(|word| {
                            block()
                                .min_width(0.0)
                                .when(word.is_ascii() || word.contains('.'), |fragment| {
                                    fragment.single_line()
                                })
                                .child(word.to_owned())
                        }),
                ),
            block()
                .min_height(theme.tokens.typography.xs.line_height)
                .text_token(&theme.tokens.typography.xs)
                .ink(theme.danger_foreground)
                .dbg("source-control-add-error")
                .children(error.map(|error| error.fade(block().child(error.value.clone()))))
        ))
    }
}

pub(super) fn open(
    store: Model<WorkspaceStore>,
    listed: Vec<String>,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let add = cx.model(|cx| {
        let kind = HostKind::Github;
        let input = cx.model(|cx| {
            InputState::new(window, cx).placeholder(tr!(&format!(
                "source_control.host_placeholder_{}",
                slug(kind)
            )))
        });
        input.update(cx, |input, cx| input.set_value(prefill(kind), window, cx));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |add: &mut AddHost, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    add.error = None;
                    cx.changed();
                }
                InputEvent::PressEnter { .. } => add.add(window, cx),
                _ => {}
            },
        );
        AddHost {
            store,
            listed,
            kind,
            input,
            error: None,
            connecting: None,
            _subscription: subscription,
        }
    });
    let focus = add.read(cx).input.clone();
    window.open_sheet_dialog(cx, add, |dialog, add, _, cx| {
        if let Some(editor) = add.read(cx).connecting.clone() {
            return dialog
                .title(editor.read(cx).title(cx))
                .footer(HostEditor::footer(&editor, cx));
        }
        let confirm = add.clone();
        dialog.title(tr_s!("source_control.add_host")).footer(
            kids!(
                DialogActions::new(),
                Button::new_dbg("source-control-add-cancel")
                    .outline_sm()
                    .label(tr!("settings.cancel"))
                    .on_activate(|_, window, cx| window.close_dialog(cx)),
                Button::new_dbg("source-control-add-confirm")
                    .primary_sm()
                    .label(tr!("source_control.continue"))
                    .on_activate(update_win_cb!(confirm => |add, window, cx| add.add(window, cx)))
            )
            .widget(),
        )
    });
    focus.update(cx, |input, cx| input.focus(window, cx));
}
