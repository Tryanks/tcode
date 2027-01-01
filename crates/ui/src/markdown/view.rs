use crate::ui_prelude::*;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::image_save::SavableImage;
use crate::scene::Decorate as _;
use crate::scene::{Control, Skin};
use crate::widgets::input::SelectAll;
use crate::widgets::menu::{ContextMenuExt as _, CopyText, OpenUrl, PopupMenu};
use fuju::{Button, Event};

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

pub type MenuExtension = Rc<dyn Fn(PopupMenu, &mut Surface, &mut ClientUi) -> PopupMenu>;

#[derive(Clone)]
pub struct MarkdownView {
    id: ViewKey,
    state: Model<MarkdownState>,
    style: Skin,
    selectable: Option<bool>,
    selection_entry: Option<(Model<SelectionDocument>, u64)>,
    compact_headings: Option<bool>,
    base_dir: Option<PathBuf>,
    image_host: Option<crate::store::ImageHost>,
    menu_extension: Option<MenuExtension>,
}

impl MarkdownView {
    pub fn new(state: &Model<MarkdownState>) -> Self {
        Self {
            id: ViewKey::Name(state.id().to_string().into()),
            state: state.clone(),
            style: Skin::default(),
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

    pub fn selection_entry(mut self, document: &Model<SelectionDocument>, entry: u64) -> Self {
        self.selection_entry = Some((document.clone(), entry));
        self
    }
}

crate::impl_styled!(MarkdownView => style);

impl Control for MarkdownView {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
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
        let mut body=block().id(self.id).on_input(true,clone_move!(state=>move|event,_,_,cx|{
            if matches!(event,Event::PointerDown{button:Button::Secondary,..}|Event::LongPress{..}){
                state.update(cx,|s,cx|s.set_pending_context(None,cx));
            }
        }));
        let current = state.read(cx);
        if let Some(membership) = &current.selection {
            body = body.bind_layout(membership.document.read(cx).participant(
                membership.entry,
                state.id(),
                focus_handle.clone(),
                current.runs.clone(),
            ));
        }
        let element = body
            .shortcuts(super::CONTEXT)
            .focus_target(&focus_handle)
            .fill_width()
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
            .widget();
        match state.read(cx).own_document() {
            Some(document) => SelectionArea::new(&document, element).fill_width().widget(),
            None => element,
        }
    }
}

pub(super) fn code_items(
    menu: PopupMenu,
    code: &str,
    lang: Option<&str>,
    cx: &ClientUi,
) -> PopupMenu {
    let extension = lang
        .and_then(crate::highlight::file_extension)
        .unwrap_or("txt");
    menu.menu(ts!("code_copy"), CopyText(code.to_owned()))
        .save_text(ts!("code_save"), format!("code.{extension}"), code, cx)
}

fn select_whole(state: &Model<MarkdownState>, cx: &mut ClientUi) -> bool {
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

    use crate::scene::{Component, IntoWidget, PointerButton, RowList, block};
    use crate::session::{Model, ModelCx, Surface};
    use crate::test_frames::{Driver, TestPage};
    use fuju::Modifiers;

    use super::*;
    use crate::markdown::selection::SelectionDocument;

    fn copied(cx: &mut Driver) -> String {
        cx.copy_text(String::new());
        cx.dispatch_action(crate::widgets::input::Copy);
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default()
    }

    fn selected_in(markdown: &Model<MarkdownState>, cx: &mut Driver) -> String {
        markdown.read_with(cx, |state, cx| {
            state
                .selection
                .as_ref()
                .map(|membership| membership.document.read(cx).selected_text(cx))
                .unwrap_or_default()
        })
    }

    struct CrossViewRoot {
        first: Model<MarkdownState>,
        second: Model<MarkdownState>,
        document: Model<SelectionDocument>,
    }

    struct OuterListRoot {
        markdown: Model<MarkdownState>,
        list_state: RowList,
    }

    impl CrossViewRoot {
        fn new(cx: &mut ModelCx<Self>) -> Self {
            let first = cx.model(|cx| MarkdownState::new("Hello world", cx));
            let second = cx.model(|cx| MarkdownState::new("Second message", cx));
            let views = [first.clone(), second.clone()];
            let document = cx.model(|_| {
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
        markdown: Model<MarkdownState>,
    }

    struct RightClickRoot {
        markdown: Model<MarkdownState>,
        bubbled_right_clicks: Rc<RefCell<usize>>,
    }

    impl RightClickRoot {
        fn new(cx: &mut ModelCx<Self>) -> Self {
            Self {
                markdown: cx.model(|cx| {
                    MarkdownState::new("Alpha beta\n\n[click](https://example.com)", cx)
                }),
                bubbled_right_clicks: Rc::default(),
            }
        }
    }

    impl Component for RightClickRoot {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            let bubbled = self.bubbled_right_clicks.clone();
            block()
                .fill()
                .child(MarkdownView::new(&self.markdown).selectable(true))
                .on_press(PointerButton::Secondary, move |_, _, _| {
                    *bubbled.borrow_mut() += 1;
                })
        }
    }

    impl MultiBlockRoot {
        fn with_text(text: &str, cx: &mut ModelCx<Self>) -> Self {
            Self {
                markdown: cx.model(|cx| MarkdownState::new(text, cx)),
            }
        }
    }

    impl Component for MultiBlockRoot {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            block()
                .fill()
                .child(MarkdownView::new(&self.markdown).selectable(true))
        }
    }

    impl Component for CrossViewRoot {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            SelectionArea::new(
                &self.document,
                block()
                    .fill()
                    .pad_top(10.)
                    .child(
                        block().height(40.).child(
                            MarkdownView::new(&self.first).selection_entry(&self.document, 0),
                        ),
                    )
                    .child(
                        block().height(40.).child(
                            MarkdownView::new(&self.second).selection_entry(&self.document, 1),
                        ),
                    ),
            )
            .fill()
        }
    }

    impl OuterListRoot {
        fn new(text: &str, cx: &mut ModelCx<Self>) -> Self {
            let text = text.to_string();
            Self {
                markdown: cx.model(|cx| MarkdownState::new(&text, cx)),
                list_state: RowList::new(1, 100.),
            }
        }
    }

    impl Component for OuterListRoot {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            let markdown = self.markdown.clone();
            block().fill().child(
                crate::scene::list(self.list_state.clone(), move |_, _, _| {
                    block()
                        .fill_width()
                        .child(MarkdownView::new(&markdown).selectable(true))
                        .widget()
                })
                .fill(),
            )
        }
    }

