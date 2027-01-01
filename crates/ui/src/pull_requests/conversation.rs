use crate::motion::STEP;
use std::rc::Rc;

use crate::scene::Decorate as _;
use crate::scene::list;
use tcode_core::pull_request::PullRequestState;
use tcode_protocol::{
    PullRequestAction, PullRequestActionResult, PullRequestCapabilities, PullRequestComment,
    PullRequestReaction, PullRequestReactionContent, PullRequestRead, PullRequestReadResponse,
    PullRequestReviewState, PullRequestReviewThread,
};

use super::compose::{EditorSpec, Sheet, Slot, Write};
use super::detail::{PullRequestView, Replies, Tab, ago_rfc3339, reason};
use crate::ui_prelude::*;
use crate::{
    markdown::ImageResolver, markdown::MarkdownState, markdown::MarkdownView, material,
    store::MediaState, store::pull_request_media, store::pull_request_media_state,
    widgets::Popover, widgets::menu::CopyText, widgets::menu::DropdownMenu as _,
    widgets::menu::OpenUrl, widgets::tooltip::Tooltip,
};
crate::tr_scope!("pull_requests.");

crate::actions!(tcode_pull_requests @partial =>
    pub(super) enum CommentMenu {
        Edit { id: String },
        EditDescription,
        Quote { id: String, thread: Option<String> },
        React { id: String },
    }
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Item {
    Notice,
    Meta,
    Description,
    Comment(usize),
    Thread(usize),
    Event(PullRequestState, String),
    PendingReview,
    Composer,
}

pub(super) fn visible_body(body: &str) -> Option<String> {
    let mut visible = String::new();
    let mut rest = body;
    while let Some(start) = rest.find("<!--") {
        visible.push_str(&rest[..start]);
        rest = rest[start..]
            .find("-->")
            .map_or("", |end| &rest[start + end + 3..]);
    }
    visible.push_str(rest);
    let visible = visible.trim().to_owned();
    (!visible.is_empty()).then_some(visible)
}

fn reaction_name(content: PullRequestReactionContent) -> &'static str {
    match content {
        PullRequestReactionContent::ThumbsUp => "pull_requests.reactions.thumbs_up",
        PullRequestReactionContent::ThumbsDown => "pull_requests.reactions.thumbs_down",
        PullRequestReactionContent::Laugh => "pull_requests.reactions.laugh",
        PullRequestReactionContent::Hooray => "pull_requests.reactions.hooray",
        PullRequestReactionContent::Confused => "pull_requests.reactions.confused",
        PullRequestReactionContent::Heart => "pull_requests.reactions.heart",
        PullRequestReactionContent::Rocket => "pull_requests.reactions.rocket",
        PullRequestReactionContent::Eyes => "pull_requests.reactions.eyes",
    }
}

fn reaction_emoji(content: PullRequestReactionContent) -> &'static str {
    match content {
        PullRequestReactionContent::ThumbsUp => "👍",
        PullRequestReactionContent::ThumbsDown => "👎",
        PullRequestReactionContent::Laugh => "😄",
        PullRequestReactionContent::Hooray => "🎉",
        PullRequestReactionContent::Confused => "😕",
        PullRequestReactionContent::Heart => "❤️",
        PullRequestReactionContent::Rocket => "🚀",
        PullRequestReactionContent::Eyes => "👀",
    }
}

fn reply_field(cx: &ClientUi) -> crate::scene::Block {
    crate::scene::block()
        .height(material::input_height(false))
        .pad_x(8.0)
        .horizontal()
        .items_center()
        .round(material::radius_input(cx))
        .border(1.)
        .border_color(cx.theme().input)
        .background(cx.theme().background)
        .text_body(false, cx)
        .muted_fg(cx)
        .child(fade_text(t!("compose.reply_row")))
}

fn fade_on_edit(comment: &str, editor: Option<Widget>, text: Option<Widget>) -> Option<Widget> {
    if editor.is_none() && text.is_none() {
        return None;
    }
    let id = ss!("pr-comment-editing-{comment}");
    let editing = editor.is_some();
    Some(
        crate::motion::Sampled::new(move |window, cx| {
            let fade = crate::motion::CrossFade::binary(id, editing, window, cx);
            let layers = [(0, text), (1, editor)]
                .into_iter()
                .filter_map(|(layer, element)| element.map(|element| (layer, element)));
            fade.render(layers).full_min().widget()
        })
        .widget(),
    )
}

fn reaction_chip(id: SmolStr, label: String, own: bool, cx: &ClientUi) -> Button {
    Button::new(id)
        .ghost()
        .outline_sm()
        .round(material::radius_chip(cx))
        .selected(own)
        .aria_label(label)
        .text_xs_tok(cx)
}

impl super::detail::ConversationView {
    fn sync_rows(
        &mut self,
        items: Vec<Item>,
        conversation: Option<&tcode_protocol::PullRequestConversation>,
        pending: usize,
        cx: &ClientUi,
    ) {
        if self.rows == items {
            return;
        }
        let keys = item_keys(&items, conversation);
        if !self.keys.is_empty() && !cx.reduce_motion() {
            let top = self.list.top();
            let viewport = self.list.viewport();
            let shown = (top.index..self.rows.len())
                .take_while(|index| {
                    self.list.bounds_for_item(*index).is_some_and(|bounds| {
                        bounds.y < viewport.bottom() && bounds.bottom() >= viewport.y
                    })
                })
                .count();
            let reach = top.index..top.index + shown;
            let at = cx.clock().now();
            let changed = crate::motion::list_rows::changes(&self.keys, &keys);
            for (index, arrival) in changed.arrived {
                if reach.contains(&index) {
                    self.arrivals.arrive(keys[index], arrival, (), at);
                }
            }
            if let Some(drawn) = &self.drawn {
                for (index, attach) in changed.left {
                    if index < top.index + shown && index >= top.index {
                        let left = LeftRow {
                            item: self.rows[index].clone(),
                            conversation: drawn.clone(),
                            pending: self.drawn_pending,
                        };
                        self.arrivals.leave(self.keys[index], left, attach, at);
                    }
                }
            }
        }
        crate::diff::list::reconcile_rows(&self.list, &self.rows, &items);
        self.rows = items;
        self.keys = keys;
        self.drawn = conversation.cloned().map(Rc::new);
        self.drawn_pending = pending;
    }
}

#[derive(Clone)]
pub(super) struct LeftRow {
    item: Item,
    conversation: Rc<tcode_protocol::PullRequestConversation>,
    pending: usize,
}

fn item_keys(
    items: &[Item],
    conversation: Option<&tcode_protocol::PullRequestConversation>,
) -> Vec<u64> {
    let key = |name: &dyn Fn(&mut std::hash::DefaultHasher)| {
        use std::hash::Hasher as _;
        let mut hasher = std::hash::DefaultHasher::new();
        name(&mut hasher);
        hasher.finish()
    };
    items
        .iter()
        .map(|item| {
            use std::hash::Hash as _;
            key(&|hasher| match item {
                Item::Comment(index) => (
                    "comment",
                    conversation
                        .and_then(|conversation| conversation.comments.get(*index))
                        .map(|comment| comment.id.as_str()),
                )
                    .hash(hasher),
                Item::Thread(index) => (
                    "thread",
                    conversation
                        .and_then(|conversation| conversation.threads.get(*index))
                        .map(|thread| thread.id.as_str()),
                )
                    .hash(hasher),
                Item::Event(state, at) => ("event", format!("{state:?}"), at).hash(hasher),
                other => format!("{other:?}").hash(hasher),
            })
        })
        .collect()
}

