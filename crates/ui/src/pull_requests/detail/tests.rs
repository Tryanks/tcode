use super::*;
use crate::test_client::ScriptedHost;
use crate::test_frames::{draw_settled, resize, tap};
use gpui::TestAppContext;
use tcode_protocol::{
    PullRequestCapabilities, PullRequestComment, PullRequestPatch, Query, QueryResponse,
    ServerEvent, Topic,
};

const HEAD: &str = "2222222222222222222222222222222222222222";

struct Mounted<'a> {
    host: ScriptedHost,
    view: Entity<PullRequestView>,
    cx: &'a mut gpui::VisualTestContext,
}

impl Mounted<'_> {
    fn reads(&self) -> Vec<(u64, PullRequestRead)> {
        self.host
            .queries()
            .into_iter()
            .filter_map(|(id, query)| match query {
                Query::PullRequest { read, .. } => Some((id, read)),
                _ => None,
            })
            .collect()
    }

    fn answer(&self, id: u64, response: PullRequestReadResponse, fresh_for: u64) {
        self.host.reply_query(
            id,
            Ok(QueryResponse::PullRequest {
                response: Box::new(response),
                fresh_for,
            }),
        );
    }

    fn answer_other(&self, id: u64, read: PullRequestRead, fresh_for: u64) {
        let response = match read {
            PullRequestRead::Conversation => {
                PullRequestReadResponse::Conversation(Box::new(conversation()))
            }
            PullRequestRead::ViewedFiles => {
                PullRequestReadResponse::ViewedFiles(PullRequestViewedFiles {
                    files: Vec::new(),
                    complete: true,
                })
            }
            read => panic!("unexpected read {read:?}"),
        };
        self.answer(id, response, fresh_for);
    }
}

fn pr_session(
    provider: agent::ProviderKind,
    source: PullRequestSource,
    snapshot: Option<tcode_core::pull_request::PullRequestSnapshot>,
) -> tcode_core::project::SessionMeta {
    let mut meta = tcode_core::project::SessionMeta::new(provider, "/tmp/tcode-pr".into(), None);
    meta.id = "session".into();
    meta.pull_requests = vec![ThreadPullRequestLink {
        key: PullRequestKey::new("github.com", "octo/repo", 7),
        url: "https://github.com/octo/repo/pull/7".into(),
        source,
        linked_at: None,
        snapshot,
        stack: Default::default(),
        sync_error: None,
        watch: None,
    }];
    meta
}

fn files(range: std::ops::Range<usize>, next_cursor: Option<&str>) -> PullRequestFiles {
    PullRequestFiles {
        base: "1111111111111111111111111111111111111111".into(),
        head: HEAD.into(),
        files: range
            .map(|index| PullRequestFile {
                path: format!("src/{index}.rs"),
                previous_path: None,
                kind: agent::FileChangeKind::Modify,
                additions: Some(1),
                deletions: Some(0),
                patch: PullRequestPatch::Hunks("@@ -1 +1,2 @@\n a\n+b\n".into()),
                url: None,
            })
            .collect(),
        next_cursor: next_cursor.map(str::to_owned),
        complete: next_cursor.is_none(),
        changed_files: Some(150),
    }
}

struct PhonePage(Entity<PullRequestView>);
impl Render for PhonePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let actions = self.0.update(cx, |view, cx| view.nav_actions(cx));
        v_flex()
            .size_full()
            .child(
                h_flex().children(actions.into_iter().enumerate().map(|(index, action)| {
                    div()
                        .debug_selector(move || format!("phone-action-{index}"))
                        .child(action)
                })),
            )
            .child(div().flex_1().child(self.0.clone()))
    }
}

