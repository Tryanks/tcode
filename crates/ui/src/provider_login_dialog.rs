use crate::overlay::DialogActions;
use crate::session::Subscription;
use crate::store::{StoreChange, TopicKind, WorkspaceStore};
use crate::ui_prelude::*;
use crate::widgets::input::{Input, InputEvent, InputState};
use agent::ProviderKind;
use tcode_core::provider_status::{AuthStatus, ProviderLogin};

crate::tr_scope!("providers.login.");

pub(crate) struct ProviderLoginDialog {
    store: Model<WorkspaceStore>,
    provider: ProviderKind,
    profile_id: String,
    code: Model<InputState>,
    seen_login: bool,
    _subscriptions: [Subscription; 2],
}

pub(crate) fn open(
    store: Model<WorkspaceStore>,
    provider: ProviderKind,
    profile_id: String,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    store.update(cx, |store, _| {
        store.start_provider_login(profile_id.clone())
    });
    show(store, provider, profile_id, window, cx);
}

pub(crate) fn show(
    store: Model<WorkspaceStore>,
    provider: ProviderKind,
    profile_id: String,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let dialog = cx.model(|cx| {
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
        store: Model<WorkspaceStore>,
        provider: ProviderKind,
        profile_id: String,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let code = cx.model(|cx| InputState::new(window, cx).placeholder(t!("code_hint")));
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

    fn follow_host(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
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
        cx.changed();
    }

    fn submit(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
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

    fn retry(&mut self, cx: &mut ModelCx<Self>) {
        let profile_id = self.profile_id.clone();
        self.store
            .update(cx, |store, _| store.start_provider_login(profile_id));
    }

    fn cancel(&mut self, cx: &mut ModelCx<Self>) {
        let profile_id = self.profile_id.clone();
        self.store
            .update(cx, |store, _| store.cancel_provider_login(profile_id));
    }

    fn shown(&self, cx: &ClientUi) -> Shown {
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

impl Component for ProviderLoginDialog {
    fn view(&mut self, _window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let mut actions = DialogActions::new().child(
            Button::new("provider-login-cancel")
                .ghost()
                .label(tr!("settings.cancel"))
                .on_activate(cx.handler(|this, _, window, cx| {
                    this.cancel(cx);
                    window.close_dialog(cx);
                })),
        );
        let body = match self.shown(cx) {
            Shown::Waiting => vstack().child(crate::typography::secondary(
                tr!(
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
                        .on_activate(cx.handler(|this, _, window, cx| this.submit(window, cx))),
                );
                vstack()
                    .gap(16.0)
                    .child(crate::typography::secondary(t!("instructions"), false, cx))
                    .when_some(url, |body, url| {
                        let copy = url.clone();
                        body.child(kids!(
                            hstack().gap(8.0),
                            Button::new("provider-login-open")
                                .label(t!("open_browser"))
                                .click_url(url),
                            Button::new("provider-login-copy")
                                .ghost()
                                .label(t!("copy_link"))
                                .click_copy(copy)
                        ))
                    })
                    .child(kids!(
                        vstack().gap(6.0),
                        crate::fade_caption(t!("code"), cx),
                        Input::new(&self.code)
                    ))
            }
            Shown::Device(url, code) => kids!(
                vstack().gap(16.0),
                crate::typography::secondary(t!("device_instructions"), false, cx),
                kids!(
                    hstack().gap(8.0).items_center(),
                    block()
                        .dbg("provider-login-device-code")
                        .text_title(cx)
                        .text_code(cx)
                        .child(code.clone()),
                    Button::new("provider-login-copy-code")
                        .ghost()
                        .label(t!("copy_code"))
                        .click_copy(code)
                )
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
                vstack().when_some(message, |body, message| {
                    body.child(
                        block()
                            .text_secondary(false, cx)
                            .ink(cx.theme().danger_foreground)
                            .child(t!("failed", message = message)),
                    )
                })
            }
        };
        kids!(vstack().gap(16.0), body, actions)
    }
}