impl PullRequestView {
    fn items(&self, cx: &ClientUi) -> Vec<Item> {
        let Some(conversation) = self.page().and_then(|page| page.conversation.data.as_ref())
        else {
            return Vec::new();
        };
        let mut timed: Vec<(String, Item)> = Vec::new();
        for (index, comment) in conversation.comments.iter().enumerate() {
            if visible_body(&comment.body).is_some() || comment.review_state.is_some() {
                timed.push((comment.created_at.clone(), Item::Comment(index)));
            }
        }
        for (index, thread) in conversation.threads.iter().enumerate() {
            let at = thread
                .comments
                .first()
                .map(|comment| comment.created_at.clone())
                .unwrap_or_default();
            timed.push((at, Item::Thread(index)));
        }
        if let Some(snapshot) = self.link(cx).and_then(|link| link.snapshot) {
            match snapshot.state {
                PullRequestState::Merged => {
                    if let Some(at) = snapshot.merged_at {
                        timed.push((at.clone(), Item::Event(PullRequestState::Merged, at)));
                    }
                }
                PullRequestState::Closed => {
                    if let Some(at) = snapshot.closed_at {
                        timed.push((at.clone(), Item::Event(PullRequestState::Closed, at)));
                    }
                }
                PullRequestState::Open => {}
            }
        }
        timed.sort_by(|left, right| left.0.cmp(&right.0));
        let mut items = Vec::with_capacity(timed.len() + 5);
        if !conversation.complete {
            items.push(Item::Notice);
        }
        items.push(Item::Meta);
        items.push(Item::Description);
        items.extend(timed.into_iter().map(|(_, item)| item));
        if self.draft(cx).is_some() {
            items.push(Item::PendingReview);
        }
        items.push(Item::Composer);
        items
    }

    pub(super) fn scroll_conversation_to_end(&mut self, cx: &mut ModelCx<Self>) {
        let items = self.items(cx);
        let count = items.len();
        let pending = self.pending_count(cx);
        if let Some(page) = self.page_mut()
            && count > 0
        {
            page.conversation_view
                .sync_rows(items, page.conversation.data.as_ref(), pending, cx);
            let view = &page.conversation_view;
            view.scroll.scroll_to(
                &view.list,
                crate::motion::ScrollTarget::Row(crate::scene::ListPosition {
                    index: count - 1,
                    offset: 0.,
                }),
                cx,
            );
        }
    }

    fn writable(&self, cx: &ClientUi) -> bool {
        !self.read_only(cx) && !self.writes().is_some_and(|writes| writes.waiting)
    }

    pub(super) fn on_comment_menu(
        &mut self,
        action: &CommentMenu,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        match action {
            CommentMenu::Edit { id } => {
                let body = self.comment_body(id).unwrap_or_default();
                self.open_editor(
                    Slot::Edit(id.clone()),
                    t!("compose.comment_placeholder").into(),
                    body.clone(),
                    Some(body),
                    window,
                    cx,
                );
            }
            CommentMenu::EditDescription => {
                let body = self
                    .page()
                    .and_then(|page| page.conversation.data.as_ref())
                    .map(|conversation| conversation.description.body.clone())
                    .unwrap_or_default();
                self.open_editor(
                    Slot::Description,
                    t!("compose.comment_placeholder").into(),
                    body.clone(),
                    Some(body),
                    window,
                    cx,
                );
            }
            CommentMenu::Quote { id, thread } => {
                let body = self.comment_body(id).unwrap_or_default();
                let quote = body
                    .lines()
                    .map(|line| format!("> {line}"))
                    .collect::<Vec<_>>()
                    .join("\n")
                    + "\n\n";
                let slot = thread.clone().map_or(Slot::Composer, Slot::Reply);
                let held = self
                    .writes()
                    .and_then(|writes| writes.editors.get(&slot))
                    .map(|editor| editor.input.clone());
                match held {
                    Some(input) => input.update(cx, |input, cx| {
                        let text = input.value().to_string();
                        let joined = if text.trim().is_empty() {
                            quote.clone()
                        } else {
                            format!("{text}\n\n{quote}")
                        };
                        input.set_value(joined, window, cx);
                        input.focus(window, cx);
                    }),
                    None => self.open_editor(
                        slot.clone(),
                        tr!(if thread.is_some() {
                            "pull_requests.compose.reply_placeholder"
                        } else {
                            "pull_requests.compose.comment_placeholder"
                        })
                        .into(),
                        quote,
                        None,
                        window,
                        cx,
                    ),
                }
                if self.compact(cx) {
                    self.open_sheet(Some(Sheet::Editor(slot)), cx);
                } else if thread.is_none() {
                    self.scroll_conversation_to_end(cx);
                }
            }
            CommentMenu::React { id } => self.open_sheet(Some(Sheet::Reactions(id.clone())), cx),
        }
        if let Some(page) = self.page() {
            page.conversation_view.list.remeasure();
        }
        cx.changed();
    }

    fn react(
        &mut self,
        subject: String,
        content: PullRequestReactionContent,
        reacted: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        if let Some(writes) = self.writes_mut() {
            writes.reactions.insert((subject.clone(), content), reacted);
            writes.sheet = None;
        }
        let key = (subject.clone(), content);
        self.send_write(
            PullRequestAction::React {
                subject_id: subject.clone(),
                content,
                reacted,
            },
            Write::Reaction,
            format!("react {subject} {content:?}"),
            window,
            cx,
            move |this, result, _, cx| {
                if matches!(result, PullRequestActionResult::Rejected(_))
                    && let Some(writes) = this.writes_mut()
                {
                    writes.reactions.remove(&key);
                }
                cx.changed();
            },
        );
    }

    fn resolve(
        &mut self,
        thread: String,
        resolved: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let id = thread.clone();
        self.send_write(
            PullRequestAction::ResolveThread {
                thread_id: thread.clone(),
                resolved,
            },
            Write::Resolve(resolved),
            format!("resolve {thread}"),
            window,
            cx,
            move |this, result, _, cx| {
                if *result == PullRequestActionResult::Applied
                    && let Some(page) = this.page_mut()
                {
                    if resolved {
                        page.conversation_view.expanded.remove(&id);
                    } else {
                        page.conversation_view.expanded.insert(id.clone());
                    }
                    page.conversation_view.list.remeasure();
                }
                cx.changed();
            },
        );
    }

    pub(super) fn show_thread(&mut self, id: &str, cx: &mut ModelCx<Self>) {
        let items = self.items(cx);
        let pending = self.pending_count(cx);
        let Some(page) = self.page_mut() else { return };
        page.tab = Some(Tab::Conversation);
        let position = items.iter().position(|item| match item {
            Item::Thread(index) => page
                .conversation
                .data
                .as_ref()
                .and_then(|conversation| conversation.threads.get(*index))
                .is_some_and(|thread| thread.id == id),
            _ => false,
        });
        page.conversation_view.expanded.insert(id.to_owned());
        if let Some(position) = position {
            page.conversation_view
                .sync_rows(items, page.conversation.data.as_ref(), pending, cx);
            let view = &page.conversation_view;
            view.scroll.scroll_to(
                &view.list,
                crate::motion::ScrollTarget::Row(crate::scene::ListPosition {
                    index: position,
                    offset: 0.,
                }),
                cx,
            );
        }
        cx.changed();
    }

