use super::*;
use tcode_core::quote::QuoteSource;

const ABOVE_THE_PASSAGE: f32 = 48.;

pub(super) struct QuoteHighlight {
    entry_id: String,
    span: Range<usize>,
    landed: bool,
}

fn same_passage(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}

impl TimelineView {
    pub(in crate::chat) fn quotable(&self, cx: &App) -> bool {
        let store = self.workspace_store.read(cx);
        !store.view_only() && !store.native_subagent_readonly_for(self.session_id.as_deref(), cx)
    }

    pub(in crate::chat) fn asks_side_questions(&self, cx: &App) -> bool {
        self.workspace_store
            .read(cx)
            .session_status_for(self.session_id.as_deref(), cx)
            .is_some_and(|status| status.side_questions)
    }

    pub(super) fn quote_items(&self, cx: &App) -> Vec<crate::touch_selection::EditMenuItem> {
        if !self.quotable(cx) || self.selected_reply(cx).is_none() {
            return Vec::new();
        }
        let item =
            |selector,
             icon,
             label: String,
             act: fn(&mut ChatView, &mut Window, &mut Context<ChatView>)| {
                let chat = self.chat.clone();
                crate::touch_selection::EditMenuItem::new(selector, label, move |window, cx| {
                    let _ = chat.update(cx, |chat, cx| act(chat, window, cx));
                })
                .icon(icon)
            };
        let mut items = vec![item(
            "quote",
            IconName::TextQuote,
            tr_s!("quote.action"),
            ChatView::quote_selection,
        )];
        if self.asks_side_questions(cx) {
            items.push(item(
                "ask-about",
                IconName::MessageCircleQuestionMark,
                tr_s!("side_question.action"),
                ChatView::ask_about_selection,
            ));
        }
        items
    }

    pub(in crate::chat) fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.selection
            .update(cx, |selection, cx| selection.clear(cx));
    }

    fn selected_reply(&self, cx: &App) -> Option<(u64, String, usize)> {
        let entry = match self.selection.read(cx).span()? {
            (start, end) if start.entry == end.entry => start.entry,
            _ => return None,
        };
        self.workspace_store
            .read(cx)
            .with_timeline_for(
                self.session_id.as_deref(),
                |timeline| {
                    let reply = timeline.entries.get(entry as usize)?;
                    matches!(
                        reply.content,
                        EntryContent::Item(ItemContent::AssistantMessage { .. })
                    )
                    .then(|| (entry, reply.id.clone(), reply.turn))
                },
                cx,
            )
            .flatten()
    }

    pub(in crate::chat) fn selected_quote(&self, cx: &App) -> Option<(QuoteSource, String)> {
        let (reply, entry_id, turn) = self.selected_reply(cx)?;
        let (entry, span, text) = self.selection.read(cx).selected_span(cx)?;
        (entry == reply).then(|| {
            (
                QuoteSource {
                    entry_id,
                    turn: self
                        .workspace_store
                        .read(cx)
                        .absolute_turn_for(self.session_key.as_deref(), turn),
                    span,
                },
                text,
            )
        })
    }

    pub(in crate::chat) fn locate_quote(
        &mut self,
        source: QuoteSource,
        text: String,
        cx: &mut Context<Self>,
    ) {
        self.pending_quote = None;
        let loaded_from = self
            .workspace_store
            .read(cx)
            .absolute_turn_for(self.session_key.as_deref(), 0);
        if source.turn < loaded_from
            && let Some(session_id) = self.session_id.clone()
        {
            let turn = source.turn;
            self.pending_quote = Some((source, text));
            self.workspace_store.update(cx, |store, cx| {
                store.show_thread_at_turn(session_id, turn, cx)
            });
            return;
        }
        self.show_quote(source, text, cx);
    }

    pub(super) fn land_pending_quote(&mut self, cx: &mut Context<Self>) {
        if let Some((source, text)) = self.pending_quote.take() {
            self.highlighted_turn = None;
            self.show_quote(source, text, cx);
        }
    }

    fn show_quote(&mut self, source: QuoteSource, text: String, cx: &mut Context<Self>) {
        let quoted = self
            .workspace_store
            .read(cx)
            .with_timeline_for(
                self.session_id.as_deref(),
                |timeline| {
                    timeline.entries.iter().any(|entry| {
                        let EntryContent::Item(ItemContent::AssistantMessage {
                            text: markdown,
                            ..
                        }) = &entry.content
                        else {
                            return false;
                        };
                        entry.id == source.entry_id
                            && crate::markdown::parse::parse_document(
                                &crate::chat::model::assistant_markdown(markdown),
                            )
                            .root
                            .visible_text()
                            .text
                            .get(source.span.clone())
                            .is_some_and(|passage| same_passage(passage, &text))
                    })
                },
                cx,
            )
            .unwrap_or_default();
        if !quoted || !self.reveal(&source.entry_id, cx) {
            self.quote_highlight = None;
            self.missing_quote = Some(crate::chat::model::one_line(&text).into());
            self.sync_quote_highlight(cx);
            cx.notify();
            return;
        }
        self.quote_highlight = Some(QuoteHighlight {
            entry_id: source.entry_id,
            span: source.span,
            landed: false,
        });
        self.sync_quote_highlight(cx);
        cx.notify();
    }

    pub(super) fn dismiss_quote_highlight(&mut self, cx: &mut Context<Self>) -> bool {
        let dismissed = self.quote_highlight.take().is_some();
        if dismissed {
            self.sync_quote_highlight(cx);
        }
        dismissed
    }

    pub(super) fn sync_quote_highlight(&self, cx: &mut App) {
        for (id, md) in &self.md_states {
            let span = self
                .quote_highlight
                .as_ref()
                .filter(|highlight| highlight.entry_id == *id)
                .map(|highlight| highlight.span.clone());
            md.state
                .update(cx, |state, cx| state.set_highlighted_span(span, cx));
        }
    }

    pub(super) fn land_quote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.missing_quote.take() {
            window.push_notification(
                crate::overlay::Notification::info(text).title(tr!("quote.missing")),
                cx,
            );
        }
        let Some(highlight) = self.quote_highlight.as_ref().filter(|quote| !quote.landed) else {
            return;
        };
        let Some(top) = self
            .md_states
            .get(&highlight.entry_id)
            .and_then(|md| md.state.read(cx).highlight_top())
        else {
            return;
        };
        let Some(row) = self.markdown_row(&highlight.entry_id, cx) else {
            return;
        };
        if let Some(highlight) = &mut self.quote_highlight {
            highlight.landed = true;
        }
        let above = px(ABOVE_THE_PASSAGE);
        if top > above {
            self.list_scroll.scroll_to(
                &self.list_state,
                crate::motion::ScrollTarget::Row(ListOffset {
                    item_ix: row,
                    offset_in_item: top - above,
                }),
                cx,
            );
        }
    }
}
