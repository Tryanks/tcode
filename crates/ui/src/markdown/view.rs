use crate::ui_prelude::*;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::image_save::SavableImage;
use crate::widgets::input::SelectAll;
use crate::widgets::menu::{ContextMenuExt as _, CopyText, OpenUrl, PopupMenu};
use gpui::{
    Bounds, Element, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, LayoutId,
    LongPressEvent, MouseButton, MouseDownEvent, StyleRefinement, TouchPhase,
};
use gpui_base::StyledExt as _;

use super::{
    link_target::LinkTarget,
    selection::{SelectionArea, SelectionDocument},
    state::{MarkdownState, PendingContextTarget},
};

crate::tr_scope!("markdown.");
crate::actions!(tcode_markdown =>
    struct OpenImage { url: String, title: String }
    struct ShowMathSource { path: String, source: bool }
);

pub type MenuExtension = Rc<dyn Fn(PopupMenu, &mut Window, &mut App) -> PopupMenu>;

#[derive(Clone)]
pub struct MarkdownView {
    id: ElementId,
    state: Entity<MarkdownState>,
    style: StyleRefinement,
    selectable: Option<bool>,
    selection_entry: Option<(Entity<SelectionDocument>, u64)>,
    compact_headings: Option<bool>,
    base_dir: Option<PathBuf>,
    image_host: Option<crate::store::ImageHost>,
    menu_extension: Option<MenuExtension>,
}

impl MarkdownView {
    pub fn new(state: &Entity<MarkdownState>) -> Self {
        Self {
            id: ElementId::Name(state.entity_id().to_string().into()),
            state: state.clone(),
            style: StyleRefinement::default(),
            selectable: None,
            selection_entry: None,
            compact_headings: None,
            base_dir: None,
            image_host: None,
            menu_extension: None,
        }
    }

    crate::builders!(some =>
        pub compact_headings(bool),
        pub selectable(bool),
        pub(crate) image_host(crate::store::ImageHost),
        pub menu_extension(MenuExtension),
    );
    crate::builders!(into into => pub base_dir(impl Into<PathBuf>));

    pub fn selection_entry(mut self, document: &Entity<SelectionDocument>, entry: u64) -> Self {
        self.selection_entry = Some((document.clone(), entry));
        self
    }
}

crate::impl_styled!(MarkdownView => style);

pub struct MarkdownViewPrepaintState {
    hitbox: Hitbox,
}