    fn draw_win(cx: &mut Driver) {
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    fn drag_select(cx: &mut Driver, start: fuju::Point, end: fuju::Point) {
        cx.press(start, PointerButton::Primary, Modifiers::default());
        draw_win(cx);
        cx.move_to(end, Modifiers::default());
        draw_win(cx);
        cx.release(end, PointerButton::Primary, Modifiers::default());
        draw_win(cx);
    }

    fn copy_after_drag(cx: &mut Driver, start: fuju::Point, end: fuju::Point) -> String {
        drag_select(cx, start, end);
        copied(cx)
    }

    #[test]
    fn math_render_source_switch_and_streaming_fallback() {
        let cx = &mut crate::test_frames::TestPage::new();
        let (root, cx) = open_timeline_row("```latex\n1+2=3\n```", cx);
        assert!(cx.bounds("markdown-math-root-0").is_some());
        assert!(cx.bounds("markdown-code-line-0").is_none());
        let (first, end) = (
            cx.bounds("math-glyph-0").unwrap(),
            cx.bounds("math-glyph-3").unwrap(),
        );
        assert_eq!(
            copy_after_drag(
                cx,
                fuju::Point::new(first.left(), first.center().y),
                fuju::Point::new(end.left(), end.center().y)
            ),
            "1+2"
        );
        let block = cx.bounds("markdown-math-root-0").unwrap();
        cx.move_to(block.center(), Modifiers::default());
        draw_win(cx);
        for expected in [true, false] {
            let toggle = cx.bounds("markdown-math-toggle-root-0").unwrap();
            cx.move_to(toggle.center(), Modifiers::default());
            cx.click_at(toggle.center(), Modifiers::default());
            draw_win(cx);
            assert_eq!(cx.bounds("markdown-code-line-0").is_some(), expected);
        }
        root.update(cx, |root, cx| {
            root.markdown
                .update(cx, |md, cx| md.set_text("```latex\n\\frac{1}{", cx))
        });
        draw_win(cx);
        assert!(cx.bounds("markdown-code-line-0").is_some());
        root.update(cx, |root, cx| {
            root.markdown
                .update(cx, |md, cx| md.push_str("2}\n```", cx))
        });
        draw_win(cx);
        assert!(cx.bounds("markdown-code-line-0").is_none());
        root.update(cx, |root, cx| {
            root.markdown
                .update(cx, |md, cx| md.set_text("before $1+2=3$ after", cx))
        });
        draw_win(cx);
        let first = cx.bounds("math-glyph-0").unwrap();
        assert_eq!(
            copy_after_drag(
                cx,
                fuju::Point::new(first.left(), first.center().y),
                fuju::Point::new(380., first.center().y)
            ),
            "1+2=3 after"
        );
    }

    #[test]
    fn code_block_copy_button_copies_the_whole_fence() {
        let cx = &mut crate::test_frames::TestPage::new();
        let lines = (0..100).map(|ix| format!("line {ix}")).collect::<Vec<_>>();
        let source = format!("```text\n{}\n```", lines.join("\n"));
        let (_, cx) = open_timeline_row(&source, cx);
        let button = cx.bounds("markdown-code-copy-root-0").unwrap();
        cx.click_at(button.center(), Modifiers::default());
        cx.flush();
        let copied = cx.clipboard_text();
        assert_eq!(copied.as_deref(), Some(lines.join("\n").as_str()));
    }

    fn open_timeline_row<'a>(
        source: &str,
        cx: &'a mut TestPage,
    ) -> (Model<OuterListRoot>, &'a mut Driver) {
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        let source = source.to_string();
        let (view, cx) = cx.mount(|_, cx| OuterListRoot::new(&source, cx));
        cx.resize(fuju::Size::new(393., 852.));
        for _ in 0..2 {
            cx.flush();
            draw_win(cx);
        }
        (view, cx)
    }

