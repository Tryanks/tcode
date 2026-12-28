use crate::motion::STEP;
use crate::ui_prelude::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::widgets::menu::{ContextMenuExt as _, PopupMenu};
use gpui::{ClickEvent, ObjectFit, Role, ScrollHandle, StyledImage as _, img};
use std::{cell::Cell, rc::Rc};

use tcode_core::session::SteeringStatus;

use super::super::OpenRewind;
use super::assistant;
use crate::markdown::{MarkdownState, MarkdownView, MenuExtension};
use crate::widgets::copy::{action_button, copy_button};

pub(crate) type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
pub(crate) type SharedClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

const CLAMP_LINES: f32 = 10.;
const FADE_LINES: f32 = 2.;
const HINT: Pixels = px(20.);
pub(crate) type UserMessageArgs<'a> = (
    usize,
    &'a str,
    &'a str,
    &'a Path,
    &'a [String],
    Option<SteeringStatus>,
    bool,
);

pub(crate) struct BubbleData<'a> {
    pub(crate) image_host: crate::store::ImageHost,
    pub(crate) entry_id: &'a str,
    pub(crate) taken: Option<f32>,
    pub(crate) visible: &'a str,
    pub(crate) cwd: &'a Path,
    pub(crate) attachments: &'a [String],
    pub(crate) steering: Option<SteeringStatus>,
    pub(crate) pinned: bool,
    pub(crate) located: bool,
    pub(crate) compact: bool,
    pub(crate) copied: bool,
    pub(crate) expanded: bool,
    pub(crate) markdown: Option<Entity<MarkdownState>>,
    pub(crate) rewind: Option<(RewindMenu, AnyElement)>,
    pub(crate) rewind_failure: Option<AnyElement>,
    pub(crate) tags: Option<AnyElement>,
    pub(crate) hover: crate::motion::ListHover,
    pub(crate) motion: crate::motion::owned::Owned,
}

#[derive(Clone, PartialEq)]
pub(crate) struct RewindMenu {
    pub(crate) key: String,
    pub(crate) turn: usize,
    pub(crate) steer: Option<String>,
    pub(crate) blocked: Option<String>,
    pub(crate) in_progress: bool,
}

fn bubble_menu_items(copy_text: Arc<str>, rewind: Option<RewindMenu>) -> MenuExtension {
    Rc::new(move |menu: PopupMenu, window: &mut Window, cx: &mut App| {
        let menu = if copy_text.trim().is_empty() {
            menu
        } else {
            assistant::message_items(copy_text.clone(), "message.md")(menu, window, cx)
        };
        match &rewind {
            Some(rewind) => menu.separator().menu_with_enable(
                tr_s!("rewind.action_menu"),
                OpenRewind {
                    key: rewind.key.clone(),
                    turn: rewind.turn,
                    steer: rewind.steer.clone(),
                },
                rewind.blocked.is_none() && !rewind.in_progress,
            ),
            None => menu,
        }
    })
}

pub(crate) fn is_image_path(path: &str) -> bool {
    tcode_core::attachments::is_image_attachment(&tcode_core::attachments::mime_from_path(
        std::path::Path::new(path),
    ))
}

pub(crate) fn attachment_strip(
    entry_id: &str,
    attachments: &[String],
    images: Vec<ClickHandler>,
    image_host: crate::store::ImageHost,
    end: bool,
    motion: &crate::motion::owned::Owned,
    cx: &App,
) -> (Option<gpui::Div>, Option<gpui::Div>) {
    let (image_paths, file_paths): (Vec<&String>, Vec<&String>) =
        attachments.iter().partition(|path| is_image_path(path));
    let files = (!file_paths.is_empty()).then(|| {
        h_flex()
            .gap_2()
            .when(end, |strip| strip.justify_end())
            .flex_wrap()
            .children(
                file_paths
                    .into_iter()
                    .enumerate()
                    .map(|(index, path)| file_chip(entry_id, index, path, image_host, cx)),
            )
    });
    let thumbnails = (!image_paths.is_empty()).then(|| {
        h_flex()
            .gap_2()
            .when(end, |strip| strip.justify_end())
            .flex_wrap()
            .children(
                image_paths
                    .into_iter()
                    .zip(images)
                    .enumerate()
                    .map(|(image_index, (path, on_click))| {
                        let menu_path = path.clone();
                        let path = PathBuf::from(path);
                        crate::material::accessible_clickable(
                            div(),
                            ss!("user-image-{entry_id}-{image_index}"),
                            Role::Button,
                            tr_s!("markdown.open_image"),
                            cx,
                        )
                        .size(px(120.))
                        .rounded(crate::material::radius_card(cx))
                        .overflow_hidden()
                        .bg(cx.theme().muted)
                        .cursor_pointer()
                        .child(crate::motion::Sampled::new({
                            let source = crate::store::image_preview(image_host, path, 120., true);
                            let id = ss!("user-image-{entry_id}-{image_index}");
                            let motion = motion.clone();
                            move |window, cx| {
                                let arrived = crate::motion::image_arrival(
                                    crate::motion::Clock::from(&motion),
                                    id,
                                    &source,
                                    STEP,
                                    window,
                                    cx,
                                );
                                img(source)
                                    .id("attachment-image")
                                    .size(px(120.))
                                    .rounded(crate::material::radius_card(cx))
                                    .object_fit(ObjectFit::Cover)
                                    .opacity(arrived)
                                    .with_fallback(crate::image_viewer::unpreviewed(
                                        true, false, cx,
                                    ))
                                    .into_any_element()
                            }
                        }))
                        .on_click(on_click)
                        .context_menu(move |menu, _, cx| {
                            menu.image_items(
                                crate::image_save::SavableImage::file(image_host, &menu_path),
                                menu_path.clone(),
                                cx,
                            )
                            .separator()
                            .path_items(&menu_path, None)
                        })
                        .touch(crate::window_seam::is_mobile(cx))
                    })
                    .collect::<Vec<_>>(),
            )
    });

    (thumbnails, files)
}

