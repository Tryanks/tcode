use crate::ui_prelude::*;
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Weak};

use crate::scene::{Activation, Block};
use crate::widgets::copy::{action_button, copy_button};
use crate::widgets::menu::{ContextMenuExt as _, CopyText, PopupMenu};

use crate::markdown::parse::ParsedDocument;
use crate::markdown::{MarkdownState, MarkdownView, MenuExtension};
use tcode_core::session::TimelineEntry;

use super::super::model::{MdSync, md_sync};
use super::super::{AskAboutSelection, ForkThroughTurn, QuoteSelection, TimelineView};

pub(crate) struct MdState {
    pub(crate) state: Model<MarkdownState>,
    pub(crate) synced: Arc<str>,
    synced_from: Weak<TimelineEntry>,
    streaming: Cell<bool>,
    pub(crate) quotes: Option<crate::session::Subscription>,
}

impl MdState {
    pub(crate) fn new(text: &str, cx: &mut ClientUi) -> Self {
        Self {
            state: cx.model(|cx| MarkdownState::new(text, cx)),
            synced: Arc::from(text),
            synced_from: Weak::new(),
            streaming: Cell::new(false),
            quotes: None,
        }
    }

    pub(crate) fn from_parsed(text: &str, parsed: ParsedDocument, cx: &mut ClientUi) -> Self {
        Self {
            state: cx.model(|cx| MarkdownState::from_parsed(text, parsed, cx)),
            synced: Arc::from(text),
            synced_from: Weak::new(),
            streaming: Cell::new(false),
            quotes: None,
        }
    }

    pub(crate) fn in_scene(self, scene: &crate::motion::Epoch, cx: &mut ClientUi) -> Self {
        self.state.update(cx, |state, _| state.set_scene(scene));
        self
    }

    pub(crate) fn set_streaming(&self, streaming: bool, cx: &mut ClientUi) {
        if self.streaming.replace(streaming) != streaming {
            self.state
                .update(cx, |state, cx| state.set_streaming(streaming, cx));
        }
    }

    pub(crate) fn settle(&self, cx: &mut ClientUi) {
        if self.state.read(cx).revealing() {
            self.state.update(cx, |state, cx| state.settle(cx));
        }
    }

    pub(crate) fn synced_from(&self, entry: &Arc<TimelineEntry>) -> bool {
        std::ptr::eq(self.synced_from.as_ptr(), Arc::as_ptr(entry))
    }

    pub(crate) fn sync_from(
        &mut self,
        entry: &Arc<TimelineEntry>,
        text: String,
        cx: &mut ClientUi,
    ) {
        self.sync(text, cx);
        self.synced_from = Arc::downgrade(entry);
    }

    pub(crate) fn sync(&mut self, text: String, cx: &mut ClientUi) {
        match md_sync(&self.synced, &text) {
            MdSync::Noop => {}
            MdSync::Push(delta) => {
                self.state
                    .update(cx, |state, cx| state.push_str(&delta, cx));
                self.synced = Arc::from(text);
            }
            MdSync::Reset => {
                self.state.update(cx, |state, cx| state.set_text(&text, cx));
                self.synced = Arc::from(text);
            }
        }
    }
}

pub(crate) struct AssistantData<'a> {
    pub(crate) image_host: crate::store::ImageHost,
    pub(crate) id: &'a str,
    pub(crate) copy_text: Arc<str>,
    pub(crate) summarized: bool,
    pub(crate) cwd: &'a Path,
    pub(crate) markdown: Option<Model<MarkdownState>>,
    pub(crate) pinned: bool,
    pub(crate) compact: bool,
    pub(crate) actions: MessageActions,
    pub(crate) fork: Option<TurnFork>,
    pub(crate) quote: Option<QuoteMenu>,
    pub(crate) copied: bool,
    pub(crate) hover: crate::motion::ListHover,
    pub(crate) motion: crate::motion::owned::Owned,
}

#[derive(Clone)]
pub(crate) struct QuoteMenu {
    pub(crate) timeline: crate::session::WeakModel<TimelineView>,
    pub(crate) ask: bool,
}

#[derive(Clone)]
pub(crate) struct TurnFork {
    pub(crate) turn: usize,
    pub(crate) blocked: bool,
    pub(crate) on_fork: ForkHandler,
}