    fn show_in_files(&mut self, thread: &PullRequestReviewThread, cx: &mut ModelCx<Self>) {
        let Some(anchor) = thread.anchor.clone() else {
            return;
        };
        let index = self
            .files_of()
            .and_then(|files| files.iter().position(|file| file.path == anchor.path));
        if let Some(page) = self.page_mut() {
            page.tab = Some(Tab::Files);
            page.files_view.collapsed.insert(anchor.path.clone(), false);
            if let (Some(index), Some(list)) = (index, page.files_view.list.as_ref()) {
                list.scroll_to_file(index, cx);
            }
        }
        cx.changed();
    }

    fn resolver(&self) -> Option<ImageResolver> {
        let (session, key) = self.current.clone()?;
        let account = self.page()?.conversation.data.as_ref()?.account.clone();
        let host = self.image_host;
        let source = {
            let (session, key, account) = (session.clone(), key.clone(), account.clone());
            Rc::new(move |url: &str| {
                Some(pull_request_media(
                    host,
                    session.clone(),
                    key.clone(),
                    account.clone(),
                    url.to_owned(),
                ))
            })
        };
        let store = self.store.clone();
        let pending = Rc::new(
            move |url: &str,
                  title: &str,
                  window: &mut Surface,
                  cx: &mut ClientUi|
                  -> Option<Widget> {
                let state =
                    pull_request_media_state(host, &session, &key, &account, url, window, cx);
                let host_name = super::host_name(store.read(cx), &key.host);
                settle_media(url, media_stand_in(state, url, title, &host_name, cx))
            },
        );
        Some(ImageResolver { source, pending })
    }

    pub(super) fn markdown(
        &self,
        id: &str,
        body: &str,
        cx: &mut ModelCx<Self>,
    ) -> Model<MarkdownState> {
        let resolver = self.resolver();
        let account = self
            .page()
            .and_then(|page| page.conversation.data.as_ref())
            .map(|conversation| conversation.account.clone())
            .unwrap_or_default();
        let Some(page) = self.page() else {
            return cx.model(|cx| MarkdownState::new(body, cx));
        };
        let held = page
            .conversation_view
            .markdown
            .borrow()
            .get(id)
            .filter(|(held_account, _)| *held_account == account)
            .map(|(_, state)| state.clone());
        if let Some(state) = held {
            state.update(cx, |state, cx| state.set_text(body, cx));
            return state;
        }
        let state = cx.model(|cx| {
            let mut state = MarkdownState::new(body, cx);
            state.set_selectable(true, cx);
            state.set_compact_headings(true, cx);
            state.set_image_resolver(resolver, cx);
            state
        });
        page.conversation_view
            .markdown
            .borrow_mut()
            .insert(id.to_owned(), (account, state.clone()));
        state
    }

    pub(super) fn avatar(
        &self,
        login: &str,
        url: Option<&str>,
        size: f32,
        cx: &ClientUi,
    ) -> Widget {
        avatar_image(login, self.avatar_source(url), size, cx)
    }

    pub(super) fn avatar_source(&self, url: Option<&str>) -> Option<crate::scene::PictureSource> {
        let ((session, key), url) = self.current.as_ref().zip(url)?;
        let account = self.page()?.conversation.data.as_ref()?.account.clone();
        Some(
            pull_request_media(
                self.image_host,
                session.clone(),
                key.clone(),
                account,
                url.to_owned(),
            )
            .into(),
        )
    }

