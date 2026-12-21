use super::super::*;
use crate::motion::STEP;
use crate::overlay::Notification;
use client::{DictationEvent as SpeechEvent, Readiness, SpeechState, SpeechStatus};
use gpui_base::input::InputEditsEvent;
use tcode_client::speech::{Revision, SpeechModel};

mod client;

pub(in super::super) struct Voice {
    state: Entity<SpeechState>,
    insertion: Option<Insertion>,
    pub(in super::super) pending_submit: Option<bool>,
}

struct Insertion {
    start: usize,
    hypothesis: String,
    writes: std::collections::VecDeque<(std::ops::Range<usize>, usize)>,
    _edits: Subscription,
}

impl Voice {
    pub(in super::super) fn new(
        link: tcode_client::HostLink,
        window: &mut Window,
        cx: &mut Context<Composer>,
        subscriptions: &mut Vec<Subscription>,
    ) -> Self {
        let state = cx.new(|_| SpeechState::new(link));
        subscriptions.push(
            cx.subscribe_in(&state, window, |this, _, event, window, cx| {
                this.on_dictation_event(event, window, cx);
            }),
        );
        subscriptions.push(cx.observe(&state, |_, _, cx| cx.notify()));
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.voice
                    .state
                    .update(cx, |state, cx| state.refresh_permission(cx));
            }
        }));
        subscriptions.push(cx.on_release(|this, cx| {
            this.voice.insertion = None;
            this.voice.state.update(cx, |state, cx| state.cancel(cx));
        }));
        Self {
            state,
            insertion: None,
            pending_submit: None,
        }
    }
}

impl Composer {
    pub(in super::super) fn render_mic_button(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.voice
            .state
            .update(cx, |state, cx| state.follow_setup(cx));
        let state = self.voice.state.read(cx);
        let readiness = state.readiness()?;
        let status = state.status();
        let preparing = matches!(status, SpeechStatus::Connecting | SpeechStatus::Stopping);
        let unusable = match readiness {
            Readiness::Unusable(reason) if !status.is_active() => Some(reason),
            _ => None,
        };
        let tooltip: SharedString = if let Some(reason) = unusable {
            tr!(reason)
        } else if status == SpeechStatus::Stopping {
            tr!("composer.voice_stop_waiting")
        } else if preparing {
            tr!("composer.voice_preparing")
        } else if status.is_active() {
            tr!("composer.voice_stop")
        } else if matches!(readiness, Readiness::Downloading) {
            tr!("composer.voice_downloading")
        } else {
            tr!("composer.voice_start")
        }
        .into_owned()
        .into();
        let recording = status == SpeechStatus::Recording;
        let level = state.level();
        let mark = crate::motion::Sampled::new(move |window, cx| {
            let theme = cx.theme().clone();
            let color = crate::motion::step(
                "voice-mic-color",
                if recording {
                    theme.danger_foreground
                } else {
                    theme.muted_foreground
                },
                window,
                cx,
            );
            let halo = gpui_base::motion::spring(
                "voice-mic-halo",
                if recording { 0.08 + level * 0.42 } else { 0. },
                gpui_base::motion::Spring::new(STEP).with_epsilon(0.25),
                window,
                cx,
            );
            crate::motion::cross_fade_part(
                "voice-mic-mark",
                preparing,
                window,
                cx,
                move |preparing, _, cx| {
                    if *preparing {
                        return Spinner::new().color(color).into_any_element();
                    }
                    kids!(
                        div().relative(),
                        div()
                            .absolute()
                            .inset(-cx.theme().tokens.spacing.xxs)
                            .rounded_full()
                            .bg(cx.theme().danger.opacity(halo.max(0.))),
                        Icon::empty().path("icons/mic.svg").text_color(color)
                    )
                    .into_any_element()
                },
            )
        });
        Some(
            Button::new("voice-mic")
                .ghost()
                .with_size(px(BAR_ICON_SIZE))
                .square()
                .dbg("voice-mic")
                .disabled(unusable.is_some())
                .aria_tooltip(tooltip)
                .child(mark)
                .on_click(cx.listener(|this, _, window, cx| this.press_mic(window, cx)))
                .into_any_element(),
        )
    }

    fn press_mic(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.voice.state.read(cx);
        if !state.status().is_active() {
            match state.readiness() {
                Some(Readiness::Absent { model, size }) => {
                    return self.offer_speech_model(model, size, window, cx);
                }
                Some(Readiness::Downloading) => {
                    return crate::shell::open_settings_section("voice", cx);
                }
                _ => {}
            }
        }
        self.voice.state.update(cx, |state, cx| state.toggle(cx));
    }