    fn right_click_menu(cx: &mut Driver, at: fuju::Point) {
        cx.press(at, PointerButton::Secondary, Modifiers::default());
        cx.release(at, PointerButton::Secondary, Modifiers::default());
        cx.flush();
        draw_win(cx);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn mixed_inline_text_wraps_with_the_width_of_the_rendered_glyphs() {
        let mut app = TestPage::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            gpui_platform::current_platform(true).text_system(),
        );
        app.update(crate::test_client::init);
        app.update(crate::markdown::init);
        let source = "[@GPT-5.4](tcode-agent://codex/gpt-5.4) **Shell Integration 与终端图形渲染、`ROW_DATA_CELLS_RAW` 原生 API 的边界**";
        struct Message(Model<MarkdownState>);
        impl Component for Message {
            fn view(&mut self, _: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
                block()
                    .fill_width()
                    .font_family("DejaVu Sans")
                    .text_token(&crate::typography::chat_prose(cx))
                    .child(MarkdownView::new(&self.0).selectable(true))
            }
        }
        let (view, cx) = app.mount(|_, cx| Message(cx.model(|cx| MarkdownState::new(source, cx))));
        for (width, scale) in [(320., 2.), (128., 1.), (96., 1.25)] {
            cx.simulate_scale_factor_change(scale);
            cx.resize(fuju::Size::new(width, 852.));
            cx.flush();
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

    #[test]
    fn a_message_is_as_tall_as_its_blocks_on_a_display_of_another_scale() {
        let cx = &mut crate::test_frames::TestPage::new();
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        let source = format!(
            "Ask [@GPT](tcode-agent://codex/gpt-5.4)\n\n| Row |\n| --- |\n{}\nEnd.",
            "| text |\n".repeat(20)
        );
        let mut message = None;
        let (_, cx) = cx.mount(|window, cx| {
            let view = cx.model(|cx| MultiBlockRoot {
                markdown: cx.model(|cx| MarkdownState::new(&source, cx)),
            });
            message = Some(view.read(cx).markdown.clone());
            crate::overlay::Root::new(view, window, cx)
        });
        let message = message.unwrap();
        cx.resize(fuju::Size::new(500., 2000.));
        for scale in [2., 1., 1.25] {
            cx.simulate_scale_factor_change(scale);
            cx.flush();
            draw_win(cx);
            let last = cx.bounds("markdown-block-2").unwrap();
            let bottom = message.read_with(cx, |state, _| state.bounds.bottom());
            assert!(
                (bottom - last.bottom()).abs() < 0.5,
                "at scale {scale} the message ends at {bottom:?}, its last block at {:?}",
                last.bottom()
            );
        }
    }

    #[test]
    fn a_wrapped_inline_code_link_keeps_its_text_and_target() {
        let cx = &mut crate::test_frames::TestPage::new();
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
            let start = fuju::Point::new(first.bounds.left(), first.bounds.center().y);
            let end = fuju::Point::new(last.bounds.right(), last.bounds.center().y);
            assert!(end.y > start.y && end.x <= state.bounds.right());
            (start, end, last.bounds.center())
        });
        assert_eq!(copy_after_drag(cx, start, end), code);
        cx.click_at(click, Modifiers::default());
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com"));
    }