    fn comment_head(
        &self,
        comment: &PullRequestComment,
        action: Option<Widget>,
        size: f32,
        place: Place,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let muted = cx.theme().muted_foreground;
        let login = comment
            .author
            .as_ref()
            .map(|author| author.login.clone())
            .unwrap_or_else(|| ts!("conversation.ghost"));
        let avatar = self.avatar(
            &login,
            comment
                .author
                .as_ref()
                .and_then(|author| author.avatar_url.as_deref()),
            size,
            cx,
        );
        let created = comment.created_at.clone();
        let url = comment.url.clone();
        let body = comment.body.clone();
        let writable = self.writable(cx);
        let update = self
            .page()
            .and_then(|page| page.conversation.data.as_ref())
            .is_some_and(|conversation| conversation.permissions.update);
        let mut writes: Vec<(&'static str, CommentMenu)> = Vec::new();
        if writable {
            if place.description {
                if update {
                    writes.push((
                        "pull_requests.compose.edit_description",
                        CommentMenu::EditDescription,
                    ));
                }
            } else if comment.viewer_can_update && comment.review_state.is_none() {
                writes.push((
                    "pull_requests.compose.edit",
                    CommentMenu::Edit {
                        id: comment.id.clone(),
                    },
                ));
            }
            writes.push((
                "pull_requests.compose.quote_reply",
                CommentMenu::Quote {
                    id: comment.id.clone(),
                    thread: place.thread.clone(),
                },
            ));
            if self.can_react(comment) {
                writes.push((
                    "pull_requests.reactions.add_menu",
                    CommentMenu::React {
                        id: comment.id.clone(),
                    },
                ));
            }
        }
        let add_reaction =
            (writable && self.can_react(comment) && self.shown_reactions(comment).is_empty())
                .then(|| self.reaction_popover(comment, true, cx));
        let head = ss!("pr-comment-head-{}", comment.id);
        let hover = self
            .page()
            .map(|page| page.conversation_view.hover.on_hover(head.clone()));
        kids!(kids!(hstack()
            .id(head)
            .when_some(hover, |head, hover| head.on_hover(hover))
            .gap(8.0)
            .items_center()
            .text_secondary(self.compact(cx), cx), avatar, crate::scene::block().font_medium().fg(cx).child(fade_text(login)), ..action, crate::scene::block()
                    .id(ss!("pr-ago-{}", comment.id))
                    .ink(muted)
                    .children(
                        ago_rfc3339(&comment.created_at, self.store.read(cx).host_now_secs(cx))
                            .map(crate::widgets::fade_text),
                    )
                    .with_tooltip(move |_, _| {
                        let local = chrono::DateTime::parse_from_rfc3339(&created)
                            .map(|time| {
                                time.with_timezone(&chrono::Local)
                                    .format("%Y-%m-%d %H:%M")
                                    .to_string()
                            })
                            .unwrap_or_default();
                        Tooltip::new(local)
                    }), if comment.edited_at.is_some() => crate::scene::block().child(fade_text(t!("conversation.edited"))))
            .spacer(), ..add_reaction, {
                let host_name = self.host_name(cx);
                Button::new(ss!("pr-comment-menu-{}", comment.id))
                    .ghost_xs()
                    .compact()
                    .icon(IconName::Ellipsis)
                    .dropdown_menu(move |mut menu, _, _| {
                        for (label, action) in &writes {
                            menu = menu.menu(tr_s!(label), action.clone());
                        }
                        if !writes.is_empty() {
                            menu = menu.separator();
                        }
                        let menu = match &url {
                            Some(url) => menu
                                .menu(ts!("conversation.copy_comment_link"), CopyText(url.clone()))
                                .menu(
                                    ts!("open_on_host", host_name = &host_name),
                                    OpenUrl(url.clone()),
                                ),
                            None => menu,
                        };
                        menu.menu(ts!("conversation.copy_text"), CopyText(body.clone()))
                    })
            })
            .widget()
    }

    fn shown_reactions(&self, comment: &PullRequestComment) -> Vec<PullRequestReaction> {
        let mut shown = comment.reactions.clone();
        if let Some(writes) = self.writes() {
            for ((subject, content), reacted) in &writes.reactions {
                if *subject != comment.id {
                    continue;
                }
                match shown
                    .iter_mut()
                    .find(|reaction| reaction.content == *content)
                {
                    Some(reaction) if reaction.viewer_reacted != *reacted => {
                        reaction.viewer_reacted = *reacted;
                        reaction.count = if *reacted {
                            reaction.count + 1
                        } else {
                            reaction.count.saturating_sub(1)
                        };
                    }
                    Some(_) => {}
                    None if *reacted => shown.push(PullRequestReaction {
                        content: *content,
                        count: 1,
                        viewer_reacted: true,
                    }),
                    None => {}
                }
            }
        }
        shown.retain(|reaction| reaction.count > 0);
        shown.sort_by_key(|reaction| {
            PullRequestReactionContent::ALL
                .iter()
                .position(|content| *content == reaction.content)
        });
        shown
    }

    fn reaction_popover(
        &self,
        comment: &PullRequestComment,
        head: bool,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let compact = self.compact(cx);
        let id = comment.id.clone();
        let sheet = Sheet::Reactions(id.clone());
        let own: Vec<_> = self
            .shown_reactions(comment)
            .into_iter()
            .filter(|reaction| reaction.viewer_reacted)
            .map(|reaction| reaction.content)
            .collect();
        let view = cx.owner();
        let open_id = id.clone();
        let reveal = head && !compact && !crate::window_seam::is_mobile(cx);
        let chip_id = ss!("pr-reaction-add-{id}-{head}");
        let chip = reaction_chip(chip_id.clone(), ts!("reactions.add"), false, cx)
            .icon(IconName::Sticker)
            .tooltip(t!("reactions.add"))
            .on_activate(cx.handler(move |this, _, _, cx| {
                this.open_sheet(Some(Sheet::Reactions(open_id.clone())), cx)
            }));
        let hover = reveal
            .then(|| self.page().map(|page| page.conversation_view.hover.clone()))
            .flatten();
        let head_key = ss!("pr-comment-head-{id}");
        let popover = Popover::new(ss!("pr-reactions-{id}-{head}"))
            .open(self.sheet_open(&sheet))
            .on_open_change(clone_move!(view => move |open, _, cx| {
                if !*open {
                    view.update(cx, |view, cx| view.open_sheet(None, cx));
                }
            }))
            .trigger_with(move |_, _, _, _| match hover {
                Some(hover) => crate::motion::Sampled::new(move |window, cx| {
                    let (focus, focused) =
                        crate::motion::focus_ring::focus_reveal(&chip_id.into(), false, window, cx);
                    let shown = hover.reveal(&head_key, window, cx).max(focused);
                    chip.focus_target(&focus).opacity(shown).widget()
                })
                .widget(),
                None => chip.widget(),
            });
        let popover = if compact {
            popover.bottom_sheet(t!("reactions.add"))
        } else {
            popover
        };
        let shared = self
            .page()
            .map(|page| page.conversation_view.shared.clone());
        let travel_key = ss!("pr-reaction-add-{id}");
        let popover = popover
            .content(move |_, _, cx| {
                hstack().pad(4.0).gap(4.0).children(
                    PullRequestReactionContent::ALL.into_iter().map(|content| {
                        let reacted = own.contains(&content);
                        let (view, id) = (view.clone(), id.clone());
                        Button::new(ss!("pr-reaction-{id}-{content:?}"))
                            .ghost()
                            .chip()
                            .touch(compact)
                            .selected(reacted)
                            .aria_label(tr!(reaction_name(content)))
                            .aria_toggled(if reacted {
                                fuju::Toggle::On
                            } else {
                                fuju::Toggle::Off
                            })
                            .text_token(&cx.theme().tokens.typography.md)
                            .child(fade_text(reaction_emoji(content)))
                            .on_activate(update_win_cb!(view => |view, window, cx| {
                                view.react(id.clone(), content, !reacted, window, cx)
                            }))
                    }),
                )
            })
            .widget();
        match shared {
            Some(shared) => {
                let site = SmolStr::new_static(if head { "head" } else { "reactions" });
                shared.arrive(&travel_key, &site, cx);
                shared.element(travel_key, popover).widget()
            }
            None => popover,
        }
    }

    fn reactions(&self, comment: &PullRequestComment, cx: &mut ModelCx<Self>) -> Option<Widget> {
        let shown = self.shown_reactions(comment);
        if shown.is_empty() {
            return None;
        }
        let interactive = self.writable(cx) && self.can_react(comment);
        let mut add = interactive.then(|| self.reaction_popover(comment, false, cx));
        let mut chips: Vec<(SmolStr, Option<PullRequestReaction>)> = shown
            .into_iter()
            .map(|reaction| (ss!("{:?}", reaction.content), Some(reaction)))
            .collect();
        if add.is_some() {
            chips.push(("add".into(), None));
        }
        let view = cx.owner();
        let comment_id = comment.id.clone();
        Some(
            crate::motion::Sampled::new(move |window, cx| {
                let chips = crate::motion::keyed_across(
                    ss!("pr-reactions-row-{comment_id}"),
                    chips,
                    window,
                    cx,
                    |_, reaction, _, cx| {
                        let chip = match reaction {
                            None => add.take(),
                            Some(reaction) => Some(Self::reaction_row_chip(
                                &view,
                                &comment_id,
                                reaction,
                                interactive,
                                cx,
                            )),
                        };
                        crate::scene::block().pad_left(4.0).children(chip).widget()
                    },
                );
                chips.render(
                    hstack()
                        .flex_wrap()
                        .gap_y(4.0)
                        .pad_top(4.0)
                        .margin_left(crate::scene::em(-0.25)),
                )
            })
            .widget(),
        )
    }

    fn reaction_row_chip(
        view: &Model<Self>,
        comment_id: &str,
        reaction: &PullRequestReaction,
        interactive: bool,
        cx: &ClientUi,
    ) -> Widget {
        let own = reaction.viewer_reacted;
        let label = ts!(
            "reactions.chip_label",
            name = tr!(reaction_name(reaction.content)).into_owned(),
            count = reaction.count
        );
        let chip = kids!(
            reaction_chip(
                ss!("pr-reaction-chip-{}-{:?}", comment_id, reaction.content),
                label,
                own,
                cx,
            )
            .aria_toggled(if own {
                fuju::Toggle::On
            } else {
                fuju::Toggle::Off
            }),
            fade_text(reaction_emoji(reaction.content)),
            {
                let id = ss!("pr-reaction-count-{}-{:?}", comment_id, reaction.content);
                let count = reaction.count.to_string();
                crate::motion::sampled_cross_fade(id, count, |count, _, _| {
                    crate::scene::block().child(count.clone())
                })
            }
        );
        if interactive {
            let (view, id, content) = (view.clone(), comment_id.to_owned(), reaction.content);
            chip.on_activate(update_win_cb!(view => |this, window, cx| {
                this.react(id.clone(), content, !own, window, cx)
            }))
            .widget()
        } else {
            chip.widget()
        }
    }

    fn body(
        &self,
        comment: &PullRequestComment,
        clamp: bool,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let body = visible_body(&comment.body)?;
        let state = self.markdown(&comment.id, &body, cx);
        let expanded = self
            .page()
            .is_some_and(|page| page.conversation_view.expanded.contains(&comment.id));
        let long = clamp && body.lines().count() > 16;
        let id = comment.id.clone();
        Some(
            kids!(vstack()
            .min_width(0.0)
            .text_body(self.compact(cx), cx), crate::scene::block()
                    .min_width(0.0)
                    .when(long && !expanded, |body| {
                        body.max_height(320.).clip()
                    })
                    .child(
                        MarkdownView::new(&state)
                            .compact_headings(true)
                            .selectable(true),
                    ), if long => crate::scene::block().pad_top(4.0).child(
                        Button::new(ss!("pr-comment-more-{id}"))
                            .ghost_xs()
                            .label(if expanded {
                                t!("conversation.show_less")
                            } else {
                                t!("conversation.show_full")
                            })
                            .on_activate(cx.handler(move |this, _, _, cx| {
                                this.toggle_expanded(&id, cx);
                            })),
                    ))
            .widget(),
        )
    }

    fn toggle_expanded(&mut self, id: &str, cx: &mut ModelCx<Self>) {
        self.edit_page(cx, |page| {
            let view = &mut page.conversation_view;
            if !view.expanded.remove(id) {
                view.expanded.insert(id.to_owned());
            }
            view.list.remeasure();
        });
    }

    fn comment_card(
        &mut self,
        comment: &PullRequestComment,
        description: bool,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let compact = self.compact(cx);
        let muted = cx.theme().muted_foreground;
        let verdict = comment.review_state.map(|state| {
            let (icon, color) = super::review_verdict_icon(Some(state), muted, cx);
            let label = match state {
                PullRequestReviewState::Approved => "pull_requests.conversation.approved",
                PullRequestReviewState::ChangesRequested => {
                    "pull_requests.conversation.changes_requested"
                }
                PullRequestReviewState::Dismissed => "pull_requests.conversation.dismissed",
                PullRequestReviewState::Commented | PullRequestReviewState::Pending => {
                    "pull_requests.conversation.reviewed"
                }
            };
            kids!(
                hstack().gap(4.0).items_center().ink(color),
                Icon::new(icon),
                fade_text(tr!(label))
            )
            .widget()
        });
        let action = verdict.or_else(|| {
            Some(
                crate::scene::block()
                    .ink(muted)
                    .child(fade_text(tr!(
                        if description {
                            "pull_requests.conversation.opened"
                        } else {
                            "pull_requests.conversation.commented"
                        },
                        pr = self.noun(cx).pr
                    )))
                    .widget(),
            )
        });
        let head = self.comment_head(
            comment,
            action,
            if compact { 24. } else { 20. },
            Place {
                description,
                thread: None,
            },
            cx,
        );
        let slot = if description {
            Slot::Description
        } else {
            Slot::Edit(comment.id.clone())
        };
        let editing = self.editing_body(&slot, cx);
        let text = self.body(comment, true, cx);
        let empty_description = description && editing.is_none() && text.is_none();
        let body = fade_on_edit(&comment.id, editing, text);
        kids!(vstack()
            .full_min()
            .pad_y(8.0)
            .gap(4.0)
            .border_bottom(1.)
            .border_color(cx.theme().border), head, ..body, if empty_description => crate::scene::block()
                        .text_body(compact, cx)
                        .ink(muted)
                        .child(t!("conversation.no_description")), ..self.reactions(comment, cx))
        .widget()
    }

    fn read_replies(&mut self, thread: &PullRequestReviewThread, cx: &mut ModelCx<Self>) {
        let id = thread.id.clone();
        let after = self
            .page()
            .and_then(|page| page.conversation_view.replies.get(&id))
            .and_then(|replies| replies.after.clone())
            .or_else(|| thread.replies_after.clone());
        let Some(after) = after else { return };
        let Some(page) = self.page_mut() else { return };
        let replies = page
            .conversation_view
            .replies
            .entry(id.clone())
            .or_insert_with(|| Replies {
                after: Some(after.clone()),
                ..Default::default()
            });
        replies.loading = true;
        replies.error = None;
        let key = id.clone();
        self.read(
            PullRequestRead::ThreadReplies {
                thread_id: id,
                after,
            },
            PullRequestReadResponse::thread_replies,
            cx,
            move |page, result, _| {
                let replies = page.conversation_view.replies.entry(key).or_default();
                replies.loading = false;
                match result {
                    Ok((more, _)) => {
                        replies.comments.extend(more.comments);
                        replies.after = more.after;
                        page.conversation_view.list.remeasure();
                    }
                    Err(error) => {
                        replies.error = Some(reason(&error));
                        page.conversation_view.list.remeasure();
                    }
                }
            },
        );
    }

    pub(super) fn thread_card(
        &self,
        thread: &PullRequestReviewThread,
        inline: bool,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let muted = cx.theme().muted_foreground;
        let compact = self.compact(cx);
        let expanded = self
            .page()
            .is_some_and(|page| page.conversation_view.expanded.contains(&thread.id));
        let collapsed = thread.resolved && !expanded;
        let lines = thread
            .anchor
            .as_ref()
            .map(|a| super::review::lines_label(a.start_line, a.end_line, a.side));
        let rail = if thread.resolved || thread.outdated {
            muted
        } else {
            cx.theme().primary
        };
        let count = thread.total_comments;
        let id = thread.id.clone();
        let thread_for_files = thread.clone();
        let current = thread.anchor.is_some() && !thread.outdated;
        let chip = |label: &'static str, shown: bool, cx: &ClientUi| {
            let chip = material::semantic_chip(tr!(label), cx.theme().secondary, muted, cx);
            let id = ss!("pr-thread-{}-{inline}-{label}", thread.id);
            crate::motion::sampled_fade_if(id, shown, |_, _| chip)
        };
        let head = kids!(
            material::card_header_row(cx)
                .text_secondary(compact, cx)
                .font_family(cx.theme().font_family.clone())
                .when(!inline, |head| {
                    kids!(
                        head,
                        Icon::new(IconName::File),
                        crate::scene::block()
                            .clip_min()
                            .text_meta_mono(compact, cx)
                            .fg(cx)
                            .child(fade_text(match thread.anchor.as_ref() {
                                Some(anchor) if anchor.start_line != anchor.end_line => {
                                    format!(
                                        "{}:{}–{}",
                                        thread.path, anchor.start_line, anchor.end_line
                                    )
                                }
                                Some(anchor) => format!("{}:{}", thread.path, anchor.end_line),
                                None => thread.path.clone(),
                            }))
                    )
                })
                .when(inline, |head| {
                    head.children(lines.clone().map(crate::widgets::fade_text))
                }),
            chip("pull_requests.conversation.outdated", thread.outdated, cx,),
            chip("pull_requests.conversation.resolved", thread.resolved, cx,),
            fade_text(tr!(
                if count == 1 {
                    "pull_requests.conversation.comment_count_one"
                } else {
                    "pull_requests.conversation.comment_count"
                },
                count = count
            ))
        )
        .spacer()
        .when(inline, |head| {
            let id = id.clone();
            head.child(
                Button::new(ss!("pr-thread-show-{}", thread.id))
                    .ghost_xs()
                    .label(t!("files.show_in_conversation"))
                    .on_activate(cx.handler(move |this, _, _, cx| this.show_thread(&id, cx))),
            )
        })
        .child_if(!inline && current, || {
            Button::new(ss!("pr-thread-files-{}", thread.id))
                .ghost_xs()
                .label(t!("conversation.view_in_files"))
                .on_activate(
                    cx.handler(move |this, _, _, cx| this.show_in_files(&thread_for_files, cx)),
                )
        });
        let head_id = ss!("pr-thread-head-{}-{inline}", thread.id);
        let head = if thread.resolved {
            let id = id.clone();
            material::accessible_clickable(
                head,
                head_id,
                fuju::Role::Button,
                ts!("conversation.resolved"),
                cx,
            )
            .aria_expanded(!collapsed)
            .pointer()
            .on_activate(cx.handler(move |this, _, _, cx| this.toggle_expanded(&id, cx)))
            .widget()
        } else {
            head.id(head_id).widget()
        };
        let mut card = kids!(
            material::card(cx)
                .min_width(crate::scene::fraction(1.))
                .margin_y(4.0)
                .pad_x(0.0)
                .pad_top(0.0)
                .when(collapsed, |card| card.pad_bottom(0.0))
                .font_family(cx.theme().font_family.clone()),
            {
                let rail_id = ss!("pr-thread-rail-{}-{inline}", thread.id);
                crate::motion::Sampled::new(move |window, cx| {
                    let rail = crate::motion::step(rail_id, rail, window, cx);
                    crate::scene::block()
                        .absolute()
                        .left(0.)
                        .top(6.)
                        .bottom(6.)
                        .width(2.)
                        .pill()
                        .background(rail)
                        .widget()
                })
            },
            head
        );
        if collapsed {
            if !inline && self.can_resolve(thread) && self.writable(cx) {
                card = card.child(
                    hstack()
                        .pad_x(material::CARD_INSET)
                        .pad_bottom(4.0)
                        .justify_end()
                        .child(self.resolve_button(thread, cx)),
                );
            }
            return card.widget();
        }
        if !inline && let Some(hunk) = &thread.diff_hunk {
            card = card.child(
                vstack()
                    .margin_x(material::CARD_INSET)
                    .text_code(cx)
                    .children(hunk.lines().map(|line| {
                        let bg = match line.chars().next() {
                            Some('+') => Some(cx.theme().success_subtle),
                            Some('-') => Some(cx.theme().danger_subtle),
                            _ => None,
                        };
                        crate::scene::block()
                            .pad_x(4.0)
                            .single_line()
                            .clip()
                            .when_some(bg, |row, bg| row.background(bg))
                            .child(line.to_owned())
                    })),
            );
        }
        let replies = self
            .page()
            .and_then(|page| page.conversation_view.replies.get(&thread.id));
        let mut comments: Vec<PullRequestComment> = thread.comments.clone();
        if !inline && let Some(replies) = replies {
            comments.extend(replies.comments.iter().cloned());
        }
        let shown = if inline { 1 } else { comments.len() };
        for comment in comments.into_iter().take(shown) {
            let head = self.comment_head(
                &comment,
                None,
                16.,
                Place {
                    description: false,
                    thread: Some(thread.id.clone()),
                },
                cx,
            );
            let editing = (!inline)
                .then(|| self.editing_body(&Slot::Edit(comment.id.clone()), cx))
                .flatten();
            let body = fade_on_edit(&comment.id, editing, self.body(&comment, inline, cx));
            card = card.child(kids!(
                vstack().pad_x(material::CARD_INSET).gap(4.0),
                head,
                ..body,
                ..self.reactions(&comment, cx)
            ));
        }
        if inline {
            return card.widget();
        }
        let loading = replies.is_some_and(|replies| replies.loading);
        let after = replies.map_or(thread.replies_after.clone(), |replies| {
            replies.after.clone()
        });
        let read = thread.comments.len() as u64
            + replies.map_or(0, |replies| replies.comments.len() as u64);
        if after.is_some() {
            let remaining = thread.total_comments.saturating_sub(read);
            let failed_id = ss!("pr-thread-replies-failed-{}", thread.id);
            let thread = thread.clone();
            card = card.child(
                crate::scene::block().pad_x(material::CARD_INSET).child(
                    Button::new(ss!("pr-thread-more-{}", thread.id))
                        .ghost_xs()
                        .disabled(loading)
                        .label(if loading {
                            t!("conversation.loading")
                        } else if remaining == 1 {
                            t!("conversation.more_replies_one")
                        } else if remaining > 1 {
                            t!("conversation.more_replies", count = remaining)
                        } else {
                            t!("conversation.more_replies_unknown")
                        })
                        .on_activate(
                            cx.handler(move |this, _, _, cx| this.read_replies(&thread, cx)),
                        ),
                ),
            );
            let error = replies.and_then(|replies| replies.error.clone());
            let note = crate::scene::block()
                .pad_x(material::CARD_INSET)
                .text_secondary(compact, cx)
                .ink(cx.theme().warning_foreground);
            card =
                card.child(crate::motion::Sampled::new(
                    move |window, cx| match crate::motion::shown(failed_id, error, window, cx) {
                        Some(kept) => kept.fold(note.child(t!(
                            "conversation.replies_failed",
                            reason = kept.value.clone()
                        ))),
                        None => crate::scene::block().absolute().widget(),
                    },
                ));
        } else if read < thread.total_comments {
            card = card.child(
                crate::scene::block()
                    .pad_x(material::CARD_INSET)
                    .text_secondary(compact, cx)
                    .child(t!("conversation.replies_capped")),
            );
        }
        card.children(self.thread_footer(thread, cx)).widget()
    }

