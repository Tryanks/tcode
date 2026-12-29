use crate::ui_prelude::*;
use std::path::PathBuf;

use gpui::{Div, ObjectFit, Role, StyledImage as _, img};
use gpui_base::StyledExt as _;

use crate::chat::components::visualize::{self, FileRead, Shown, Visual};
use crate::material::{StatusTone, accessible_clickable, event_card};
use crate::store::images::HostImages;
use crate::widgets::copy::copy_button;
use crate::widgets::menu::{ContextMenuExt as _, CopyText};

use super::{
    directive::{Directive, FileCitation, GitStep, Place, Writing},
    link_target::LinkTarget,
    state::MarkdownState,
};

crate::i18n::tr_scope!("markdown.directive.");

const CARD_MAX_WIDTH: f32 = 440.;
const THUMBNAIL: f32 = 32.;
const LINE_ICON: f32 = 14.;

fn extension(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default()
}

fn is_image(path: &str) -> bool {
    matches!(
        extension(path).as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff"
    )
}

fn icon_for(path: &str) -> IconName {
    match extension(path).as_str() {
        "xlsx" | "xls" | "csv" | "tsv" | "ods" => IconName::FileSpreadsheet,
        "pptx" | "ppt" | "key" | "odp" => IconName::Presentation,
        "pdf" | "docx" | "doc" | "md" | "txt" | "rtf" | "odt" => IconName::FileText,
        _ if is_image(path) => IconName::Image,
        _ => IconName::File,
    }
}

impl Place {
    fn label(&self) -> String {
        match self {
            Self::Lines { start, end } => match end.as_ref().filter(|end| *end != start) {
                Some(end) => format!("{start}–{end}"),
                None => start.clone(),
            },
            Self::Cells(cells) => cells.clone(),
            Self::Slide(number) => ts!("slide", number = number),
            Self::Page(number) => ts!("page", number = number),
        }
    }
}

impl FileCitation {
    fn label(&self) -> String {
        match &self.place {
            Some(place @ Place::Lines { .. }) => format!("{}:{}", self.name(), place.label()),
            Some(place) => format!("{} · {}", self.name(), place.label()),
            None => self.name().to_owned(),
        }
    }