    #[test]
    fn cross_view_drag_copies_in_document_order() {
        let cx = &mut crate::test_frames::TestPage::new();
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        let (_, cx) = cx.mount(|_, cx| CrossViewRoot::new(cx));
        cx.flush();
        draw_win(cx);
        assert_eq!(
            copy_after_drag(cx, fuju::Point::new(1., 15.), fuju::Point::new(300., 70.)),
            "Hello world\nSecond message"
        );
    }

    #[test]
    fn drag_across_mixed_blocks_copies_every_block_kind() {
        let cx = &mut crate::test_frames::TestPage::new();
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        for (source, expected) in [
            ("Alpha beta\n\nGamma delta", "Alpha beta\nGamma delta"),
            (
                "# Title\n\nIntro para\n\n- item one\n- item two\n\n```\ncode line\n```\n\nTail para",
                "Title\nIntro para\nitem one\nitem two\ncode line\nTail para",
            ),
        ] {
            let (view, cx) = cx.mount(|_, cx| MultiBlockRoot::with_text(source, cx));
            cx.flush();
            draw_win(cx);
            let (start, end) = view.read_with(cx, |root, cx| {
                let state = root.markdown.read(cx);
                let first = state.list_state.bounds_for_item(0).unwrap();
                let last = state
                    .list_state
                    .bounds_for_item(state.list_state.len() - 1)
                    .unwrap();
                (
                    fuju::Point::new(1., first.center().y),
                    fuju::Point::new(300., last.center().y),
                )
            });
            assert_eq!(copy_after_drag(cx, start, end), expected, "{source:?}");
        }
    }