#[gpui::test]
fn the_phone_navigation_menu_delivers_its_link_action(cx: &mut TestAppContext) {
    use gpui::VisualContext as _;
    let Mounted { host, view, cx } = mount(cx);
    let session = pr_session(
        agent::ProviderKind::Codex,
        PullRequestSource::Dismissed,
        None,
    );
    host.push(
        Topic::Index,
        ServerEvent::IndexSnapshot(tcode_protocol::IndexSnapshot {
            summary: Default::default(),
            sessions: vec![session],
            projects: Vec::new(),
        }),
    );
    draw_settled(cx);
    cx.run_until_parked();
    host.store
        .update(cx, |store, cx| store.show_alone("session".into(), cx));
    view.update(cx, |view, cx| {
        view.window_state
            .update(cx, |state, cx| state.set_compact(true, cx))
    });
    cx.replace_root_view(|_, _| PhonePage(view.clone()));
    resize(cx, 393., 852.);
    draw_settled(cx);
    let more = cx.debug_bounds("phone-action-1").unwrap().center();
    tap(cx, 1, more);
    draw_settled(cx);
    let link = cx
        .debug_bounds("menu-item-3")
        .expect("link menu item")
        .center();
    tap(cx, 1, link);
    draw_settled(cx);
    let commands = host.commands();
    assert!(
        commands.iter().any(|(_, command)| matches!(
            command,
            tcode_protocol::Command::LinkPullRequest { session_id, .. } if session_id == "session"
        )),
        "phone menu must send a link command: {commands:?}"
    );
}

fn mount(cx: &mut TestAppContext) -> Mounted<'_> {
    let host = ScriptedHost::local(cx);
    cx.update(crate::markdown::init);
    let window_state = cx.new(|_| WindowState::default());
    let store = host.store.clone();
    let (view, cx) =
        cx.add_window_view(|_, cx| PullRequestView::new(store, window_state.clone(), cx));
    resize(cx, 1200., 800.);
    view.update(cx, |view, cx| {
        view.show(
            "session".into(),
            PullRequestKey::new("github.com", "octo/repo", 7),
            cx,
        )
    });
    draw_settled(cx);
    Mounted { host, view, cx }
}

fn conversation() -> PullRequestConversation {
    PullRequestConversation {
        description: PullRequestComment {
            id: "PR_7".into(),
            author: None,
            body: String::new(),
            created_at: "2026-10-01T00:00:00Z".into(),
            edited_at: None,
            url: None,
            review_state: None,
            reactions: Vec::new(),
            viewer_can_update: false,
            viewer_can_react: false,
        },
        comments: Vec::new(),
        threads: Vec::new(),
        complete: true,
        account: "account".into(),
        permissions: Default::default(),
        labels: Vec::new(),
        reviewers: Vec::new(),
        capabilities: PullRequestCapabilities::ALL,
    }
}

#[gpui::test]
fn an_expiry_reread_keeps_the_pages_read_after_page_one_and_the_scroll(cx: &mut TestAppContext) {
    let m = mount(cx);
    m.cx.update(|_, cx| cx.set_reduce_motion(true));
    let later = 3600;
    for (id, read) in m.reads() {
        match read {
            PullRequestRead::Files { cursor: None } => m.answer(
                id,
                PullRequestReadResponse::Files(files(0..100, Some("2"))),
                0,
            ),
            read => m.answer_other(id, read, later),
        }
    }
    draw_settled(m.cx);
    let reread = m
        .reads()
        .into_iter()
        .find_map(|(id, read)| (read == PullRequestRead::Files { cursor: None }).then_some(id))
        .expect("an expired page 1 is read again");

    let scroll_to = |cx: &mut gpui::VisualTestContext, file: usize| {
        m.view.update(cx, |view, cx| {
            view.page()
                .unwrap()
                .files_view
                .list
                .as_ref()
                .unwrap()
                .scroll_to_file(file, cx);
            cx.notify();
        });
        draw_settled(cx);
    };
    scroll_to(m.cx, 95);
    let page_two = m.reads();
    assert_eq!(
        page_two.iter().map(|(_, read)| read).collect::<Vec<_>>(),
        [&PullRequestRead::Files {
            cursor: Some("2".into())
        }],
        "nearing the end of page 1 reads page 2"
    );
    m.view.update(m.cx, |view, cx| {
        view.page()
            .unwrap()
            .files_view
            .list
            .as_ref()
            .unwrap()
            .unified_list
            .scroll_by(px(7.));
        cx.notify();
    });
    draw_settled(m.cx);
    let top_of = |cx: &mut gpui::VisualTestContext| {
        m.view.read_with(cx, |view, _| {
            view.page()
                .unwrap()
                .files_view
                .list
                .as_ref()
                .unwrap()
                .unified_list
                .logical_scroll_top()
        })
    };
    let before_append = top_of(m.cx);
    m.answer(
        page_two[0].0,
        PullRequestReadResponse::Files(files(100..150, None)),
        later,
    );
    draw_settled(m.cx);
    let after_append = top_of(m.cx);
    assert_eq!(
        (after_append.item_ix, after_append.offset_in_item),
        (before_append.item_ix, before_append.offset_in_item),
        "paging keeps the same source row and exact offset"
    );
    scroll_to(m.cx, 120);

    m.answer(
        reread,
        PullRequestReadResponse::Files(files(0..100, Some("2"))),
        later,
    );
    draw_settled(m.cx);
    m.view.update(m.cx, |view, _| {
        let page = view.page().unwrap();
        let held = page.files.data.as_ref().unwrap();
        assert_eq!(
            (held.files.len(), held.next_cursor.as_deref(), held.complete),
            (150, None, true),
            "the re-read of page 1 keeps the pages read after it"
        );
        assert_eq!(
            page.files_view.list.as_ref().unwrap().top_file(false),
            Some(120),
            "and the reader's place in them"
        );
    });
    assert!(m.reads().is_empty());
}

