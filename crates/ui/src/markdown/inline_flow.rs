use crate::motion::STEP;
use crate::ui_prelude::*;
use std::{
    ops::Range,
    rc::Rc,
    sync::{Arc, Mutex},
};

use crate::scene::RunStyle;
use crate::scene::{Control, ImageFit, fraction};
use crate::widgets::tooltip::{Tooltip, tooltip_area};
use fuju::{Color, Role, Size};

use super::{
    inline::{Inline, InlineState},
    menu_target::MenuTarget,
    nodes::LinkMark,
    selection::RunOrigin,
    state::{MarkdownState, PendingContextTarget},
};

const INLINE_CODE_PADDING_X: f32 = 4.;
const INLINE_CODE_PADDING_Y: f32 = 1.;

#[derive(Clone)]
pub(super) struct InlineCodeStyle {
    pub(super) font_family: SmolStr,
    pub(super) font_size: f32,
    pub(super) background: Color,
    pub(super) radius: f32,
}

impl InlineCodeStyle {
    fn line_height(&self) -> f32 {
        self.font_size + 3.
    }
}

pub(super) struct InlineFlow {
    id: ViewKey,
    path: Rc<[u32]>,
    view: Model<MarkdownState>,
    items: Vec<InlineFlowItem>,
}

#[derive(Clone)]
pub(super) struct TextRun {
    pub(super) text: SmolStr,
    pub(super) links: Vec<(Range<usize>, LinkMark)>,
    pub(super) highlights: Vec<(Range<usize>, RunStyle)>,
    pub(super) code_style: Option<InlineCodeStyle>,
}

pub(super) enum InlineFlowItem {
    Math {
        math: super::math_parse::MathSpan,
        state: Arc<Mutex<InlineState>>,
        base: usize,
        path: String,
    },
    Text {
        state: Arc<Mutex<InlineState>>,
        base: usize,
        run: TextRun,
    },
    Image {
        url: std::sync::Arc<str>,
        link: Option<LinkMark>,
        title: String,
    },
    ImageLink {
        url: SmolStr,
        label: SmolStr,
    },
    Mention {
        url: SmolStr,
        label: SmolStr,
    },
    Quote {
        source: tcode_core::quote::QuoteSource,
        text: SmolStr,
    },
    Directive(super::directive::Directive),
}

impl InlineFlow {
    pub(super) fn new(
        id: String,
        path: Rc<[u32]>,
        view: Model<MarkdownState>,
        items: Vec<InlineFlowItem>,
    ) -> Self {
        Self {
            id: id.into(),
            path,
            view,
            items,
        }
    }
}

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

impl Control for InlineFlow {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let view = self.view;
        let mut paragraph = Inline::empty(self.id.clone(), view.clone());
        for (index, item) in self.items.into_iter().enumerate() {
            let origin = |offset| RunOrigin::new(self.path.clone()).offset(offset);
            let element = match item {
                InlineFlowItem::Text { state, base, run } => {
                    let Some(code) = run.code_style else {
                        paragraph.push_text(origin(base), run);
                        continue;
                    };
                    let height = code.line_height();
                    let len = run.text.len();
                    let fades = view.read(cx).fades(&origin(base), len);
                    state.lock().unwrap().set_text(run.text);
                    let inline = Inline::new(
                        index,
                        view.clone(),
                        state,
                        run.links,
                        run.highlights,
                        Vec::new(),
                    )
                    .origin(Some(origin(base)));
                    block()
                        .fixed()
                        .pad_x(INLINE_CODE_PADDING_X)
                        .pad_y(INLINE_CODE_PADDING_Y)
                        .round(code.radius)
                        .background(
                            code.background
                                .opacity(super::stream_fade::surround_opacity(&fades, len)),
                        )
                        .font_family(code.font_family)
                        .text_size(code.font_size)
                        .line_height(height)
                        .child(inline)
                        .widget()
                }
                InlineFlowItem::Image { url, link, title } => {
                    let source = view.read(cx).image_source(&url);
                    let intrinsic = source
                        .resolve(window, cx)
                        .and_then(Result::ok)
                        .map(|frame| frame.size());
                    let target = inline_image_size_for_line(intrinsic, 26.);
                    let path = format!("{}/image/{index}", self.id);
                    let glide = view.read(cx).glide(&path);
                    let size = glide.toward(
                        crate::motion::size_key(intrinsic.unwrap_or_default()),
                        target,
                        cx,
                    );
                    glide.painted_at(size, window);
                    image_with_actions(
                        index,
                        &view,
                        (&url, link.as_ref(), &title),
                        false,
                        |image, source, cx| {
                            let arrived = crate::motion::image_arrival(
                                crate::motion::Clock::from(&view.read(cx).motion()),
                                path,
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
                }
                InlineFlowItem::ImageLink { url, label } => {
                    super::image_link::badge(index, view.clone(), url, label, window, cx).widget()
                }
                InlineFlowItem::Mention { url, label } => {
                    mention_chip(index, &view, &url, &label, window, cx)
                }
                InlineFlowItem::Quote { source, text } => {
                    quote_chip(index, &view, &source, &text, cx)
                }
                InlineFlowItem::Directive(d) => super::directive_view::chip(index, &view, &d, cx),
                InlineFlowItem::Math {
                    math,
                    state,
                    base,
                    path,
                } => super::math::inline(&math, &state, &path, origin(base), &view, window, cx),
            };
            paragraph.embed(block().fixed().child(element).widget());
        }
        paragraph
    }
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
    text: &SmolStr,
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
    url: &SmolStr,
    label: &SmolStr,
    _window: &Surface,
    cx: &ClientUi,
) -> Widget {
    use tcode_core::mention::MentionRef;
    let target = MentionRef::parse(url).unwrap_or_else(|| MentionRef::DecodedPath(url.to_string()));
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
    let menu = crate::mention_chip::menu(target.clone(), label.clone(), base_dir, conversation);
    match target {
        MentionRef::Agent { .. } | MentionRef::Project { .. } => {
            crate::widgets::menu::DropdownMenu::dropdown_menu(chip, menu).widget()
        }
        MentionRef::Thread { .. } | MentionRef::DecodedPath(_) => {
            let view = view.clone();
            let url = url.clone();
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