    fn offer_speech_model(
        &self,
        model: std::sync::Arc<dyn SpeechModel>,
        size: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let size = crate::thread_export::format_size(size);
        let description = if cfg!(target_family = "wasm") {
            let machine = crate::machines::host_title(&self.workspace_store, cx);
            tr!(
                "composer.voice_model_offer_remote",
                size = size,
                machine = machine
            )
        } else {
            tr!("composer.voice_model_offer", size = size)
        };
        window.confirm_dialog(
            cx,
            ConfirmSpec::new(
                tr!("composer.voice_model_offer_title"),
                description,
                tr!("composer.voice_model_download"),
                move |_, cx| {
                    model.download();
                    crate::shell::open_settings_section("voice", cx);
                    true
                },
            ),
        );
    }

    pub(in super::super) fn dictating(&self, cx: &App) -> bool {
        matches!(
            self.voice.state.read(cx).status(),
            SpeechStatus::Connecting | SpeechStatus::Recording
        )
    }

    pub(in super::super) fn stop_dictation(&mut self, cx: &mut Context<Self>) -> bool {
        let status = self.voice.state.read(cx).status();
        if status.is_active() {
            self.voice.state.update(cx, |state, cx| state.toggle(cx));
        }
        status.is_active()
    }

    pub(in super::super) fn submit_after_dictation(
        &mut self,
        steer: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.voice.state.read(cx).status().is_active() {
            return false;
        }
        self.voice.pending_submit = Some(steer);
        self.voice.state.update(cx, |state, cx| state.stop(cx));
        true
    }

    pub(in super::super) fn abort_dictation(&mut self, cx: &mut Context<Self>) {
        self.voice.insertion = None;
        self.voice.pending_submit = None;
        self.voice.state.update(cx, |state, cx| state.cancel(cx));
    }

    fn on_dictation_event(
        &mut self,
        event: &SpeechEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SpeechEvent::Started => {
                if self.voice.state.read(cx).status().is_active() {
                    self.focus(window, cx);
                    let edits =
                        cx.subscribe(&self.input, |this, _, event: &InputEditsEvent, cx| {
                            this.on_draft_edited(event, cx);
                        });
                    self.voice.insertion = Some(Insertion {
                        start: self.input.read(cx).cursor(),
                        hypothesis: String::new(),
                        writes: Default::default(),
                        _edits: edits,
                    });
                }
            }
            SpeechEvent::Revised(revision) => self.write_revision(revision, window, cx),
            SpeechEvent::Final => {
                self.voice.insertion = None;
                if let Some(steer) = self.voice.pending_submit.take() {
                    let input = self.input.clone();
                    self.submit(&input, steer, window, cx);
                }
            }
            SpeechEvent::Error(error) => {
                self.voice.insertion = None;
                self.voice.pending_submit = None;
                let notification = Notification::error(tr!("composer.voice_error", error = error));
                #[cfg(target_os = "macos")]
                let notification = match error {
                    tcode_client::speech::SpeechError::Recognizer(error) if error.ends_with("(kLSRErrorDomain 201)") =>
                    {
                        Notification::error(tr!("composer.voice_enable_dictation"))
                            .id1::<Voice>("dictation-disabled")
                            .autohide(false)
                            .action(|_, _, _| {
                                Button::new("open-dictation-settings")
                                    .outline()
                                    .label(tr!("composer.voice_open_dictation_settings"))
                                    .on_click(|_, _, cx| {
                                        cx.open_url(
                                            "x-apple.systempreferences:com.apple.preference.keyboard?Dictation",
                                        );
                                    })
                            })
                    }
                    _ => notification,
                };
                window.push_notification(notification, cx);
            }
            SpeechEvent::Cancelled => {
                self.voice.insertion = None;
                self.voice.pending_submit = None;
            }
        }
        cx.notify();
    }

    fn write_revision(&mut self, revision: &Revision, window: &mut Window, cx: &mut Context<Self>) {
        let Some(insertion) = self.voice.insertion.as_mut() else {
            return;
        };
        if revision.settled.is_empty() && revision.hypothesis == insertion.hypothesis {
            return;
        }
        let range = insertion.start..insertion.start + insertion.hypothesis.len();
        let text = format!("{}{}", revision.settled, revision.hypothesis);
        insertion
            .writes
            .push_back((range.clone(), range.start + text.len()));
        insertion.start += revision.settled.len();
        insertion.hypothesis.clone_from(&revision.hypothesis);
        self.input.update(cx, |input, cx| {
            input.set_selected_range(range, cx);
            input.replace(text, window, cx);
        });
    }

    fn on_draft_edited(&mut self, event: &InputEditsEvent, cx: &mut Context<Self>) {
        let Some(insertion) = self.voice.insertion.as_mut() else {
            return;
        };
        let written = match (event.edits(), insertion.writes.front()) {
            ([(edit, _)], Some((range, end))) => {
                edit.start_byte == range.start
                    && edit.old_end_byte == range.end
                    && edit.new_end_byte == *end
            }
            _ => false,
        };
        if written {
            insertion.writes.pop_front();
        } else {
            self.abort_dictation(cx);
        }
    }
}