impl Element for MarkdownView {
    crate::element_head!(
        (Entity<MarkdownState>, AnyElement),
        MarkdownViewPrepaintState,
        this => Some(this.id.clone())
    );

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let state = self.state.clone();
        let holds = {
            let current = state.read(cx);
            (match (&self.selection_entry, self.selectable) {
                (Some((document, entry)), _) => current.is_selection_entry(document, *entry),
                (None, Some(selectable)) => selectable == current.selection.is_some(),
                (None, None) => true,
            }) && !current.wants_focus_out_watch()
                && self
                    .compact_headings
                    .is_none_or(|compact| compact == current.compact_headings)
                && self
                    .base_dir
                    .as_ref()
                    .is_none_or(|base_dir| current.base_dir.as_ref() == Some(base_dir))
                && self
                    .image_host
                    .is_none_or(|host| current.image_host == host)
        };
        if !holds {
            state.update(cx, |state, cx| {
                if let Some((document, entry)) = &self.selection_entry {
                    state.set_selection_entry(document, *entry, cx);
                } else if let Some(selectable) = self.selectable {
                    state.set_selectable(selectable, cx);
                }
                state.clear_own_selection_on_focus_out(window, cx);
                if let Some(compact) = self.compact_headings {
                    state.set_compact_headings(compact, cx);
                }
                if let Some(base_dir) = &self.base_dir {
                    state.set_base_dir(Some(base_dir.clone()), cx);
                }
                if let Some(host) = self.image_host {
                    state.set_image_host(host, cx);
                }
            });
        }
        let focus_handle = state.read(cx).focus_handle.clone();
        let compact = crate::window_seam::window_is_compact(window, cx);
        let element = div()
            .key_context(super::CONTEXT)
            .track_focus(&focus_handle)
            .w_full()
            .relative()
            .on_action(clone_move!(state => move |_: &SelectAll, _, cx| {
                if !select_whole(&state, cx) {
                    cx.propagate();
                }
            }))
            .on_action(clone_move!(state => move |action: &OpenImage, window, cx| {
                let source = state
                    .read(cx)
                    .opened_image_source(&action.url.clone().into());
                crate::image_viewer::open(source, action.title.clone(), window, cx);
            }))
            .on_action(clone_move!(state => move |action: &ShowMathSource, _, cx| {
                state.update(cx, |state, cx| {
                    state.set_math_source(&action.path, action.source, cx)
                });
            }))
            .child(state.clone())
            .refine_style(&self.style)
            .context_menu(
                clone_move!(state, extension = self.menu_extension => move |menu, window, cx| {
                    let (selected, pending, base_dir) = {
                        let markdown = state.read(cx);
                        (
                            markdown
                                .selection
                                .as_ref()
                                .map(|membership| membership.document.read(cx).selected_text(cx)),
                            markdown.pending_context.clone(),
                            markdown.base_dir().map(Path::to_path_buf),
                        )
                    };
                    if compact && pending.is_none() {
                        return menu;
                    }
                    let menu = match selected {
                        Some(selected) if !compact => menu.selection_items(selected, true),
                        _ => menu,
                    };
                    let menu = match pending {
                        None => menu,
                        Some(PendingContextTarget::Link(pending)) => match pending.target.clone() {
                            LinkTarget::Web(url) => menu
                                .separator()
                                .menu(ts!("link_open"), OpenUrl(url.clone()))
                                .menu(
                                    ts!("link_copy_address"),
                                    CopyText(pending.raw_url.to_string()),
                                )
                                .menu(
                                    ts!("link_copy_text"),
                                    CopyText(pending.text.to_string()),
                                )
                                .when(
                                    extension.is_some()
                                        && tcode_core::pull_request::is_pull_request_url(&url),
                                    |menu| {
                                        menu.menu(
                                            tr_s!("pull_requests.link_to_thread"),
                                            crate::pull_requests::LinkUrl(url),
                                        )
                                    },
                                ),
                            LinkTarget::Local(path) => menu
                                .separator()
                                .path_items(&path.to_string_lossy(), base_dir.as_deref()),
                            LinkTarget::Thread(anchor) => menu
                                .separator()
                                .menu(ts!("link_open"), anchor)
                                .menu(
                                    ts!("link_copy_address"),
                                    CopyText(pending.target.address().unwrap_or_default()),
                                ),
                            LinkTarget::MachineThread(anchor) => menu
                                .separator()
                                .menu(ts!("link_open"), anchor)
                                .menu(
                                    ts!("link_copy_address"),
                                    CopyText(pending.target.address().unwrap_or_default()),
                                ),
                            LinkTarget::Agent { .. } | LinkTarget::Project { .. } => menu
                                .separator()
                                .menu(
                                    ts!("link_copy_address"),
                                    CopyText(pending.target.address().unwrap_or_default()),
                                )
                                .menu(
                                    ts!("link_copy_text"),
                                    CopyText(pending.text.to_string()),
                                ),
                            LinkTarget::Quote(_) => menu.separator().menu(
                                ts!("link_copy_text"),
                                CopyText(pending.text.to_string()),
                            ),
                        },
                        Some(PendingContextTarget::CodeBlock { code, lang }) => {
                            code_items(menu.separator(), &code, lang.as_deref(), cx)
                        }
                        Some(PendingContextTarget::Diagram { code, picture }) => menu
                            .separator()
                            .menu(ts!("code_copy"), CopyText(code))
                            .when_some(picture, |menu, picture| {
                                menu.image_items(
                                    SavableImage::Drawn(picture),
                                    ts!("mermaid_diagram"),
                                    cx,
                                )
                            }),
                        Some(PendingContextTarget::Math {
                            path,
                            latex,
                            show_source,
                        }) => menu
                            .separator()
                            .menu(ts!("math_copy"), CopyText(latex))
                            .when_some(show_source, |menu, show_source| {
                                menu.menu(
                                    tr_s!(if show_source {
                                        "markdown.math_show_rendered"
                                    } else {
                                        "markdown.math_show_source"
                                    }),
                                    ShowMathSource {
                                        path,
                                        source: !show_source,
                                    },
                                )
                            }),
                        Some(PendingContextTarget::Image { url, title }) => {
                            let savable = state.read(cx).opened_image_source(&url).savable();
                            let menu = menu
                                .separator()
                                .menu(
                                    ts!("open_image"),
                                    OpenImage {
                                        url: url.to_string(),
                                        title: title.clone(),
                                    },
                                )
                                .when_some(savable, |menu, image| {
                                    menu.image_items(image, title, cx)
                                });
                            match state.read(cx).resolve_link(&url, cx) {
                                LinkTarget::Web(address) => menu
                                    .menu(ts!("image_copy_address"), CopyText(address)),
                                LinkTarget::Local(path) => menu
                                    .separator()
                                    .path_items(&path.to_string_lossy(), base_dir.as_deref()),
                                LinkTarget::Thread(_)
                                | LinkTarget::MachineThread(_)
                                | LinkTarget::Agent { .. }
                                | LinkTarget::Project { .. }
                                | LinkTarget::Quote(_) => menu,
                            }
                        }
                    };
                    match &extension {
                        Some(extension) if !compact => extension(menu.separator(), window, cx),
                        _ => menu,
                    }
                }),
            )
            .touch(compact)
            .into_any_element();
        let mut element = match state.read(cx).own_document() {
            Some(document) => SelectionArea::new(&document, element)
                .w_full()
                .into_any_element(),
            None => element,
        };
        let layout_id = element.request_layout(window, cx);
        (layout_id, (state, element))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        request_layout.1.prepaint(window, cx);
        request_layout.0.read(cx).measure_unrevealed();
        request_layout.0.read(cx).register_edges(cx);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        if let Some(membership) = &request_layout.0.read(cx).selection {
            let state = request_layout.0.read(cx);
            membership.document.read(cx).register_participant(
                membership.entry,
                bounds,
                request_layout.0.entity_id(),
                &state.focus_handle,
                &state.runs,
            );
        }
        MarkdownViewPrepaintState { hitbox }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let hitbox = &prepaint.hitbox;
        window.on_mouse_event(clone_move!(hitbox, state = request_layout.0 => move |event: &MouseDownEvent, phase, window, cx| {
                if phase.capture()
                    && event.button == MouseButton::Right
                    && hitbox.is_hovered(window)
                {
                    state.update(cx, |state, cx| state.set_pending_context(None, cx));
                }
            }));
        window.on_mouse_event(clone_move!(hitbox, state = request_layout.0 => move |event: &LongPressEvent, phase, window, cx| {
                if phase.capture()
                    && event.phase == TouchPhase::Started
                    && hitbox.is_hovered(window)
                {
                    state.update(cx, |state, cx| state.set_pending_context(None, cx));
                }
            }));
        request_layout.1.paint(window, cx);
    }
}