    pub(super) fn capabilities(&self) -> Option<PullRequestCapabilities> {
        self.page()
            .and_then(|page| page.conversation.data.as_ref())
            .map(|conversation| conversation.capabilities)
    }

    fn can_reply(&self, thread: &PullRequestReviewThread) -> bool {
        self.capabilities().is_some_and(|host| host.reply) && thread.viewer_can_reply
    }

    fn can_resolve(&self, thread: &PullRequestReviewThread) -> bool {
        self.capabilities().is_some_and(|host| host.resolve) && thread.viewer_can_resolve
    }

    fn can_react(&self, comment: &PullRequestComment) -> bool {
        self.capabilities().is_some_and(|host| host.reactions) && comment.viewer_can_react
    }

    fn thread_footer(
        &self,
        thread: &PullRequestReviewThread,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        if !self.writable(cx) || !(self.can_reply(thread) || self.can_resolve(thread)) {
            return None;
        }
        let compact = self.compact(cx);
        let slot = Slot::Reply(thread.id.clone());
        let line = thread
            .anchor
            .as_ref()
            .map_or_else(String::new, |anchor| anchor.end_line.to_string());
        let spec = EditorSpec {
            context: Some(ts!(
                "compose.replying_to",
                path = thread.path.clone(),
                line = line.clone()
            )),
            submit: t!("compose.reply").into(),
            aria: t!("compose.reply_placeholder").into(),
            cancel: true,
        };
        let reply_slot = slot.clone();
        let reply: Option<Widget> = self.can_reply(thread).then(|| {
            if compact {
                self.editor_sheet(
                    slot.clone(),
                    t!("compose.reply_row").into(),
                    t!(
                        "compose.reply_sheet",
                        path = thread.path.clone(),
                        line = line.clone()
                    )
                    .into(),
                    spec.clone(),
                    move |this, window, cx| {
                        this.open_editor(
                            reply_slot.clone(),
                            t!("compose.reply_placeholder").into(),
                            String::new(),
                            None,
                            window,
                            cx,
                        )
                    },
                    cx,
                )
            } else {
                let editor = self.editor_element(&cx.owner(), &slot, spec.clone(), cx);
                let editing = editor.is_some();
                let reply = match editor {
                    Some(editor) => editor,
                    None => reply_field(cx)
                        .id(ss!("pr-reply-row-{}", thread.id))
                        .cursor_text()
                        .on_activate(cx.handler(move |this, _, window, cx| {
                            this.open_editor(
                                reply_slot.clone(),
                                t!("compose.reply_placeholder").into(),
                                String::new(),
                                None,
                                window,
                                cx,
                            );
                            if let Some(page) = this.page() {
                                page.conversation_view.list.remeasure();
                            }
                        }))
                        .widget(),
                };
                let id = ss!("pr-reply-editing-{}", thread.id);
                let mut reply = Some(reply);
                crate::motion::Sampled::new(move |window, cx| {
                    crate::motion::cross_fade(id, editing, window, cx, |shown, _, cx| {
                        match reply.take().filter(|_| *shown == editing) {
                            Some(reply) => reply,
                            None if !*shown => crate::scene::block()
                                .fill_width()
                                .child(reply_field(cx))
                                .widget(),
                            None => crate::empty(),
                        }
                    })
                })
                .widget()
            }
        });
        let resolve = self
            .can_resolve(thread)
            .then(|| self.resolve_button(thread, cx));
        Some(
            hstack()
                .pad_x(material::CARD_INSET)
                .gap(8.0)
                .items_center()
                .children(reply.map(|reply| crate::scene::block().grow_min().child(reply)))
                .when(!self.can_reply(thread), |footer| footer.spacer())
                .children(resolve)
                .widget(),
        )
    }

