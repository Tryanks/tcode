use super::super::*;
use super::files::UploadStatus;
use crate::device::DevicePreferences;
use crate::motion::STEP;
use crate::overlay::{DialogButtons, Notification};
use crate::widgets::radio::{RadioList, RadioOption};
use client::{DictationEvent as SpeechEvent, Readiness, SpeechState, SpeechStatus};
use gpui_base::input::InputEditsEvent;
use tcode_client::speech::{Revision, SpeechModel};

mod client;
mod strip;

pub(in super::super) struct Voice {
    state: Entity<SpeechState>,
    strip: Entity<strip::TakeStrip>,
    insertion: Option<Insertion>,
    pub(in super::super) pending_submit: Option<bool>,
    sending: Option<Sending>,
}

struct Sending {
    file: u64,
    steer: bool,
    _upload: Subscription,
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
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Composer>,
        subscriptions: &mut Vec<Subscription>,
    ) -> Self {
        let state = cx.new(|_| SpeechState::new(link));
        let strip = cx.new(|cx| strip::TakeStrip::new(state.clone(), compact, cx));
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
            strip,
            insertion: None,
            pending_submit: None,
            sending: None,
        }
    }

    pub(in super::super) fn set_compact(&self, compact: bool, cx: &mut App) {
        self.strip
            .update(cx, |strip, cx| strip.set_compact(compact, cx));
    }
}

impl Composer {
    pub(in super::super) fn render_mic_button(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.voice
            .state
            .update(cx, |state, cx| state.follow_setup(cx));
        let hears = self.model_hears(cx);
        let state = self.voice.state.read(cx);
        let status = state.status();
        let take = state.active_take();
        let choice = DevicePreferences::send_recordings(cx);
        let may_record = hears && state.records() && choice != Some(false);
        let readiness = match state.readiness() {
            _ if may_record || take.is_some() => Readiness::Usable,
            readiness => readiness,
        };
        let preparing = matches!(status, SpeechStatus::Connecting | SpeechStatus::Stopping);
        let unusable = match readiness {
            Readiness::Unusable(reason) if !status.is_active() => Some(reason),
            _ => None,
        };
        let tooltip: SharedString = if let Some(reason) = unusable {
            tr!(reason)
        } else if take.is_some() {
            tr!(if status == SpeechStatus::Recording {
                "composer.voice_record_stop"
            } else {
                "composer.voice_record_discard"
            })
        } else if status == SpeechStatus::Stopping {
            tr!("composer.voice_stop_waiting")
        } else if preparing {
            tr!("composer.voice_preparing")
        } else if status.is_active() {
            tr!("composer.voice_stop")
        } else if matches!(readiness, Readiness::Downloading) {
            tr!("composer.voice_downloading")
        } else if may_record && choice == Some(true) {
            tr!("composer.voice_record_start")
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
        let mic = Button::new("voice-mic")
            .ghost()
            .with_size(px(BAR_ICON_SIZE))
            .square()
            .dbg("voice-mic")
            .disabled(unusable.is_some() || self.recording_on_its_way(cx))
            .aria_tooltip(tooltip)
            .child(mark)
            .on_click(cx.listener(|this, _, window, cx| this.press_mic(window, cx)));
        div().flex_none().child(mic).into_any_element()
    }

    pub(in super::super) fn recording_take(&self, cx: &App) -> bool {
        self.voice.state.read(cx).active_take().is_some()
    }

    pub(in super::super) fn render_take_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let discard = Button::new("voice-discard")
            .motion(&self.button_motion())
            .ghost()
            .with_size(px(BAR_ICON_SIZE))
            .square()
            .touch(self.compact)
            .focusable(false)
            .dbg("voice-discard")
            .icon(IconName::Close)
            .muted_fg(cx)
            .aria_tooltip(tr!("composer.voice_record_discard"))
            .on_click(cx.listener(|this, _, _, cx| this.abort_dictation(cx)));
        kids!(
            h_flex()
                .w_full()
                .h(field_resting_height(self.compact))
                .items_center()
                .gap_sm(cx),
            discard,
            div().grow_min().child(self.voice.strip.clone())
        )
        .into_any_element()
    }

    fn model_hears(&self, cx: &App) -> bool {
        let state = self.composer_state(cx);
        let answering = state
            .pending_user_input
            .as_ref()
            .is_some_and(|pending| pending.delivery.is_blocking());
        !answering
            && state.pending_plan.is_none()
            && state
                .active_model_spec
                .as_ref()
                .is_some_and(|model| model.hears)
    }

    fn press_mic(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.voice.state.read(cx);
        if state.status().is_active() {
            self.voice
                .state
                .update(cx, |state, cx| state.stop_or_give_up(cx));
            return;
        }
        if self.recording_on_its_way(cx) {
            return;
        }
        if self.model_hears(cx) && state.records() {
            match DevicePreferences::send_recordings(cx) {
                None => return self.ask_how_to_use_the_mic(window, cx),
                Some(true) => return self.record_message(cx),
                Some(false) => {}
            }
        }
        self.dictate(window, cx);
    }