    #[test]
    fn link_click_survives_pixel_jitter_but_not_a_drag() {
        let cx = &mut crate::test_frames::TestPage::new();
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        let (view, cx) = cx.mount(|_, cx| RightClickRoot::new(cx));
        let cx: &mut Driver = cx;
        cx.flush();
        draw_win(cx);

        let link_pos = view.read_with(cx, |root, cx| {
            let link = root
                .markdown
                .read(cx)
                .list_state
                .bounds_for_item(1)
                .unwrap();
            fuju::Point::new(5., link.center().y)
        });

        let far = fuju::Point::new(link_pos.x + 60., link_pos.y);
        cx.press(link_pos, PointerButton::Primary, Modifiers::default());
        cx.move_to(far, Modifiers::default());
        cx.release(far, PointerButton::Primary, Modifiers::default());
        assert_eq!(cx.opened_url(), None, "a drag must not open the link");

        let jittered = fuju::Point::new(link_pos.x + 1., link_pos.y + 1.);
        cx.press(link_pos, PointerButton::Primary, Modifiers::default());
        cx.move_to(jittered, Modifiers::default());
        cx.release(jittered, PointerButton::Primary, Modifiers::default());
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com"));
    }

    fn right_click_window(cx: &mut TestPage) -> (Model<RightClickRoot>, &mut Driver) {
        let view = Rc::new(std::cell::OnceCell::new());
        let (_, cx) = cx.mount({
            let view = view.clone();
            move |window, cx| {
                let root = cx.model(RightClickRoot::new);
                view.set(root.clone()).ok().unwrap();
                crate::overlay::Root::new(root, window, cx)
            }
        });
        (view.get().unwrap().clone(), cx)
    }

    #[test]
    fn link_context_menu_action_opens_the_url() {
        let cx = &mut crate::test_frames::TestPage::new();
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        cx.update(crate::widgets::menu::init);
        let (view, cx) = right_click_window(cx);
        cx.flush();
        draw_win(cx);

        let link_pos = view.read_with(cx, |root, cx| {
            let link = root
                .markdown
                .read(cx)
                .list_state
                .bounds_for_item(1)
                .unwrap();
            fuju::Point::new(5., link.center().y)
        });
        right_click_menu(cx, link_pos);

        cx.keys("down down enter");
        cx.flush();
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com"));
    }

    #[test]
    fn right_click_on_text_opens_the_selection_menu_and_is_swallowed() {
        let cx = &mut crate::test_frames::TestPage::new();
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        cx.update(crate::widgets::menu::init);
        let (view, cx) = right_click_window(cx);
        cx.flush();
        draw_win(cx);

        let (text_pos, link_pos) = view.read_with(cx, |root, cx| {
            let state = root.markdown.read(cx);
            let text = state.list_state.bounds_for_item(0).unwrap();
            let link = state.list_state.bounds_for_item(1).unwrap();
            (
                fuju::Point::new(5., text.center().y),
                fuju::Point::new(5., link.center().y),
            )
        });

        cx.press(text_pos, PointerButton::Secondary, Modifiers::default());
        cx.release(text_pos, PointerButton::Secondary, Modifiers::default());
        cx.flush();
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

        cx.keys("down enter");
        cx.flush();
        draw_win(cx);
        let markdown = view.read_with(cx, |root, _| root.markdown.clone());
        assert_eq!(selected_in(&markdown, cx), "Alpha beta\nclick");
        cx.press(text_pos, PointerButton::Secondary, Modifiers::default());
        cx.release(text_pos, PointerButton::Secondary, Modifiers::default());
        cx.flush();
        draw_win(cx);
        cx.keys("down enter");
        cx.flush();
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("Alpha beta\nclick")
        );