    fn resolve_button(
        &self,
        thread: &PullRequestReviewThread,
        cx: &mut ModelCx<Self>,
    ) -> impl IntoWidget {
        let resolved = thread.resolved;
        let id = thread.id.clone();
        let busy = self.busy(&format!("resolve {id}"));
        let path = &thread.path;
        let tooltip = match (&thread.anchor, resolved) {
            (Some(anchor), false) => {
                t!("compose.resolve_label", path = path, line = anchor.end_line)
            }
            (Some(anchor), true) => {
                t!(
                    "compose.unresolve_label",
                    path = path,
                    line = anchor.end_line
                )
            }
            (None, false) => t!("compose.resolve_label_file", path = path),
            (None, true) => t!("compose.unresolve_label_file", path = path),
        };
        Button::new(ss!("pr-thread-resolve-{id}"))
            .ghost_xs()
            .loading(busy)
            .icon(if resolved {
                IconName::RotateCcw
            } else {
                IconName::Check
            })
            .label(tr!(if resolved {
                "pull_requests.compose.unresolve"
            } else {
                "pull_requests.compose.resolve"
            }))
            .tooltip(tooltip)
            .on_activate(cx.handler(move |this, _, window, cx| {
                this.resolve(id.clone(), !resolved, window, cx)
            }))
    }

