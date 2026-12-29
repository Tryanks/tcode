use super::*;
use std::collections::HashSet;
use std::ops::Range;

const VIEWPORT_ROW_HINT: usize = 12;
const BUILD_MARGIN_ROWS: usize = 24;
const EVICT_MARGIN_ROWS: usize = 72;
const TAIL_PIN_ROWS: usize = 4;

#[derive(Clone, Debug)]
pub(super) struct MarkdownEntry {
    pub id: String,
    pub row: usize,
}

pub(super) struct ResidencyInput<'a> {
    pub row_count: usize,
    pub visible_rows: Range<usize>,
    pub one_shot_row_target: Option<usize>,
    pub entries: &'a [MarkdownEntry],
    pub stream_running: bool,
    pub resident_ids: &'a HashSet<String>,
}

pub(super) struct ResidencyScope {
    build_rows: Range<usize>,
    keep_rows: Range<usize>,
    tail_start: usize,
    last_row: Option<usize>,
    stream_running: bool,
}

impl ResidencyScope {
    pub(super) fn new(
        row_count: usize,
        visible_rows: Range<usize>,
        one_shot_row_target: Option<usize>,
        stream_running: bool,
    ) -> Self {
        let visible_rows = one_shot_row_target
            .filter(|row| *row < row_count)
            .map(|row| row..(row + VIEWPORT_ROW_HINT).min(row_count))
            .unwrap_or(visible_rows);
        Self {
            build_rows: expand_row_window(visible_rows.clone(), BUILD_MARGIN_ROWS, row_count),
            keep_rows: expand_row_window(visible_rows, EVICT_MARGIN_ROWS, row_count),
            tail_start: row_count.saturating_sub(TAIL_PIN_ROWS),
            last_row: row_count.checked_sub(1),
            stream_running,
        }
    }

    pub(super) fn includes(&self, row: usize) -> bool {
        self.keep_rows.contains(&row) || self.pinned(row)
    }