type ForkHandler = Rc<dyn Fn(usize, &mut Surface, &mut ClientUi)>;

impl PartialEq for TurnFork {
    fn eq(&self, other: &Self) -> bool {
        (self.turn, self.blocked) == (other.turn, other.blocked)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MessageActions {
    None,
    Below,
    InFooter,
}

fn hover_key(id: &str) -> SmolStr {
    ss!("assistant-{id}")
}

#[derive(Clone)]
pub(crate) struct EndingActions {
    pub(crate) id: String,
    pub(crate) copied: bool,
    pub(crate) compact: bool,
    pub(crate) fork: Option<TurnFork>,
}

impl EndingActions {
    pub(crate) fn render(
        &self,
        hover: &crate::motion::ListHover,
        motion: &crate::motion::owned::Owned,
        text: &Arc<str>,
        on_copy: impl Fn(&Activation, &mut Surface, &mut ClientUi) + 'static,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Widget {
        let key = format!("assistant:{}", self.id);
        let selector = format!("copy-{key}");
        let (focus, focused) = crate::motion::focus_ring::focus_reveal(
            &ViewKey::from(SmolStr::from(selector.clone())),
            true,
            window,
            cx,
        );
        let fork_selector = format!("fork-{}", self.id);
        let (fork_focus, fork_focused) = crate::motion::focus_ring::focus_reveal(
            &ViewKey::from(SmolStr::from(fork_selector)),
            true,
            window,
            cx,
        );
        let reveal = if self.compact {
            1.
        } else {
            hover
                .reveal(&hover_key(&self.id), window, cx)
                .max(focused)
                .max(fork_focused)
        };
        let copy = copy_button(&key, self.copied, self.compact, on_copy, cx)
            .touch_in_row(self.compact)
            .focus_target(&focus)
            .motion(motion)
            .dbg(selector)
            .context_menu({
                let items = message_items(text.clone(), "message.md");
                move |menu, window, cx| items(menu, window, cx)
            })
            .touch(crate::window_seam::is_mobile(cx));
        let fork = fork_action(
            &self.id,
            self.fork.clone(),
            Some(fork_focus),
            self.compact,
            motion,
            window,
            cx,
        );
        action_row(self.compact)
            .opacity(reveal)
            .child(kids!(hstack().gap(ACTION_GAP).items_center(), copy, ..fork))
            .widget()
    }

    pub(crate) fn on_hover(
        &self,
        hover: &crate::motion::ListHover,
    ) -> Option<impl Fn(&bool, &mut Surface, &mut ClientUi) + 'static> {
        (!self.compact).then(|| hover.on_hover(hover_key(&self.id)))
    }
}

fn fork_action(
    id: &str,
    fork: Option<TurnFork>,
    focus: Option<crate::session::Focus>,
    compact: bool,
    motion: &crate::motion::owned::Owned,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Option<Widget> {
    let selector = format!("fork-{id}");
    motion
        .shown(ss!("fork-fold-{id}"), fork, window, cx)
        .map(|shown| {
            let TurnFork {
                turn,
                blocked,
                on_fork,
            } = shown.value.clone();
            let button = action_button(
                SmolStr::from(selector.clone()),
                IconName::GitBranch,
                if blocked {
                    tr_s!("fork.blocked")
                } else {
                    tr_s!("fork.action")
                },
                cx,
            )
            .disabled(blocked)
            .touch_in_row(compact)
            .motion(motion)
            .dbg(selector)
            .on_activate(move |_, window, cx| on_fork(turn, window, cx));
            let button = match &focus {
                Some(focus) => button.focus_target(focus),
                None => button,
            };
            shown.fold_across_gap(ACTION_GAP, button.widget())
        })
}

pub(crate) fn message_items(text: Arc<str>, file: &'static str) -> MenuExtension {
    Rc::new(move |menu: PopupMenu, _: &mut Surface, cx: &mut ClientUi| {
        menu.menu(tr_s!("chat.copy_message"), CopyText(text.to_string()))
            .save_text(tr_s!("chat.save_message"), file, text.to_string(), cx)
    })
}

fn answer_menu_items(
    id: &str,
    text: Arc<str>,
    fork: Option<TurnFork>,
    quote: Option<QuoteMenu>,
) -> MenuExtension {
    let message = message_items(text, "message.md");
    let id = id.to_owned();
    Rc::new(
        move |menu: PopupMenu, window: &mut Surface, cx: &mut ClientUi| {
            let quoted = quote.as_ref().filter(|quote| {
                quote
                    .timeline
                    .upgrade()
                    .and_then(|timeline| timeline.read(cx).selected_quote(cx))
                    .is_some_and(|(source, _)| source.entry_id == id)
            });
            let menu = match quoted {
                Some(quote) => {
                    let menu = menu.menu(tr_s!("quote.action"), QuoteSelection);
                    let menu = if quote.ask {
                        menu.menu(tr_s!("side_question.action"), AskAboutSelection)
                    } else {
                        menu
                    };
                    menu.separator()
                }
                None => menu,
            };
            let menu = message(menu, window, cx);
            match &fork {
                Some(fork) => menu.separator().menu_with_enable(
                    tr_s!("fork.action"),
                    ForkThroughTurn { turn: fork.turn },
                    !fork.blocked,
                ),
                None => menu,
            }
        },
    )
}

const MESSAGE_GAP: f32 = 2.;
const ACTION_GAP: f32 = 2.;

pub(crate) fn assistant(
    data: AssistantData<'_>,
    on_copy: impl Fn(&Activation, &mut Surface, &mut ClientUi) + 'static,
    cx: &ClientUi,
) -> Widget {
    let AssistantData {
        image_host,
        id,
        copy_text,
        summarized,
        cwd,
        markdown,
        pinned,
        compact,
        actions,
        fork,
        quote,
        copied,
        hover,
        motion,
    } = data;
    let menu_items = answer_menu_items(id, copy_text.clone(), fork.clone(), quote);
    let content = markdown.map_or_else(
        || block().child(copy_text.to_string()).widget(),
        |markdown| {
            MarkdownView::new(&markdown)
                .compact_headings(true)
                .selectable(true)
                .image_host(image_host)
                .base_dir(cwd)
                .menu_extension(menu_items.clone())
                .widget()
        },
    );
    let body = block()
        .fill_width()
        .text_token(&crate::typography::chat_prose(cx))
        .child(content);
    let message = kids!(
        vstack().fill_width().items_start().gap(MESSAGE_GAP),
        body,
        if summarized => block()
            .text_xs_tok(cx)
            .muted_fg(cx)
            .child(tr!("chat.message_summarized"))
    );
    let margin_menu = move |menu: PopupMenu, window: &mut Surface, cx: &mut ModelCx<PopupMenu>| {
        menu_items(menu, window, cx)
    };

    let copy_menu = margin_menu.clone();
    let hover_key = hover_key(id);
    let fold_id = ss!("assistant-actions-{id}");
    let fork_id = id.to_owned();
    let key = format!("assistant:{id}");
    let below = actions == MessageActions::Below;
    let reveals = !compact
        && match actions {
            MessageActions::None => false,
            MessageActions::Below => !pinned,
            MessageActions::InFooter => true,
        };
    let on_hover = hover.on_hover(hover_key.clone());
    kids!(
        vstack()
            .id(hover_key.clone())
            .fill_width()
            .items_start()
            .when(reveals, |message| message.on_hover(on_hover)),
        message,
        crate::motion::Sampled::new(move |window, cx| {
            match motion.shown_if(fold_id, below, window, cx) {
                Some(fold) => {
                    let reveal = hover.reveal(&hover_key, window, cx);
                    let actions = kids!(
                        hstack().gap(ACTION_GAP).items_center(),
                        copy_button(&key, copied, compact, on_copy, cx)
                            .touch_in_row(compact)
                            .motion(&motion)
                            .dbg(format!("copy-{key}"))
                            .context_menu(copy_menu)
                            .touch(crate::window_seam::is_mobile(cx)),
                        ..fork_action(&fork_id, fork.clone(), None, compact, &motion, window, cx,)
                    );
                    fold.fold(
                        block()
                            .pad_top(MESSAGE_GAP)
                            .child(reserve_action_row(actions, reveal, pinned, compact)),
                    )
                }
                None => crate::empty(),
            }
        })
    )
    .context_menu(margin_menu)
    .widget()
}

pub(crate) fn reserve_action_row(
    actions: impl IntoWidget,
    reveal: f32,
    pinned: bool,
    compact: bool,
) -> Block {
    action_row(compact)
        .when(!pinned && !compact, |this| {
            this.opacity(reveal)
                .when(reveal <= 0., |this| this.invisible())
        })
        .child(actions)
}

fn action_row(compact: bool) -> Block {
    block()
        .height(if compact {
            crate::material::TOUCH_TARGET
        } else {
            crate::material::CHAT_ACTION_ROW_HEIGHT
        })
        .horizontal()
        .items_center()
}

#[cfg(test)]
mod tests {
    use super::MdState;
    use crate::chat::model::plain_text_as_markdown;
    use crate::markdown::MarkdownState;
    use crate::session::Model;
    use crate::test_frames::Driver;

    fn rendered(state: &Model<MarkdownState>, cx: &mut Driver) -> String {
        state.read_with(cx, |state, _| state.rendered_text())
    }

    fn rendered_links(state: &Model<MarkdownState>, cx: &mut Driver) -> Vec<(String, String)> {
        use crate::markdown::nodes::BlockNode;
        fn collect(block: &BlockNode, out: &mut Vec<(String, String)>) {
            match block {
                BlockNode::Root { children }
                | BlockNode::Blockquote { children }
                | BlockNode::List { children, .. }
                | BlockNode::ListItem { children, .. } => {
                    for child in children {
                        collect(child, out);
                    }
                }
                BlockNode::Paragraph(paragraph)
                | BlockNode::Heading {
                    children: paragraph,
                    ..
                } => {
                    for inline in &paragraph.children {
                        for (range, mark) in &inline.marks {
                            if let Some(link) = &mark.link {
                                out.push((
                                    inline.text[range.clone()].to_owned(),
                                    link.url.to_string(),
                                ));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        state.read_with(cx, |state, _| {
            let mut links = Vec::new();
            collect(&state.parsed_root(), &mut links);
            links
        })
    }

    #[test]
    fn plain_text_markdown_escapes_inline_and_block_syntax() {
        let cx = &mut crate::test_frames::Driver::new();
        cx.with_client(crate::test_client::init);
        cx.with_client(crate::markdown::init);
        let cases = [
            "*not italic* _nor this_ **nor bold**",
            "# not a heading",
            "- not a list",
            "1. not a list",
            "`not code`",
            "before\n``` not a fence\n``` still not a fence",
            "[not a link](https://example.com)",
            "callbacks[key](key)",
            "你好，世界！（测试）",
            "&#32; literal entity",
            "<div>not html</div>",
            r"Literal \(x_i\), \[y^2\], $z$ and $$w$$",
        ];

        let cases = cases
            .into_iter()
            .map(|input| (input, format!("{input}\n")))
            .chain([
                ("line one\nline two", "line one\nline two\n".into()),
                ("para one\n\npara two", "para one\npara two\n".into()),
                (
                    "    let x = 1;\n        nested();",
                    "    let x = 1;\n        nested();\n".into(),
                ),
                ("\tindented with a tab", "\tindented with a tab\n".into()),
            ]);
        for (input, expected) in cases {
            let markdown = plain_text_as_markdown(input);
            let state = cx.with_client(|cx| cx.model(|cx| MarkdownState::new(&markdown, cx)));
            assert_eq!(rendered(&state, cx), expected, "input: {input:?}");
            assert!(
                rendered_links(&state, cx).is_empty(),
                "input should not create links: {input:?}"
            );
        }
    }

    #[test]
    fn plain_text_markdown_renders_composer_mentions_as_hyperlinks() {
        let cx = &mut crate::test_frames::Driver::new();
        use tcode_core::mention::{AgentTarget, MentionRef, link};
        cx.with_client(crate::test_client::init);
        cx.with_client(crate::markdown::init);

        let dir = link(".agents", &MentionRef::DecodedPath(".agents".into()));
        let file = link(
            "annotations.rs",
            &MentionRef::DecodedPath("crates/core/src/annotations.rs".into()),
        );
        let special = link(
            "*[a_b]*.md",
            &MentionRef::DecodedPath("dir/*[a_b]*.md".into()),
        );
        let thread = link(
            "Fix *panic* in [PR #1]",
            &MentionRef::thread("ee74292a-4887-4f96-9cf4-f871786e133d"),
        );
        let agent = link(
            "gpt-5.4:codex",
            &MentionRef::Agent {
                target: AgentTarget::Model(tcode_core::collaboration::ModelRef {
                    provider: agent::ProviderKind::Codex,
                    profile_id: None,
                    model: "gpt-5.4".into(),
                }),
                machine: None,
            },
        );
        let input = format!("{dir}\n{thread}\n{agent}\n看{file} and [prefix {special}\n!{file}");

        let markdown = plain_text_as_markdown(&input);
        let state = cx.with_client(|cx| cx.model(|cx| MarkdownState::new(&markdown, cx)));
        assert_eq!(
            rendered(&state, cx),
            "@.agents\n@Fix *panic* in [PR #1]\n@gpt-5.4:codex\n看@annotations.rs and [prefix @*[a_b]*.md\n!@annotations.rs\n"
        );
        assert_eq!(
            rendered_links(&state, cx),
            vec![
                ("@.agents".into(), ".agents".into()),
                (
                    "@Fix *panic* in [PR #1]".into(),
                    "tcode-thread://ee74292a-4887-4f96-9cf4-f871786e133d".into(),
                ),
                (
                    "@gpt-5.4:codex".into(),
                    "tcode-agent://codex/gpt-5.4".into(),
                ),
                (
                    "@annotations.rs".into(),
                    "crates/core/src/annotations.rs".into(),
                ),
                ("@*[a_b]*.md".into(), "dir/*%5Ba_b%5D*.md".into()),
                (
                    "@annotations.rs".into(),
                    "crates/core/src/annotations.rs".into(),
                ),
            ]
        );
    }

    #[test]
    fn a_message_shows_its_latest_text_across_append_rewrite_shrink_and_clear() {
        let cx = &mut crate::test_frames::Driver::new();
        cx.with_client(crate::test_client::init);
        cx.with_client(crate::markdown::init);
        let mut md = cx.with_client(|cx| MdState::new("", cx));
        for (text, expected) in [
            ("", ""),
            ("Seed", "Seed\n"),
            ("Seed", "Seed\n"),
            ("Seed tail 文", "Seed tail 文\n"),
            ("Replacement", "Replacement\n"),
            ("Replace", "Replace\n"),
            ("new", "new\n"),
            ("new **value**", "new value\n"),
            ("", ""),
        ] {
            cx.with_client(|cx| md.sync(text.into(), cx));
            assert_eq!(rendered(&md.state, cx), expected);
        }
    }

    #[test]
    fn a_marker_still_arriving_is_not_shown_until_it_is_whole_or_the_message_ends() {
        let cx = &mut crate::test_frames::Driver::new();
        cx.with_client(crate::test_client::init);
        cx.with_client(crate::markdown::init);
        let whole = "Here: :codex-file-citation{path=\"/out/a.pdf\"} done";
        let mut md = cx.with_client(|cx| MdState::new("", cx));
        cx.with_client(|cx| md.set_streaming(true, cx));
        for end in 1..=whole.len() {
            cx.with_client(|cx| md.sync(whole[..end].into(), cx));
            let shown = rendered(&md.state, cx);
            assert!(
                "Here: a.pdf done".starts_with(shown.trim_end()),
                "{shown:?} after {:?}",
                &whole[..end]
            );
        }
        assert_eq!(rendered(&md.state, cx), "Here: a.pdf done\n");

        let cut = "Here: :codex-file-citation{path=\"/out";
        let mut md = cx.with_client(|cx| MdState::new("", cx));
        cx.with_client(|cx| {
            md.set_streaming(true, cx);
            md.sync(cut.into(), cx);
        });
        assert_eq!(rendered(&md.state, cx), "Here:\n");
        cx.with_client(|cx| md.set_streaming(false, cx));
        assert_eq!(rendered(&md.state, cx), format!("{cut}\n"));
    }
}
