use crate::ui_prelude::*;
use std::ops::Range;

use agent::ItemStatus;
use gpui::{ClickEvent, Div, HighlightStyle, Role};
use gpui_base::StyledExt as _;

use crate::icon::IconNamed;
use crate::material::StatusTone;
use crate::widgets::menu::{ContextMenuExt as _, CopyText};
use crate::widgets::{BreathingDot, Spinner};

pub(in crate::chat) type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::chat) struct Verb(pub(in crate::chat) &'static str);

impl Verb {
    pub(in crate::chat) fn text(self, status: ItemStatus) -> SharedString {
        let form = match status {
            ItemStatus::InProgress => "running",
            ItemStatus::Completed | ItemStatus::Failed | ItemStatus::Interrupted => "done",
            ItemStatus::Declined => "asked",
        };
        tr_s!(&format!("tools.verb.{}.{form}", self.0)).into()
    }
}

#[derive(Clone, Default)]
pub(in crate::chat) struct Argument {
    pub(in crate::chat) text: String,
    pub(in crate::chat) mono: bool,
    pub(in crate::chat) markers: Vec<Range<usize>>,
    pub(in crate::chat) detail: Option<String>,
    pub(in crate::chat) machine: Option<String>,
}

impl Argument {
    pub(in crate::chat) fn plain(text: impl Into<String>) -> Option<Self> {
        let text = text.into();
        (!text.is_empty()).then(|| Self {
            text,
            ..Self::default()
        })
    }

    pub(in crate::chat) fn mono(text: impl Into<String>) -> Option<Self> {
        Self::plain(text).map(|argument| Self {
            mono: true,
            ..argument
        })
    }

    pub(in crate::chat) fn detail(mut self, detail: Option<String>) -> Self {
        self.detail = detail.filter(|detail| !detail.is_empty());
        self
    }

    pub(in crate::chat) fn machine(mut self, machine: &str) -> Self {
        self.machine = Some(machine.to_owned());
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::chat) enum Chip {
    Count(String),
    Lines { added: u32, deleted: u32 },
    Exit(i32),
    Warning(String),
}

pub(in crate::chat) struct Header {
    pub(in crate::chat) icon: SharedString,
    pub(in crate::chat) verb: Option<Verb>,
    pub(in crate::chat) shimmer: bool,
    pub(in crate::chat) subject: Option<SharedString>,
    pub(in crate::chat) title: Option<SharedString>,
    pub(in crate::chat) argument: Option<Argument>,
    pub(in crate::chat) chips: Vec<Chip>,
    pub(in crate::chat) error: Option<String>,
    pub(in crate::chat) elapsed_ms: Option<u64>,
    pub(in crate::chat) background: bool,
    pub(in crate::chat) undone_when_failed: bool,
    pub(in crate::chat) actions: Vec<AnyElement>,
}

impl Header {
    pub(in crate::chat) fn new(icon: impl IconNamed, verb: Verb) -> Self {
        Self::with_icon(icon.path(), verb)
    }

    pub(in crate::chat) fn with_icon(icon: impl Into<SharedString>, verb: Verb) -> Self {
        Self {
            icon: icon.into(),
            verb: Some(verb),
            shimmer: false,
            subject: None,
            title: None,
            argument: None,
            chips: Vec::new(),
            error: None,
            elapsed_ms: None,
            background: false,
            undone_when_failed: false,
            actions: Vec::new(),
        }
    }

    pub(in crate::chat) fn bare(icon: impl IconNamed) -> Self {
        Self {
            verb: None,
            ..Self::new(icon, Verb("call"))
        }
    }

    crate::builders!(flag => pub(in crate::chat) undone_when_failed, pub(in crate::chat) shimmer);
    crate::builders!(opt_str => pub(in crate::chat) subject);
    crate::builders!(val => pub(in crate::chat) argument(Option<Argument>), pub(in crate::chat) error(Option<String>));

    pub(in crate::chat) fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.verb = None;
        self.title = Some(title.into());
        self
    }

    pub(in crate::chat) fn chip(mut self, chip: Option<Chip>) -> Self {
        self.chips.extend(chip);
        self
    }

    pub(in crate::chat) fn verb_text(&self, status: ItemStatus) -> Option<SharedString> {
        if self.background {
            return Some(tr!("tools.status.background").into());
        }
        let status = if self.undone_when_failed && status == ItemStatus::Failed {
            ItemStatus::Declined
        } else {
            status
        };
        self.verb.map(|verb| verb.text(status))
    }

    pub(in crate::chat) fn label(&self, status: ItemStatus) -> String {
        let mut words: Vec<String> = Vec::new();
        words.extend(self.verb_text(status).map(|verb| verb.to_string()));
        words.extend(self.subject.as_ref().map(|subject| subject.to_string()));
        words.extend(self.title.as_ref().map(|title| title.to_string()));
        words.extend(self.argument.as_ref().map(|argument| argument.text.clone()));
        words.join(" ")
    }
}

pub(in crate::chat) fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

pub(in crate::chat) fn failure_line(
    header: &Header,
    status: ItemStatus,
    output: Option<&str>,
) -> Option<String> {
    if status != ItemStatus::Failed
        || header
            .chips
            .iter()
            .any(|chip| matches!(chip, Chip::Exit(_)))
    {
        return None;
    }
    header.error.clone().or_else(|| output.and_then(first_line))
}

pub(in crate::chat) enum Detail {
    None,
    Shut,
    Fold(crate::motion::Shown<()>, AnyElement, u64),
}

pub(in crate::chat) fn fold(
    motion: &crate::motion::owned::Owned,
    id: &str,
    open: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<crate::motion::Shown<()>> {
    motion.shown(format!("tool-fold-{id}"), open.then_some(()), window, cx)
}

fn glide_body(
    motion: &crate::motion::owned::Owned,
    key: &str,
    shows: u64,
    body: AnyElement,
) -> impl IntoElement {
    let glide = motion.glide_state(format!("tool-body-glide-{key}"));
    crate::motion::SizeGlide::new(&glide, body).on_change(shows)
}

pub(in crate::chat) const OUTPUT_FILE: &str = "output.txt";

pub(in crate::chat) struct WindowSpec {
    pub(in crate::chat) key: String,
    pub(in crate::chat) header: Header,
    pub(in crate::chat) status: ItemStatus,
    pub(in crate::chat) error: Option<String>,
    pub(in crate::chat) elapsed_ms: Option<u64>,
    pub(in crate::chat) compact: bool,
    pub(in crate::chat) copy: Vec<(String, String)>,
    pub(in crate::chat) whole_output: Option<(String, crate::chat::CopyWholeOutput)>,
    pub(in crate::chat) path: Option<(String, std::path::PathBuf)>,
    pub(in crate::chat) hover: crate::motion::ListHover,
    pub(in crate::chat) motion: crate::motion::owned::Owned,
}

pub(in crate::chat) fn elapsed_of(entry: &tcode_core::session::TimelineEntry) -> Option<u64> {
    Some(entry.finished_ts?.saturating_sub(entry.ts?))
}

pub(in crate::chat) fn elapsed(
    header: &Header,
    entry: &tcode_core::session::TimelineEntry,
) -> Option<u64> {
    header.elapsed_ms.or_else(|| elapsed_of(entry))
}

pub(in crate::chat) fn tool_window(
    spec: WindowSpec,
    detail: Detail,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let WindowSpec {
        key,
        header,
        status,
        error,
        elapsed_ms,
        compact,
        copy,
        whole_output,
        path,
        hover,
        motion,
    } = spec;
    let output_label = tr_s!("chat.copy_output");
    let output = copy
        .iter()
        .find(|(label, _)| *label == output_label)
        .map(|(_, text)| text.clone());
    let folds = !matches!(detail, Detail::None);
    let open = match &detail {
        Detail::Fold(shown, ..) => !shown.leaving(),
        Detail::None | Detail::Shut => false,
    };
    let label = header.label(status);
    let radius = crate::material::radius_chip(cx);
    let fill = folds.then(|| hover.layer(format!("activity-row-{key}"), cx.theme().accent, radius));
    let row = header_row(
        &motion, &key, header, status, elapsed_ms, compact, folds, open, fill, cx,
    );
    let row: AnyElement = if folds {
        crate::material::accessible_clickable(
            row,
            ss!("activity-row-{key}"),
            Role::Button,
            label,
            cx,
        )
        .dbg(format!("activity-row-{key}"))
        .aria_expanded(open)
        .rounded(radius)
        .cursor_pointer()
        .on_click(on_toggle)
        .into_any_element()
    } else {
        row.dbg(format!("activity-row-{key}")).into_any_element()
    };

    let body = |body: AnyElement| {
        let key = key.clone();
        crate::material::rail_detail(
            div()
                .full_min()
                .dbg(format!("tool-detail-{key}"))
                .child(body),
            cx,
        )
        .dbg("activity-detail")
        .text_xs_tok(cx)
        .into_any_element()
    };
    let detail = match detail {
        Detail::Fold(shown, content, shows) => {
            Some(shown.fold(div().w_full().pt_1().child(glide_body(
                &motion,
                &key,
                shows,
                body(content),
            ))))
        }
        Detail::None | Detail::Shut => None,
    };
    v_flex()
        .id(ss!("tool-window-{key}"))
        .w_full()
        .child(row)
        .when_some(error.filter(|_| !open), |window, error| {
            window.child(
                div()
                    .w_full()
                    .pt_1()
                    .child(error_line(&key, error, folds, cx)),
            )
        })
        .children(detail)
        .context_menu(move |menu, _, cx| {
            let menu = match &path {
                Some((path, base)) => {
                    let full = base.join(path);
                    menu.path_items(&full.to_string_lossy(), Some(base))
                        .separator()
                }
                None => menu,
            };
            let menu = copy
                .iter()
                .cloned()
                .fold(menu, |menu, (label, text)| menu.menu(label, CopyText(text)));
            let save = tr_s!("chat.save_output");
            match (&whole_output, &output) {
                (Some((label, action)), _) => menu
                    .menu(label.clone(), action.clone())
                    .when(crate::save_file::supported(cx), |menu| {
                        menu.menu(save, crate::chat::SaveWholeOutput(action.item_id.clone()))
                    }),
                (None, Some(output)) => menu.save_text(save, OUTPUT_FILE, output.clone(), cx),
                (None, None) => menu,
            }
        })
        .touch(crate::window_seam::is_mobile(cx))
        .into_any_element()
}

fn error_line(key: &str, error: String, folds: bool, cx: &App) -> impl IntoElement {
    let key = key.to_owned();
    div()
        .full_min()
        .pl(px(30.))
        .overflow_hidden()
        .text_secondary(false, cx)
        .text_color(cx.theme().danger_foreground)
        .mono(cx)
        .dbg(format!("tool-error-{key}"))
        .map(|line| {
            if folds {
                line.child(fade_text(error))
            } else {
                line.child(error)
            }
        })
}

#[allow(clippy::too_many_arguments)]
fn header_row(
    motion: &crate::motion::owned::Owned,
    key: &str,
    header: Header,
    status: ItemStatus,
    elapsed_ms: Option<u64>,
    compact: bool,
    folds: bool,
    open: bool,
    fill: Option<crate::motion::Sampled>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let verb = header.verb_text(status);
    let Header {
        icon,
        shimmer,
        subject,
        title,
        argument,
        chips,
        background,
        actions,
        ..
    } = header;
    let mono = theme.mono_font_family.clone();
    let verb = verb.map(|text| {
        if shimmer && status == ItemStatus::InProgress && !background {
            super::super::components::indicator::shimmer_label(
                ss!("tool-verb-{key}"),
                text.to_string().into(),
                cx,
            )
        } else {
            fade_text(text).into_any_element()
        }
    });
    kids!(
        h_flex()
            .w_full()
            .min_h(px(crate::material::bar_height(
                crate::material::Bar::Section,
                false,
            )))
            .px_1()
            .gap_2()
            .items_center()
            .when(!compact, |row| row.py_0p5())
            .text_body(false, cx)
            .when_some(fill, |row, fill| row.relative().child(fill)),
        status_glyph(motion, key, icon, status, background, cx),
        h_flex()
            .min_w_0()
            .gap_2()
            .overflow_hidden()
            .when_some(verb, |row, verb| {
                row.child(
                    div()
                        .flex_none()
                        .font_medium()
                        .text_color(theme.foreground)
                        .whitespace_nowrap()
                        .child(verb),
                )
            })
            .when_some(subject, |row, subject| {
                row.child(
                    div()
                        .flex_none()
                        .max_w(px(260.))
                        .overflow_hidden()
                        .font_medium()
                        .text_color(theme.foreground)
                        .child(fade_text(subject)),
                )
            })
            .when_some(title, |row, title| {
                let key = key.to_owned();
                row.child(
                    div()
                        .clip_min()
                        .font_medium()
                        .text_color(theme.foreground)
                        .dbg(format!("tool-title-{key}"))
                        .child(fade_text(title)),
                )
            })
            .when_some(argument, |row, argument| {
                let Argument {
                    text,
                    mono: monospace,
                    markers,
                    detail,
                    machine,
                } = argument;
                let machine = machine.map(|id| crate::machines::machine(&id, cx).name);
                let (text, detail) = match machine {
                    Some(name) if text.is_empty() => (name, detail),
                    Some(name) => (
                        text,
                        Some(match detail {
                            Some(detail) => format!("{name} · {detail}"),
                            None => name,
                        }),
                    ),
                    None => (text, detail),
                };
                let faint = HighlightStyle {
                    color: Some(muted.opacity(0.45)),
                    ..Default::default()
                };
                let highlights = markers.into_iter().map(move |range| (range, faint));
                let key = key.to_owned();
                row.child(
                    div()
                        .min_w_0()
                        .text_secondary(false, cx)
                        .when(monospace, |text| text.font_family(mono.clone()))
                        .overflow_hidden()
                        .dbg(format!("tool-argument-{key}"))
                        .child(fade_text(text).with_highlights(highlights)),
                )
                .when_some(detail, |row, detail| {
                    row.child(
                        div()
                            .flex_none()
                            .max_w(px(320.))
                            .text_secondary(false, cx)
                            .text_color(muted.opacity(0.75))
                            .overflow_hidden()
                            .child(fade_text(detail)),
                    )
                })
            }),
        ..chips.into_iter().map(|chip| chip_element(key, chip, cx))
    )
    .when_some(status_chip(key, status, cx), |row, chip| row.child(chip))
    .when_some(
        elapsed_ms.filter(|elapsed| *elapsed >= 100),
        |row, elapsed| {
            let key = key.to_owned();
            row.child(
                div()
                    .flex_none()
                    .text_meta_mono(false, cx)
                    .dbg(format!("tool-elapsed-{key}"))
                    .child(fade_text(super::super::model::format_elapsed(elapsed))),
            )
        },
    )
    .when(!actions.is_empty(), |row| {
        kids!(row, div().grow_min(), ..actions)
    })
    .child_if(folds, || {
        crate::widgets::Chevron::new(ss!("tool-chevron-{key}"), open)
            .owned(motion)
            .text_color(muted)
    })
}

fn chip_element(key: &str, chip: Chip, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let mono = theme.mono_font_family.clone();
    let key = key.to_owned();
    let content: AnyElement = match chip {
        Chip::Count(text) => crate::fade_mono(text, false, cx).into_any_element(),
        Chip::Lines { added, deleted } => kids!(
            h_flex()
                .gap_2()
                .text_token(&theme.tokens.typography.xs)
                .font_family(mono),
            div()
                .text_color(theme.success_foreground)
                .child(format!("+{added}")),
            div()
                .text_color(theme.danger_foreground)
                .child(format!("-{deleted}"))
        )
        .into_any_element(),
        Chip::Exit(code) => crate::material::status_chip(
            StatusTone::Danger,
            tr!("tools.exit_code", code = code),
            cx,
        )
        .font_family(mono)
        .into_any_element(),
        Chip::Warning(text) => {
            crate::material::status_chip(StatusTone::Warning, text, cx).into_any_element()
        }
    };
    div()
        .flex_none()
        .dbg(format!("tool-chip-{key}"))
        .child(content)
        .into_any_element()
}

pub(in crate::chat) fn status_chip(key: &str, status: ItemStatus, cx: &App) -> Option<AnyElement> {
    let chip = match status {
        ItemStatus::Interrupted => crate::material::status_chip(
            StatusTone::Warning,
            tr!("tools.status.interrupted").into_owned(),
            cx,
        ),
        ItemStatus::Declined => {
            crate::material::quiet_status_chip(tr!("tools.status.declined").into_owned(), cx)
        }
        ItemStatus::InProgress | ItemStatus::Completed | ItemStatus::Failed => return None,
    };
    Some(
        chip.dbg(format!("tool-status-chip-{key}"))
            .into_any_element(),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Glyph {
    Running,
    Background,
    Settled { failed: bool },
}

fn status_glyph(
    motion: &crate::motion::owned::Owned,
    key: &str,
    icon: SharedString,
    status: ItemStatus,
    background: bool,
    cx: &App,
) -> AnyElement {
    let glyph = match status {
        ItemStatus::InProgress if background => Glyph::Background,
        ItemStatus::InProgress => Glyph::Running,
        status => Glyph::Settled {
            failed: status == ItemStatus::Failed,
        },
    };
    let id = ss!("tool-status-{key}");
    let motion = motion.clone();
    let primary = cx.theme().primary;
    let muted = cx.theme().muted_foreground;
    let background = cx.theme().background;
    let danger = cx.theme().danger_foreground;
    crate::motion::Sampled::new(move |window, cx| {
        motion.cross_fade_part(id, glyph, window, cx, move |glyph, _, _| match glyph {
            Glyph::Running => Spinner::new().color(primary).into_any_element(),
            Glyph::Background => BreathingDot::new(primary).into_any_element(),
            Glyph::Settled { failed } => {
                let icon = Icon::empty()
                    .path(icon.clone())
                    .text_color(muted)
                    .into_any_element();
                if !failed {
                    return icon;
                }
                kids!(
                    div().relative().flex_none(),
                    icon,
                    div()
                        .absolute()
                        .right(px(-3.))
                        .bottom(px(-3.))
                        .rounded_full()
                        .bg(background)
                        .child(Icon::new(IconName::CircleX).size(px(7.)).text_color(danger))
                )
                .into_any_element()
            }
        })
    })
    .into_any_element()
}

pub(in crate::chat) fn section(label: &str, content: impl IntoElement, cx: &App) -> Div {
    kids!(
        v_flex().full_min().gap_1(),
        div()
            .text_size(px(10.5))
            .font_medium()
            .muted_fg(cx)
            .child(crate::material::tracked_uppercase(label)),
        content
    )
}