#[gpui::test]
fn a_reread_with_a_new_comment_keeps_the_readers_place(cx: &mut TestAppContext) {
    let m = mount(cx);
    let with_comments = |count: usize| {
        let mut conv = conversation();
        conv.comments = (0..count)
            .map(|index| PullRequestComment {
                id: format!("C_{index}"),
                body: format!("Comment {index}"),
                created_at: format!("2026-10-02T00:00:{index:02}Z"),
                ..conv.description.clone()
            })
            .collect();
        PullRequestReadResponse::Conversation(Box::new(conv))
    };
    let later = 3600;
    for (id, read) in m.reads() {
        match read {
            PullRequestRead::Conversation => m.answer(id, with_comments(40), 0),
            PullRequestRead::Files { cursor: None } => {
                m.answer(id, PullRequestReadResponse::Files(files(0..1, None)), later)
            }
            read => m.answer_other(id, read, later),
        }
    }
    m.view
        .update(m.cx, |view, cx| view.select_tab(Tab::Conversation, cx));
    draw_settled(m.cx);
    m.view.update(m.cx, |view, cx| {
        view.page()
            .unwrap()
            .conversation_view
            .list
            .scroll_by(px(1500.));
        cx.notify();
    });
    draw_settled(m.cx);
    let top = |cx: &mut gpui::VisualTestContext| {
        m.view.read_with(cx, |view, _| {
            view.page()
                .unwrap()
                .conversation_view
                .list
                .logical_scroll_top()
        })
    };
    let before = top(m.cx);
    assert!(before.item_ix > 0, "the reader scrolled into the comments");
    let (reread, _) = m
        .reads()
        .into_iter()
        .find(|(_, read)| *read == PullRequestRead::Conversation)
        .expect("an expired conversation is read again");
    m.answer(reread, with_comments(41), later);
    draw_settled(m.cx);
    let after = top(m.cx);
    assert_eq!(
        (after.item_ix, after.offset_in_item),
        (before.item_ix, before.offset_in_item),
        "a new comment below keeps the row and offset the reader was at"
    );
}

