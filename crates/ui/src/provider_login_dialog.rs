use crate::overlay::DialogActions;
use crate::store::{StoreChange, TopicKind, WorkspaceStore};
use crate::ui_prelude::*;
use crate::widgets::input::{Input, InputEvent, InputState};
use agent::ProviderKind;
use gpui::{
    App, AppContext as _, Context, Entity, ParentElement as _, Render, Styled as _, Subscription,
    Window,
};
use tcode_core::provider_status::{AuthStatus, ProviderLogin};

crate::tr_scope!("providers.login.");

pub(crate) struct ProviderLoginDialog {
    store: Entity<WorkspaceStore>,
    provider: ProviderKind,
    profile_id: String,
    code: Entity<InputState>,
    seen_login: bool,
    _subscriptions: [Subscription; 2],
}

pub(crate) fn open(
    store: Entity<WorkspaceStore>,
    provider: ProviderKind,
    profile_id: String,
    window: &mut Window,
    cx: &mut App,
) {
    store.update(cx, |store, _| {
        store.start_provider_login(profile_id.clone())
    });
    show(store, provider, profile_id, window, cx);
}

pub(crate) fn show(
    store: Entity<WorkspaceStore>,
    provider: ProviderKind,
    profile_id: String,
    window: &mut Window,
    cx: &mut App,
) {
    let dialog = cx.new(|cx| {
        ProviderLoginDialog::new(store.clone(), provider, profile_id.clone(), window, cx)
    });
    window.open_sheet_dialog(cx, dialog, move |builder, dialog, _, cx| {
        let name = store.read(cx).provider_profile_display_name(&profile_id);
        builder
            .title(ts!("title", name = name))
            .on_cancel(move |_, _, cx| {
                dialog.update(cx, |dialog, cx| dialog.cancel(cx));
                true
            })
    });
}

impl ProviderLoginDialog {
    fn new(
        store: Entity<WorkspaceStore>,
        provider: ProviderKind,
        profile_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let code = cx.new(|cx| InputState::new(window, cx).placeholder(t!("code_hint")));
        let subscriptions = [
            cx.subscribe_in(
                &store,
                window,
                |this, _, change: &StoreChange, window, cx| {
                    if change.topic == TopicKind::Providers {
                        this.follow_host(window, cx);
                    }
                },
            ),
            cx.subscribe_in(&code, window, |this, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.submit(window, cx);
                }
            }),
        ];
        Self {
            store,
            provider,
            profile_id,
            code,
            seen_login: false,
            _subscriptions: subscriptions,
        }
    }

    fn follow_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = self
            .store
            .read(cx)
            .provider_profile_snapshot(&self.profile_id)
            .unwrap_or_default();
        if snapshot.login.is_some() {
            self.seen_login = true;
        } else if self.seen_login
            && snapshot
                .auth
                .is_some_and(|auth| auth.status == AuthStatus::Authenticated)
        {
            window.close_dialog(cx);
            return;
        }
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = self.code.read(cx).value().trim().to_owned();
        if code.is_empty() {
            return;
        }
        self.code
            .update(cx, |input, cx| input.set_value("", window, cx));
        let profile_id = self.profile_id.clone();
        self.store.update(cx, |store, _| {
            store.submit_provider_login_code(profile_id, code)
        });
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        let profile_id = self.profile_id.clone();
        self.store
            .update(cx, |store, _| store.start_provider_login(profile_id));
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        let profile_id = self.profile_id.clone();
        self.store
            .update(cx, |store, _| store.cancel_provider_login(profile_id));
    }

    fn shown(&self, cx: &App) -> Shown {
        let Some(snapshot) = self
            .store
            .read(cx)
            .provider_profile_snapshot(&self.profile_id)
        else {
            return Shown::Waiting;
        };
        match snapshot.login {
            Some(ProviderLogin::AwaitingCode { url }) => Shown::Code(url),
            Some(ProviderLogin::AwaitingDevice { url, code }) => Shown::Device(url, code),
            Some(ProviderLogin::Failed { message }) => Shown::Failed(Some(message)),
            Some(ProviderLogin::Starting | ProviderLogin::Finishing) => Shown::Waiting,
            None if self.seen_login
                && !snapshot.checking
                && !snapshot
                    .auth
                    .is_some_and(|auth| auth.status == AuthStatus::Authenticated) =>
            {
                Shown::Failed(None)
            }
            None => Shown::Waiting,
        }
    }
}

enum Shown {
    Waiting,
    Code(Option<String>),
    Device(Option<String>, String),
    Failed(Option<String>),
}

impl Render for ProviderLoginDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut actions = DialogActions::new().child(
            Button::new("provider-login-cancel")
                .ghost()
                .label(crate::tr!("settings.cancel"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.cancel(cx);
                    window.close_dialog(cx);
                })),
        );
        let body = match self.shown(cx) {
            Shown::Waiting => v_flex().child(crate::typography::secondary(
                crate::tr!(
                    "providers.login.waiting",
                    name = self.provider.display_name()
                ),
                false,
                cx,
            )),
            Shown::Code(url) => {
                actions = actions.child(
                    Button::new("provider-login-continue")
                        .primary()
                        .label(t!("continue"))
                        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                );
                v_flex()
                    .gap_4()
                    .child(crate::typography::secondary(t!("instructions"), false, cx))
                    .when_some(url, |body, url| {
                        let copy = url.clone();
                        body.child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("provider-login-open")
                                        .label(t!("open_browser"))
                                        .click_url(url),
                                )
                                .child(
                                    Button::new("provider-login-copy")
                                        .ghost()
                                        .label(t!("copy_link"))
                                        .click_copy(copy),
                                ),
                        )
                    })
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(crate::fade_caption(t!("code"), cx))
                            .child(Input::new(&self.code)),
                    )
            }
            Shown::Device(url, code) => v_flex()
                .gap_4()
                .child(crate::fade_secondary(t!("device_instructions"), false, cx))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .dbg("provider-login-device-code")
                                .text_title(cx)
                                .text_code(cx)
                                .child(code.clone()),
                        )
                        .child(
                            Button::new("provider-login-copy-code")
                                .ghost()
                                .label(t!("copy_code"))
                                .click_copy(code),
                        ),
                )
                .when_some(url, |body, url| {
                    body.child(
                        Button::new("provider-login-open")
                            .label(t!("open_browser"))
                            .click_url(url),
                    )
                }),
            Shown::Failed(message) => {
                actions = actions.child(
                    Button::new("provider-login-retry")
                        .primary()
                        .label(t!("retry"))
                        .click(cx, |this, _, _, cx| this.retry(cx)),
                );
                v_flex().when_some(message, |body, message| {
                    body.child(
                        div()
                            .text_secondary(false, cx)
                            .text_color(cx.theme().danger)
                            .child(t!("failed", message = message)),
                    )
                })
            }
        };
        v_flex().gap_4().child(body).child(actions)
    }
}
