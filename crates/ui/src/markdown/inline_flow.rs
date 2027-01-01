use crate::motion::STEP;
use crate::scene::{ImageFit, fraction};
use crate::ui_prelude::*;
use crate::widgets::tooltip::{Tooltip, tooltip_area};
use fuju::{Role, Size};

use super::{
    inline::Inline,
    menu_target::MenuTarget,
    nodes::{LinkMark, Paragraph},
    selection::RunOrigin,
    state::{MarkdownState, PendingContextTarget},
};

pub(super) fn image_with_actions<E: IntoWidget>(
    ix: usize,
    view: &Model<MarkdownState>,
    (url, link, title): (&std::sync::Arc<str>, Option<&LinkMark>, &str),
    grow_unpreviewed: bool,
    wrap: impl FnOnce(crate::scene::Block, crate::scene::PictureSource, &mut ClientUi) -> E,
    cx: &mut ClientUi,
) -> Widget {
    let source = view.read(cx).image_source(url);
    let opened = view.read(cx).opened_image_source(url);
    let link = link.cloned();
    let has_link = link.is_some();
    let title = title.to_owned();
    let tooltip_title = title.clone();
    let menu_view = view.clone();
    let menu_target = PendingContextTarget::Image {
        url: url.clone(),
        title: title.clone(),
    };
    let view = view.clone();
    let label = if !title.trim().is_empty() {
        title.clone()
    } else if let Some(link) = &link {
        link.url.to_string()
    } else {
        tr_s!("markdown.open_image")
    };
    let role = if has_link { Role::Link } else { Role::Button };
    let image = crate::material::accessible_clickable(
        crate::scene::picture(source.clone()),
        ix,
        role,
        label,
        cx,
    )
    .object_fit(ImageFit::Contain)
    .with_fallback(crate::image_viewer::unpreviewed(grow_unpreviewed, true, cx))
    .pointer()
    .on_activate(move |_, window, cx| {
        cx.stop_propagation();
        if let Some(link) = &link {
            MarkdownState::open_link(&view, &link.url, window, cx);
        } else {
            crate::image_viewer::open(opened.clone(), title.clone(), window, cx);
        }
    });
    let wrapped = MenuTarget::new(wrap(image, source, cx), menu_view, menu_target);
    if has_link {
        tooltip_area(("image-tooltip", ix), wrapped, move |_, _| {
            Tooltip::new(tooltip_title.clone())
        })
        .widget()
    } else {
        wrapped.widget()
    }
}

pub(super) fn mixed(
    paragraph: &Paragraph,
    id: &str,
    view: &Model<MarkdownState>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let mut inline = Inline::new(id.to_owned(), view.clone(), String::new());
    let path = super::selection::render_path(id);
    let mut offset = 0;
    for (index, child) in paragraph.children.iter().enumerate() {
        let start = offset;
        let origin = || RunOrigin::new(path.clone()).offset(start);
        offset += child.text.len();
        let element = if let Some(math) = &child.math {
            let element = super::math::inline(
                math,
                &child.text,
                &format!("{id}-math-{index}"),
                origin(),
                view,
                cx,
            );
            offset = start + child.rendered_text().len();
            element
        } else if let Some(directive) = &child.directive {
            super::directive_view::chip(index, view, directive, cx)
        } else if let Some((url, label)) = super::link_target::mention_for_node(child) {
            mention_chip(index, view, url, label.into(), cx)
        } else if let Some(quote) = super::link_target::quote_for_node(child) {
            quote_chip(index, view, &quote.source, &quote.text, cx)
        } else if let Some(link) = super::image_link::for_node(child) {
            super::image_link::badge(
                index,
                view.clone(),
                link.url.clone(),
                child.text.clone(),
                window,
                cx,
            )
            .widget()
        } else if let Some(image) = &child.image {
            let source = view.read(cx).image_source(&image.url);
            let intrinsic = source
                .resolve(window, cx)
                .and_then(Result::ok)
                .map(|frame| frame.size());
            let target = inline_image_size_for_line(intrinsic, 26.);
            let key = format!("{id}/image/{index}");
            let glide = view.read(cx).glide(&key);
            let size = glide.toward(
                crate::motion::size_key(intrinsic.unwrap_or_default()),
                target,
                cx,
            );
            glide.painted_at(size, window);
            image_with_actions(
                index,
                view,
                (&image.url, image.link.as_ref(), &image.title()),
                false,
                |image, source, cx| {
                    let arrived = crate::motion::image_arrival(
                        crate::motion::Clock::from(&view.read(cx).motion()),
                        key,
                        &source,
                        STEP,
                        window,
                        cx,
                    );
                    image
                        .opacity(arrived)
                        .max_width(fraction(1.))
                        .width(size.width)
                        .height(size.height)
                },
                cx,
            )
        } else {
            if !child.text.is_empty() {
                inline.push_text(child, Some(origin()), cx);
            }
            continue;
        };
        inline.embed(block().fixed().child(element).widget());
    }
    inline.widget()
}

fn inline_image_size_for_line(intrinsic: Option<Size>, line_height: f32) -> Size {
    let height = line_height * 0.75;
    let ratio = intrinsic
        .filter(|size| size.width > 0.0 && size.height > 0.0)
        .map(|size| size.width / size.height)
        .unwrap_or(1.);
    fuju::Size::new((height * ratio).max(1.), height.max(1.))
}

fn quote_chip(
    ix: usize,
    view: &Model<MarkdownState>,
    source: &tcode_core::quote::QuoteSource,
    text: &str,
    cx: &ClientUi,
) -> Widget {
    let opened = super::state::QuoteOpened {
        source: source.clone(),
        text: text.to_string(),
    };
    let view = view.clone();
    crate::quote_chip::chip(("markdown-quote", ix), text, false, cx)
        .dbg("quote-chip")
        .on_activate(move |_, _, cx| {
            cx.stop_propagation();
            view.update(cx, |_, cx| cx.emit(opened.clone()));
        })
        .widget()
}

fn mention_chip(
    ix: usize,
    view: &Model<MarkdownState>,
    url: String,
    label: SmolStr,
    cx: &ClientUi,
) -> Widget {
    use tcode_core::mention::MentionRef;
    let target = MentionRef::parse(&url).unwrap_or_else(|| MentionRef::DecodedPath(url.clone()));
    let base_dir = view.read(cx).base_dir().map(std::path::Path::to_path_buf);
    let conversation = view.read(cx).conversation(cx);
    let chip = crate::mention_chip::chip(
        ("markdown-mention", ix),
        label.clone(),
        &target,
        conversation.as_ref(),
        false,
        cx,
    )
    .dbg("markdown-mention")
    .pointer();
    let menu = crate::mention_chip::menu(target.clone(), label, base_dir, conversation);
    match target {
        MentionRef::Agent { .. } | MentionRef::Project { .. } => {
            crate::widgets::menu::DropdownMenu::dropdown_menu(chip, menu).widget()
        }
        MentionRef::Thread { .. } | MentionRef::DecodedPath(_) => {
            let view = view.clone();
            crate::widgets::menu::ContextMenuExt::context_menu(
                chip.on_activate(move |_, window, cx| {
                    cx.stop_propagation();
                    MarkdownState::open_link(&view, &url, window, cx);
                }),
                menu,
            )
            .widget()
        }
    }
}