#[gpui::test]
fn the_labels_row_is_absent_where_the_host_has_no_labels(cx: &mut TestAppContext) {
    for (labels, applied, shown) in [
        (true, false, true),
        (false, false, false),
        (false, true, true),
    ] {
        let m = mount(cx);
        let later = 3600;
        for (id, read) in m.reads() {
            match read {
                PullRequestRead::Conversation => m.answer(
                    id,
                    PullRequestReadResponse::Conversation(Box::new(PullRequestConversation {
                        reviewers: vec![tcode_protocol::PullRequestReviewerState {
                            reviewer: tcode_protocol::PullRequestReviewer {
                                id: "reviewer".into(),
                                login: "reviewer".into(),
                                kind: tcode_protocol::PullRequestReviewerKind::User,
                            },
                            avatar_url: None,
                            verdict: None,
                        }],
                        labels: applied
                            .then(|| tcode_protocol::PullRequestLabel {
                                id: "bug".into(),
                                name: "bug".into(),
                                color: None,
                                description: None,
                            })
                            .into_iter()
                            .collect(),
                        capabilities: PullRequestCapabilities {
                            labels,
                            ..PullRequestCapabilities::ALL
                        },
                        ..conversation()
                    })),
                    later,
                ),
                PullRequestRead::Files { cursor: None } => {
                    m.answer(id, PullRequestReadResponse::Files(files(0..1, None)), later)
                }
                read => m.answer_other(id, read, later),
            }
        }
        draw_settled(m.cx);
        m.view
            .update(m.cx, |view, cx| view.select_tab(Tab::Conversation, cx));
        draw_settled(m.cx);
        assert!(m.cx.debug_bounds("pr-meta-reviewers").is_some());
        assert_eq!(
            m.cx.debug_bounds("pr-meta-labels").is_some(),
            shown,
            "labels offered: {labels}, applied: {applied}"
        );
    }
}

#[gpui::test]
fn a_snapshot_without_a_file_count_labels_the_files_tab_without_one(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let m = mount(cx);
    let session = pr_session(
        agent::ProviderKind::ClaudeCode,
        PullRequestSource::Manual,
        Some(tcode_core::pull_request::PullRequestSnapshot {
            state: PullRequestState::Open,
            title: "Change".into(),
            head_branch: "feature".into(),
            base_branch: "main".into(),
            is_draft: false,
            updated_at: Some("2026-10-01T00:00:00Z".into()),
            synced_at: 1,
            closed_at: None,
            merged_at: None,
            author: None,
            additions: None,
            deletions: None,
            changed_files: None,
            review_decision: None,
            checks_state: None,
            mergeability: Mergeability::Unknown,
        }),
    );
    m.host.push(
        Topic::Index,
        ServerEvent::IndexSnapshot(tcode_protocol::IndexSnapshot {
            summary: Default::default(),
            sessions: vec![session],
            projects: Vec::new(),
        }),
    );
    draw_settled(m.cx);
    m.cx.run_until_parked();
    draw_settled(m.cx);
    let label = |cx: &mut gpui::VisualTestContext| {
        m.view
            .read_with(cx, |view, cx| view.files_label(cx).to_string())
    };
    assert_eq!(label(m.cx), "Files");

    let later = 3600;
    let (id, _) = m
        .reads()
        .into_iter()
        .find(|(_, read)| *read == PullRequestRead::Files { cursor: None })
        .expect("the first page of files is read");
    m.answer(id, PullRequestReadResponse::Files(files(0..3, None)), later);
    draw_settled(m.cx);
    assert_eq!(
        label(m.cx),
        "Files 150",
        "the files read's count once it answers"
    );
}

#[gpui::test]
fn switching_language_relocalizes_the_file_filter_placeholder(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    crate::settings::apply_locale(Some(crate::LANGUAGE_SIMPLIFIED_CHINESE));
    let m = mount(cx);
    let later = 3600;
    for (id, read) in m.reads() {
        match read {
            PullRequestRead::Files { cursor: None } => {
                m.answer(id, PullRequestReadResponse::Files(files(0..3, None)), later)
            }
            read => m.answer_other(id, read, later),
        }
    }
    draw_settled(m.cx);
    crate::settings::assert_follows_language_switch(m.cx, "pull_requests.files.filter", |cx| {
        m.view.read_with(cx, |view, cx| {
            let (filter, _) = view.file_filter.as_ref().expect("the file column");
            filter.read(cx).presentation().placeholder().to_string()
        })
    });
}
