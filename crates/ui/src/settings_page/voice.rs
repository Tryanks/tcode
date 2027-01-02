use super::*;
use crate::widgets::progress::Progress;
use tcode_client::speech::{ModelSpeech, Unavailable};
use tcode_protocol::{SpeechModelState, SpeechModelStatus};

crate::tr_scope!("settings.voice.");

const LICENSE: &str = "https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE";

impl SettingsPage {
    pub(super) fn render_voice(
        &mut self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        let hearing = self.records_voice.then(|| {
            crate::settings_rows::settings_group(
                t!("hearing_section"),
                vec![self.hearing_row(cx)],
                cx,
            )
        });
        let Some(speech) = self.speech.clone() else {
            return kids!(vstack(), ..hearing);
        };
        let system = cfg!(target_os = "macos") && !cx.is_browser();
        let uses_model = !system || DevicePreferences::model_dictation(cx);
        let engine = system.then(|| {
            crate::settings_rows::settings_group(
                t!("engine_section"),
                vec![self.voice_engine_row(cx)],
                cx,
            )
        });
        let model = speech
            .model
            .status()
            .filter(|status| uses_model || status.state != SpeechModelState::Absent)
            .map(|status| self.speech_model_group(&speech, status, window, cx));
        kids!(
            vstack().gap(crate::material::section_gap(cx)),
            ..hearing,
            ..engine,
            ..model
        )
    }

    fn hearing_row(&self, cx: &mut ModelCx<Self>) -> Widget {
        let send = DevicePreferences::send_recordings(cx).unwrap_or(false);
        let option =
            |value: bool, id: &'static str, label: String, description: String| SelectRowOption {
                value,
                id: id.into(),
                label: label.into(),
                description: Some(description.into()),
                selected: value == send,
            };
        let (text, recording) = (ts!("hearing.text"), ts!("hearing.recording"));
        crate::settings_rows::SelectRow::new(
            "voice-hearing",
            t!("hearing.title"),
            if send {
                recording.clone()
            } else {
                text.clone()
            },
            vec![
                option(
                    false,
                    "voice-hearing-text",
                    text,
                    ts!("hearing.text_description"),
                ),
                option(
                    true,
                    "voice-hearing-recording",
                    tr_s!("choice.recommended_option", label = recording),
                    ts!("hearing.recording_description"),
                ),
            ],
            |send, _, cx| DevicePreferences::set_send_recordings(send, cx),
        )
        .description(t!("hearing.description"))
        .menu_width(320.)
        .render_with(self.flip_row("voice-hearing", cx), cx)
    }

    fn voice_engine_row(&self, cx: &mut ModelCx<Self>) -> Widget {
        let model = DevicePreferences::model_dictation(cx);
        let option = |value: bool, id: &'static str, label: SmolStr, description| SelectRowOption {
            value,
            id: id.into(),
            label,
            description: Some(description),
            selected: value == model,
        };
        let (system, local) = (t!("engine.system"), t!("engine.model"));
        crate::settings_rows::SelectRow::new(
            "voice-engine",
            t!("engine.title"),
            if model { local.clone() } else { system.clone() },
            vec![
                option(
                    false,
                    "voice-engine-system",
                    system.into(),
                    t!("engine.system_description").into(),
                ),
                option(
                    true,
                    "voice-engine-model",
                    local.into(),
                    t!("engine.model_description").into(),
                ),
            ],
            |model, _, cx| DevicePreferences::set_model_dictation(model, cx),
        )
        .menu_width(280.)
        .render_with(self.flip_row("voice-engine", cx), cx)
    }

    fn speech_model_group(
        &self,
        speech: &ModelSpeech,
        status: SpeechModelStatus,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        let compact = self.window_state.read(cx).compact;
        let size = crate::thread_export::format_size(status.size);
        let description = match status.state {
            SpeechModelState::Absent => t!("model.absent", size = size),
            SpeechModelState::Downloading { done } => t!(
                "model.downloading",
                done = crate::thread_export::format_size(done),
                size = size
            ),
            SpeechModelState::Ready => t!("model.ready", size = size),
            SpeechModelState::Unsupported => t!("model.unsupported"),
        };
        let model = speech.model.clone();
        let action = match status.state {
            SpeechModelState::Absent => Some(
                Button::new("speech-model-download")
                    .primary_sm()
                    .label(if status.error.is_some() {
                        t!("model.retry")
                    } else {
                        t!("model.download")
                    })
                    .on_activate(move |_, _, _| model.download()),
            ),
            SpeechModelState::Downloading { .. } => Some(
                Button::new("speech-model-cancel")
                    .outline_sm()
                    .label(t!("model.cancel"))
                    .on_activate(move |_, _, _| model.cancel_download()),
            ),
            SpeechModelState::Ready => Some(
                Button::new("speech-model-delete")
                    .danger()
                    .outline_sm()
                    .label(t!("model.delete"))
                    .on_activate(move |_, _, _| model.delete()),
            ),
            SpeechModelState::Unsupported => None,
        };
        let row = self.flip_row("speech-model", cx);
        let labels = crate::settings_rows::row_labels(
            t!("model.name"),
            Some(description.into()),
            None,
            row.compact(),
            cx,
        );
        let layout = row
            .row(
                labels,
                action.map_or_else(|| block().widget(), IntoWidget::widget),
                cx,
            )
            .dbg("settings-speech-model-row");
        let progress = match status.state {
            SpeechModelState::Downloading { done } => {
                Some(100. * done as f32 / status.size.max(1) as f32)
            }
            _ => None,
        };
        let progress =
            crate::motion::shown("speech-model-progress", progress, window, cx).map(|shown| {
                shown.fold(
                    block()
                        .pad_x(crate::material::CARD_INSET)
                        .pad_bottom(10.)
                        .child(
                            Progress::new("speech-model-progress")
                                .small()
                                .value(shown.value),
                        ),
                )
            });
        let error =
            crate::motion::shown("speech-model-error", status.error, window, cx).map(|shown| {
                shown.fold(
                    block()
                        .pad_x(crate::material::CARD_INSET)
                        .pad_bottom(10.)
                        .text_secondary(compact, cx)
                        .ink(cx.theme().danger_foreground)
                        .child(t!("model.failed", error = shown.value.clone())),
                )
            });
        let card = kids!(
            crate::material::group(cx),
            row.render(layout),
            ..progress,
            ..error
        );
        let place = if cx.is_browser() {
            let machine = crate::machines::host_title(&self.store, cx);
            t!("on_machine", machine = machine)
        } else {
            t!("here")
        };
        let insecure = speech.recognizer.availability("en-US") == Err(Unavailable::InsecurePage);
        kids!(
            vstack(),
            crate::material::group_caption(t!("model_section"), cx),
            card,
            crate::settings_rows::footnote(place, compact, cx),
            if insecure => crate::settings_rows::footnote(t!("insecure"), compact, cx),
            kids!(
                hstack()
                    .flex_wrap()
                    .items_center()
                    .gap(4.0)
                    .pad_left(crate::material::CARD_INSET)
                    .pad_top(cx.theme().tokens.spacing.sm)
                    .text_secondary(compact, cx),
                fade_text(t!("model.attribution")),
                crate::settings_rows::external_link(
                    "speech-model-license",
                    t!("model.license").into(),
                    LICENSE.into(),
                )
            )
        )
    }
}