fn file_chip(
    entry_id: &str,
    index: usize,
    path: &str,
    image_host: crate::store::ImageHost,
    cx: &App,
) -> impl gpui::IntoElement {
    use crate::sizing::Sizable as _;
    use crate::widgets::button::ButtonVariants as _;
    use crate::widgets::menu::ContextMenuExt as _;
    let menu_path = path.to_owned();
    let path = std::path::Path::new(path);
    let open = path.to_owned();
    let name = path.file_name().map_or_else(
        || path.to_string_lossy().into_owned(),
        |name| name.to_string_lossy().into_owned(),
    );
    let folder = path
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned())
        .filter(|parent| !parent.is_empty());
    let mut chip = crate::widgets::Button::new(ss!("user-file-{entry_id}-{index}"))
        .secondary()
        .small()
        .chip()
        .dbg(format!("user-file-{index}"))
        .aria_label(name.clone())
        .max_w(px(420.))
        .overflow_hidden()
        .tooltip(menu_path.clone())
        .icon(
            if tcode_core::attachments::mime_from_path(path).starts_with("audio/") {
                IconName::Mic
            } else {
                IconName::File
            },
        )
        .child(
            div()
                .flex_none()
                .max_w(px(220.))
                .overflow_hidden()
                .text_meta_mono(false, cx)
                .child(fade_text(name)),
        );
    if let Some(folder) = folder {
        chip = chip.child(
            div()
                .clip_min()
                .text_meta_mono(false, cx)
                .muted_fg(cx)
                .child(fade_text(folder)),
        );
    }
    chip.on_click(move |_, window, cx| {
        crate::host_file::open_attachment(image_host, &open, window, cx);
    })
    .context_menu(move |menu, _, _| menu.path_items(&menu_path, None))
    .touch(crate::window_seam::is_mobile(cx))
}

pub(crate) struct BubbleHandlers {
    pub(crate) copy: ClickHandler,
    pub(crate) images: Vec<ClickHandler>,
    pub(crate) toggle_expanded: SharedClickHandler,
}

#[derive(Clone, Default)]
struct Natural(Rc<Cell<Pixels>>);

fn clamped(
    id: SharedString,
    content: AnyElement,
    natural: Natural,
    limit: Pixels,
    reach: Pixels,
    open: f32,
) -> AnyElement {
    let clip = ScrollHandle::new();
    let held = (open < 1.).then(|| limit + (natural.0.get() - limit).max(px(0.)) * open);
    let fade = crate::markdown::FadeOut {
        clip: clip.clone(),
        reach,
        inset: HINT * (1. - open),
        strength: 1. - open,
    };
    let body = div()
        .id(id)
        .track_scroll(&clip)
        .when_some(held, |body, held| body.max_h(held))
        .overflow_hidden()
        .child(content)
        .into_any_element();
    crate::motion::wrap_prepaint(None, body, move |_, _, body, window, cx| {
        let body = body.as_mut().expect("child");
        crate::markdown::fading(Some(fade.clone()), || body.prepaint(window, cx));
        let measured = clip.bounds().size.height + clip.max_offset().y;
        if (natural.0.replace(measured) > limit) != (measured > limit) {
            window.refresh();
        }
    })
}