pub(super) fn code_items(menu: PopupMenu, code: &str, lang: Option<&str>, cx: &App) -> PopupMenu {
    let extension = lang
        .and_then(crate::highlight::file_extension)
        .unwrap_or("txt");
    menu.menu(ts!("code_copy"), CopyText(code.to_owned()))
        .save_text(ts!("code_save"), format!("code.{extension}"), code, cx)
}

fn select_whole(state: &Entity<MarkdownState>, cx: &mut App) -> bool {
    let Some(membership) = state.read(cx).selection.clone() else {
        return false;
    };
    membership.document.update(cx, |document, cx| {
        document.select_entry(membership.entry, cx)
    });
    true
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{
        AppContext as _, Context, Entity, IntoElement, ListAlignment, ListState, Modifiers,
        MouseButton, Render, TestAppContext, VisualTestContext, Window, div, point, px,
    };

    use super::*;
    use crate::markdown::selection::SelectionDocument;

    fn copied(cx: &mut VisualTestContext) -> String {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
        cx.dispatch_action(gpui_base::input::Copy);
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default()
    }

    fn selected_in(markdown: &Entity<MarkdownState>, cx: &mut VisualTestContext) -> String {
        markdown.read_with(cx, |state, cx| {
            state
                .selection
                .as_ref()
                .map(|membership| membership.document.read(cx).selected_text(cx))
                .unwrap_or_default()
        })
    }

    struct CrossViewRoot {
        first: Entity<MarkdownState>,
        second: Entity<MarkdownState>,
        document: Entity<SelectionDocument>,
    }

    struct OuterListRoot {
        markdown: Entity<MarkdownState>,
        list_state: ListState,
    }

    impl CrossViewRoot {
        fn new(cx: &mut Context<Self>) -> Self {
            let first = cx.new(|cx| MarkdownState::new("Hello world", cx));
            let second = cx.new(|cx| MarkdownState::new("Second message", cx));
            let views = [first.clone(), second.clone()];
            let document = cx.new(|_| {
                SelectionDocument::new(Rc::new(move |range, cx| {
                    views
                        .iter()
                        .enumerate()
                        .map(|(entry, view)| (entry as u64, view.read(cx).parsed_root() as _))
                        .filter(|(entry, _)| range.contains(entry))
                        .collect()
                }))
            });
            Self {
                first,
                second,
                document,
            }
        }
    }

    struct MultiBlockRoot {
        markdown: Entity<MarkdownState>,
    }

    struct RightClickRoot {
        markdown: Entity<MarkdownState>,
        bubbled_right_clicks: Rc<RefCell<usize>>,
    }

    impl RightClickRoot {
        fn new(cx: &mut Context<Self>) -> Self {
            Self {
                markdown: cx
                    .new(|cx| MarkdownState::new("Alpha beta\n\n[click](https://example.com)", cx)),
                bubbled_right_clicks: Rc::default(),
            }
        }
    }

    impl Render for RightClickRoot {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let bubbled = self.bubbled_right_clicks.clone();
            div()
                .size_full()
                .child(MarkdownView::new(&self.markdown).selectable(true))
                .on_mouse_down(MouseButton::Right, move |_, _, _| {
                    *bubbled.borrow_mut() += 1;
                })
        }
    }

    impl MultiBlockRoot {
        fn with_text(text: &str, cx: &mut Context<Self>) -> Self {
            Self {
                markdown: cx.new(|cx| MarkdownState::new(text, cx)),
            }
        }
    }

    impl Render for MultiBlockRoot {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(MarkdownView::new(&self.markdown).selectable(true))
        }
    }

    impl Render for CrossViewRoot {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            SelectionArea::new(
                &self.document,
                div()
                    .size_full()
                    .pt(px(10.))
                    .child(
                        div().h(px(40.)).child(
                            MarkdownView::new(&self.first).selection_entry(&self.document, 0),
                        ),
                    )
                    .child(
                        div().h(px(40.)).child(
                            MarkdownView::new(&self.second).selection_entry(&self.document, 1),
                        ),
                    ),
            )
            .size_full()
        }
    }

    impl OuterListRoot {
        fn new(text: &str, cx: &mut Context<Self>) -> Self {
            let text = text.to_string();
            Self {
                markdown: cx.new(|cx| MarkdownState::new(&text, cx)),
                list_state: ListState::new(1, ListAlignment::Top, px(100.)),
            }
        }
    }

    impl Render for OuterListRoot {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let markdown = self.markdown.clone();
            div().size_full().child(
                gpui::list(self.list_state.clone(), move |_, _, _| {
                    div()
                        .w_full()
                        .child(MarkdownView::new(&markdown).selectable(true))
                        .into_any_element()
                })
                .size_full(),
            )
        }
    }

    fn draw_win(cx: &mut VisualTestContext) {
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    fn drag_select(
        cx: &mut VisualTestContext,
        start: gpui::Point<gpui::Pixels>,
        end: gpui::Point<gpui::Pixels>,
    ) {
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        draw_win(cx);
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        draw_win(cx);
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        draw_win(cx);
    }

    fn copy_after_drag(
        cx: &mut VisualTestContext,
        start: gpui::Point<gpui::Pixels>,
        end: gpui::Point<gpui::Pixels>,
    ) -> String {
        drag_select(cx, start, end);
        copied(cx)
    }

    #[gpui::test]
    fn math_render_source_switch_and_streaming_fallback(cx: &mut TestAppContext) {
        let (root, cx) = open_timeline_row("```latex\n1+2=3\n```", cx);
        assert!(cx.debug_bounds("markdown-math-root-0").is_some());
        assert!(cx.debug_bounds("markdown-code-line-0").is_none());
        let (first, end) = (
            cx.debug_bounds("math-glyph-0").unwrap(),
            cx.debug_bounds("math-glyph-3").unwrap(),
        );
        assert_eq!(
            copy_after_drag(
                cx,
                point(first.left(), first.center().y),
                point(end.left(), end.center().y)
            ),
            "1+2"
        );
        let block = cx.debug_bounds("markdown-math-root-0").unwrap();
        cx.simulate_mouse_move(block.center(), None, Modifiers::default());
        draw_win(cx);
        for expected in [true, false] {
            let toggle = cx.debug_bounds("markdown-math-toggle-root-0").unwrap();
            cx.simulate_mouse_move(toggle.center(), None, Modifiers::default());
            cx.simulate_click(toggle.center(), Modifiers::default());
            draw_win(cx);
            assert_eq!(cx.debug_bounds("markdown-code-line-0").is_some(), expected);
        }
        root.update(cx, |root, cx| {
            root.markdown
                .update(cx, |md, cx| md.set_text("```latex\n\\frac{1}{", cx))
        });
        draw_win(cx);
        assert!(cx.debug_bounds("markdown-code-line-0").is_some());
        root.update(cx, |root, cx| {
            root.markdown
                .update(cx, |md, cx| md.push_str("2}\n```", cx))
        });
        draw_win(cx);
        assert!(cx.debug_bounds("markdown-code-line-0").is_none());
        root.update(cx, |root, cx| {
            root.markdown
                .update(cx, |md, cx| md.set_text("before $1+2=3$ after", cx))
        });
        draw_win(cx);
        let first = cx.debug_bounds("math-glyph-0").unwrap();
        assert_eq!(
            copy_after_drag(
                cx,
                point(first.left(), first.center().y),
                point(px(380.), first.center().y)
            ),
            "1+2=3 after"
        );
    }

    #[gpui::test]
    fn code_block_copy_button_copies_the_whole_fence(cx: &mut TestAppContext) {
        let lines = (0..100).map(|ix| format!("line {ix}")).collect::<Vec<_>>();
        let source = format!("```text\n{}\n```", lines.join("\n"));
        let (_, cx) = open_timeline_row(&source, cx);
        let button = cx.debug_bounds("markdown-code-copy-root-0").unwrap();
        cx.simulate_click(button.center(), Modifiers::default());
        cx.run_until_parked();
        let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(copied.as_deref(), Some(lines.join("\n").as_str()));
    }

    fn open_timeline_row<'a>(
        source: &str,
        cx: &'a mut TestAppContext,
    ) -> (Entity<OuterListRoot>, &'a mut VisualTestContext) {
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        let source = source.to_string();
        let (view, cx) = cx.add_window_view(|_, cx| OuterListRoot::new(&source, cx));
        cx.simulate_resize(gpui::size(px(393.), px(852.)));
        for _ in 0..2 {
            cx.run_until_parked();
            draw_win(cx);
        }
        (view, cx)
    }

    fn right_click_menu(cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>) {
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        cx.run_until_parked();
        draw_win(cx);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn mixed_inline_text_wraps_with_the_width_of_the_rendered_glyphs() {
        let mut app = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            gpui_platform::current_platform(true).text_system(),
        );
        app.update(crate::test_client::init);
        app.update(crate::markdown::init);
        let source = "[@GPT-5.4](tcode-agent://codex/gpt-5.4) **Shell Integration 与终端图形渲染、`ROW_DATA_CELLS_RAW` 原生 API 的边界**";
        struct Message(Entity<MarkdownState>);
        impl Render for Message {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div()
                    .w_full()
                    .font_family("DejaVu Sans")
                    .text_token(&crate::typography::chat_prose(cx))
                    .child(MarkdownView::new(&self.0).selectable(true))
            }
        }
        let (view, cx) =
            app.add_window_view(|_, cx| Message(cx.new(|cx| MarkdownState::new(source, cx))));
        for (width, scale) in [(320., 2.), (128., 1.), (96., 1.25)] {
            cx.simulate_scale_factor_change(scale);
            cx.simulate_resize(gpui::size(px(width), px(852.)));
            cx.run_until_parked();
            draw_win(cx);
            view.read_with(cx, |view, cx| {
                let state = view.0.read(cx);
                let runs = state.runs.borrow();
                assert_eq!(
                    runs.iter().map(|run| run.text.as_ref()).collect::<String>(),
                    " Shell Integration 与终端图形渲染、ROW_DATA_CELLS_RAW 原生 API 的边界"
                );
                assert!(runs.iter().any(|run| run.text.contains("Shell")));
                for run in runs.iter() {
                    let end = run.layout.position_for_index(run.text.len()).unwrap();
                    assert!(
                        end.x <= state.bounds.right(),
                        "{:?} ends at {end:?} outside {:?}",
                        run.text,
                        state.bounds
                    );
                }
            });
        }
        app.quit();
    }

    #[gpui::test]
    fn a_message_is_as_tall_as_its_blocks_on_a_display_of_another_scale(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        let source = format!(
            "Ask [@GPT](tcode-agent://codex/gpt-5.4)\n\n| Row |\n| --- |\n{}\nEnd.",
            "| text |\n".repeat(20)
        );
        let mut message = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MultiBlockRoot {
                markdown: cx.new(|cx| MarkdownState::new(&source, cx)),
            });
            message = Some(view.read(cx).markdown.clone());
            gpui_base::Root::new(view, window, cx)
        });
        let message = message.unwrap();
        cx.simulate_resize(gpui::size(px(500.), px(2000.)));
        for scale in [2., 1., 1.25] {
            cx.simulate_scale_factor_change(scale);
            cx.run_until_parked();
            draw_win(cx);
            let last = cx.debug_bounds("markdown-block-2").unwrap();
            let bottom = message.read_with(cx, |state, _| state.bounds.bottom());
            assert!(
                (bottom - last.bottom()).abs() < px(0.5),
                "at scale {scale} the message ends at {bottom:?}, its last block at {:?}",
                last.bottom()
            );
        }
    }

    #[gpui::test]
    fn a_wrapped_inline_code_link_keeps_its_text_and_target(cx: &mut TestAppContext) {
        let code = "project/module/terminal/renderer/very_long_filename_with_a_suffix.rs";
        let source = format!("[diagram](image.png) [`{code}`](https://example.com) end");
        let (view, cx) = open_timeline_row(&source, cx);
        let (start, end, click) = view.read_with(cx, |root, cx| {
            let state = root.markdown.read(cx);
            let runs = state.runs.borrow();
            let first = runs
                .iter()
                .find(|run| run.text.starts_with("project"))
                .unwrap();
            let last = runs.iter().find(|run| run.text.ends_with(".rs")).unwrap();
            let start = point(first.bounds.left(), first.bounds.center().y);
            let end = point(last.bounds.right(), last.bounds.center().y);
            assert!(end.y > start.y && end.x <= state.bounds.right());
            (start, end, last.bounds.center())
        });
        assert_eq!(copy_after_drag(cx, start, end), code);
        cx.simulate_click(click, Modifiers::default());
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com"));
    }

    #[gpui::test]
    fn cross_view_drag_copies_in_document_order(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        let (_, cx) = cx.add_window_view(|_, cx| CrossViewRoot::new(cx));
        cx.run_until_parked();
        draw_win(cx);
        assert_eq!(
            copy_after_drag(cx, point(px(1.), px(15.)), point(px(300.), px(70.))),
            "Hello world\nSecond message"
        );
    }

    #[gpui::test]
    fn drag_across_mixed_blocks_copies_every_block_kind(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        for (source, expected) in [
            ("Alpha beta\n\nGamma delta", "Alpha beta\nGamma delta"),
            (
                "# Title\n\nIntro para\n\n- item one\n- item two\n\n```\ncode line\n```\n\nTail para",
                "Title\nIntro para\nitem one\nitem two\ncode line\nTail para",
            ),
        ] {
            let (view, cx) = cx.add_window_view(|_, cx| MultiBlockRoot::with_text(source, cx));
            cx.run_until_parked();
            draw_win(cx);
            let (start, end) = view.read_with(cx, |root, cx| {
                let state = root.markdown.read(cx);
                let first = state.list_state.bounds_for_item(0).unwrap();
                let last = state
                    .list_state
                    .bounds_for_item(state.list_state.item_count() - 1)
                    .unwrap();
                (
                    point(px(1.), first.center().y),
                    point(px(300.), last.center().y),
                )
            });
            assert_eq!(copy_after_drag(cx, start, end), expected, "{source:?}");
        }
    }

    #[gpui::test]
    fn link_click_survives_pixel_jitter_but_not_a_drag(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        let (view, cx) = cx.add_window_view(|_, cx| RightClickRoot::new(cx));
        let cx: &mut VisualTestContext = cx;
        cx.run_until_parked();
        draw_win(cx);

        let link_pos = view.read_with(cx, |root, cx| {
            let link = root
                .markdown
                .read(cx)
                .list_state
                .bounds_for_item(1)
                .unwrap();
            point(px(5.), link.center().y)
        });

        let far = point(link_pos.x + px(60.), link_pos.y);
        cx.simulate_mouse_down(link_pos, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(far, Some(MouseButton::Left), Modifiers::default());
        cx.simulate_mouse_up(far, MouseButton::Left, Modifiers::default());
        assert_eq!(cx.opened_url(), None, "a drag must not open the link");

        let jittered = point(link_pos.x + px(1.), link_pos.y + px(1.));
        cx.simulate_mouse_down(link_pos, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(jittered, Some(MouseButton::Left), Modifiers::default());
        cx.simulate_mouse_up(jittered, MouseButton::Left, Modifiers::default());
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com"));
    }

    fn right_click_window(
        cx: &mut TestAppContext,
    ) -> (Entity<RightClickRoot>, &mut VisualTestContext) {
        let view = Rc::new(std::cell::OnceCell::new());
        let (_, cx) = cx.add_window_view({
            let view = view.clone();
            move |window, cx| {
                let root = cx.new(RightClickRoot::new);
                view.set(root.clone()).ok().unwrap();
                gpui_base::Root::new(root, window, cx)
            }
        });
        (view.get().unwrap().clone(), cx)
    }

    #[gpui::test]
    fn link_context_menu_action_opens_the_url(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        cx.update(crate::widgets::menu::init);
        let (view, cx) = right_click_window(cx);
        cx.run_until_parked();
        draw_win(cx);

        let link_pos = view.read_with(cx, |root, cx| {
            let link = root
                .markdown
                .read(cx)
                .list_state
                .bounds_for_item(1)
                .unwrap();
            point(px(5.), link.center().y)
        });
        right_click_menu(cx, link_pos);

        cx.simulate_keystrokes("down down enter");
        cx.run_until_parked();
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com"));
    }

    #[gpui::test]
    fn right_click_on_text_opens_the_selection_menu_and_is_swallowed(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        cx.update(crate::widgets::menu::init);
        let (view, cx) = right_click_window(cx);
        cx.run_until_parked();
        draw_win(cx);

        let (text_pos, link_pos) = view.read_with(cx, |root, cx| {
            let state = root.markdown.read(cx);
            let text = state.list_state.bounds_for_item(0).unwrap();
            let link = state.list_state.bounds_for_item(1).unwrap();
            (
                point(px(5.), text.center().y),
                point(px(5.), link.center().y),
            )
        });

        cx.simulate_mouse_down(text_pos, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(text_pos, MouseButton::Right, Modifiers::default());
        cx.run_until_parked();
        draw_win(cx);
        let bubbled = view.read_with(cx, |root, _| *root.bubbled_right_clicks.borrow());
        assert_eq!(bubbled, 0, "right-click on plain text must not propagate");
        let markdown_focus =
            view.read_with(cx, |root, cx| root.markdown.read(cx).focus_handle.clone());
        let focused = cx.update(|window, cx| window.focused(cx));
        assert!(
            focused.is_some_and(|focused| focused != markdown_focus),
            "a plain-text right-click must open and focus the context menu"
        );

        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        draw_win(cx);
        let markdown = view.read_with(cx, |root, _| root.markdown.clone());
        assert_eq!(selected_in(&markdown, cx), "Alpha beta\nclick");
        cx.simulate_mouse_down(text_pos, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(text_pos, MouseButton::Right, Modifiers::default());
        cx.run_until_parked();
        draw_win(cx);
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("Alpha beta\nclick")
        );

        cx.simulate_mouse_down(link_pos, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(link_pos, MouseButton::Right, Modifiers::default());
        cx.run_until_parked();
        draw_win(cx);
        let bubbled = view.read_with(cx, |root, _| *root.bubbled_right_clicks.borrow());
        assert_eq!(bubbled, 0, "right-click on a link must not propagate");
        let focused = cx.update(|window, cx| window.focused(cx));
        assert!(
            focused.is_some_and(|focused| focused != markdown_focus),
            "a link right-click must open and focus the context menu"
        );
    }

    #[gpui::test]
    fn copy_from_the_menu_of_a_right_click_on_the_selection_copies_it(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        cx.update(crate::widgets::menu::init);
        let (view, cx) = right_click_window(cx);
        view.update(cx, |root, cx| {
            root.markdown.update(cx, |md, cx| {
                md.set_text("```text\nfirst line\nsecond\n```", cx)
            })
        });
        cx.run_until_parked();
        draw_win(cx);
        let line = cx.debug_bounds("markdown-code-line-0").unwrap();
        let (start, end) = (
            point(line.left() + px(1.), line.center().y),
            point(line.right() - px(1.), line.center().y),
        );
        assert_eq!(copy_after_drag(cx, start, end), "first line");

        let inside = point(line.left() + px(20.), line.center().y);
        right_click_menu(cx, inside);
        let copy = cx.debug_bounds("menu-item-0").expect("menu opens").center();
        cx.simulate_click(copy, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("first line")
        );
    }

    #[gpui::test]
    fn a_long_press_saves_an_image_to_the_phones_photos(cx: &mut TestAppContext) {
        let (photos, saved) = async_channel::unbounded();
        cx.update(crate::test_client::init);
        cx.update(|cx| {
            crate::test_client::attach(
                Rc::new(crate::test_client::TestHost {
                    photos: Some(photos),
                    ..Default::default()
                }),
                false,
                cx,
            )
        });
        cx.update(crate::markdown::init);
        cx.update(crate::widgets::menu::init);
        cx.update(crate::window_seam::force_mobile_layout);
        let mut gif = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(200, 100)
            .write_to(&mut gif, image::ImageFormat::Gif)
            .expect("encode the picture");
        let gif = gif.into_inner();
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"/>"#;
        let served = [("gif", gif.clone()), ("svg", svg.to_vec())];
        let (view, cx) = right_click_window(cx);
        cx.update(|_, cx| {
            cx.set_http_client(gpui::http_client::FakeHttpClient::create(move |request| {
                let path = request.uri().path().to_owned();
                let (_, body) = served
                    .iter()
                    .find(|(name, _)| path.ends_with(name))
                    .expect("a served picture");
                let body = body.clone();
                async move { Ok(gpui::http_client::Response::new(body.into())) }
            }));
        });
        crate::test_frames::resize_phone(cx);
        let mut photo = |name: &str| {
            view.update(cx, |root, cx| {
                root.markdown.update(cx, |markdown, cx| {
                    markdown.set_text(&format!("![shot](https://example.com/{name})"), cx)
                })
            });
            crate::test_frames::draw_settled(cx);
            crate::test_frames::long_press_at(cx, point(px(20.), px(20.)));
            crate::test_frames::draw_settled(cx);
            crate::test_frames::click(cx, "menu-item-1");
            saved.try_recv().expect("the picture reaches the photos")
        };

        let animated = photo("a.gif");
        assert_eq!((animated.name.as_str(), animated.bytes), ("shot.gif", gif));
        let drawn = photo("b.svg");
        assert_eq!(
            (drawn.name.as_str(), drawn.mime.as_str()),
            ("shot.png", "image/png")
        );
        image::load_from_memory(&drawn.bytes).expect("a photo library reads no SVG");
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[gpui::test]
    fn an_image_is_copied_as_a_png_whatever_it_was(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        cx.update(crate::widgets::menu::init);
        let mut gif = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(200, 100)
            .write_to(&mut gif, image::ImageFormat::Gif)
            .expect("encode the picture");
        let gif = gif.into_inner();
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"/>"#;
        let (view, cx) = right_click_window(cx);
        for (name, body) in [("a.gif", gif), ("b.svg", svg.to_vec())] {
            cx.update(|_, cx| {
                cx.set_http_client(gpui::http_client::FakeHttpClient::create(move |_| {
                    let body = body.clone();
                    async move { Ok(gpui::http_client::Response::new(body.into())) }
                }));
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
            });
            view.update(cx, |root, cx| {
                root.markdown.update(cx, |markdown, cx| {
                    markdown.set_text(&format!("![shot](https://example.com/{name})"), cx)
                })
            });
            crate::test_frames::draw_settled(cx);
            right_click_menu(cx, point(px(20.), px(20.)));
            crate::test_frames::draw_settled(cx);
            crate::test_frames::click(cx, "menu-item-4");
            cx.run_until_parked();
            let copied = cx.update(|_, cx| cx.read_from_clipboard()).unwrap();
            let [gpui::ClipboardEntry::Image(copied)] = copied.entries.as_slice() else {
                panic!("{name} is copied as an image");
            };
            assert_eq!(copied.format(), gpui::ImageFormat::Png, "{name}");
            image::load_from_memory_with_format(copied.bytes(), image::ImageFormat::Png)
                .expect("the bytes are a PNG");
        }
    }

    #[gpui::test]
    fn a_long_press_on_a_code_blocks_copy_button_saves_the_code(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        let (scratch, kept) = cx.update(crate::test_client::PhoneFiles::attach);
        cx.update(crate::markdown::init);
        cx.update(crate::widgets::menu::init);
        cx.update(crate::window_seam::force_mobile_layout);
        let (view, cx) = right_click_window(cx);
        crate::test_frames::resize_phone(cx);
        view.update(cx, |root, cx| {
            root.markdown.update(cx, |markdown, cx| {
                markdown.set_text("```rust\nfn main() {}\n```", cx)
            })
        });
        crate::test_frames::draw_settled(cx);
        crate::test_frames::long_press(cx, "markdown-code-copy-root-0");
        crate::test_frames::draw_settled(cx);
        crate::test_frames::click(cx, "menu-item-1");
        assert_eq!(
            kept.try_recv().expect("the code reaches the phone's files"),
            ("code.rs".into(), b"fn main() {}".to_vec())
        );
        std::fs::remove_dir(&scratch).expect("the scratch is empty again");
    }

    #[gpui::test]
    fn inline_formula_menu_copies_latex_and_switches_to_source(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        cx.update(crate::widgets::menu::init);
        let (view, cx) = right_click_window(cx);
        view.update(cx, |root, cx| {
            root.markdown
                .update(cx, |md, cx| md.set_text("before $x^2$ after", cx))
        });
        cx.run_until_parked();
        draw_win(cx);
        let formula = cx.debug_bounds("math-glyph-0").unwrap().center();
        let menu = |keys: &str, cx: &mut VisualTestContext| {
            right_click_menu(cx, formula);
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
            draw_win(cx);
        };

        menu("down down enter", cx);
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("x^2")
        );
        menu("down down down enter", cx);
        assert!(cx.debug_bounds("math-glyph-0").is_none());
        menu("down down down enter", cx);
        assert!(cx.debug_bounds("math-glyph-0").is_some());
    }
}
