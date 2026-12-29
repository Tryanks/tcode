use super::*;
use crate::widgets::progress::Progress;
use tcode_client::speech::{LANGUAGES, ModelSpeech, Unavailable};
use tcode_protocol::{SpeechChoice, SpeechModelKind, SpeechModelState, SpeechModelStatus};

crate::tr_scope!("settings.voice.");

const SENSE_VOICE_LICENSE: &str = "https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE";
const TINYASR_LICENSE: &str = "https://huggingface.co/TelegramMessenger/TinyASR/blob/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/LICENSE";

fn language_name(code: &str) -> &str {
    LANGUAGES
        .iter()
        .find(|(known, _)| *known == code)
        .map_or(code, |(_, name)| name)
}

pub(crate) fn model_name(status: &SpeechModelStatus) -> String {
    match &status.choice {
        Some(choice) if choice.model == SpeechModelKind::TinyAsr => {
            ts!(
                "model.tinyasr_in",
                language = language_name(&choice.language)
            )
        }
        _ => ts!("model.name"),
    }
}

impl SettingsPage {
    pub(super) fn render_voice(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let hearing = self.records_voice.then(|| {
            crate::settings_rows::settings_group(
                t!("hearing_section"),
                vec![self.hearing_row(cx)],
                cx,
            )
        });
        let Some(speech) = self.speech.clone() else {
            return kids!(v_flex(), ..hearing);
        };
        let uses_model = cfg!(not(target_os = "macos")) || DevicePreferences::model_dictation(cx);
        let engine = cfg!(target_os = "macos").then(|| {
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
            .map(|status| self.speech_model_group(&speech, status, uses_model, window, cx));
        kids!(
            v_flex().gap(crate::material::section_gap(cx)),
            ..hearing,
            ..engine,
            ..model
        )
    }

    fn hearing_row(&self, cx: &mut Context<Self>) -> AnyElement {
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

    fn voice_engine_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let model = DevicePreferences::model_dictation(cx);
        let option =
            |value: bool, id: &'static str, label: SharedString, description| SelectRowOption {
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
        uses_model: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let compact = self.window_state.read(cx).compact;
        let size = crate::thread_export::format_size(status.size);
        let tinyasr = status
            .choice
            .as_ref()
            .filter(|choice| choice.model == SpeechModelKind::TinyAsr);
        let description = match status.state {
            SpeechModelState::Absent => match tinyasr {
                Some(choice) => t!(
                    "model.tinyasr_absent",
                    language = language_name(&choice.language),
                    size = size
                ),
                None => t!("model.absent", size = size),
            },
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
                    .on_click(move |_, _, _| model.download()),
            ),
            SpeechModelState::Downloading { .. } => Some(
                Button::new("speech-model-cancel")
                    .outline_sm()
                    .label(t!("model.cancel"))
                    .on_click(move |_, _, _| model.cancel_download()),
            ),
            SpeechModelState::Ready => Some(
                Button::new("speech-model-delete")
                    .danger()
                    .outline_sm()
                    .label(t!("model.delete"))
                    .on_click(move |_, _, _| model.delete()),
            ),
            SpeechModelState::Unsupported => None,
        };
        let row = self.flip_row("speech-model", cx);
        let labels = crate::settings_rows::row_labels(
            model_name(&status),
            Some(description.into()),
            None,
            row.compact(),
            cx,
        );
        let layout = row
            .row(
                labels,
                action.map_or_else(|| div().into_any_element(), IntoElement::into_any_element),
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
                    div().px(px(crate::material::CARD_INSET)).pb(px(10.)).child(
                        Progress::new("speech-model-progress")
                            .small()
                            .value(shown.value),
                    ),
                )
            });
        let error =
            crate::motion::shown("speech-model-error", status.error, window, cx).map(|shown| {
                shown.fold(
                    div()
                        .px(px(crate::material::CARD_INSET))
                        .pb(px(10.))
                        .text_secondary(compact, cx)
                        .text_color(cx.theme().danger_foreground)
                        .child(t!("model.failed", error = shown.value.clone())),
                )
            });
        let choices = status
            .choice
            .as_ref()
            .filter(|_| uses_model)
            .map(|choice| self.speech_choice_rows(speech, choice, cx))
            .unwrap_or_default();
        let card = kids!(
            crate::material::group(cx),
            ..choices,
            row.render(layout),
            ..progress,
            ..error
        );
        let (attribution, license) = match tinyasr {
            Some(_) => (t!("model.tinyasr_attribution"), TINYASR_LICENSE),
            None => (t!("model.attribution"), SENSE_VOICE_LICENSE),
        };
        let place = if cfg!(target_family = "wasm") {
            let machine = crate::machines::host_title(&self.store, cx);
            t!("on_machine", machine = machine)
        } else {
            t!("here")
        };
        let insecure = speech.recognizer.availability("en-US") == Err(Unavailable::InsecurePage);
        kids!(
            v_flex(),
            crate::material::group_caption(t!("model_section"), cx),
            card,
            crate::settings_rows::footnote(place, compact, cx),
            if insecure => crate::settings_rows::footnote(t!("insecure"), compact, cx),
            kids!(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .pl(px(crate::material::CARD_INSET))
                    .pt(cx.theme().tokens.spacing.sm)
                    .text_secondary(compact, cx),
                fade_text(attribution),
                crate::settings_rows::external_link(
                    "speech-model-license",
                    t!("model.license").into(),
                    license.into(),
                )
            )
        )
    }

    fn speech_choice_rows(
        &self,
        speech: &ModelSpeech,
        choice: &SpeechChoice,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let name = |model: SpeechModelKind| match model {
            SpeechModelKind::TinyAsr => t!("model.tinyasr_name"),
            SpeechModelKind::SenseVoiceSmall => t!("model.name"),
        };
        if choice.models.len() > 1 {
            let options = choice
                .models
                .iter()
                .map(|&model| SelectRowOption {
                    value: model,
                    id: match model {
                        SpeechModelKind::TinyAsr => "speech-model-tinyasr",
                        SpeechModelKind::SenseVoiceSmall => "speech-model-sense-voice",
                    }
                    .into(),
                    label: name(model).into(),
                    description: Some(
                        match model {
                            SpeechModelKind::TinyAsr => {
                                t!("model.tinyasr_description", count = LANGUAGES.len())
                            }
                            SpeechModelKind::SenseVoiceSmall => t!("model.sense_voice_description"),
                        }
                        .into(),
                    ),
                    selected: model == choice.model,
                })
                .collect();
            let (model, language) = (speech.model.clone(), choice.language.clone());
            rows.push(
                crate::settings_rows::SelectRow::new(
                    "speech-model-choice",
                    t!("model.choice"),
                    name(choice.model),
                    options,
                    move |chosen, _, _| model.choose(chosen, &language),
                )
                .menu_width(300.)
                .render_with(self.flip_row("speech-model-choice", cx), cx),
            );
        }
        if choice.model == SpeechModelKind::TinyAsr {
            let options = LANGUAGES
                .iter()
                .map(|&(code, label)| SelectRowOption {
                    value: code,
                    id: ss!("speech-language-{code}"),
                    label: label.into(),
                    description: None,
                    selected: code == choice.language,
                })
                .collect();
            let model = speech.model.clone();
            let row = crate::settings_rows::SelectRow::new(
                "speech-language",
                t!("model.language"),
                language_name(&choice.language).to_owned(),
                options,
                move |language, _, _| model.choose(SpeechModelKind::TinyAsr, language),
            )
            .render_with(self.flip_row("speech-language", cx), cx);
            rows.push(row);
        }
        rows
    }
}