pub(crate) fn rewind_button(
    menu: &RewindMenu,
    compact: bool,
    motion: &crate::motion::owned::Owned,
    cx: &App,
) -> crate::widgets::Button {
    let key = menu.key.clone();
    action_button(
        ss!("rewind-{key}"),
        IconName::Undo,
        menu.blocked
            .clone()
            .unwrap_or_else(|| tr_s!("rewind.action")),
        cx,
    )
    .disabled(menu.blocked.is_some())
    .touch_in_row(compact)
    .motion(motion)
    .dbg(format!("rewind-{key}"))
}

pub(crate) fn rewind_in_progress(key: &str, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let selector = format!("rewind-in-progress-{key}");
    kids!(
        h_flex()
            .gap_1()
            .px_1()
            .items_center()
            .dbg(selector)
            .text_xs_tok(cx)
            .text_color(muted),
        crate::widgets::Spinner::new().xsmall().color(muted),
        fade_text(tr!("rewind.in_progress"))
    )
    .into_any_element()
}

pub(crate) fn bubble_width_of(
    text: &str,
    written: &str,
    font_size: Pixels,
    window: &Window,
) -> Pixels {
    let text_style = window.text_style();
    let written = tcode_core::quote::fold(written, &mut Default::default());
    let mut chips = written.lines().map(|line| {
        tcode_core::mention::mentions(line).len() + tcode_core::quote::quotes(line).len()
    });
    text.lines().fold(px(0.), |width, line| {
        let run = text_style.to_run(line.len());
        let beside = px(crate::mention_chip::BESIDE_THE_LABEL * chips.next().unwrap_or(0) as f32);
        width.max(
            window
                .text_system()
                .layout_line(line, font_size, &[run], None)
                .width
                + beside,
        )
    })
}