        cx.press(link_pos, PointerButton::Secondary, Modifiers::default());
        cx.release(link_pos, PointerButton::Secondary, Modifiers::default());
        cx.flush();
        draw_win(cx);
        let bubbled = view.read_with(cx, |root, _| *root.bubbled_right_clicks.borrow());
        assert_eq!(bubbled, 0, "right-click on a link must not propagate");
        let focused = cx.update(|window, cx| window.focused(cx));
        assert!(
            focused.is_some_and(|focused| focused != markdown_focus),
            "a link right-click must open and focus the context menu"
        );
    }

    #[test]
    fn copy_from_the_menu_of_a_right_click_on_the_selection_copies_it() {
        let cx = &mut crate::test_frames::TestPage::new();
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        cx.update(crate::widgets::menu::init);
        let (view, cx) = right_click_window(cx);
        view.update(cx, |root, cx| {
            root.markdown.update(cx, |md, cx| {
                md.set_text("```text\nfirst line\nsecond\n```", cx)
            })
        });
        cx.flush();
        draw_win(cx);
        let line = cx.bounds("markdown-code-line-0").unwrap();
        let (start, end) = (
            fuju::Point::new(line.left() + 1., line.center().y),
            fuju::Point::new(line.right() - 1., line.center().y),
        );
        assert_eq!(copy_after_drag(cx, start, end), "first line");

        let inside = fuju::Point::new(line.left() + 20., line.center().y);
        right_click_menu(cx, inside);
        let copy = cx.bounds("menu-item-0").expect("menu opens").center();
        cx.click_at(copy, Modifiers::default());
        cx.flush();
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("first line")
        );
    }

    #[test]
    fn a_long_press_saves_an_image_to_the_phones_photos() {
        let cx = &mut crate::test_frames::TestPage::new();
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
            cx.set_global(crate::store::images::Download(std::rc::Rc::new(
                move |request| {
                    let path = url::Url::parse(&request).unwrap().path().to_owned();
                    let (_, body) = served
                        .iter()
                        .find(|(name, _)| path.ends_with(name))
                        .expect("a served picture");
                    let body = body.clone();
                    Box::pin(async move { Ok(body) })
                },
            )));
        });
        crate::test_frames::resize_phone(cx);
        let mut photo = |name: &str| {
            view.update(cx, |root, cx| {
                root.markdown.update(cx, |markdown, cx| {
                    markdown.set_text(&format!("![shot](https://example.com/{name})"), cx)
                })
            });
            crate::test_frames::draw_settled(cx);
            crate::test_frames::long_press_at(cx, fuju::Point::new(20., 20.));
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
    #[test]
    fn an_image_is_copied_as_a_png_whatever_it_was() {
        let cx = &mut crate::test_frames::TestPage::new();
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
                cx.set_global(crate::store::images::Download(std::rc::Rc::new(
                    move |_| {
                        let body = body.clone();
                        Box::pin(async move { Ok(body) })
                    },
                )));
                cx.copy_text(String::new());
            });
            view.update(cx, |root, cx| {
                root.markdown.update(cx, |markdown, cx| {
                    markdown.set_text(&format!("![shot](https://example.com/{name})"), cx)
                })
            });
            crate::test_frames::draw_settled(cx);
            right_click_menu(cx, fuju::Point::new(20., 20.));
            crate::test_frames::draw_settled(cx);
            crate::test_frames::click(cx, "menu-item-4");
            cx.flush();
            let copied = cx
                .clipboard_png()
                .unwrap_or_else(|| panic!("{name} is copied as an image"));
            assert_eq!(
                image::guess_format(copied).unwrap(),
                image::ImageFormat::Png,
                "{name}"
            );
            image::load_from_memory_with_format(copied, image::ImageFormat::Png)
                .expect("the bytes are a PNG");
        }
    }

    #[test]
    fn a_long_press_on_a_code_blocks_copy_button_saves_the_code() {
        let cx = &mut crate::test_frames::TestPage::new();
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

    #[test]
    fn inline_formula_menu_copies_latex_and_switches_to_source() {
        let cx = &mut crate::test_frames::TestPage::new();
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        cx.update(crate::widgets::menu::init);
        let (view, cx) = right_click_window(cx);
        view.update(cx, |root, cx| {
            root.markdown
                .update(cx, |md, cx| md.set_text("before $x^2$ after", cx))
        });
        cx.flush();
        draw_win(cx);
        let formula = cx.bounds("math-glyph-0").unwrap().center();
        let menu = |keys: &str, cx: &mut Driver| {
            right_click_menu(cx, formula);
            cx.keys(keys);
            cx.flush();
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
        assert!(cx.bounds("math-glyph-0").is_none());
        menu("down down down enter", cx);
        assert!(cx.bounds("math-glyph-0").is_some());
    }
}