    fn detail(&self, view: &Entity<MarkdownState>, cx: &App) -> String {
        let relative = view.read(cx).base_dir().map_or_else(
            || self.path.clone(),
            |base| crate::workspace_walk::relativize_to_workspace(&self.path, base),
        );
        let folder = relative
            .rfind(['/', '\\'])
            .map(|at| relative[..at].to_owned())
            .filter(|folder| !folder.is_empty());
        let kind = Some(extension(&self.path).to_uppercase()).filter(|kind| !kind.is_empty());
        kind.into_iter()
            .chain(self.place.as_ref().map(Place::label))
            .chain(folder)
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

fn open_path(view: &Entity<MarkdownState>, path: &str, window: &mut Window, cx: &mut App) {
    let state = view.read(cx);
    let host = state.image_host;
    match state.marked_file(path, cx) {
        Some(file) => crate::host_file::open_attachment(host, &file, window, cx),
        None => cx.open_url(path),
    }
}

pub(super) fn chip(
    ix: usize,
    view: &Entity<MarkdownState>,
    directive: &Directive,
    cx: &App,
) -> AnyElement {
    let (icon, label, target) = match directive {
        Directive::File(file) => (
            icon_for(&file.path),
            file.label(),
            (!file.live).then(|| file.path.clone()),
        ),
        Directive::Annotation { index } => (
            IconName::MessageSquareMore,
            ts!("annotation", index = index),
            None,
        ),
        Directive::Resource { label, target } => (IconName::Link, label.clone(), target.clone()),
        _ => unreachable!("only these are written inside a line"),
    };
    chip_frame(("markdown-directive", ix), icon, label, target, view, cx)
}

fn chip_frame(
    id: impl Into<ElementId>,
    icon: IconName,
    label: String,
    target: Option<String>,
    view: &Entity<MarkdownState>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let accent = theme.accent;
    let frame = |el: Div| {
        el.flex_none()
            .items_center()
            .gap_1()
            .px(px(6.))
            .max_w(px(crate::mention_chip::MAX_WIDTH))
            .overflow_hidden()
            .rounded(crate::material::radius_chip(cx))
            .bg(theme.foreground.opacity(0.06))
            .text_color(theme.foreground)
    };
    let icon = Icon::new(icon).small().text_color(theme.muted_foreground);
    let text = div().clip_min().child(fade_text(label.clone()));
    let Some(target) = target else {
        return kids!(frame(h_flex()), icon, text).into_any_element();
    };
    let (menu_view, menu_path) = (view.clone(), target.clone());
    let (view, tooltip) = (view.clone(), target.clone());
    kids!(
        accessible_clickable(frame(h_flex()), id, Role::Link, label, cx)
            .cursor_pointer()
            .hover(move |chip| chip.bg(accent)),
        icon,
        text
    )
    .with_text_tooltip(tooltip)
    .on_click(move |_, window, cx| {
        cx.stop_propagation();
        open_path(&view, &target, window, cx);
    })
    .context_menu(move |menu, _, cx| target_items(menu, menu_view.read(cx), &menu_path, cx))
    .into_any_element()
}

fn target_items(
    menu: crate::widgets::menu::PopupMenu,
    view: &MarkdownState,
    path: &str,
    cx: &App,
) -> crate::widgets::menu::PopupMenu {
    match view.marked_file(path, cx) {
        Some(file) => menu.path_items(&file.to_string_lossy(), view.base_dir()),
        None => menu.menu(
            tr_s!("markdown.link_copy_address"),
            CopyText(path.to_owned()),
        ),
    }
}

struct Tile<'a> {
    key: String,
    icon: IconName,
    title: String,
    detail: String,
    path: &'a str,
    opens: bool,
}

fn tile_card(tile: Tile<'_>, view: &Entity<MarkdownState>, cx: &mut App) -> AnyElement {
    let Tile {
        key,
        icon,
        title,
        detail,
        path,
        opens,
    } = tile;
    let picture = is_image(path).then(|| {
        let source = view.read(cx).image_source(&path.to_owned().into());
        div().flex_none().size(px(THUMBNAIL)).child(
            img(source)
                .size(px(THUMBNAIL))
                .rounded(crate::material::radius_chip(cx))
                .object_fit(ObjectFit::Cover)
                .with_fallback(crate::image_viewer::unpreviewed(true, false, cx)),
        )
    });
    let picture = picture.unwrap_or_else(|| event_card::icon_tile(icon, cx));
    let detail = Some(detail)
        .filter(|detail| !detail.is_empty())
        .map(SharedString::from);
    let header = kids!(
        event_card::header(false, cx),
        picture,
        event_card::header_text(title.clone(), detail, cx)
    );
    let card = event_card::event_card(cx).max_w(px(CARD_MAX_WIDTH));
    if !opens {
        return kids!(card, header).into_any_element();
    }
    let remote = HostImages::link(view.read(cx).image_host, cx).is_some_and(|l| l.is_remote());
    let glyph = if remote && !path.contains("://") {
        Icon::empty().path("icons/download.svg")
    } else {
        Icon::new(IconName::ExternalLink)
    };
    let header = header.child(
        glyph
            .size(px(LINE_ICON))
            .flex_none()
            .text_color(cx.theme().muted_foreground),
    );
    let hovered = cx.theme().foreground.opacity(0.06);
    let (menu_view, menu_path) = (view.clone(), path.to_owned());
    let (view, target) = (view.clone(), path.to_owned());
    kids!(
        accessible_clickable(card, ss!("directive-{key}"), Role::Button, title, cx)
            .dbg(format!("directive-{key}"))
            .cursor_pointer()
            .hover(move |card| card.bg(hovered)),
        header
    )
    .with_text_tooltip(path.to_owned())
    .on_click(move |_, window, cx| {
        cx.stop_propagation();
        open_path(&view, &target, window, cx);
    })
    .context_menu(move |menu, _, cx| target_items(menu, menu_view.read(cx), &menu_path, cx))
    .into_any_element()
}

fn quiet_line(icon: IconName, content: AnyElement, cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .w_full()
        .gap_2()
        .items_center()
        .text_secondary(false, cx)
        .child(
            Icon::new(icon)
                .size(px(LINE_ICON))
                .flex_none()
                .text_color(theme.muted_foreground),
        )
        .child(div().flex_1().min_w_0().child(content))
}

fn priority_chip(priority: u8, cx: &App) -> Div {
    let label = format!("P{priority}");
    match priority {
        0 => crate::material::status_chip(StatusTone::Danger, label, cx),
        1 => crate::material::status_chip(StatusTone::Warning, label, cx),
        2 => crate::material::status_chip(StatusTone::Info, label, cx),
        _ => crate::material::quiet_status_chip(label, cx),
    }
}

fn text_card(cx: &App) -> Div {
    event_card::comment_card(cx)
        .gap(px(8.))
        .text_token(&cx.theme().tokens.typography.sm)
}

fn stacked(children: Vec<AnyElement>) -> Div {
    v_flex().full_min().gap(px(6.)).children(children)
}

fn git_line(step: GitStep, branch: Option<&str>) -> (IconName, String) {
    match (step, branch) {
        (GitStep::Stage, _) => (IconName::Plus, ts!("git_stage")),
        (GitStep::Commit, _) => (IconName::Check, ts!("git_commit")),
        (GitStep::CreateBranch, Some(branch)) => (
            IconName::GitBranch,
            ts!("git_branch_named", branch = branch),
        ),
        (GitStep::CreateBranch, None) => (IconName::GitBranch, ts!("git_branch")),
        (GitStep::Push, Some(branch)) => {
            (IconName::ArrowUp, ts!("git_push_named", branch = branch))
        }
        (GitStep::Push, None) => (IconName::ArrowUp, ts!("git_push")),
        (GitStep::CreatePullRequest, _) => (IconName::GitPullRequest, ts!("git_pull_request")),
    }
}

fn writing_card(
    writing: &Writing,
    path: &str,
    children: Vec<AnyElement>,
    view: &Entity<MarkdownState>,
    window: &Window,
    cx: &mut App,
) -> Div {
    let copied = view.read(cx).copied.is(path);
    let compact = crate::window_seam::window_is_compact(window, cx);
    let motion = view.read(cx).motion();
    let copy = {
        let (view, path, text) = (view.clone(), path.to_owned(), writing.text.clone());
        copy_button(
            &format!("writing-{path}"),
            copied,
            compact,
            move |_, _, cx| {
                cx.stop_propagation();
                view.update(cx, |state, cx| {
                    state.copy_code(path.clone(), text.clone(), cx)
                });
            },
            cx,
        )
        .motion(&motion)
    };
    let people = [
        writing.to.as_ref().map(|name| ts!("to", name = name)),
        writing.cc.as_ref().map(|name| ts!("cc", name = name)),
        writing.bcc.as_ref().map(|name| ts!("bcc", name = name)),
    ];
    let muted = cx.theme().muted_foreground;
    let heading = writing.heading.clone().unwrap_or_else(|| ts!("draft"));
    kids!(
        text_card(cx),
        kids!(
            event_card::comment_header(cx),
            Icon::new(IconName::Pencil)
                .size(px(LINE_ICON))
                .flex_none()
                .text_color(muted),
            div().grow_clip().font_medium().child(fade_text(heading)),
            copy
        ),
        ..people.into_iter().flatten().map(|line| {
            div()
                .full_min()
                .text_xs_tok(cx)
                .text_color(muted)
                .child(fade_text(line))
        }),
        stacked(children)
    )
}

fn page_card(
    path: Option<&str>,
    title: Option<&str>,
    key: &str,
    view: &Entity<MarkdownState>,
    cx: &mut App,
) -> AnyElement {
    let title = title.map_or_else(|| ts!("visualization"), str::to_owned);
    let Some(path) = path else {
        return quiet_line(IconName::ChartPie, fade_text(title).into_any_element(), cx)
            .into_any_element();
    };
    view.update(cx, |state, cx| state.read_page(path, cx));
    let shown = match view.read(cx).pages.get(path) {
        None => Shown::Building,
        Some(page) => match &page.file {
            None | Some(FileRead::Reading { .. }) => Shown::Building,
            Some(FileRead::Failed(why)) => Shown::Unreadable(why.message(path)),
            Some(FileRead::Read) => Shown::Page {
                state: page.state.clone(),
                html: page.html.clone(),
                title,
            },
        },
    };
    visualize::visualization(key, shown, None, cx)
}

pub(super) fn block(
    directive: &Directive,
    path: &str,
    children: Vec<AnyElement>,
    view: &Entity<MarkdownState>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let key = format!("{}-{path}", view.entity_id());
    match directive {
        Directive::File(file) => tile_card(
            Tile {
                key: path.to_owned(),
                icon: icon_for(&file.path),
                title: file.name().to_owned(),
                detail: file.detail(view, cx),
                path: &file.path,
                opens: !file.live,
            },
            view,
            cx,
        ),
        Directive::Template {
            name,
            kind,
            directory,
        } => tile_card(
            Tile {
                key: path.to_owned(),
                icon: IconName::LayoutDashboard,
                title: name.clone(),
                detail: match kind {
                    Some(kind) => format!("{} · {kind}", ts!("template")),
                    None => ts!("template"),
                },
                path: directory,
                opens: true,
            },
            view,
            cx,
        ),
        Directive::Completed => {
            quiet_line(IconName::Check, stacked(children).into_any_element(), cx).into_any_element()
        }
        Directive::Comment { priority, file } => kids!(
            text_card(cx),
            kids!(
                event_card::comment_header(cx),
                ..priority.map(|priority| priority_chip(priority, cx)),
                chip_frame(
                    ss!("directive-file-{path}"),
                    icon_for(&file.path),
                    file.label(),
                    Some(file.path.clone()),
                    view,
                    cx,
                )
            ),
            stacked(children)
        )
        .into_any_element(),
        Directive::Inbox => kids!(
            text_card(cx),
            h_flex()
                .full_min()
                .items_start()
                .gap(px(10.))
                .child(event_card::icon_tile(IconName::Inbox, cx))
                .child(stacked(children))
        )
        .into_any_element(),
        Directive::Writing(writing) => {
            writing_card(writing, path, children, view, window, cx).into_any_element()
        }
        Directive::Page {
            path: page, title, ..
        } => page_card(page.as_deref(), title.as_deref(), &key, view, cx),
        Directive::Git {
            step,
            cwd,
            branch,
            url,
        } => {
            let (icon, said) = git_line(*step, branch.as_deref());
            let folder = cwd
                .as_deref()
                .and_then(|cwd| cwd.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next());
            let said = match folder {
                Some(folder) => format!("{said} · {folder}"),
                None => said,
            };
            let line = quiet_line(icon, fade_text(said).into_any_element(), cx);
            match url {
                Some(url) => line
                    .child(chip_frame(
                        ss!("directive-link-{path}"),
                        IconName::ExternalLink,
                        url.clone(),
                        Some(url.clone()),
                        view,
                        cx,
                    ))
                    .into_any_element(),
                None => line.into_any_element(),
            }
        }
        Directive::ArchiveThread => quiet_line(
            IconName::Inbox,
            fade_text(ts!("archive_thread")).into_any_element(),
            cx,
        )
        .into_any_element(),
        Directive::Annotation { .. } | Directive::Resource { .. } => {
            unreachable!("these are written inside a line")
        }
    }
}

impl MarkdownState {
    fn marked_file(&self, path: &str, cx: &App) -> Option<PathBuf> {
        match self.resolve_link(path, cx) {
            LinkTarget::Local(file) => Some(file),
            _ if path.contains("://") => None,
            _ => Some(
                self.base_dir()
                    .map_or_else(|| PathBuf::from(path), |base| base.join(path)),
            ),
        }
    }

    fn read_page(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.pages.contains_key(path) {
            return;
        }
        let Some(link) = HostImages::link(self.image_host, cx) else {
            return;
        };
        let file = self
            .marked_file(path, cx)
            .unwrap_or_else(|| PathBuf::from(path));
        let transfer = link.read_original(tcode_protocol::OriginalTarget::File { path: file });
        let key = path.to_owned();
        let read = cx.spawn(async move |this, cx| {
            let read = visualize::read_page(transfer).await;
            let _ = this.update(cx, |state, cx| {
                let Some(page) = state.pages.get_mut(&key) else {
                    return;
                };
                page.file = Some(match read {
                    Ok(html) => {
                        page.set_html(&html, cx);
                        FileRead::Read
                    }
                    Err(why) => FileRead::Failed(why),
                });
                state.remeasure_all(cx);
            });
        });
        let mut page = Visual::new("", cx);
        page.file = Some(FileRead::Reading { _read: read });
        let resized = cx.observe(&page.state, |state, _, cx| state.remeasure_all(cx));
        self.page_resizes.push(resized);
        self.pages.insert(path.to_owned(), page);
    }
}