    fn dictate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.voice.state.read(cx).readiness() {
            Readiness::Absent { model, size } => self.offer_speech_model(model, size, window, cx),
            Readiness::Downloading => crate::shell::open_settings_section("voice", cx),
            Readiness::Usable => self.voice.state.update(cx, |state, cx| state.dictate(cx)),
            Readiness::Unusable(_) => {}
        }
    }

    fn record_message(&mut self, cx: &mut Context<Self>) {
        use crate::attachments::TransferLink;
        use tcode_core::attachments::MAX_BYTES;
        let max_bytes = match self.workspace_store.read(cx).attachment_link() {
            TransferLink::Local | TransferLink::Lan | TransferLink::Relay { unmetered: true } => {
                MAX_BYTES
            }
            TransferLink::Tunnel
            | TransferLink::Relay { unmetered: false }
            | TransferLink::Unknown => {
                DevicePreferences::remote_attachment_limit_bytes(cx).min(MAX_BYTES)
            }
        };
        self.voice
            .state
            .update(cx, |state, cx| state.record(max_bytes, cx));
    }

    fn ask_how_to_use_the_mic(&self, window: &mut Window, cx: &mut Context<Self>) {
        let model = self
            .composer_state(cx)
            .active_model_spec
            .as_ref()
            .map(|model| model.display_name.clone())
            .unwrap_or_default();
        let composer = cx.entity();
        let compact = self.compact;
        let send = Rc::new(Cell::new(false));
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let option = |value: bool, id: &'static str, title, description| {
                let send = send.clone();
                RadioOption::new(id, title)
                    .description(description)
                    .selected(send.get() == value)
                    .on_select(move |window, _| {
                        send.set(value);
                        window.refresh();
                    })
            };
            let options = RadioList::new("voice-use").compact(compact).options([
                option(
                    false,
                    "voice-use-text",
                    tr!("settings.voice.hearing.text"),
                    tr!("settings.voice.hearing.text_description"),
                ),
                option(
                    true,
                    "voice-use-recording",
                    tr!("settings.voice.hearing.recording"),
                    tr!("settings.voice.hearing.recording_description"),
                )
                .badge(
                    crate::material::badge_pill(true, compact, cx).child(tr!("choice.recommended")),
                ),
            ]);
            let chosen = send.clone();
            alert
                .title(tr!("composer.voice_use_title", model = model.clone()))
                .description(kids!(
                    v_flex().gap_3(),
                    div().child(tr!("composer.voice_use_body")),
                    crate::material::group(cx).child(options)
                ))
                .button_props(
                    DialogButtons::default()
                        .ok_text(tr!("composer.voice_use_confirm"))
                        .show_cancel(true),
                )
                .on_ok(clone_move!(composer => move |_, window, cx| {
                    let send = chosen.get();
                    DevicePreferences::set_send_recordings(send, cx);
                    composer.update(cx, |composer, cx| match send {
                        true => composer.record_message(cx),
                        false => composer.dictate(window, cx),
                    });
                    true
                }))
        });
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
        if self.recording_take(cx) {
            self.abort_dictation(cx);
        } else if status.is_active() {
            self.voice
                .state
                .update(cx, |state, cx| state.stop_or_give_up(cx));
        }
        status.is_active()
    }

    pub(in super::super) fn submit_after_dictation(
        &mut self,
        steer: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.recording_on_its_way(cx) {
            return true;
        }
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
        self.voice.sending = None;
        self.voice.state.update(cx, |state, cx| state.cancel(cx));
    }

    pub(in super::super) fn recording_on_its_way(&self, cx: &App) -> bool {
        self.voice.sending.as_ref().is_some_and(|sending| {
            self.attached.read(cx).upload_status(sending.file) != UploadStatus::Removed
        })
    }

    pub(in super::super) fn forget_recording(&mut self) {
        self.voice.sending = None;
    }

    fn take_recording(
        &mut self,
        wav: Vec<u8>,
        stopped_by_user: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let steer = self.voice.pending_submit.take().unwrap_or(false);
        let file = self
            .attached
            .update(cx, |attached, cx| attached.attach_recording(wav, cx));
        if !stopped_by_user {
            window.notify_info(tr!("composer.voice_record_ended"), cx);
        } else if !self.model_hears(cx) {
            window.notify_info(tr!("composer.voice_record_unheard"), cx);
        } else {
            let attached = self.attached.clone();
            self.voice.sending = Some(Sending {
                file,
                steer,
                _upload: cx.observe_in(&attached, window, |this, _, window, cx| {
                    this.recording_settled(window, cx)
                }),
            });
        }
    }

    fn recording_settled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let attached = self.attached.read(cx);
        let Some((sending, status)) = self
            .voice
            .sending
            .take_if(|sending| attached.upload_status(sending.file) != UploadStatus::Uploading)
            .map(|sending| {
                let status = attached.upload_status(sending.file);
                (sending, status)
            })
        else {
            return;
        };
        if status == UploadStatus::Uploaded {
            let input = self.input.clone();
            self.submit(&input, sending.steer, window, cx);
        }
    }

    fn on_dictation_event(
        &mut self,
        event: &SpeechEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SpeechEvent::Started => {
                if self.recording_take(cx) {
                    self.input.update(cx, |input, cx| {
                        crate::widgets::input::commit_marked_text(input, window, cx);
                    });
                    self.focus(window, cx);
                } else if self.voice.state.read(cx).status().is_active() {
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
            SpeechEvent::Recorded {
                wav,
                stopped_by_user,
            } => self.take_recording(wav.clone(), *stopped_by_user, window, cx),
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