    fn editing_body(&self, slot: &Slot, cx: &mut ModelCx<Self>) -> Option<Widget> {
        self.editor_element(
            &cx.owner(),
            slot,
            EditorSpec {
                context: None,
                submit: t!("compose.save").into(),
                aria: t!("compose.edit").into(),
                cancel: true,
            },
            cx,
        )
    }

    fn composer(&self, cx: &mut ModelCx<Self>) -> Widget {
        let number = self
            .current
            .as_ref()
            .map(|(_, key)| key.number.to_string())
            .unwrap_or_default();
        let spec = EditorSpec {
            context: None,
            submit: t!("compose.comment").into(),
            aria: t!("compose.comment_label", number = number.clone()).into(),
            cancel: false,
        };
        let editor = if self.compact(cx) {
            self.editor_sheet(
                Slot::Composer,
                t!("compose.add_comment_row").into(),
                t!("compose.comment_label", number = number).into(),
                spec,
                |this, window, cx| {
                    this.open_editor(
                        Slot::Composer,
                        t!("compose.comment_placeholder").into(),
                        String::new(),
                        None,
                        window,
                        cx,
                    )
                },
                cx,
            )
        } else if self.read_only(cx) {
            crate::typography::secondary(t!("compose.read_only"), self.compact(cx), cx).widget()
        } else {
            self.editor_element(&cx.owner(), &Slot::Composer, spec, cx)
                .unwrap_or_else(crate::empty)
        };
        vstack()
            .pad_y(12.0)
            .gap(8.0)
            .border_top(1.)
            .border_color(cx.theme().border)
            .child(editor)
            .widget()
    }

    fn render_item(
        &mut self,
        index: usize,
        scope: u64,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let items = self.items(cx);
        let (Some(item), Some(conversation)) = (
            items.get(index).cloned(),
            self.page().and_then(|page| page.conversation.data.clone()),
        ) else {
            return crate::empty();
        };
        let pending = self.pending_count(cx);
        let row = self.render_row(item, &conversation, pending, cx);
        let Some(view) = self.page().map(|page| &page.conversation_view) else {
            return row;
        };
        let key = view.keys.get(index).copied().unwrap_or_default();
        let around = view.arrivals.around(key, cx);
        around.draw(
            "pr-conversation-row",
            key,
            crate::motion::list_rows::Glide::Height { scope },
            row,
            |left: &LeftRow, _| {
                self.render_row(left.item.clone(), &left.conversation, left.pending, cx)
            },
            window,
        )
    }

    fn pending_count(&self, cx: &ClientUi) -> usize {
        self.draft(cx).map_or(0, |draft| draft.comments.len())
    }

    fn render_row(
        &mut self,
        item: Item,
        conversation: &tcode_protocol::PullRequestConversation,
        pending: usize,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let row = match item.clone() {
            Item::Notice => {
                let url = self.url(cx);
                let host_name = self.host_name(cx);
                kids!(
                    hstack().margin_y(8.0).gap(8.0).items_center(),
                    crate::scene::block()
                        .grow()
                        .child(crate::diff::list::render_notice(
                            ts!("conversation.capped_unknown"),
                            cx,
                        )),
                    ..url.map(|url| {
                        Button::new("pr-capped-open")
                            .ghost_xs()
                            .label(t!("open_on_host", host_name = &host_name))
                            .on_activate(move |_, _, cx| cx.open_url(&url))
                    })
                )
                .widget()
            }
            Item::Meta => match self.meta_block(cx) {
                Some(block) => block,
                None => crate::empty(),
            },
            Item::PendingReview => self.pending_review_line(pending, cx),
            Item::Composer => self.composer(cx),
            Item::Description => self.comment_card(&conversation.description, true, cx),
            Item::Comment(index) => match conversation.comments.get(index) {
                Some(comment) => self.comment_card(comment, false, cx),
                None => crate::empty(),
            },
            Item::Thread(index) => match conversation.threads.get(index) {
                Some(thread) => crate::scene::block()
                    .pad_y(4.0)
                    .child(self.thread_card(thread, false, cx))
                    .widget(),
                None => crate::empty(),
            },
            Item::Event(state, at) => {
                let ago =
                    ago_rfc3339(&at, self.store.read(cx).host_now_secs(cx)).unwrap_or_default();
                let (icon, label) = match state {
                    PullRequestState::Merged => {
                        (IconName::GitMerge, t!("conversation.merged", ago = ago))
                    }
                    _ => (
                        IconName::GitPullRequestClosed,
                        t!("conversation.closed", ago = ago),
                    ),
                };
                kids!(
                    hstack()
                        .pad_y(8.0)
                        .gap(8.0)
                        .items_center()
                        .text_secondary(self.compact(cx), cx),
                    Icon::new(icon),
                    fade_text(label)
                )
                .widget()
            }
        };
        let compact = self.compact(cx);
        crate::scene::block()
            .pad_x(if compact {
                material::COMPACT_PAGE_INSET
            } else {
                cx.theme().tokens.spacing.sm
            })
            .child(row)
            .widget()
    }

    pub(super) fn render_conversation(
        &mut self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let loading = self.page().is_some_and(|page| {
            page.conversation.data.is_none() && page.conversation.error.is_none()
        });
        let body = self.conversation_body(window, cx);
        self.settle_body("conversation", loading, body, window, cx)
    }

