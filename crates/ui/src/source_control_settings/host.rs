use super::{Platform, Standing, mark, noun};
use crate::scene::Dismiss;
use crate::session::{Emits, Subscription};
use crate::ui_prelude::*;
use crate::{
    overlay::DialogActions, store::StoreChange, store::TopicKind, store::WorkspaceStore,
    widgets::choice::Choice, widgets::choice::ChoiceGroup, widgets::input::Input,
    widgets::input::InputEvent, widgets::input::InputState,
};

use tcode_core::settings::{CredentialSource, HostAccount, TokenCheck};
use tcode_protocol::CommandResponse;

crate::tr_scope!("source_control.");
#[derive(Clone, Debug)]
enum Answer {
    Checked(TokenCheck),
    Failed(String),
}

pub(crate) struct HostEditor {
    store: Model<WorkspaceStore>,
    pub(crate) host: String,
    connect: bool,
    page: bool,
    compact: bool,
    token: Model<InputState>,
    email: Model<InputState>,
    with_email: Option<bool>,
    replacing: bool,
    verifying: bool,
    answer: Option<Answer>,
    chosen: Option<tcode_core::pull_request::HostKind>,
    _subscriptions: Vec<Subscription>,
}

impl Emits<Dismiss> for HostEditor {}

impl HostEditor {
    pub(crate) fn new(
        store: Model<WorkspaceStore>,
        host: String,
        connect: bool,
        page: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let token = cx.model(|cx| InputState::new(window, cx).masked(true));
        let email = cx.model(|cx| InputState::new(window, cx).placeholder(t!("bitbucket_email")));
        let typed = |editor: &mut Self,
                     _: &Model<InputState>,
                     event: &InputEvent,
                     window: &mut Surface,
                     cx: &mut ModelCx<Self>| {
            match event {
                InputEvent::Change => {
                    if !matches!(
                        editor.answer,
                        Some(Answer::Checked(TokenCheck::Accepted { .. }))
                    ) {
                        editor.answer = None;
                    }
                    cx.changed();
                }
                InputEvent::PressEnter { .. } => editor.verify(window, cx),
                _ => {}
            }
        };
        let subscriptions = vec![
            cx.subscribe_in(&token, window, typed),
            cx.subscribe_in(&email, window, typed),
            cx.subscribe(&store, |_, _, change: &StoreChange, cx| {
                if change.topic == TopicKind::Settings {
                    cx.changed();
                }
            }),
        ];
        Self {
            compact: crate::window_seam::window_is_compact(window, cx),
            store,
            host,
            connect,
            page,
            token,
            email,
            with_email: None,
            replacing: false,
            verifying: false,
            answer: None,
            chosen: None,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn focus_token(&self, window: &mut Surface, cx: &mut ClientUi) {
        self.token.update(cx, |input, cx| input.focus(window, cx));
    }

    pub(crate) fn chosen(mut self, kind: tcode_core::pull_request::HostKind) -> Self {
        self.chosen = Some(kind);
        self
    }

    fn platform(&self, cx: &ClientUi) -> Option<Platform> {
        Platform::read(self.store.read(cx), &self.host, self.chosen)
    }

    fn with_email(&self, platform: &Platform) -> bool {
        platform.kind.takes_email()
            && self
                .with_email
                .unwrap_or(platform.source() != Some(&CredentialSource::SavedBearer))
    }

    fn accepted(&self) -> Option<Option<&HostAccount>> {
        match &self.answer {
            Some(Answer::Checked(TokenCheck::Accepted { account })) => Some(account.as_ref()),
            _ => None,
        }
    }

    fn asks_for_token(&self, platform: &Platform) -> bool {
        self.connect
            || self.replacing
            || !matches!(
                platform.source(),
                Some(CredentialSource::Cli { .. } | CredentialSource::Env { .. })
            )
    }

    fn typed(&self, platform: &Platform, cx: &ClientUi) -> Option<(String, Option<String>)> {
        let token = self.token.read(cx).value().trim().to_owned();
        if token.is_empty() {
            return None;
        }
        let email = if self.with_email(platform) {
            let email = self.email.read(cx).value().trim().to_owned();
            if email.is_empty() {
                return None;
            }
            Some(email)
        } else {
            None
        };
        Some((token, email))
    }

    fn verify(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(platform) = self.platform(cx) else {
            return;
        };
        let Some((token, email)) = self.typed(&platform, cx) else {
            return;
        };
        if self.verifying || self.accepted().is_some() {
            return;
        }
        self.verifying = true;
        self.answer = None;
        cx.changed();
        let host = self.host.clone();
        let asked = self.store.update(cx, |store, cx| {
            store.verify_host_token(host, token, email, cx)
        });
        cx.spawn_in_then(window, asked, move |editor, response, window, cx| {
            editor.verifying = false;
            editor.answer = Some(match response {
                Ok(CommandResponse::TokenCheck(check)) => Answer::Checked(check),
                Ok(other) => Answer::Failed(format!("{other:?}")),
                Err(error) => Answer::Failed(error.message),
            });
            if editor.accepted().is_some() {
                editor
                    .token
                    .update(cx, |input, cx| input.set_value("", window, cx));
                editor.replacing = false;
            }
            cx.changed();
        });
    }

    fn save_anyway(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(platform) = self.platform(cx) else {
            return;
        };
        let Some((token, email)) = self.typed(&platform, cx) else {
            return;
        };
        let host = self.host.clone();
        self.store.update(cx, |store, _| {
            store.set_host_token(host, Some(token), email)
        });
        self.token
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.finish(window, cx);
    }

    fn finish(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if self.page {
            cx.emit(Dismiss);
        } else {
            window.close_dialog(cx);
        }
    }
}

fn confirm_disconnect(
    store: Model<WorkspaceStore>,
    host: String,
    platform: &Platform,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    {
        let fallback: Vec<_> = platform
            .status
            .iter()
            .flat_map(|status| &status.order)
            .filter(|source| {
                matches!(
                    source,
                    CredentialSource::Env { .. } | CredentialSource::Cli { .. }
                )
            })
            .map(|source| match source {
                CredentialSource::Env { name } => name.clone(),
                source => super::source_label(source),
            })
            .collect();
        let description = if fallback.is_empty() {
            ts!("disconnect_desc")
        } else {
            ts!("disconnect_desc_fallback", order = fallback.join(" → "))
        };
        window.confirm_dialog(
            cx,
            crate::overlay::ConfirmSpec::new(
                t!("disconnect_title", host = &host),
                description,
                t!("disconnect_confirm"),
                move |_, cx| {
                    store.update(cx, |store, _| {
                        store.set_host_token(host.clone(), None, None)
                    });
                    true
                },
            )
            .danger(),
        );
    }
}

impl HostEditor {
    fn confirm_remove(&self, platform: &Platform, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let editor = cx.owner().downgrade();
        let page = self.page;
        super::confirm_remove(
            self.store.clone(),
            self.host.clone(),
            platform.kind,
            move |window, cx| {
                if page {
                    let _ = editor.update(cx, |_, cx| cx.emit(Dismiss));
                } else {
                    window.close_all_dialogs(cx);
                }
            },
            window,
            cx,
        );
    }

    pub(crate) fn title(&self, cx: &ClientUi) -> Widget {
        let Some(platform) = self.platform(cx) else {
            return crate::empty();
        };
        let compact = self.compact;
        kids!(
            hstack().gap(12.0).items_center(),
            mark(platform.kind).fixed(),
            kids!(
                vstack().min_width(0.0),
                {
                    if self.connect {
                        ts!("connect_title", host = &self.host)
                    } else {
                        self.host.clone()
                    }
                },
                block()
                    .text_secondary(compact, cx)
                    .font_weight(400)
                    .child(platform.kind_line())
            )
        )
        .widget()
    }

    pub(crate) fn footer(editor: &Model<Self>, cx: &ClientUi) -> Widget {
        let this = editor.read(cx);
        let Some(platform) = this.platform(cx) else {
            return crate::empty();
        };
        let mut leading = Vec::new();
        if !this.connect && this.accepted().is_none() {
            leading.extend(this.danger_actions(editor, &platform, cx));
        }
        let mut actions = DialogActions::new().leading(leading);
        if this.accepted().is_some() || !this.asks_for_token(&platform) {
            let done = editor.clone();
            actions = actions.child(
                Button::new_dbg("source-control-done")
                    .primary_sm()
                    .label(t!("done"))
                    .on_activate(
                        update_win_cb!(done => |editor, window, cx| editor.finish(window, cx)),
                    ),
            );
            return actions.widget();
        }
        let verify = editor.clone();
        kids!(
            actions,
            Button::new_dbg("source-control-cancel")
                .outline_sm()
                .label(tr!("settings.cancel"))
                .on_activate(|_, window, cx| window.close_dialog(cx)),
            this.verify_button(&platform, cx).small().on_activate(
                update_win_cb!(verify => |editor, window, cx| editor.verify(window, cx))
            )
        )
        .widget()
    }

    fn verify_button(&self, platform: &Platform, cx: &ClientUi) -> Button {
        Button::new_dbg("source-control-verify")
            .primary()
            .loading(self.verifying)
            .disabled(self.typed(platform, cx).is_none())
            .label(if self.verifying {
                t!("verifying")
            } else {
                t_if!(self.connect, "verify_connect", "verify_save")
            })
    }

    fn danger_actions(
        &self,
        editor: &Model<Self>,
        platform: &Platform,
        cx: &ClientUi,
    ) -> Vec<Widget> {
        let compact = self.compact;
        let mut actions = Vec::new();
        let token_set = platform
            .status
            .as_ref()
            .is_some_and(|status| status.token_set);
        let action = |id: &'static str, label: SmolStr| {
            Button::new(id)
                .dbg(id)
                .text()
                .small()
                .touch(compact)
                .label(label)
                .ink(cx.theme().danger_foreground)
        };
        if token_set {
            let disconnect = editor.clone();
            let shown = platform.clone();
            actions.push(
                action("source-control-disconnect", t!("disconnect").into())
                    .on_activate(move |_, window, cx| {
                        let (store, host) = {
                            let editor = disconnect.read(cx);
                            (editor.store.clone(), editor.host.clone())
                        };
                        confirm_disconnect(store, host, &shown, window, cx)
                    })
                    .widget(),
            );
        }
        if platform.added {
            let remove = editor.clone();
            let shown = platform.clone();
            actions.push(
                action("source-control-remove", t!("remove_host").into())
                    .on_activate(update_win_cb!(remove => |editor, window, cx| editor.confirm_remove(&shown, window, cx)))
                    .widget(),
            );
        }
        actions
    }

    fn answer(&self, cx: &mut ModelCx<Self>) -> Option<Widget> {
        let theme = cx.theme().clone();
        let host = &self.host;
        let (text, tone, anyway, key) = match self.answer.as_ref()? {
            Answer::Checked(TokenCheck::Accepted { .. }) => return None,
            Answer::Checked(TokenCheck::Rejected { status }) => (
                t!("check_rejected", host = host, status = status),
                theme.danger_foreground,
                false,
                "rejected",
            ),
            Answer::Checked(TokenCheck::MissingScopes { scopes }) => (
                t!(
                    "check_missing_scopes",
                    host = host,
                    scopes = scopes.join(", ")
                ),
                theme.danger_foreground,
                false,
                "missing-scopes",
            ),
            Answer::Checked(TokenCheck::Unreachable { status: None }) => (
                t!("check_unreachable", host = host),
                theme.warning_foreground,
                true,
                "unreachable",
            ),
            Answer::Checked(TokenCheck::Unreachable {
                status: Some(status),
            }) => (
                t!("check_unexpected", host = host, status = status),
                theme.warning_foreground,
                true,
                "unreachable",
            ),
            Answer::Checked(TokenCheck::Unreadable { status, error }) => (
                t!(
                    "check_unreadable",
                    host = host,
                    status = status,
                    error = error
                ),
                theme.warning_foreground,
                true,
                "unreadable",
            ),
            Answer::Checked(TokenCheck::Unconfirmed) => (
                t!("check_unconfirmed", host = host),
                theme.warning_foreground,
                true,
                "unconfirmed",
            ),
            Answer::Failed(reason) => (
                t!("check_failed", reason = reason),
                theme.danger_foreground,
                false,
                "failed",
            ),
        };
        let compact = self.compact;
        let selector = format!("source-control-check-{key}");
        Some(
            kids!(hstack()
                .fill_width()
                .gap(8.0)
                .items_start()
                .dbg(selector)
                .text_secondary(compact, cx)
                .ink(tone), Icon::new(IconName::TriangleAlert).fixed().margin_top(2.), kids!(hstack()
                        .grow_min()
                        .flex_wrap()
                        .gap(4.0), text.into_owned(), if anyway => Button::new_dbg("source-control-save-anyway")
                                    .text()
                                    .xsmall()
                                    .label(t!("save_anyway"))
                                    .ink(cx.theme().link)
                                    .on_activate(cx.handler(|editor, _, window, cx| {
                                        editor.save_anyway(window, cx)
                                    }))))
                .widget(),
        )
    }

    fn connected(&self, account: Option<&HostAccount>, cx: &ClientUi) -> Widget {
        let theme = cx.theme();
        let compact = self.compact;
        let Some(platform) = self.platform(cx) else {
            return crate::empty();
        };
        kids!(
            vstack().fill_width().gap(12.0),
            kids!(
                crate::material::notice(crate::material::StatusTone::Success, cx)
                    .dbg("source-control-connected")
                    .text_body(compact, cx)
                    .ink(theme.success_foreground),
                Icon::new(IconName::Check).fixed(),
                match account {
                    Some(account) => {
                        super::connected_as(&account.login, account.name.as_deref(), cx)
                    }
                    None => block().child(fade_text(t!("connected"))).widget(),
                }
            ),
            crate::typography::secondary(
                t!(
                    "connected_body",
                    host = &self.host,
                    pr = noun(platform.kind)
                ),
                compact,
                cx,
            )
        )
        .widget()
    }

    fn command_card(&self, lead: String, command: String, warning: bool, cx: &ClientUi) -> Widget {
        let theme = cx.theme();
        let compact = self.compact;
        let copied = command.clone();
        kids!(
            crate::material::card_secondary(cx)
                .fill_width()
                .dbg("source-control-command")
                .gap(8.0)
                .text_secondary(compact, cx),
            kids!(hstack()
                    .gap(8.0)
                    .items_start(), if warning => Icon::new(IconName::TriangleAlert)
                                .fixed()
                                .margin_top(2.)
                                .ink(theme.warning_foreground), block().grow_min().child(lead)),
            kids!(
                hstack().fill_width().gap(8.0).items_center(),
                hstack()
                    .grow_min()
                    .flex_wrap()
                    .pad_x(8.0)
                    .pad_y(4.0)
                    .round(crate::material::radius_chip(cx))
                    .background(theme.secondary)
                    .ink(theme.foreground)
                    .font_family(theme.mono_font_family.clone())
                    .children(
                        command
                            .split_inclusive(' ')
                            .map(|word| block().single_line().child(word.to_owned())),
                    ),
                crate::widgets::copy::copy_button(
                    &format!("source-control-command-{}", self.host),
                    false,
                    compact,
                    move |_, _, cx| { cx.copy_text(copied.clone()) },
                    cx,
                )
            )
        )
        .widget()
    }

    fn token_help(&self, platform: &Platform, cx: &mut ModelCx<Self>) -> Widget {
        let compact = self.compact;
        let status = platform.status.clone();
        let with_email = self.with_email(platform);
        let mut help = vstack().fill_width().gap(6.0).items_start();
        if platform.kind.takes_email() {
            let method = |id: &str, label: SmolStr, chosen: bool, cx: &mut ModelCx<Self>| {
                Choice::new(ss!("source-control-method-{id}"), label)
                    .selected(with_email == chosen)
                    .on_select({
                        let editor = cx.owner().downgrade();
                        move |_, cx| {
                            let _ = editor.update(cx, |editor, cx| {
                                editor.with_email = Some(chosen);
                                editor.answer = None;
                                cx.changed();
                            });
                        }
                    })
            };
            let api = method("api", ts!("bitbucket_api_token").into(), true, cx);
            let access = method("access", ts!("bitbucket_access_token").into(), false, cx);
            help = help.child(
                ChoiceGroup::new("source-control-method")
                    .compact(compact)
                    .choices([api, access]),
            );
            let (description, label, link) = if with_email {
                (
                    t!("bitbucket_api_desc"),
                    t!("bitbucket_api_link"),
                    status.as_ref().and_then(|status| status.token_url.clone()),
                )
            } else {
                (
                    t!("bitbucket_access_desc"),
                    t!("bitbucket_access_link"),
                    status
                        .as_ref()
                        .and_then(|status| status.access_token_url.clone()),
                )
            };
            return help
                .child(crate::typography::secondary(
                    description.into_owned(),
                    compact,
                    cx,
                ))
                .when_some(link, |help, url| {
                    help.child(crate::settings_rows::external_link(
                        "source-control-token-link",
                        label.into_owned().into(),
                        url,
                    ))
                })
                .widget();
        }
        let scopes = status
            .as_ref()
            .map(|status| status.token_scopes.clone())
            .unwrap_or_default();
        help.child_if(!scopes.is_empty(), || {
            kids!(
                hstack()
                    .flex_wrap()
                    .gap(4.0)
                    .items_center()
                    .text_secondary(compact, cx),
                fade_text(t!("scopes_needed")),
                ..scopes
                    .into_iter()
                    .map(|scope| { crate::material::chip(scope, cx).mono(cx) })
            )
        })
        .when_some(status.and_then(|status| status.token_url), |help, url| {
            help.child(crate::settings_rows::external_link(
                "source-control-token-link",
                ts!("open_token_page", host = &self.host).into(),
                url,
            ))
        })
        .widget()
    }

    fn token_fields(&self, platform: &Platform, cx: &mut ModelCx<Self>) -> Widget {
        let compact = self.compact;
        let placeholder = t_if!(self.connect, "token_placeholder", "token_placeholder_new");
        kids!(vstack()
            .fill_width()
            .gap(6.0), if self.with_email(platform) => Input::new(&self.email)
                        .aria_label(t!("bitbucket_email_label", host = &self.host)), Input::new(&self.token)
                    .placeholder(placeholder)
                    .aria_label(t!("token_label", host = &self.host)), crate::typography::secondary(t!("token_kept"), compact, cx), ..self.answer(cx))
            .widget()
    }

    fn step(number: usize, title: String, content: impl IntoWidget, cx: &ClientUi) -> Widget {
        let theme = cx.theme();
        kids!(
            hstack().fill_width().gap(12.0).items_start(),
            block()
                .fixed()
                .size(20.)
                .pill()
                .background(theme.secondary)
                .center()
                .text_token(&theme.tokens.typography.xs)
                .ink(theme.muted_foreground)
                .child(number.to_string()),
            kids!(
                vstack().grow_min().gap(6.0),
                crate::typography::body(title, false, cx),
                content
            )
        )
        .widget()
    }

    fn render_connect(
        &mut self,
        platform: &Platform,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        if let Some(account) = self.accepted() {
            let account = account.cloned();
            return vstack()
                .fill_width()
                .child(self.connected(account.as_ref(), cx));
        }
        let help = self.token_help(platform, cx);
        let fields = self.token_fields(platform, cx);
        let theme_gap = cx.theme().tokens.spacing.lg;
        let create = if platform.kind.takes_email() {
            ts!("connect_step_token_choice")
        } else {
            ts!("connect_step_token", host = &self.host)
        };
        kids!(
            vstack().fill_width().gap(theme_gap),
            Self::step(1, create, help, cx),
            Self::step(2, ts!("token_field"), fields, cx),
            ..platform.sign_in().map(|(tool, command)| {
                self.command_card(ts!("cli_alternative", tool = &tool), command, false, cx)
            })
        )
    }

    fn field(
        label: String,
        value: impl IntoWidget,
        compact: bool,
        cx: &ClientUi,
    ) -> impl IntoWidget {
        kids!(
            hstack()
                .fill_width()
                .gap(12.0)
                .items_center()
                .text_secondary(compact, cx),
            block().fixed().min_width(56.).child(fade_text(label)),
            block().grow_min().fg(cx).child(value)
        )
    }

    fn problem(&self, platform: &Platform, cx: &ClientUi) -> Option<Widget> {
        let compact = self.compact;
        let theme = cx.theme();
        match platform.standing() {
            Standing::Rejected { status, at } => {
                let ago = crate::time::humanize_ago(
                    self.store.read(cx).host_now_secs(cx).saturating_sub(at),
                );
                Some(
                    kids!(
                        crate::material::notice(crate::material::StatusTone::Danger, cx)
                            .dbg("source-control-problem-rejected")
                            .items_start()
                            .text_secondary(compact, cx),
                        Icon::new(IconName::TriangleAlert)
                            .fixed()
                            .margin_top(2.)
                            .ink(theme.danger_foreground),
                        kids!(
                            vstack().grow_min(),
                            block()
                                .ink(theme.danger_foreground)
                                .font_weight(500)
                                .child(t!("rejected")),
                            block().ink(theme.foreground).child(t!(
                                "problem_rejected",
                                host = &self.host,
                                ago = ago,
                                status = status,
                                pr = noun(platform.kind)
                            ))
                        )
                    )
                    .widget(),
                )
            }
            Standing::NotSignedIn { .. } => platform.sign_in().map(|(tool, command)| {
                self.command_card(
                    ts!("notice_not_signed_in", tool = &tool, host = &self.host),
                    command,
                    true,
                    cx,
                )
            }),
            _ => None,
        }
    }

    fn accounts(&self, platform: &Platform, cx: &mut ModelCx<Self>) -> Option<Widget> {
        let status = platform.status.as_ref()?;
        let Some(CredentialSource::Cli { tool }) = &status.source else {
            return None;
        };
        if status.accounts.len() < 2 {
            return None;
        }
        let compact = self.compact;
        let chosen = platform
            .choice
            .account
            .clone()
            .filter(|account| status.accounts.contains(account));
        let active = status
            .login
            .clone()
            .filter(|_| chosen.is_none())
            .map(|login| ts!("active_account_now", login = format!("@{login}")));
        let options: Vec<(Option<String>, String, Option<String>)> =
            std::iter::once((None, ts!("active_account"), active))
                .chain(
                    status
                        .accounts
                        .iter()
                        .map(|account| (Some(account.clone()), format!("@{account}"), None)),
                )
                .collect();
        let count = options.len();
        let theme = cx.theme().clone();
        let rows = options
            .into_iter()
            .enumerate()
            .map(|(index, (account, label, detail))| {
                let checked = account == chosen;
                let store = self.store.clone();
                let host = self.host.clone();
                let kind = platform.kind;
                let indicator = block()
                    .fixed()
                    .size(16.)
                    .pill()
                    .border(1.)
                    .border_color(if checked { theme.primary } else { theme.border })
                    .center()
                    .child_if(checked, || {
                        block().size(8.).pill().background(theme.primary)
                    });
                let id = ss!(
                    "source-control-account-{}",
                    account.as_deref().unwrap_or("active")
                );
                let selector = id.to_string();
                kids!(
                    block()
                        .role(fuju::Role::RadioButton)
                        .id(id)
                        .dbg(selector)
                        .checked(checked)
                        .set_position(index + 1, count)
                        .aria_label(label.clone())
                        .horizontal()
                        .items_center()
                        .gap(12.0)
                        .fill_width()
                        .pad_x(crate::material::CARD_INSET)
                        .pad_y(8.0)
                        .pointer()
                        .text_body(compact, cx)
                        .on_activate(move |_, _, cx| {
                            store.update(cx, |store, _| {
                                store.patch_source_control_host(
                                    host.clone(),
                                    kind,
                                    None,
                                    Some(account.clone()),
                                )
                            })
                        }),
                    indicator,
                    kids!(
                        vstack().min_width(0.0),
                        fade_text(label),
                        ..detail.map(|detail| crate::typography::secondary(detail, compact, cx))
                    )
                )
                .widget()
            })
            .collect::<Vec<_>>();
        Some(
            kids!(
                vstack().fill_width().gap(6.0),
                crate::typography::caption(fade_text(t!("cli_accounts", tool = tool)), cx,),
                crate::material::grouped(
                    vec![
                        vstack()
                            .id("source-control-accounts")
                            .role(fuju::Role::RadioGroup)
                            .aria_label(t!("cli_accounts", tool = tool))
                            .children(rows)
                            .widget(),
                    ],
                    cx,
                )
                .shadow_none()
            )
            .widget(),
        )
    }

    fn render_manage(
        &mut self,
        platform: &Platform,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        let compact = self.compact;
        let standing = platform.standing();
        let gap = cx.theme().tokens.spacing.lg;
        let mut body = vstack()
            .fill_width()
            .gap(gap)
            .children(self.problem(platform, cx));
        let order = super::order(platform.status.as_ref());
        let source = platform.source().cloned();
        let mut fields = vstack().fill_width().gap(4.0).child(Self::field(
            ts!("field_status"),
            kids!(
                hstack().gap(6.0).items_center(),
                ..super::dot(&standing, cx),
                super::status_text(&standing, cx)
            ),
            compact,
            cx,
        ));
        if let Some(source) = &source {
            let tooltip = ts!("order", order = order);
            fields = fields.child(Self::field(
                ts!("field_source"),
                block()
                    .id("source-control-source")
                    .child(fade_text(super::source_label(source)))
                    .with_text_tooltip(tooltip),
                compact,
                cx,
            ));
        }
        if let Some(login) = platform
            .status
            .as_ref()
            .and_then(|status| status.login.clone())
        {
            fields = fields.child(Self::field(
                ts!("field_account"),
                fade_text(format!("@{login}")),
                compact,
                cx,
            ));
        }
        body = body.child(fields);
        if let Some(account) = self.accepted() {
            let account = account.cloned();
            return body.child(self.connected(account.as_ref(), cx));
        }
        body = body.children(self.accounts(platform, cx));
        if let Some(CredentialSource::Env { name }) = &source {
            body = body.child(crate::typography::secondary(
                t!("env_note", name = name),
                compact,
                cx,
            ));
        }
        if platform
            .status
            .as_ref()
            .is_some_and(|status| status.env_overrides_account)
        {
            body = body.child(crate::typography::secondary(
                t!("env_override"),
                compact,
                cx,
            ));
        }
        if self.asks_for_token(platform) {
            let help = self.token_help(platform, cx);
            let fields = self.token_fields(platform, cx);
            body = body.child(kids!(
                vstack().fill_width().gap(6.0),
                crate::typography::caption(fade_text(t!("new_token")), cx),
                fields,
                help
            ));
        } else {
            body = body.child(kids!(
                vstack().items_start().gap(2.0),
                Button::new_dbg("source-control-use-token")
                    .text()
                    .xsmall()
                    .label(t!("use_token_instead"))
                    .ink(cx.theme().link)
                    .on_activate(cx.handler(|editor, _, window, cx| {
                        editor.replacing = true;
                        editor.token.update(cx, |input, cx| input.focus(window, cx));
                        cx.changed();
                    })),
                crate::typography::secondary(t!("saved_first"), compact, cx)
            ));
        }
        if let Some(CredentialSource::Cli { tool }) = &source {
            body = body.child(crate::typography::secondary(
                t!("cli_logout_note", tool = tool),
                compact,
                cx,
            ));
        }
        let store = self.store.clone();
        let host = self.host.clone();
        let kind = platform.kind;
        let switch = crate::settings_rows::ToggleRow::new(
            "source-control-enabled",
            ts!("use_title"),
            platform.choice.enabled,
            compact,
            move |enabled, _, cx| {
                store.update(cx, |store, _| {
                    store.patch_source_control_host(host.clone(), kind, Some(*enabled), None)
                })
            },
        )
        .description(if platform.added {
            ts!("use_desc", host = &self.host, pr = noun(kind))
        } else {
            format!(
                "{} {}",
                t!("use_desc", host = &self.host, pr = noun(kind)),
                t!("not_removable", host = &self.host)
            )
        });
        body.child(crate::material::group(cx).shadow_none().child(switch))
    }
}

impl Component for HostEditor {
    fn view(&mut self, _: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let Some(platform) = self.platform(cx) else {
            return block();
        };
        let body = if self.connect {
            self.render_connect(&platform, cx)
        } else {
            self.render_manage(&platform, cx)
        };
        if !self.page {
            return body;
        }
        let editor = cx.owner();
        let asks = self.accepted().is_none() && self.asks_for_token(&platform);
        let dangers = self.danger_actions(&editor, &platform, cx);
        body.when(asks, |body| {
            let verify = editor.clone();
            body.child(
                self.verify_button(&platform, cx)
                    .fill_width()
                    .touch(true)
                    .on_activate(
                        update_win_cb!(verify => |editor, window, cx| editor.verify(window, cx)),
                    ),
            )
        })
        .child_if(!dangers.is_empty(), || {
            crate::material::grouped(
                dangers
                    .into_iter()
                    .map(|action| {
                        hstack()
                            .fill_width()
                            .justify_center()
                            .pad_y(4.0)
                            .child(action)
                            .widget()
                    })
                    .collect(),
                cx,
            )
        })
    }
}

pub(super) fn open(
    store: Model<WorkspaceStore>,
    host: String,
    connect: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let editor = cx.model(|cx| HostEditor::new(store, host, connect, false, window, cx));
    let focus = editor.clone();
    window.open_sheet_dialog(cx, editor, |dialog, editor, _, cx| {
        dialog
            .title(editor.read(cx).title(cx))
            .footer(HostEditor::footer(&editor, cx))
    });
    if connect {
        focus.update(cx, |editor, cx| editor.focus_token(window, cx));
    }
}