    fn pinned(&self, row: usize) -> bool {
        self.last_row.is_some() && row >= self.tail_start
            || self.stream_running && self.last_row == Some(row)
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct ResidencyDecisions {
    pub build: HashSet<String>,
    pub evict: HashSet<String>,
}

pub(super) fn decide(input: ResidencyInput<'_>) -> ResidencyDecisions {
    let scope = ResidencyScope::new(
        input.row_count,
        input.visible_rows,
        input.one_shot_row_target,
        input.stream_running,
    );

    let build = input
        .entries
        .iter()
        .filter(|entry| scope.build_rows.contains(&entry.row) || scope.pinned(entry.row))
        .map(|entry| entry.id.clone())
        .collect();
    let keep = input
        .entries
        .iter()
        .filter(|entry| scope.includes(entry.row))
        .map(|entry| entry.id.as_str())
        .collect::<HashSet<_>>();
    let evict = input
        .resident_ids
        .iter()
        .filter(|id| !keep.contains(id.as_str()))
        .cloned()
        .collect();

    ResidencyDecisions { build, evict }
}

pub(in crate::chat) fn tail_row_window(row_count: usize) -> Range<usize> {
    row_count.saturating_sub(VIEWPORT_ROW_HINT)..row_count
}

pub(in crate::chat) fn viewport_row_window(scroll_top: usize, row_count: usize) -> Range<usize> {
    scroll_top..(scroll_top + VIEWPORT_ROW_HINT).min(row_count)
}

fn expand_row_window(window: Range<usize>, margin: usize, row_count: usize) -> Range<usize> {
    window.start.min(row_count).saturating_sub(margin)
        ..window
            .end
            .min(row_count)
            .saturating_add(margin)
            .min(row_count)
}

pub(in crate::chat) const ASYNC_MARKDOWN_THRESHOLD_BYTES: usize = 4 * 1024;

pub(in crate::chat) struct PendingMarkdownBuild {
    generation: u64,
    session_key: Option<String>,
    desired_text: String,
}

impl TimelineView {
    pub(in crate::chat) fn sync_markdown_residency(
        &mut self,
        one_shot_row_target: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let running = self
            .workspace_store
            .read(cx)
            .session_status_for(self.session_id.as_deref(), cx)
            .is_some_and(|status| status.activity.turn_running);
        let row_count = self.rows.len();
        let resident_ids = self
            .md_states
            .keys()
            .chain(self.visuals.keys())
            .cloned()
            .collect();
        let (texts, visuals, decisions) = self
            .workspace_store
            .read(cx)
            .with_timeline_for(
                self.session_id.as_deref(),
                |timeline| {
                    let scope = ResidencyScope::new(
                        row_count,
                        self.markdown_visible_rows.clone(),
                        one_shot_row_target,
                        running,
                    );
                    let entries = markdown_entries_for_residency(timeline, &self.rows, &scope);
                    let decisions = decide(ResidencyInput {
                        row_count,
                        visible_rows: self.markdown_visible_rows.clone(),
                        one_shot_row_target,
                        entries: &entries,
                        stream_running: running,
                        resident_ids: &resident_ids,
                    });
                    let mut texts = Vec::new();
                    let mut visuals = Vec::new();
                    let last = timeline.entries.len().checked_sub(1);
                    for (index, entry) in timeline.entries.iter().enumerate() {
                        if !decisions.build.contains(&entry.id) {
                            continue;
                        }
                        let row = row_of_entry(&self.rows, index, entry.turn);
                        if tools::visualize::card(entry).is_some() {
                            visuals.push((row, entry.clone()));
                            continue;
                        }
                        let streaming = running && Some(index) == last;
                        let text = if self
                            .md_states
                            .get(&entry.id)
                            .is_some_and(|md| md.synced_from(entry))
                        {
                            None
                        } else {
                            let Some(text) = entry_markdown(entry) else {
                                continue;
                            };
                            Some(text)
                        };
                        texts.push((row, entry.clone(), text, streaming));
                    }
                    (texts, visuals, decisions)
                },
                cx,
            )
            .unwrap_or_default();
        self.md_states.retain(|id, _| !decisions.evict.contains(id));
        self.visuals.retain(|id, _| !decisions.evict.contains(id));
        self.pending_md_builds
            .retain(|id, _| decisions.build.contains(id) && !decisions.evict.contains(id));

        let mut rebuilt_rows = HashSet::new();
        for (row, entry, text, streaming) in texts {
            let id = entry.id.clone();
            if let Some(md) = self.md_states.get_mut(&id) {
                if let Some(text) = text {
                    md.sync_from(&entry, text, cx);
                }
                md.set_streaming(streaming, cx);
                continue;
            }
            let Some(text) = text else {
                continue;
            };
            if let Some(pending) = self.pending_md_builds.get_mut(&id) {
                pending.desired_text = text;
            } else if text.len() > ASYNC_MARKDOWN_THRESHOLD_BYTES {
                self.spawn_markdown_build(id, text, cx);
            } else {
                let mut md = MdState::new(&text, cx).in_scene(&self.scene, cx);
                md.sync_from(&entry, text, cx);
                md.set_streaming(streaming, cx);
                md.quotes = Some(self.watch_quotes(&md.state, cx));
                self.md_states.insert(id, md);
                rebuilt_rows.extend(row);
            }
        }
        for (row, entry) in visuals {
            if self.sync_visual(&entry, cx) {
                rebuilt_rows.extend(row);
            }
        }
        self.place_messages_in_selection(cx);
        self.sync_quote_highlight(cx);
        let mut rebuilt_rows = rebuilt_rows
            .into_iter()
            .filter(|row| *row < self.rows.len())
            .collect::<Vec<_>>();
        rebuilt_rows.sort_unstable();
        let Some((&first, rest)) = rebuilt_rows.split_first() else {
            return;
        };
        let mut range = first..first + 1;
        for &row in rest {
            if row == range.end {
                range.end += 1;
            } else {
                self.list_state.remeasure_items(range);
                range = row..row + 1;
            }
        }
        self.list_state.remeasure_items(range);
    }

    fn sync_visual(&mut self, entry: &Arc<TimelineEntry>, cx: &mut Context<Self>) -> bool {
        use components::visualize::{FileRead, Visual};
        let Some(visualization) = tools::visualize::card(entry) else {
            return false;
        };
        let (inline, file) = match visualization.page {
            tools::visualize::Page::Inline(html) => (html, None),
            tools::visualize::Page::File(path) => ("", Some(path)),
        };
        let mut made = false;
        let visual = self.visuals.entry(entry.id.clone()).or_insert_with(|| {
            made = true;
            Visual::new(inline, cx)
        });
        if file.is_none() && !visual.synced_from(entry) {
            visual.set_html(inline, cx);
            visual.set_synced_from(entry);
        }
        if let Some(path) = file
            && !visualization.running
            && visual.file.is_none()
            && let Some(read) = self.read_visual(entry.id.clone(), path, cx)
        {
            self.visuals
                .get_mut(&entry.id)
                .expect("the page was made above")
                .file = Some(FileRead::Reading { _read: read });
        }
        made
    }

    fn read_visual(&self, id: String, path: &str, cx: &mut Context<Self>) -> Option<Task<()>> {
        let host = self.workspace_store.read(cx).image_host();
        let transfer = crate::store::images::HostImages::link(host, cx)?.read_original(
            tcode_protocol::OriginalTarget::File {
                path: PathBuf::from(path),
            },
        );
        Some(cx.spawn(async move |this, cx| {
            let read = components::visualize::read_page(transfer).await;
            let _ = this.update(cx, |timeline, cx| {
                timeline.finish_visual_read(&id, read, cx);
            });
        }))
    }

    fn finish_visual_read(
        &mut self,
        id: &str,
        read: Result<String, components::visualize::Unread>,
        cx: &mut Context<Self>,
    ) {
        use components::visualize::FileRead;
        let Some(visual) = self.visuals.get_mut(id) else {
            return;
        };
        visual.file = Some(match read {
            Ok(html) => {
                visual.set_html(&html, cx);
                FileRead::Read
            }
            Err(why) => FileRead::Failed(why),
        });
        if let Some(row) = self
            .markdown_row(id, cx)
            .filter(|row| *row < self.rows.len())
        {
            self.list_state.remeasure_items(row..row + 1);
        }
        cx.notify();
    }

    pub(super) fn watch_quotes(
        &self,
        state: &Entity<crate::markdown::MarkdownState>,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe(
            state,
            |this, _, opened: &crate::markdown::QuoteOpened, cx| {
                this.locate_quote(opened.source.clone(), opened.text.clone(), cx);
            },
        )
    }

    fn place_messages_in_selection(&self, cx: &mut Context<Self>) {
        let (places, pages) = self
            .workspace_store
            .read(cx)
            .with_timeline_for(
                self.session_id.as_deref(),
                |timeline| {
                    let entries = || timeline.entries.iter().enumerate();
                    let places = entries()
                        .filter_map(|(index, entry)| {
                            let md = self.md_states.get(&entry.id)?;
                            Some((md.state.clone(), index as u64))
                        })
                        .collect::<Vec<_>>();
                    let pages = entries()
                        .filter_map(|(index, entry)| {
                            let visual = self.visuals.get(&entry.id)?;
                            Some((visual.state.clone(), index as u64))
                        })
                        .collect::<Vec<_>>();
                    (places, pages)
                },
                cx,
            )
            .unwrap_or_default();
        for (state, entry) in places {
            if !state.read(cx).is_selection_entry(&self.selection, entry) {
                state.update(cx, |state, cx| {
                    state.set_selection_entry(&self.selection, entry, cx)
                });
            }
        }
        for (state, entry) in pages {
            if !state.read(cx).is_selection_entry(&self.selection, entry) {
                state.update(cx, |state, cx| {
                    state.set_selection_entry(&self.selection, entry, cx)
                });
            }
        }
    }

    pub(in crate::chat) fn markdown_row(&self, id: &str, cx: &App) -> Option<usize> {
        self.workspace_store
            .read(cx)
            .with_timeline_for(
                self.session_id.as_deref(),
                |timeline| {
                    timeline
                        .entries
                        .iter()
                        .position(|entry| entry.id == id)
                        .and_then(|index| {
                            row_of_entry(&self.rows, index, timeline.entries[index].turn)
                        })
                },
                cx,
            )
            .flatten()
    }

    fn spawn_markdown_build(&mut self, id: String, text: String, cx: &mut Context<Self>) {
        self.next_md_build_generation = self.next_md_build_generation.wrapping_add(1);
        let generation = self.next_md_build_generation;
        self.pending_md_builds.insert(
            id.clone(),
            PendingMarkdownBuild {
                generation,
                session_key: self.session_key.clone(),
                desired_text: text.clone(),
            },
        );
        let parse_text = text;
        cx.spawn(async move |this, cx| {
            let parsed_text = parse_text.clone();
            let parsed = cx
                .background_executor()
                .spawn(async move { crate::markdown::parse::parse_document(&parse_text) })
                .await;
            let _ = this.update(cx, |chat, cx| {
                chat.finish_markdown_build(id, generation, parsed_text, parsed, cx);
            });
        })
        .detach();
    }

    fn finish_markdown_build(
        &mut self,
        id: String,
        generation: u64,
        parsed_text: String,
        parsed: crate::markdown::parse::ParsedDocument,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending_md_builds.get(&id) else {
            return;
        };
        if pending.generation != generation || pending.session_key != self.session_key {
            return;
        }
        let desired_text = pending.desired_text.clone();
        self.pending_md_builds.remove(&id);

        if desired_text != parsed_text && !desired_text.starts_with(&parsed_text) {
            self.sync_markdown_residency(None, cx);
            return;
        }

        let mut state = MdState::from_parsed(&parsed_text, parsed, cx).in_scene(&self.scene, cx);
        if desired_text != parsed_text {
            state.sync(desired_text, cx);
        }
        let row = self.markdown_row(&id, cx);
        state.quotes = Some(self.watch_quotes(&state.state, cx));
        self.md_states.insert(id, state);
        self.place_messages_in_selection(cx);
        self.sync_quote_highlight(cx);
        if let Some(row) = row.filter(|row| *row < self.rows.len()) {
            self.list_state.remeasure_items(row..row + 1);
        }
        cx.notify();
    }

    pub(in crate::chat) fn set_markdown_visible_rows(
        &mut self,
        visible_rows: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        self.painted_tail_start = None;
        let row_count = self.rows.len();
        let visible_rows = visible_rows.start.min(row_count)..visible_rows.end.min(row_count);
        self.markdown_scroll_top = Some(visible_rows.start);
        if visible_rows == self.markdown_visible_rows {
            return;
        }
        self.markdown_visible_rows = visible_rows;
        self.sync_markdown_residency(None, cx);
        cx.notify();
    }

    pub(in crate::chat) fn sync_markdown_scroll_position(&mut self, cx: &mut Context<Self>) {
        let row_count = self.rows.len();
        let scroll_top = self.list_state.logical_scroll_top().item_ix.min(row_count);
        if self.markdown_scroll_top == Some(scroll_top) {
            return;
        }
        self.markdown_scroll_top = Some(scroll_top);
        self.markdown_visible_rows = if scroll_top == row_count {
            self.markdown_tail_window()
        } else {
            self.painted_tail_start = None;
            viewport_row_window(scroll_top, row_count)
        };
        self.sync_markdown_residency(None, cx);
    }

    pub(in crate::chat) fn markdown_tail_window(&self) -> Range<usize> {
        let tail = tail_row_window(self.rows.len());
        let start = self
            .painted_tail_start
            .map_or(tail.start, |start| start.min(tail.start));
        start..tail.end
    }

    pub(in crate::chat) fn painted_rows_change(
        &self,
        painted: Range<usize>,
    ) -> Option<PaintedRowsChange> {
        let row_count = self.rows.len();
        let painted = painted.start.min(row_count)..painted.end.min(row_count);
        let tail_start = (self.list_state.is_following_tail() && painted.end == row_count)
            .then_some(painted.start);
        let window = &self.markdown_visible_rows;
        let missed = painted.start < window.start || window.end < painted.end;
        (missed || tail_start != self.painted_tail_start).then(|| PaintedRowsChange {
            tail_start,
            visible: missed.then_some(painted),
        })
    }

    pub(in crate::chat) fn adopt_painted_rows(
        &mut self,
        change: PaintedRowsChange,
        cx: &mut Context<Self>,
    ) {
        self.painted_tail_start = change.tail_start;
        if let Some(visible) = change.visible {
            self.markdown_visible_rows = visible;
            self.sync_markdown_residency(None, cx);
            cx.notify();
        }
    }
}

fn entry_markdown(entry: &TimelineEntry) -> Option<String> {
    match &entry.content {
        EntryContent::Item(ItemContent::AssistantMessage { text, .. }) => Some(text.clone()),
        EntryContent::Item(ItemContent::Plan { markdown }) => Some(markdown.clone()),
        content => {
            let (text, _, _) = user_content(content)?;
            Some(plain_text_as_markdown(text))
        }
    }
}

impl TimelineView {
    fn page_text(&self, entry: &TimelineEntry, cx: &App) -> Option<Rc<crate::html::PageText>> {
        let width = self
            .visual_width()
            .unwrap_or(crate::material::CHAT_CONTENT_MAX_WIDTH);
        if let Some(visual) = self.visuals.get(&entry.id) {
            return Some(visual.state.read(cx).page_text(width, cx));
        }
        match tools::visualize::card(entry)?.page {
            tools::visualize::Page::Inline(html) => {
                Some(crate::html::HtmlState::new(html).page_text(width, cx))
            }
            tools::visualize::Page::File(_) => None,
        }
    }
}

pub(in crate::chat) fn transcript_selection(
    timeline: gpui::WeakEntity<TimelineView>,
    cx: &mut App,
) -> Entity<SelectionDocument> {
    cx.new(|_| {
        SelectionDocument::new(Rc::new(move |range, cx| {
            let Some(chat) = timeline.upgrade() else {
                return Vec::new();
            };
            let chat = chat.read(cx);
            chat.workspace_store
                .read(cx)
                .with_timeline_for(
                    chat.session_id.as_deref(),
                    |timeline| {
                        let (start, end) = (*range.start() as usize, *range.end() as usize);
                        timeline
                            .entries
                            .iter()
                            .enumerate()
                            .skip(start)
                            .take(end.saturating_sub(start) + 1)
                            .filter_map(|(index, entry)| {
                                let text: Rc<dyn crate::markdown::selection::EntryText> =
                                    if let Some(md) = chat.md_states.get(&entry.id) {
                                        md.state.read(cx).parsed_root()
                                    } else if let Some(page) = chat.page_text(entry, cx) {
                                        page
                                    } else {
                                        Rc::new(
                                            crate::markdown::parse::parse_document(
                                                &entry_markdown(entry)?,
                                            )
                                            .root,
                                        )
                                    };
                                Some((index as u64, text))
                            })
                            .collect()
                    },
                    cx,
                )
                .unwrap_or_default()
        }))
    })
}

fn markdown_entries_for_residency(
    timeline: &Timeline,
    rows: &[TimelineRow],
    scope: &ResidencyScope,
) -> Vec<MarkdownEntry> {
    let mut entries = Vec::new();
    for (index, entry) in timeline.entries.iter().enumerate() {
        let Some(row) = row_of_entry(rows, index, entry.turn) else {
            continue;
        };
        if !scope.includes(row) {
            continue;
        }
        let markdown_bearing = matches!(
            entry.content,
            EntryContent::Item(ItemContent::AssistantMessage { .. } | ItemContent::Plan { .. })
        ) || user_content(&entry.content).is_some();
        if markdown_bearing || tools::visualize::card(entry).is_some() {
            entries.push(MarkdownEntry {
                id: entry.id.clone(),
                row,
            });
        }
    }
    entries
}

pub(in crate::chat) struct PaintedRowsChange {
    tail_start: Option<usize>,
    visible: Option<Range<usize>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::tests::*;
    use crate::test_frames::draw_settled;
    use gpui::TestAppContext;

    #[test]
    fn a_marker_shows_what_it_says_and_text_that_is_no_marker_shows_as_written() {
        use crate::chat::model::tests::{assistant, entry, user_item};

        let visible = |content| {
            let markdown = entry_markdown(&entry("message", content)).unwrap();
            crate::markdown::parse::parse_document(&markdown)
                .root
                .visible_text()
                .text
        };
        let file = r#":codex-file-citation{path="/work/out/report.pdf" purpose="output"}"#;
        let done = r#"::browser-complete{title="Checked \"**保存**\""}"#;
        for (written, shown) in [
            (file.to_owned(), "report.pdf"),
            (format!("Done.\n\n{file}\n{file}"), "Done.\nreport.pdf\nreport.pdf"),
            (format!("See {file}, page 2."), "See report.pdf, page 2."),
            (format!("- {file}"), "report.pdf"),
            (format!("**See {file}**"), "See report.pdf"),
            (
                r#":codex-file-citation{path="C:\out\a &amp; b.xlsx" sheet="Q1" range="C27"}"#.into(),
                "a & b.xlsx",
            ),
            ("As 【F:src/my_main-2.rs†L3-L9】 shows".into(), "As my_main-2.rs shows"),
            ("Before\n\u{e200}visualize\u{e202}/v/a.html\u{e201}\nAfter".into(), "Before\nAfter"),
            (format!("{done}\nMore text"), "Checked \"**保存**\"\nMore text"),
            (
                r#"::code-comment{title="[P1] Leaks" body="Close `file`." file="/a/b.rs" start=10 end=12}"#.into(),
                "Leaks\nClose file.",
            ),
            (
                r#"::inbox-item{title="Nightly" summary="All green"}"#.into(),
                "Nightly\nAll green",
            ),
            (
                ":::writing{variant=\"email\" subject=\"Hi\"}\nDear **A**,\n\nBye\n:::\nSent?".into(),
                "Dear A,\nBye\nSent?",
            ),
        ] {
            assert_eq!(visible(assistant(&written)), shown, "{written}");
        }
        for literal in [
            r#"Example: ::browser-complete{title="Checked"}"#.to_owned(),
            r#"::browser-complete{title="unfinished"#.into(),
            r#"::browser-complete{title=" "}"#.into(),
            r#"::unheard-of{title="Later"}"#.into(),
            ":codex-file-citation{purpose=\"output\"}".into(),
        ] {
            assert_eq!(visible(assistant(&literal)), literal);
        }
        assert_eq!(visible(assistant(&format!("    {file}"))), file);
        assert_eq!(visible(assistant(&format!("`{file}`"))), file);
        assert_eq!(visible(user_item(file)), file);
        assert_eq!(visible(user_item(done)), done);
    }

    #[gpui::test]
    fn in_flight_markdown_update_finishes_with_latest_text(cx: &mut TestAppContext) {
        use gpui::{VisualTestContext, px, size};
        let original = large_markdown("original");
        let latest = format!("{}\n```\nedited\n```\n", large_markdown("edited"));
        let mut thread = ScriptedThread::new(
            cx,
            log_of(&single_assistant_timeline("large", &original)),
            0,
            false,
        );
        cx.run_until_parked();
        let store = thread.store.clone();
        let window_state = cx.new(|_| WindowState::default());
        let window = cx.add_window(|window, cx| {
            ChatView::new(store, window_state, Some(THREAD.to_owned()), window, cx)
        });
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.simulate_resize(size(px(1_024.), px(700.)));
        assert!(
            painted_markdown_block(cx).is_none(),
            "the original's parse is in flight"
        );

        thread.stream(vec![answer_event("large", &latest)]);
        thread.deliver(cx);
        draw_settled(cx);
        assert!(
            cx.debug_bounds("markdown-code-line-0").is_some(),
            "the message settled on the text its parse started from"
        );
    }

    #[gpui::test]
    fn session_switch_does_not_resurrect_in_flight_markdown(cx: &mut TestAppContext) {
        use gpui::{VisualTestContext, px, size};
        let text = format!("{}\n```\nstale\n```\n", large_markdown("stale session"));
        let mut threads = seed_two_threads(
            cx,
            single_assistant_timeline("large", &text),
            single_assistant_timeline("large", "The replacement."),
        );
        let window_state = cx.new(|_| WindowState::default());
        let store = threads.store.clone();
        let window = cx.add_window(|window, cx| {
            ChatView::new(store, window_state, Some(threads.first.clone()), window, cx)
        });
        let view = window.root(cx).expect("the chat is the window's root");
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.simulate_resize(size(px(1_024.), px(700.)));
        assert!(
            painted_markdown_block(cx).is_none(),
            "the stale message's parse is in flight"
        );

        let second = threads.second.clone();
        threads.bind(&view, &second, cx);
        draw_settled(cx);

        assert!(
            painted_markdown_block(cx).is_some(),
            "the replacement message"
        );
        assert!(
            cx.debug_bounds("markdown-code-line-0").is_none(),
            "the switched-away message came back"
        );
        threads.shutdown(cx);
    }

    fn painted_markdown_block(
        cx: &mut gpui::VisualTestContext,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        static SELECTORS: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
        SELECTORS
            .get_or_init(|| {
                (0..256)
                    .map(|ix| &*format!("markdown-block-{ix}").leak())
                    .collect()
            })
            .iter()
            .find_map(|selector| cx.debug_bounds(selector))
    }

    fn large_markdown(marker: &str) -> String {
        let mut text = format!("# {marker}\n\n");
        while text.len() <= ASYNC_MARKDOWN_THRESHOLD_BYTES {
            text.push_str("- a sufficiently substantial Markdown list item\n");
        }
        text
    }
}