    fn conversation_body(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        if !self.compact(cx)
            && !self.read_only(cx)
            && self
                .page()
                .is_some_and(|page| page.conversation.data.is_some())
            && self
                .writes()
                .is_some_and(|writes| !writes.editors.contains_key(&Slot::Composer))
        {
            self.open_composer(window, cx);
        }
        let Some(page) = self.page() else {
            return crate::empty();
        };
        let Some(conversation) = page.conversation.data.as_ref() else {
            return match &page.conversation.error {
                Some(error) => {
                    let error = error.clone();
                    self.failure(&error, ts!("conversation.load_failed"), cx)
                }
                None => material::loading_skeleton(cx),
            };
        };
        let empty = visible_body(&conversation.description.body).is_none()
            && conversation.comments.is_empty()
            && conversation.threads.is_empty();
        if empty {
            let compact = self.compact(cx);
            return kids!(
                vstack()
                    .id("pr-conversation-empty")
                    .fill()
                    .overflow_y_scroll(),
                ..self.meta_block(cx).map(|block| {
                    crate::scene::block()
                        .pad_x(if compact {
                            material::COMPACT_PAGE_INSET
                        } else {
                            cx.theme().tokens.spacing.sm
                        })
                        .child(block)
                }),
                material::empty_state(
                    Icon::new(IconName::MessageSquare),
                    ts!("conversation.empty_title"),
                    String::new(),
                    cx,
                )
                .grow(),
                crate::scene::block()
                    .pad_x(if compact {
                        material::COMPACT_PAGE_INSET
                    } else {
                        cx.theme().tokens.spacing.sm
                    })
                    .child(self.composer(cx))
            )
            .widget();
        }
        let items = self.items(cx);
        let pending = self.pending_count(cx);
        let Some(page) = self.page_mut() else {
            return crate::empty();
        };
        page.conversation_view
            .sync_rows(items, page.conversation.data.as_ref(), pending, cx);
        let state = page.conversation_view.list.clone();
        page.conversation_view.scroll.step(&state, window, cx);
        let view = &mut page.conversation_view;
        view.arrivals.settle_list(&state, &view.keys, window, cx);
        page.conversation_view
            .shared
            .begin_frame(state.viewport(), cx);
        let scope = u64::from(f32::from(state.viewport().width).to_bits());
        let view = cx.owner();
        crate::scene::block()
            .id("pr-conversation")
            .grow_min_h()
            .fill()
            .child(
                list(state, move |index, window, cx| {
                    view.update(cx, |view, cx| view.render_item(index, scope, window, cx))
                })
                .fill(),
            )
            .widget()
    }
}

struct Place {
    description: bool,
    thread: Option<String>,
}

impl PullRequestView {
    fn open_composer(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let focus = window.focused(cx);
        self.open_editor(
            Slot::Composer,
            t!("compose.comment_placeholder").into(),
            String::new(),
            None,
            window,
            cx,
        );
        match focus {
            Some(focus) => window.focus(&focus, cx),
            None => window.blur(cx),
        }
    }
}

fn settle_media(url: &str, stand_in: Option<(bool, Widget)>) -> Option<Widget> {
    let (loading, stand_in) = stand_in?;
    let id = ss!("pr-media-{url}");
    Some(
        crate::motion::Sampled::new(move |window, cx| {
            let mut stand_in = Some(stand_in);
            crate::motion::cross_fade(id, loading, window, cx, |shown, _, cx| {
                match stand_in.take().filter(|_| *shown == loading) {
                    Some(stand_in) => stand_in,
                    None if *shown => loading_media(cx).widget(),
                    None => crate::empty(),
                }
            })
        })
        .widget(),
    )
}

fn loading_media(cx: &ClientUi) -> crate::scene::Block {
    crate::scene::block()
        .fill_width()
        .height(180.)
        .max_height(240.)
        .center()
        .round(material::radius_card(cx))
        .background(cx.theme().muted)
        .child(Icon::new(IconName::Image).size(20.).muted_fg(cx))
}

fn media_stand_in(
    state: MediaState,
    url: &str,
    title: &str,
    host_name: &str,
    cx: &ClientUi,
) -> Option<(bool, Widget)> {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = title.as_str();
    let muted = cx.theme().muted_foreground;
    let open = |label: SmolStr, url: String| {
        Button::new(ss!("pr-media-open-{url}"))
            .ghost_xs()
            .icon(IconName::ExternalLink)
            .label(label)
            .on_activate(move |_, _, cx| cx.open_url(&url))
    };
    let unavailable = |text: String, cx: &ClientUi| {
        kids!(
            material::card(cx)
                .horizontal()
                .fill_width()
                .items_center()
                .text_secondary(false, cx),
            Icon::new(IconName::ImageOff),
            fade_flex(if title.trim().is_empty() {
                text
            } else {
                format!("{text} · {title}")
            }),
            open(
                ts!("open_on_host", host_name = host_name).into(),
                url.to_owned(),
            )
        )
        .widget()
    };
    match state {
        MediaState::Ready => None,
        MediaState::Loading => Some((true, loading_media(cx).widget())),
        MediaState::Unavailable(reason) => Some((
            false,
            unavailable(
                match reason {
                    Some(reason) => {
                        t!("media.unavailable_because", reason = reason)
                    }
                    None => t!("media.unavailable"),
                }
                .into_owned(),
                cx,
            ),
        )),
        MediaState::TooLarge => Some((
            false,
            unavailable(
                ts!(
                    "media.too_large",
                    size = crate::thread_export::format_size(
                        tcode_protocol::MAX_PULL_REQUEST_MEDIA_BYTES as u64
                    )
                ),
                cx,
            ),
        )),
        MediaState::External(mime) => {
            let audio = mime.starts_with("audio/");
            let name = if title.trim().is_empty() {
                url.rsplit('/')
                    .next()
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        tr_s!(if audio {
                            "pull_requests.media.audio"
                        } else {
                            "pull_requests.media.video"
                        })
                    })
            } else {
                title.to_owned()
            };
            Some((
                false,
                kids!(
                    material::card_secondary(cx)
                        .horizontal()
                        .fill_width()
                        .items_center()
                        .text_body(false, cx),
                    Icon::new(if audio {
                        IconName::Music
                    } else {
                        IconName::Film
                    })
                    .ink(muted),
                    fade_flex(name),
                    Button::new(ss!("pr-media-external-{url}"))
                        .outline_xs()
                        .icon(IconName::ExternalLink)
                        .label(t!("media.open_in_browser"))
                        .on_activate({
                            let url = url.to_owned();
                            move |_, _, cx| cx.open_url(&url)
                        })
                )
                .widget(),
            ))
        }
    }
}

pub(super) fn avatar_image(
    login: &str,
    source: Option<crate::scene::PictureSource>,
    size: f32,
    cx: &ClientUi,
) -> Widget {
    let initial = login
        .chars()
        .next()
        .map(|initial| initial.to_uppercase().to_string())
        .unwrap_or_default();
    let fallback = crate::scene::block()
        .size(size)
        .pill()
        .background(cx.theme().muted)
        .child(
            crate::scene::block()
                .fill()
                .center()
                .text_size(size * 0.5)
                .font_medium()
                .muted_fg(cx)
                .child(fade_text(initial)),
        );
    let image = source.map(|source| {
        let id = ss!("pr-avatar-{login}-{size}");
        crate::motion::Sampled::new(move |window, cx| {
            let arrived = crate::motion::image_arrival(
                crate::motion::Clock::Element,
                id,
                &source,
                STEP,
                window,
                cx,
            );
            crate::scene::block()
                .fill_abs()
                .pill()
                .clip()
                .opacity(arrived)
                .child(
                    crate::scene::picture(source)
                        .size(size)
                        .object_fit(fuju::ImageFit::Cover)
                        .pill(),
                )
                .widget()
        })
    });
    kids!(crate::scene::block().fixed().size(size), fallback, ..image).widget()
}