pub(crate) fn user_bubble(
    data: BubbleData<'_>,
    handlers: BubbleHandlers,
    window: &mut Window,
    cx: &App,
) -> AnyElement {
    let BubbleData {
        image_host,
        entry_id,
        taken,
        visible,
        cwd,
        attachments,
        steering,
        pinned,
        located,
        compact,
        copied,
        expanded,
        markdown,
        rewind,
        rewind_failure,
        tags,
        hover,
        motion,
    } = data;
    let (offered, mut rewind) = rewind.unzip();
    let BubbleHandlers {
        copy,
        images,
        toggle_expanded,
    } = handlers;
    let menu_items = bubble_menu_items(Arc::from(visible), offered.clone());
    let prose = crate::typography::chat_prose(cx);
    let (padding_y, padding_x) = crate::material::user_bubble_padding(compact);
    let measured = markdown
        .as_ref()
        .map(|markdown| markdown.read(cx).rendered_text());
    let text_width = bubble_width_of(
        measured.as_deref().unwrap_or(visible),
        visible,
        prose.size,
        window,
    );

    let natural = motion.keep::<Natural>(format!("user-natural-{entry_id}"));
    let limit = prose.line_height * CLAMP_LINES;
    let reach = prose.line_height * FADE_LINES;
    let long = natural.0.get() > limit;
    let collapse = (long && expanded).then(|| {
        let toggle = toggle_expanded.clone();
        action_button(
            ss!("collapse-user-{entry_id}"),
            IconName::ChevronsDownUp,
            tr_s!("chat.message_collapse"),
            cx,
        )
        .touch_in_row(compact)
        .motion(&motion)
        .dbg(format!("collapse-user-{entry_id}"))
        .on_click(move |event, window, cx| toggle(event, window, cx))
    });
    let expand = (long && !expanded).then(|| {
        crate::material::accessible_clickable(
            div(),
            ss!("expand-user-{entry_id}"),
            Role::Button,
            tr_s!("chat.message_expand"),
            cx,
        )
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(reach + HINT + padding_y)
        .rounded_b(crate::material::radius_user_bubble())
        .cursor_pointer()
        .flex()
        .flex_col()
        .justify_end()
        .child(kids!(
            h_flex()
                .h(HINT + padding_y)
                .px(padding_x)
                .gap_1()
                .items_center()
                .text_xs_tok(cx)
                .muted_fg(cx),
            tr!("chat.message_expand"),
            Icon::new(IconName::ChevronDown).size_3()
        ))
        .dbg(format!("expand-user-{entry_id}"))
        .on_click(move |event, window, cx| toggle_expanded(event, window, cx))
    });

    let hover_key = ss!("user-{entry_id}");
    let reveals = !pinned && !compact;
    let reveal = if reveals {
        hover.reveal(&hover_key, window, cx)
    } else {
        1.
    };
    let copy = (!visible.trim().is_empty()).then(|| {
        let selector = format!("copy-user:{entry_id}");
        copy_button(&format!("user:{entry_id}"), copied, compact, copy, cx)
            .touch_in_row(compact)
            .motion(&motion)
            .dbg(selector)
            .context_menu(clone_move!(menu_items => move |menu, window, cx| {
                menu_items(menu, window, cx)
            }))
            .touch(crate::window_seam::is_mobile(cx))
    });
    let rewind_id = ss!("rewind-fold-{entry_id}");
    let actions = crate::motion::Sampled::new(clone_move!(motion => move |window, cx| {
        let gap = px(2.);
        let rewind = motion.shown(rewind_id, offered, window, cx).map(|shown| {
            let button = match rewind.take() {
                Some(button) if !shown.leaving() => button,
                _ => rewind_button(&shown.value, compact, &motion, cx).into_any_element(),
            };
            shown.fold_across_gap(gap, button)
        });
        kids!(
            h_flex().gap(gap).items_center().justify_end(),
            ..collapse,
            ..copy,
            ..rewind
        )
        .into_any_element()
    }));

    let (thumbnails, files) =
        attachment_strip(entry_id, attachments, images, image_host, true, &motion, cx);

    let content = markdown.map_or_else(
        || div().child(visible.to_string()).into_any_element(),
        |markdown| {
            MarkdownView::new(&markdown)
                .selectable(true)
                .compact_headings(true)
                .image_host(image_host)
                .base_dir(cwd)
                .menu_extension(menu_items.clone())
                .into_any_element()
        },
    );
    let (open_key, clamp_id) = (ss!("user-open-{entry_id}"), ss!("user-clamp-{entry_id}"));
    let content = crate::motion::Sampled::new(clone_move!(motion => move |window, cx| {
        let open = motion.transition(open_key, if expanded { 1f32 } else { 0. }, window, cx);
        clamped(clamp_id, content, natural, limit, reach, open)
    }));
    let highlight = motion.transition(
        ss!("user-located-{entry_id}"),
        if located { 1f32 } else { 0. },
        window,
        cx,
    );
    let bubble_selector = format!("user-bubble-{entry_id}");
    kids!(v_flex()
    .id(hover_key.clone())
    .when(reveals, |column| column.on_hover(hover.on_hover(hover_key)))
    .dbg(bubble_selector)
    .when(visible.trim().is_empty() && highlight > 0., |row| row.rounded(crate::material::radius_user_bubble()).bg(cx.theme().primary.opacity(0.12 * highlight)))
    .w_full()
    .items_end()
    .gap(px(2.))
    .when_some(steering, |column, steering| {
        let selector = format!("steering-{entry_id}");
        let chip = |label| {
            crate::material::semantic_chip(
                label,
                cx.theme().muted,
                cx.theme().muted_foreground,
                cx,
            )
        };
        let label = match steering {
            SteeringStatus::Pending => tr!("chat.steering"),
            SteeringStatus::Accepted => tr!("chat.steered"),
        };
        column.child(
            div()
                .relative()
                .dbg(selector)
                .child(chip(label).when_some(taken, |chip, taken| chip.opacity(taken)))
                .when_some(taken.filter(|taken| *taken < 1.), |frame, taken| {
                    frame.child(
                        div()
                            .absolute()
                            .top_0()
                            .right_0()
                            .opacity(1. - taken)
                            .child(chip(tr!("chat.steering"))),
                    )
                }),
        )
    }), ..thumbnails, ..files, if !visible.trim().is_empty() => {
            let pending = match (steering, taken) {
                (Some(SteeringStatus::Pending), _) => Some(1.),
                (Some(SteeringStatus::Accepted), Some(taken)) if taken < 1. => Some(1. - taken),
                _ => None,
            };
            div()
                .relative()
                .w((text_width + padding_x * 2.).ceil() + px(3.))
                .flex_none()
                .max_w_3_4()
                .px(padding_x)
                .py(padding_y)
                .rounded(crate::material::radius_user_bubble())
                .bg(crate::theme::mix(crate::material::user_bubble_fill(cx), cx.theme().primary.opacity(0.18), highlight))
                .when_some(pending, |bubble, pending| {
                    bubble
                        .border_1()
                        .border_dashed()
                        .border_color(cx.theme().border.opacity(pending))
                })
                .fg(cx)
                .text_token(&prose)
                .child(content)
                .children(expand)
        }, ..tags, kids!(h_flex()
            .max_w_full()
            .min_w_0()
            .gap_1()
            .items_center()
            .justify_end(), ..rewind_failure, assistant::reserve_action_row(
                actions, reveal, pinned, compact,
            )))
    .context_menu(move |menu, window, cx| menu_items(menu, window, cx))
    .into_any_element()
}
