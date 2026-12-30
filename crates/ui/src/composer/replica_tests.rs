use super::*;
use crate::test_client::{LiveHost, Recognizer, Recorder, ScratchDir, ScriptedHost, draft_status};
use crate::test_frames::{click_draw, draw, draw_settled, resize_desktop, tap, touch};
use gpui::{Modifiers, TestAppContext, VisualTestContext};
use std::time::Duration;
use tcode_protocol::{
    Command, CommandResponse, Query, QueryResponse, QueuedMessageStatus, ServerEvent,
    SessionStatus, Topic, test_support::session_snapshot,
};

fn attach(cx: &mut TestAppContext) -> (ScriptedHost, SessionStatus) {
    attach_as(crate::store::WorkspaceAttachment::Local, cx)
}

fn attach_as(
    attachment: crate::store::WorkspaceAttachment,
    cx: &mut TestAppContext,
) -> (ScriptedHost, SessionStatus) {
    let host = match attachment {
        crate::store::WorkspaceAttachment::Local => ScriptedHost::local(cx),
        crate::store::WorkspaceAttachment::Remote { host_id, host_name } => {
            ScriptedHost::remote(&host_id, &host_name, cx)
        }
    };
    cx.update(crate::markdown::init);
    let status = draft_status();
    host.store.update(cx, |store, cx| {
        store.show_alone(status.session_id.clone(), cx)
    });
    (host, status)
}

fn paint(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn focus_composer(composer: &Entity<Composer>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        composer.update(cx, |composer, cx| composer.focus(window, cx));
    });
}

fn composer_view<'a>(
    store: &Entity<WorkspaceStore>,
    session_id: Option<String>,
    cx: &'a mut TestAppContext,
) -> (Entity<Composer>, &'a mut VisualTestContext) {
    let store = store.clone();
    let (composer, cx) = crate::test_client::add_root_view(cx, move |window, cx| {
        cx.new(|cx| Composer::new(store, session_id, window, cx))
    });
    cx.update(|_, cx| cx.set_reduce_motion(true));
    resize_desktop(cx);
    focus_composer(&composer, cx);
    draw_settled(cx);
    (composer, cx)
}

fn composer_on<'a>(
    host: &ScriptedHost,
    mut status: SessionStatus,
    cx: &'a mut TestAppContext,
) -> (Entity<Composer>, &'a mut VisualTestContext) {
    status.draft = false;
    let session_id = status.session_id.clone();
    host.seed_status(status);
    cx.run_until_parked();
    composer_view(&host.store, Some(session_id), cx)
}

fn commands_matching<T>(host: &ScriptedHost, mut f: impl FnMut(&Command) -> Option<T>) -> Vec<T> {
    host.commands()
        .into_iter()
        .filter_map(|(_, cmd)| f(&cmd))
        .collect()
}

fn queued(
    id: u64,
    editable: bool,
    text: &str,
    fire_at_unix_secs: Option<u64>,
) -> QueuedMessageStatus {
    QueuedMessageStatus {
        id,
        editable,
        delivery_key: None,
        text: text.into(),
        fire_at_unix_secs,
        space_held: false,
        origin: None,
        sender: None,
        message_id: None,
        pending: None,
        attachments: Vec::new(),
    }
}

fn drop_paths(paths: Vec<PathBuf>, cx: &mut VisualTestContext) {
    let position = cx.debug_bounds("composer-card").unwrap().center();
    cx.simulate_event(gpui::FileDropEvent::Entered {
        position,
        paths: ExternalPaths(paths.into()),
    });
    cx.simulate_event(gpui::FileDropEvent::Pending { position });
    cx.simulate_event(gpui::FileDropEvent::Submit { position });
    draw_settled(cx);
}

fn sent_texts(host: &ScriptedHost) -> Vec<String> {
    sent_turns(host).into_iter().map(|(text, _)| text).collect()
}

fn sent_turns(host: &ScriptedHost) -> Vec<(String, Vec<PathBuf>)> {
    commands_matching(host, |cmd| match cmd {
        Command::SendTurn {
            text,
            attachment_paths,
            ..
        } => Some((text.clone(), attachment_paths.clone())),
        _ => None,
    })
}

fn field_text(composer: &Entity<Composer>, cx: &VisualTestContext) -> String {
    composer.read_with(cx, |composer, cx| {
        composer.input.read(cx).value().to_string()
    })
}

fn respond_user_inputs(host: &ScriptedHost) -> Vec<serde_json::Map<String, serde_json::Value>> {
    commands_matching(host, |cmd| match cmd {
        Command::RespondUserInput { answers, .. } => Some(answers.clone()),
        _ => None,
    })
}

fn answer_upload(
    host: &ScriptedHost,
    answer: impl FnOnce(&Query) -> Result<QueryResponse, String>,
) -> Option<Query> {
    while let Ok(line) = host.outgoing.try_recv() {
        let message = tcode_protocol::decode_client_line(&line).unwrap();
        if let tcode_protocol::ClientPayload::Query(
            query @ (Query::BeginUpload { .. }
            | Query::WriteUpload { .. }
            | Query::DiscardUpload { .. }),
        ) = message.payload
        {
            let result = answer(&query).map_err(|message| tcode_protocol::ProtocolError {
                code: "io_error".into(),
                message,
            });
            host.reply_query(message.id, result);
            return Some(query);
        }
    }
    None
}

fn remote() -> crate::store::WorkspaceAttachment {
    crate::store::WorkspaceAttachment::Remote {
        host_id: "laptop".into(),
        host_name: "Laptop".into(),
    }
}

fn scratch_file(tag: &str, name: &str, body: &str) -> (ScratchDir, PathBuf) {
    let root = ScratchDir::new(tag);
    std::fs::create_dir_all(&root.0).unwrap();
    let path = root.join(name);
    std::fs::write(&path, body).unwrap();
    (root, path)
}

#[gpui::test]
fn a_local_file_goes_whole_and_a_folder_or_large_file_as_its_path(cx: &mut TestAppContext) {
    let (host, status) = attach(cx);
    let (root, notes) = scratch_file("composer-local-file", "notes.txt", "notes");
    let large = root.join("large.log");
    std::fs::File::create(&large)
        .unwrap()
        .set_len(tcode_core::attachments::MAX_BYTES + 1)
        .unwrap();
    let (_composer, cx) = composer_on(&host, status, cx);
    drop_paths(vec![notes.clone(), root.0.clone(), large.clone()], cx);
    assert!(cx.debug_bounds("attached-file-2").is_some());
    let _ = host.drain_outgoing();
    cx.simulate_input("read these");
    cx.simulate_keystrokes("enter");
    draw_settled(cx);
    assert_eq!(
        sent_turns(&host),
        [(
            format!("read these\n\n{}\n{}", root.display(), large.display()),
            vec![notes.clone()]
        )]
    );
    assert!(cx.debug_bounds("attached-file-0").is_none());
}

#[gpui::test]
fn attachments_stay_with_the_thread_they_were_added_to(cx: &mut TestAppContext) {
    let (host, status) = attach(cx);
    let first = status.session_id.clone();
    let mut other = status.clone();
    other.session_id = "other-thread".into();
    other.draft = false;
    host.store.update(cx, |store, cx| {
        store.open_thread(&other.session_id, cx);
    });
    host.seed_status(other.clone());
    let (_root, notes) = scratch_file("composer-kept-file", "notes.txt", "notes");
    let picture = _root.join("picture.png");
    image::DynamicImage::new_rgb8(4, 4).save(&picture).unwrap();
    let (composer, cx) = composer_on(&host, status, cx);
    drop_paths(vec![notes.clone(), picture], cx);
    composer.update(cx, |composer, cx| {
        composer.set_session(Some(other.session_id.clone()), cx)
    });
    let (saved, removed) = answer_images(&host, cx);
    assert_eq!((saved.len(), removed.len()), (1, 0));
    assert!(cx.debug_bounds("attached-file-0").is_none());
    assert!(cx.debug_bounds("attached-image-0").is_none());

    let (composer, cx) = composer_view(&host.store, Some(first), cx);
    assert!(cx.debug_bounds("attached-file-0").is_some());
    assert!(cx.debug_bounds("attached-image-0").is_some());
    let _ = host.drain_outgoing();
    focus_composer(&composer, cx);
    cx.simulate_input("read these");
    cx.simulate_keystrokes("enter");
    draw_settled(cx);
    let turns = sent_turns(&host);
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].1.len(), 2);
    assert!(turns[0].1.contains(&notes));
}

#[cfg(feature = "native-dialogs")]
#[gpui::test]
fn the_desktop_plus_attaches_picked_files_as_a_drop_would(cx: &mut TestAppContext) {
    let (host, status) = attach(cx);
    let (root, notes) = scratch_file("composer-picked-files", "notes.txt", "notes");
    let plan = root.join("plan.md");
    std::fs::write(&plan, "plan").unwrap();
    let (_composer, cx) = composer_on(&host, status, cx);
    let plus = cx
        .debug_bounds("attach-files")
        .expect("the desktop draws a +");
    cx.simulate_click(plus.center(), gpui::Modifiers::default());
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && options.multiple);
        Some(vec![notes.clone(), plan.clone()])
    });
    draw_settled(cx);
    assert!(cx.debug_bounds("attached-file-0").is_some());
    assert!(cx.debug_bounds("attached-file-1").is_some());
    let _ = host.drain_outgoing();
    cx.simulate_input("read these");
    cx.simulate_keystrokes("enter");
    draw_settled(cx);
    assert_eq!(
        sent_turns(&host),
        [("read these".to_owned(), vec![notes.clone(), plan.clone()])]
    );
}

#[gpui::test]
fn a_pasted_file_is_attached_rather_than_refused(cx: &mut TestAppContext) {
    let (host, status) = attach(cx);
    let (_root, notes) = scratch_file("composer-pasted-file", "notes.txt", "notes");
    let (composer, cx) = composer_on(&host, status, cx);
    cx.update(|window, cx| {
        let item = gpui::ClipboardItem {
            entries: vec![gpui::ClipboardEntry::ExternalPaths(ExternalPaths(
                vec![notes.clone()].into(),
            ))],
        };
        composer.update(cx, |composer, cx| {
            assert!(composer.paste_images(&item, window, cx));
        });
    });
    draw_settled(cx);
    assert!(cx.debug_bounds("attached-file-0").is_some());
}

#[gpui::test]
fn a_remote_file_uploads_in_chunks_and_a_failure_can_be_retried(cx: &mut TestAppContext) {
    for library in [false, true] {
        retry_remote_upload(library, cx);
    }
}

fn retry_remote_upload(library: bool, cx: &mut TestAppContext) {
    use crate::test_frames::click;

    let (host, status) = attach_as(remote(), cx);
    let root = ScratchDir::new("composer-remote-file");
    std::fs::create_dir_all(&root.0).unwrap();
    let name = if library {
        "recording.mov"
    } else {
        "notes.txt"
    };
    let path = root.join(name);
    let content = vec![7u8; tcode_core::attachments::UPLOAD_CHUNK_BYTES + 3];
    std::fs::write(&path, &content).unwrap();
    let (picked, media) = async_channel::bounded(1);
    if library {
        cx.update(|cx| {
            crate::test_client::attach(
                Rc::new(crate::test_client::TestHost {
                    media: Some(media),
                    ..Default::default()
                }),
                false,
                cx,
            )
        });
    }
    let (composer, cx) = composer_on(&host, status, cx);
    crate::test_frames::resize(cx, 1600., 900.);
    let host_path = PathBuf::from("/host/Documents/Tcode/2026-11-08/uploads/s/u").join(name);

    if library {
        click(cx, "attach-menu");
        click(cx, "attach-photo-library");
        let file = std::fs::File::open(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        picked
            .try_send(vec![tcode_client::host::PickedEntry::OpenFile {
                name: name.into(),
                file,
                size: content.len() as u64,
            }])
            .unwrap();
        draw_settled(cx);
    } else {
        drop_paths(vec![path], cx);
    }
    let begun = answer_upload(&host, |_| Ok(QueryResponse::UploadBegun(host_path.clone())))
        .unwrap_or_else(|| panic!("the client asks the host for a path for {name}"));
    assert!(matches!(
        begun,
        Query::BeginUpload { name: ref sent, size, .. }
            if sent == name && size == content.len() as u64
    ));
    draw_settled(cx);

    focus_composer(&composer, cx);
    cx.simulate_input("read this");
    draw_settled(cx);
    click(cx, "send-message");
    let first =
        answer_upload(&host, |_| Err("connection lost".into())).expect("the first chunk goes out");
    assert!(matches!(
        first,
        Query::WriteUpload { offset: 0, ref bytes, .. }
            if bytes.len() == tcode_core::attachments::UPLOAD_CHUNK_BYTES
    ));
    draw_settled(cx);
    assert!(
        cx.debug_bounds("attached-file-0").is_some(),
        "the file stays"
    );
    click(cx, "send-message");
    assert_eq!(sent_texts(&host), Vec::<String>::new());

    click(cx, "attached-file-retry-0");
    let mut received = Vec::new();
    let mut discarded = false;
    while let Some(query) = answer_upload(&host, |query| {
        Ok(match query {
            Query::BeginUpload { .. } => QueryResponse::UploadBegun(host_path.clone()),
            Query::WriteUpload { .. } => QueryResponse::UploadWritten,
            _ => QueryResponse::UploadDiscarded,
        })
    }) {
        match query {
            Query::WriteUpload { offset, bytes, .. } => {
                assert_eq!(offset as usize, received.len());
                received.extend(bytes);
            }
            Query::DiscardUpload { path, .. } => {
                assert_eq!(path, host_path);
                discarded = true;
            }
            _ => {}
        }
        draw_settled(cx);
    }
    assert!(discarded, "the failed attempt leaves nothing on the host");
    assert_eq!(received, content);

    click(cx, "send-message");
    assert_eq!(
        sent_turns(&host),
        [("read this".to_owned(), vec![host_path.clone()])]
    );
}

#[gpui::test]
fn a_remote_client_refuses_folders_and_files_over_the_link_ceiling(cx: &mut TestAppContext) {
    let path = |direct, lan| tcode_protocol::PathInfo {
        direct,
        relay: (!direct).then(|| "https://relay.example.invalid".into()),
        lan,
        probing_direct: false,
        unmetered: false,
    };
    for (path, attached) in [
        (None, false),
        (Some(path(false, false)), false),
        (Some(path(true, true)), true),
    ] {
        let (host, status) = attach_as(remote(), cx);
        if let Some(path) = path.clone() {
            host.link
                .set_connection_state(tcode_client::ConnectionState::Connected {
                    path: Some(path),
                });
        }
        let root = ScratchDir::new("composer-remote-refused");
        std::fs::create_dir_all(&root.0).unwrap();
        let large = root.join("large.bin");
        std::fs::File::create(&large)
            .unwrap()
            .set_len(tcode_core::attachments::DEFAULT_REMOTE_BYTES + 1)
            .unwrap();
        let (_composer, cx) = composer_on(&host, status, cx);
        drop_paths(vec![root.0.clone(), large], cx);
        assert_eq!(
            cx.debug_bounds("attached-file-0").is_some(),
            attached,
            "{path:?}"
        );
        assert!(cx.debug_bounds("attached-file-1").is_none(), "{path:?}");
        if !attached {
            assert_eq!(answer_upload(&host, |_| Err("unexpected".into())), None);
        }
    }
}

fn answer_images(host: &ScriptedHost, cx: &mut VisualTestContext) -> (Vec<Vec<u8>>, Vec<PathBuf>) {
    let (mut saved, mut removed) = (Vec::new(), Vec::new());
    loop {
        draw_settled(cx);
        let before = (saved.len(), removed.len());
        while let Ok(line) = host.outgoing.try_recv() {
            let message = tcode_protocol::decode_client_line(&line).unwrap();
            let answer = match message.payload {
                tcode_protocol::ClientPayload::Query(Query::SaveAttachment {
                    dir, bytes, ..
                }) => {
                    saved.push(bytes);
                    QueryResponse::SavedAttachment(dir.join(format!("{}.png", saved.len())))
                }
                tcode_protocol::ClientPayload::Query(Query::RemoveUserFile { path }) => {
                    removed.push(path);
                    QueryResponse::UserFileRemoved
                }
                _ => continue,
            };
            host.reply_query(message.id, Ok(answer));
        }
        if before == (saved.len(), removed.len()) {
            return (saved, removed);
        }
    }
}

#[gpui::test]
fn a_long_image_goes_whole_on_the_local_network_and_elsewhere_once_confirmed(
    cx: &mut TestAppContext,
) {
    let tall = image::DynamicImage::new_rgb8(100, tcode_core::attachments::MAX_EDGE_PX * 2);
    let mut original = std::io::Cursor::new(Vec::new());
    tall.write_to(&mut original, image::ImageFormat::Png)
        .unwrap();
    let original = original.into_inner();
    for lan in [true, false] {
        let (host, status) = attach_as(remote(), cx);
        host.link
            .set_connection_state(tcode_client::ConnectionState::Connected {
                path: Some(tcode_protocol::PathInfo {
                    direct: lan,
                    relay: (!lan).then(|| "https://relay.example.invalid".into()),
                    lan,
                    probing_direct: false,
                    unmetered: false,
                }),
            });
        let root = ScratchDir::new("composer-long-image");
        std::fs::create_dir_all(&root.0).unwrap();
        let path = root.join("long.png");
        std::fs::write(&path, &original).unwrap();
        let (_composer, cx) = composer_on(&host, status, cx);
        drop_paths(vec![path], cx);
        let (saved, _) = answer_images(&host, cx);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0] == original, lan);
        if lan {
            continue;
        }
        let scaled = saved;
        for sent in [std::slice::from_ref(&original), &scaled] {
            let image = cx.debug_bounds("attached-image-0").unwrap().center();
            cx.simulate_click(image, Modifiers::none());
            assert_eq!(answer_images(&host, cx).0, Vec::<Vec<u8>>::new());
            cx.simulate_keystrokes("enter");
            let (saved, removed) = answer_images(&host, cx);
            assert_eq!(saved, sent);
            assert_eq!(removed.len(), 1, "the size it replaces leaves the host");
        }
    }
}

#[gpui::test]
fn a_rewound_prompt_goes_before_the_draft_of_the_client_that_asked(cx: &mut TestAppContext) {
    let (host, status) = attach(cx);
    let session_id = status.session_id.clone();
    let topic = Topic::SessionStatus {
        session_id: session_id.clone(),
    };
    host.seed_status(status);
    cx.run_until_parked();
    let own = host
        .store
        .read_with(cx, |store, _| store.client_id().to_owned());
    let (composer, cx) = cx.add_window_view(|window, cx| {
        Composer::new(host.store.clone(), Some(session_id.clone()), window, cx)
    });
    focus_composer(&composer, cx);
    cx.simulate_input("and also this");
    for (client_id, text) in [
        ("another-client", "asked elsewhere"),
        (own.as_str(), "the restored prompt"),
    ] {
        host.push(
            topic.clone(),
            ServerEvent::RewindPrefill {
                session_id: session_id.clone(),
                client_id: client_id.to_owned(),
                text: text.to_owned(),
                attachments: Vec::new(),
            },
        );
        cx.run_until_parked();
        paint(cx);
    }
    let _ = host.drain_outgoing();
    cx.simulate_keystrokes("enter");
    draw_settled(cx);
    assert_eq!(sent_texts(&host), ["the restored prompt\n\nand also this"]);
}

fn quoted() -> (tcode_core::quote::QuoteSource, &'static str) {
    (
        tcode_core::quote::QuoteSource {
            entry_id: "item-1".into(),
            turn: 3,
            span: 10..80,
        },
        "the first line of a reply that runs on\n    its second [line]",
    )
}

#[gpui::test]
fn a_quote_is_a_one_line_handle_in_the_field_and_the_whole_passage_when_sent(
    cx: &mut TestAppContext,
) {
    let (host, status) = attach(cx);
    let (composer, cx) = composer_on(&host, status, cx);
    let (source, passage) = quoted();
    cx.update(|window, cx| {
        composer.update(cx, |composer, cx| {
            composer.insert_quote(&source, passage, window, cx)
        })
    });
    cx.simulate_input("why?");
    draw_settled(cx);
    assert!(!field_text(&composer, cx).contains('\n'));
    cx.simulate_keystrokes("enter");
    draw_settled(cx);
    assert_eq!(
        sent_texts(&host),
        [format!(
            "{} why?",
            tcode_core::quote::link(passage, &source)
        )]
    );
}

#[gpui::test]
fn a_quote_that_comes_back_to_the_field_is_a_handle_again_and_still_sent_whole(
    cx: &mut TestAppContext,
) {
    let (host, status) = attach(cx);
    let session_id = status.session_id.clone();
    let (composer, cx) = composer_on(&host, status, cx);
    let (source, passage) = quoted();
    let restored = format!("{} why?", tcode_core::quote::link(passage, &source));
    let own = host
        .store
        .read_with(cx, |store, _| store.client_id().to_owned());
    host.push(
        Topic::SessionStatus {
            session_id: session_id.clone(),
        },
        ServerEvent::RewindPrefill {
            session_id,
            client_id: own,
            text: restored.clone(),
            attachments: Vec::new(),
        },
    );
    cx.run_until_parked();
    draw_settled(cx);
    assert!(!field_text(&composer, cx).contains('\n'));
    cx.simulate_keystrokes("enter");
    draw_settled(cx);
    assert_eq!(sent_texts(&host), [restored]);
}

#[gpui::test]
fn a_passage_offered_from_a_selection_is_written_where_the_caret_was_once_the_field_is_clicked(
    cx: &mut TestAppContext,
) {
    let (host, status) = attach(cx);
    let (composer, cx) = composer_on(&host, status, cx);
    let (source, passage) = quoted();
    let offer = |passage: &str, cx: &mut VisualTestContext| {
        composer.update(cx, |composer, cx| {
            composer.offer_quote(Some((&source, passage)), cx)
        });
        draw_settled(cx);
    };

    offer(passage, cx);
    focus_composer(&composer, cx);
    cx.simulate_input("why?");
    cx.simulate_keystrokes("enter");
    draw_settled(cx);
    assert_eq!(sent_texts(&host), ["why?"]);

    cx.simulate_input("ab");
    cx.simulate_keystrokes("left");
    offer(&passage[..9], cx);
    offer(passage, cx);
    let card = cx.debug_bounds("composer-card").unwrap();
    cx.simulate_click(
        gpui::point(card.left() + px(80.), card.top() + px(24.)),
        Modifiers::default(),
    );
    cx.simulate_keystrokes("enter");
    draw_settled(cx);
    let quote = tcode_core::quote::link(passage, &source);
    assert_eq!(sent_texts(&host).last(), Some(&format!("a {quote} b")));
}

#[gpui::test]
fn a_suggested_prompt_is_written_by_tab_and_sent_only_by_the_user(cx: &mut TestAppContext) {
    let (host, mut status) = attach(cx);
    status.prompt_suggestion = Some("run the tests".into());
    let (composer, cx) = composer_on(&host, status, cx);

    cx.simulate_input("why?");
    cx.simulate_keystrokes("home right");
    assert_eq!(field_text(&composer, cx), "why?");
    composer.update_in(cx, |composer, window, cx| {
        composer.set_input_text(String::new(), window, cx)
    });
    draw_settled(cx);

    cx.simulate_keystrokes("tab");
    draw_settled(cx);
    assert_eq!(field_text(&composer, cx), "run the tests");
    assert!(sent_texts(&host).is_empty());

    cx.simulate_keystrokes("enter");
    draw_settled(cx);
    assert_eq!(sent_texts(&host), ["run the tests"]);
    cx.simulate_keystrokes("tab");
    assert_ne!(field_text(&composer, cx), "run the tests");
}

#[gpui::test]
fn composer_history_survives_submission_and_destination_switches(cx: &mut TestAppContext) {
    let (host, mut status) = attach(cx);
    let store = host.store.clone();
    let session_id = Some(status.session_id.clone());
    let restored_status = status.clone();
    host.seed_status(status.clone());
    cx.run_until_parked();
    let (composer, cx) = cx
        .add_window_view(|window, cx| Composer::new(store.clone(), session_id.clone(), window, cx));
    focus_composer(&composer, cx);
    cx.simulate_input("Keep this prompt");
    paint(cx);
    let send = cx.debug_bounds("send-message").expect("send button");
    cx.simulate_click(send.center(), Modifiers::default());
    focus_composer(&composer, cx);
    assert_eq!(sent_texts(&host), ["Keep this prompt"]);
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    let switch = |s: &SessionStatus, cx: &mut gpui::VisualTestContext| {
        store.update(cx, |store, cx| store.show_alone(s.session_id.clone(), cx));
        composer.update(cx, |composer, cx| {
            composer.set_session(Some(s.session_id.clone()), cx)
        });
        host.seed_status(s.clone());
        cx.run_until_parked();
    };
    status.session_id = "other-thread".into();
    switch(&status, cx);
    focus_composer(&composer, cx);
    cx.simulate_input("Other destination draft");
    let field = composer.read_with(cx, |composer, _| composer.input.clone());
    cx.update(|window, cx| {
        field.update(cx, |input, cx| {
            use gpui::EntityInputHandler as _;
            input.replace_and_mark_text_in_range(None, "，你好", None, window, cx);
        });
        window.draw(cx).clear(cx);
    });
    switch(&restored_status, cx);
    cx.run_until_parked();
    focus_composer(&composer, cx);
    cx.simulate_keystrokes("enter");
    paint(cx);
    assert_eq!(sent_texts(&host), ["Keep this prompt"]);

    switch(&status, cx);
    cx.run_until_parked();
    focus_composer(&composer, cx);
    cx.simulate_input("x");
    cx.simulate_keystrokes("enter");
    paint(cx);
    assert_eq!(sent_texts(&host), ["Other destination draft，你好x"]);
}

#[gpui::test]
fn a_send_during_dictation_goes_with_the_recognizers_last_words(cx: &mut TestAppContext) {
    use tcode_client::speech::SpeechEvent;
    let (host, status) = attach(cx);
    let recognizer = std::rc::Rc::new(Recognizer::default());
    cx.update(|cx| crate::test_client::dictate_with(recognizer.clone(), cx));
    let (_composer, cx) = composer_on(&host, status, cx);
    cx.simulate_input("Note: ");
    draw_settled(cx);
    let mic = cx.debug_bounds("voice-mic").expect("mic button");
    cx.simulate_click(mic.center(), Modifiers::default());
    let events = recognizer
        .events
        .borrow()
        .clone()
        .expect("the mic starts the platform's dictation");
    for event in [
        SpeechEvent::Ready,
        SpeechEvent::Hypothesis("fix the".into()),
        SpeechEvent::Phrase("fix the bug".into()),
    ] {
        events.try_send(event).unwrap();
        cx.run_until_parked();
    }

    draw_settled(cx);
    let send = cx.debug_bounds("send-message").expect("send button");
    cx.simulate_click(send.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        sent_texts(&host).is_empty(),
        "the send waits for what is spoken but not yet written"
    );
    assert!(
        recognizer.finished.get(),
        "the recognizer is asked to finish"
    );

    events
        .try_send(SpeechEvent::Phrase(" before lunch".into()))
        .unwrap();
    events.try_send(SpeechEvent::Finished).unwrap();
    cx.run_until_parked();
    assert_eq!(sent_texts(&host), ["Note: fix the bug before lunch"]);
}

#[gpui::test]
fn a_recording_for_a_model_that_hears_is_sent_only_when_the_user_stops_it(cx: &mut TestAppContext) {
    use tcode_client::speech::SpeechEvent;
    let (host, mut status) = attach(cx);
    let dictation = std::rc::Rc::new(Recognizer::default());
    let recorder = std::rc::Rc::new(Recorder::default());
    cx.update(|cx| {
        let client = crate::test_client::TestHost {
            speech: Some(dictation.clone()),
            recorder: Some(recorder.clone()),
            ..Default::default()
        };
        crate::test_client::attach(std::rc::Rc::new(client), true, cx);
    });
    let model = |id: &str, hears| ModelSpec {
        id: id.into(),
        display_name: id.into(),
        is_default: false,
        options: Vec::new(),
        hears,
    };
    host.push(
        Topic::Providers,
        ServerEvent::ProvidersReplaced(Box::new(tcode_protocol::ProvidersStatus {
            model_catalogs: [(
                ProviderKind::Codex,
                vec![model("hears", true), model("deaf", false)],
            )]
            .into(),
            ..Default::default()
        })),
    );
    status.requested_model = Some("hears".into());
    let (_composer, cx) = composer_on(&host, status.clone(), cx);
    cx.simulate_resize(gpui::size(px(340.), px(800.)));
    draw_settled(cx);
    let speak = |cx: &mut VisualTestContext| {
        let events = recorder.events.borrow().clone().expect("a recording");
        events.try_send(SpeechEvent::Ready).unwrap();
        cx.run_until_parked();
        draw_settled(cx);
        events
    };
    let sent_after_upload = |cx: &mut VisualTestContext| {
        let mut sent = Vec::new();
        cx.run_until_parked();
        while let Ok(line) = host.outgoing.try_recv() {
            let message = tcode_protocol::decode_client_line(&line).unwrap();
            let answer = match message.payload {
                tcode_protocol::ClientPayload::Query(Query::BeginUpload { .. }) => {
                    QueryResponse::UploadBegun("/host/voice.wav".into())
                }
                tcode_protocol::ClientPayload::Query(Query::WriteUpload { .. }) => {
                    QueryResponse::UploadWritten
                }
                tcode_protocol::ClientPayload::Command(Command::SendTurn {
                    text,
                    attachment_paths,
                    ..
                }) => {
                    sent.push((text, attachment_paths));
                    continue;
                }
                _ => continue,
            };
            host.reply_query(message.id, Ok(answer));
            cx.run_until_parked();
        }
        draw_settled(cx);
        sent
    };
    let use_model = |id: &str, cx: &mut VisualTestContext| {
        let mut status = status.clone();
        status.draft = false;
        status.requested_model = Some(id.into());
        host.seed_status(status);
        cx.run_until_parked();
        draw_settled(cx);
    };

    click_draw(cx, "voice-mic");
    assert!(
        recorder.events.borrow().is_none() && dictation.events.borrow().is_none(),
        "the first press asks before anything is heard"
    );
    click_draw(cx, "voice-use-recording");
    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(gpui_base::actions::Confirm { secondary: false }),
            cx,
        )
    });
    draw_settled(cx);
    let events = speak(cx);
    click_draw(cx, "voice-mic");
    assert!(
        recorder.stopped.get(),
        "a row with no room for its other controls still has the one that stops the recording"
    );
    events.try_send(SpeechEvent::Recorded(vec![1])).unwrap();
    cx.run_until_parked();
    draw_settled(cx);
    recorder.events.take();
    click_draw(cx, "voice-mic");
    assert!(
        recorder.events.borrow().is_none(),
        "no second recording starts while the first is still on its way"
    );
    assert_eq!(
        sent_after_upload(cx),
        [(String::new(), vec![PathBuf::from("/host/voice.wav")])]
    );

    click_draw(cx, "voice-mic");
    let events = speak(cx);
    click_draw(cx, "voice-discard");
    let _ = events.try_send(SpeechEvent::Recorded(vec![3]));
    assert_eq!(
        sent_after_upload(cx),
        [],
        "a discarded recording is not sent"
    );
    assert!(
        cx.debug_bounds("attached-file-0").is_none(),
        "a discarded recording is not kept in the draft"
    );
    cx.simulate_input("typed");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        sent_after_upload(cx),
        [("typed".to_string(), Vec::new())],
        "the field is back where the waveform stood and has the keyboard"
    );

    cx.simulate_input("kept");
    click_draw(cx, "voice-mic");
    let events = speak(cx);
    cx.simulate_keystrokes("escape");
    let _ = events.try_send(SpeechEvent::Recorded(vec![4]));
    assert_eq!(
        sent_after_upload(cx),
        [],
        "Escape discards the recording from the keyboard"
    );
    assert!(
        cx.debug_bounds("attached-file-0").is_none(),
        "a recording discarded from the keyboard is not kept in the draft"
    );
    cx.simulate_input("!");
    click_draw(cx, "voice-mic");
    let events = speak(cx);
    cx.simulate_keystrokes("enter");
    events.try_send(SpeechEvent::Recorded(vec![5])).unwrap();
    assert_eq!(
        sent_after_upload(cx),
        [("kept!".to_string(), vec![PathBuf::from("/host/voice.wav")])],
        "Enter sends the recording with the draft that waited behind the waveform"
    );

    click_draw(cx, "voice-mic");
    let events = speak(cx);
    click_draw(cx, "send-message");
    events.try_send(SpeechEvent::Recorded(vec![6])).unwrap();
    assert_eq!(
        sent_after_upload(cx),
        [(String::new(), vec![PathBuf::from("/host/voice.wav")])],
        "the send button sends a recording that has no text with it"
    );

    use_model("deaf", cx);
    click_draw(cx, "voice-mic");
    let dictated = dictation.events.borrow().clone();
    dictated
        .expect("a model that cannot hear gets text whatever was chosen")
        .try_send(SpeechEvent::Finished)
        .unwrap();
    cx.run_until_parked();

    use_model("hears", cx);
    click_draw(cx, "voice-mic");
    let events = speak(cx);
    events.try_send(SpeechEvent::Recorded(vec![2])).unwrap();
    assert_eq!(
        sent_after_upload(cx),
        [],
        "a recording that was cut off is not sent"
    );
    assert!(cx.debug_bounds("attached-file-0").is_some());
}

#[derive(Default)]
struct AbsentModel {
    downloads: std::sync::atomic::AtomicUsize,
}

impl AbsentModel {
    fn downloads(&self) -> usize {
        self.downloads.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl tcode_client::speech::SpeechModel for AbsentModel {
    fn status(&self) -> Option<tcode_protocol::SpeechModelStatus> {
        Some(tcode_protocol::SpeechModelStatus {
            state: match self.downloads() {
                0 => tcode_protocol::SpeechModelState::Absent,
                _ => tcode_protocol::SpeechModelState::Downloading { done: 0 },
            },
            size: 1,
            error: None,
        })
    }
    fn changes(&self) -> async_channel::Receiver<()> {
        async_channel::bounded(1).1
    }
    fn download(&self) {
        self.downloads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    fn cancel_download(&self) {}
    fn delete(&self) {}
}

#[gpui::test]
fn the_mic_asks_before_downloading_a_missing_model_and_records_nothing_without_it(
    cx: &mut TestAppContext,
) {
    let (host, status) = attach(cx);
    let recognizer = std::rc::Rc::new(Recognizer::default());
    let model = std::sync::Arc::new(AbsentModel::default());
    let speech = tcode_client::speech::ModelSpeech {
        recognizer: recognizer.clone(),
        model: model.clone(),
    };
    cx.update(|cx| {
        let client = crate::test_client::TestHost {
            model_speech: Some(speech),
            ..Default::default()
        };
        crate::test_client::attach(std::rc::Rc::new(client), true, cx);
        crate::device::DevicePreferences::set_model_dictation(true, cx);
    });
    let (_composer, cx) = composer_on(&host, status, cx);
    let recording = || recognizer.events.borrow().is_some();

    click_draw(cx, "voice-mic");
    assert!(cx.update(|window, cx| crate::overlay::dialog_open(window, cx)));
    assert_eq!(
        model.downloads(),
        0,
        "nothing is fetched before the user agrees"
    );
    cx.update(|window, cx| window.dispatch_action(Box::new(gpui_base::actions::Cancel), cx));
    draw_settled(cx);
    assert_eq!(model.downloads(), 0);

    click_draw(cx, "voice-mic");
    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(gpui_base::actions::Confirm { secondary: false }),
            cx,
        )
    });
    draw_settled(cx);
    assert_eq!(model.downloads(), 1, "agreeing starts the download");

    click_draw(cx, "voice-mic");
    assert!(!cx.update(|window, cx| crate::overlay::dialog_open(window, cx)));
    assert_eq!(model.downloads(), 1);
    assert!(
        !recording(),
        "the mic never records before the model is there"
    );
}

#[gpui::test]
fn unavailable_permission_rows_cannot_be_chosen(cx: &mut TestAppContext) {
    let (host, mut status) = attach(cx);
    let session_id = Some(status.session_id.clone());
    let mut descriptor = agent::permission_control(status.provider).unwrap();
    let OptionDescriptor::Select { id, options, .. } = &mut descriptor else {
        panic!("the draft's provider publishes a select permission control");
    };
    let id = id.clone();
    options[1].unavailable = Some("Not available for this account".into());
    let chosen = options[0].value.clone();
    status
            .provider_option_descriptors
            .retain(|existing| !matches!(existing, OptionDescriptor::Select { id: existing, .. } if *existing == id));
    status.provider_option_descriptors.push(descriptor);
    host.seed_status(status);
    cx.run_until_parked();
    let (_composer, cx) = composer_view(&host.store, session_id, cx);
    let _ = host.drain_outgoing();
    let sent = || {
        commands_matching(&host, |cmd| match cmd {
            Command::SetActiveOption { id, value, .. } => Some((id.clone(), value.clone())),
            _ => None,
        })
    };
    click_draw(cx, "permission-chip");
    click_draw(cx, "permission-row-1");
    assert_eq!(sent(), []);
    assert!(
        cx.debug_bounds("permission-pane").is_some(),
        "the menu stays open"
    );
    click_draw(cx, "permission-row-0");
    assert_eq!(sent(), [(id, Some(serde_json::Value::String(chosen)))]);
}

struct DraftHost {
    live: LiveHost,
    session_id: String,
    launches: smol::channel::Receiver<agent::SessionOptions>,
}

fn draft_host(
    cx: &mut TestAppContext,
    name: &str,
    configure: impl FnOnce(
        &tcode_services::store::SessionStore,
        &[agent::ModelSpec],
        &mut tcode_core::settings::Settings,
    ),
) -> DraftHost {
    use agent::ProviderKind;
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update(crate::markdown::init);
    let scripted = tcode_runtime::app::scripted_provider(ProviderKind::ClaudeCode);
    let launches = scripted.launches.clone();
    let services = tcode_runtime::pipe::HostServices {
        provider_launcher: scripted.launcher.clone(),
        ..Default::default()
    };
    let mut project_id = String::new();
    let mut live = LiveHost::with_services(cx, name, services, |disk, root| {
        let project = tcode_core::project::Project::from_root(root.to_path_buf());
        project_id = project.id.clone();
        disk.upsert_project(&project).unwrap();
        let spec = |id: &str| agent::test_support::ev::model_spec(id, false);
        let models = vec![spec("first-model"), spec("shared-model")];
        disk.save_models(ProviderKind::ClaudeCode, &models).unwrap();
        let mut settings = tcode_core::settings::Settings::default();
        configure(disk, &models, &mut settings);
        tcode_services::settings::SettingsStore::new(root.to_path_buf())
            .save(&settings)
            .unwrap();
    });
    let cwd = live.root().to_path_buf();
    let session_id = live.start_draft(cx, project_id, cwd);
    let store = live.store.clone();
    store.update(cx, |store, cx| store.show_alone(session_id.clone(), cx));
    live.wait_until(cx, "the draft's status", |cx| {
        store.read_with(cx, |store, cx| {
            store
                .composer_state_for(Some(&session_id), cx)
                .active_model
                .is_some()
        })
    });
    DraftHost {
        live,
        session_id,
        launches,
    }
}

fn two_accounts(cx: &mut TestAppContext, name: &str) -> DraftHost {
    draft_host(cx, name, |_, _, settings| {
        settings.profiles.insert(
            "second-account".to_owned(),
            tcode_core::settings::ProviderProfile {
                kind: agent::ProviderKind::ClaudeCode,
                settings: tcode_core::settings::ProviderSettings {
                    home_path: Some("/profile-homes/second-account".into()),
                    ..Default::default()
                },
            },
        );
    })
}

fn show_rail(composer: &Entity<Composer>, rail: PickerRail, cx: &mut gpui::VisualTestContext) {
    composer.update(cx, |composer, cx| {
        composer.picker_rail = Some(rail);
        cx.notify();
    });
    draw_settled(cx);
}

fn open_picker(cx: &mut gpui::VisualTestContext) {
    crate::test_frames::click(cx, "model-picker");
}

fn star_in_rail_and_open_favorites<'a>(
    env: &mut DraftHost,
    cx: &'a mut TestAppContext,
    rail: PickerRail,
    check_favorites: impl FnOnce(&mut gpui::VisualTestContext, &Entity<WorkspaceStore>),
    picked: impl Fn(agent::ProviderKind, Option<&str>, Option<&str>, Option<&str>) -> bool,
) -> (Entity<Composer>, &'a mut gpui::VisualTestContext) {
    let store = env.live.store.clone();
    let session_id = env.session_id.clone();
    let (composer, cx) = cx.add_window_view(|window, cx| {
        Composer::new(store.clone(), Some(session_id.clone()), window, cx)
    });
    resize_desktop(cx);
    open_picker(cx);
    show_rail(&composer, rail, cx);
    let star = cx.debug_bounds("model-fav-1").expect("row star");
    cx.simulate_click(star.center(), Modifiers::default());
    env.live.wait_until(cx, "the star to reach the host", |cx| {
        store.read_with(cx, |store, _| !store.settings().favorite_models.is_empty())
    });
    draw_settled(cx);
    check_favorites(cx, &store);

    show_rail(&composer, PickerRail::Favorites, cx);
    assert!(cx.debug_bounds("model-fav-0").is_some());
    assert!(cx.debug_bounds("model-fav-1").is_none());
    open_picker(cx);
    assert!(
        cx.debug_bounds("model-fav-0").is_none(),
        "the picker closed"
    );
    open_picker(cx);
    show_rail(&composer, PickerRail::Favorites, cx);
    cx.simulate_keystrokes("secondary-1");
    env.live.wait_until(cx, "the favourite's pick", |cx| {
        store.read_with(cx, |store, cx| {
            store
                .composer_state_for(Some(&session_id), cx)
                .active_model
                .is_some_and(|active| {
                    picked(
                        active.provider,
                        active.profile_id.as_deref(),
                        active.acp_agent_id.as_deref(),
                        active.model.as_deref(),
                    )
                })
        })
    });
    (composer, cx)
}

#[gpui::test]
fn a_model_is_selected_under_the_account_it_was_picked_on(cx: &mut TestAppContext) {
    use agent::ProviderKind;

    let mut env = two_accounts(cx, "account-selection");
    let store = env.live.store.clone();
    let session_id = env.session_id.clone();
    let (composer, cx) = cx.add_window_view(|window, cx| {
        Composer::new(store.clone(), Some(session_id.clone()), window, cx)
    });
    resize_desktop(cx);

    open_picker(cx);
    show_rail(&composer, PickerRail::Profile("second-account".into()), cx);
    cx.simulate_keystrokes("secondary-2");
    draw_settled(cx);
    env.live
        .wait_until(cx, "the pick to reach the thread", |cx| {
            store.read_with(cx, |store, cx| {
                store
                    .composer_state_for(Some(&session_id), cx)
                    .active_model
                    .is_some_and(|active| {
                        active.model.as_deref() == Some("shared-model")
                            && active.profile_id.as_deref() == Some("second-account")
                    })
            })
        });
    draw_settled(cx);

    open_picker(cx);
    assert!(
        cx.debug_bounds("model-row-current").is_some(),
        "the account the model was picked on shows it selected"
    );
    show_rail(&composer, PickerRail::Profile("claude".into()), cx);
    assert!(
        cx.debug_bounds("model-row-current").is_none(),
        "the other account lists the same id, unselected"
    );
    cx.simulate_keystrokes("escape");
    draw_settled(cx);

    store.update(cx, |store, _| {
        store.send_turn_for(session_id.clone(), "hello".into(), Vec::new())
    });
    env.live
        .wait_until(cx, "the provider launch", |_| !env.launches.is_empty());
    let launch = env.launches.try_recv().unwrap();
    assert_eq!(launch.model.as_deref(), Some("shared-model"));
    assert!(
        launch
            .launch_env
            .pairs(ProviderKind::ClaudeCode)
            .contains(&(
                "CLAUDE_CONFIG_DIR".to_owned(),
                "/profile-homes/second-account".to_owned()
            )),
        "the thread launches on the second account"
    );
    env.live.shutdown(cx);
}

#[gpui::test]
fn a_favorite_under_the_second_account_stars_only_that_row(cx: &mut TestAppContext) {
    let mut env = two_accounts(cx, "account-favorites");
    let (_, cx) = star_in_rail_and_open_favorites(
        &mut env,
        cx,
        PickerRail::Profile("second-account".into()),
        |cx, store| {
            let starred = |profile: &str| {
                store.read_with(cx, |store, _| {
                    store
                        .picker_models_for_profile(profile)
                        .into_iter()
                        .filter(|model| model.favorite)
                        .map(|model| model.id)
                        .collect::<Vec<_>>()
                })
            };
            assert_eq!(starred("second-account"), ["shared-model"]);
            assert!(starred("claude").is_empty());
        },
        |_, profile_id, _, model| {
            model == Some("shared-model") && profile_id == Some("second-account")
        },
    );
    env.live.shutdown(cx);
}

#[gpui::test]
fn an_acp_model_can_be_starred_and_picked_from_favorites(cx: &mut TestAppContext) {
    use agent::ProviderKind;

    let mut env = draft_host(cx, "acp-favorites", |disk, models, settings| {
        let catalog = agent::AcpCatalog {
            models: models.to_vec(),
            options: Vec::new(),
        };
        let acp_agent = |id: &str, name: &str| tcode_core::acp::InstalledAcpAgent {
            id: id.into(),
            name: name.into(),
            version: String::new(),
            icon: None,
            launch: agent::AcpLaunch::Custom {
                command: id.into(),
                args: Vec::new(),
                env: Vec::new(),
            },
            enabled: true,
            env: Vec::new(),
            hidden_models: Vec::new(),
            launch_args: None,
        };
        for (id, name) in [("custom:alpha", "Alpha"), ("custom:beta", "Beta")] {
            disk.save_acp_catalog(id, &catalog).unwrap();
            settings.acp_agents.insert(id.into(), acp_agent(id, name));
        }
    });
    let (composer, cx) = star_in_rail_and_open_favorites(
        &mut env,
        cx,
        PickerRail::Acp("custom:alpha".into()),
        |cx, store| {
            let acp_order = |agent: &str| {
                store.read_with(cx, |store, _| {
                    store
                        .picker_models_for_acp(agent)
                        .into_iter()
                        .map(|model| (model.id, model.favorite))
                        .collect::<Vec<_>>()
                })
            };
            assert_eq!(
                acp_order("custom:alpha"),
                [("shared-model".into(), true), ("first-model".into(), false)]
            );
            assert_eq!(
                acp_order("custom:beta"),
                [
                    ("first-model".into(), false),
                    ("shared-model".into(), false)
                ]
            );
            assert!(store.read_with(cx, |store, _| {
                store
                    .picker_models_for_profile("claude")
                    .into_iter()
                    .all(|model| !model.favorite)
            }));
        },
        |provider, _, acp_agent_id, model| {
            provider == ProviderKind::Acp
                && acp_agent_id == Some("custom:alpha")
                && model == Some("shared-model")
        },
    );

    composer.update(cx, |composer, cx| {
        composer.picker_rail = None;
        cx.notify();
    });
    draw_settled(cx);
    open_picker(cx);
    assert!(
        cx.debug_bounds("model-row-current").is_some(),
        "Favorites opens on the running ACP model"
    );
    let store = env.live.store.clone();
    store.update(cx, |store, _| {
        for model in ["first-model", "shared-model"] {
            store.update_acp_agent(
                "custom:alpha".into(),
                tcode_core::acp::AcpAgentPatch::SetModelShown {
                    model: model.into(),
                    shown: false,
                },
            )
        }
    });
    env.live.wait_until(cx, "both ACP visibility edits", |cx| {
        store.read_with(cx, |store, _| {
            store.settings_ref().acp_agents["custom:alpha"]
                .hidden_models
                .len()
                == 2
        })
    });
    store.read_with(cx, |store, _| {
        let rows = store.acp_dialog_models("custom:alpha");
        assert!(
            rows.iter()
                .any(|row| row.id == "shared-model" && row.favorite && row.hidden)
        );
        assert!(store.picker_models_for_acp("custom:alpha").is_empty());
        assert_eq!(store.picker_models_for_acp("custom:beta").len(), 2);
    });
    show_rail(&composer, PickerRail::Favorites, cx);
    assert!(cx.debug_bounds("model-fav-0").is_none());
    show_rail(&composer, PickerRail::Acp("custom:alpha".into()), cx);
    assert!(
        cx.debug_bounds("model-row-current").is_none(),
        "hiding every model must not expose the agent-only fallback"
    );
    env.live.shutdown(cx);
}

#[gpui::test]
fn the_phone_queue_buttons_release_height_sends_steer_queue_or_nothing(cx: &mut TestAppContext) {
    use gpui::{TouchPhase, point};

    let (host, mut status) = attach(cx);
    status.activity.turn_running = true;
    status.steering_supported = true;
    let mut unsupported = status.clone();
    unsupported.steering_supported = false;
    let session_id = status.session_id.clone();
    host.seed_index(Vec::new(), Vec::new());
    host.seed_settings(Default::default());
    host.seed_status(status);
    host.push(
        Topic::SessionPlan {
            session_id: session_id.clone(),
        },
        ServerEvent::SessionPlanReplaced(tcode_protocol::SessionPlan {
            session_id: session_id.clone(),
            steps: Vec::new(),
            explanation: None,
        }),
    );
    host.push(
        Topic::SessionEvents {
            session_id: session_id.clone(),
        },
        session_snapshot(Vec::new(), 0),
    );
    cx.run_until_parked();
    let (composer, cx) = cx.add_window_view(|window, cx| {
        Composer::new(host.store.clone(), Some(session_id.clone()), window, cx)
    });
    composer.update(cx, |composer, cx| composer.set_compact(true, cx));
    cx.simulate_resize(gpui::size(px(393.), px(800.)));
    let sent = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        host.commands()
            .into_iter()
            .filter_map(|(_, command)| match command {
                tcode_protocol::Command::Steer { text, .. } => Some(("steer", text)),
                tcode_protocol::Command::SendTurn { text, .. } => Some(("queue", text)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(sent(cx).is_empty());

    for (gesture, expected) in [
        ("tap", "queue"),
        ("hold", "queue"),
        ("hold-slide", "steer"),
        ("slide", "steer"),
        ("hold-sideways", "queue"),
        ("steer-sideways", "steer"),
    ] {
        composer.update_in(cx, |composer, window, cx| composer.focus(window, cx));
        cx.simulate_input(gesture);
        draw(cx);
        let button = cx
            .debug_bounds("steer-turn")
            .expect("the Queue button is shown");
        let center = button.center();
        touch(cx, 1, TouchPhase::Started, center);
        let mut lift = center;
        if matches!(gesture, "hold" | "hold-slide" | "hold-sideways") {
            cx.executor()
                .advance_clock(gpui::GestureTuning::default().long_press_duration);
            draw(cx);
        }
        if matches!(gesture, "slide" | "steer-sideways") {
            touch(
                cx,
                1,
                TouchPhase::Moved,
                point(center.x, button.top() - px(1.)),
            );
        }
        if gesture != "tap" {
            let upper = cx
                .debug_bounds("steer-gesture-steer")
                .expect("holding reveals the upper Steer button");
            let lower = cx
                .debug_bounds("steer-gesture-queue")
                .expect("holding reveals the lower Queue button");
            lift = match gesture {
                "hold-sideways" => point(center.x - px(120.), lower.top() - px(4.)),
                "steer-sideways" => point(center.x - px(120.), upper.top() - px(40.)),
                "slide" | "hold-slide" => upper.center(),
                _ => lift,
            };
            touch(cx, 1, TouchPhase::Moved, lift);
        }
        assert!(
            sent(cx).is_empty(),
            "nothing is sent before the finger lifts"
        );
        touch(cx, 1, TouchPhase::Ended, lift);
        assert_eq!(sent(cx), vec![(expected, gesture.to_string())], "{gesture}");
    }

    composer.update_in(cx, |composer, window, cx| composer.focus(window, cx));
    cx.simulate_input("kept");
    for gesture in ["down", "cancel"] {
        draw(cx);
        let button = cx.debug_bounds("steer-turn").unwrap();
        touch(cx, 1, TouchPhase::Started, button.center());
        let away = point(button.center().x - px(120.), button.bottom() + px(1.));
        if gesture == "cancel" {
            touch(
                cx,
                1,
                TouchPhase::Moved,
                point(button.center().x, button.top() - px(1.)),
            );
            let upper = cx.debug_bounds("steer-gesture-steer").unwrap();
            touch(cx, 1, TouchPhase::Moved, upper.center());
            touch(cx, 1, TouchPhase::Cancelled, upper.center());
        } else {
            touch(cx, 1, TouchPhase::Moved, away);
            touch(cx, 1, TouchPhase::Ended, away);
        }
        assert!(sent(cx).is_empty(), "{gesture} sends nothing");
    }

    host.seed_status(unsupported);
    cx.run_until_parked();
    draw(cx);
    let button = cx.debug_bounds("steer-turn").unwrap();
    touch(cx, 1, TouchPhase::Started, button.center());
    cx.executor()
        .advance_clock(gpui::GestureTuning::default().long_press_duration);
    draw(cx);
    assert!(cx.debug_bounds("steer-gesture-steer").is_none());
    assert!(cx.debug_bounds("steer-gesture-queue").is_none());
    touch(cx, 1, TouchPhase::Cancelled, button.center());
    assert!(sent(cx).is_empty());

    tap(cx, 1, button.center());
    assert_eq!(sent(cx), vec![("queue", "kept".to_string())]);
}

#[gpui::test]
fn a_goal_wraps_after_a_long_thread_link_and_folds_to_one_row(cx: &mut TestAppContext) {
    let (host, mut status) = attach(cx);
    status.draft = false;
    status.goal = Some(agent::Goal {
        objective: "参考 [原型](tcode-thread://11111111-1111-4111-8111-111111111111@22222222-2222-4222-8222-222222222222) 开始开发\n检查布局".into(),
        status: agent::GoalStatus::Active,
        tokens_used: None,
        token_budget: None,
        time_used_secs: None,
        checks: None,
        last_check: None,
    });
    let (_composer, cx) = composer_on(&host, status.clone(), cx);
    crate::test_frames::resize(cx, 420., 800.);
    let height =
        |cx: &mut VisualTestContext| cx.debug_bounds("composer-panels").unwrap().size.height;
    let before = height(cx);

    status.goal.as_mut().unwrap().objective.push_str(
        "，缩小窗口时每一段都应该完整换行，特别是链接之后的中文段落。请确认桌面和 Web 上最后的文字也能读到。",
    );
    host.seed_status(status.clone());
    draw_settled(cx);
    let wrapped = height(cx);
    assert!(wrapped > before);

    click_draw(cx, "goal-toggle");
    let collapsed = height(cx);
    assert!(collapsed < before);
    status.goal.as_mut().unwrap().tokens_used = Some(20_000);
    host.seed_status(status.clone());
    draw_settled(cx);
    assert_eq!(height(cx), collapsed);
    click_draw(cx, "goal-toggle");
    assert_eq!(height(cx), wrapped);

    click_draw(cx, "goal-toggle");
    status.goal.as_mut().unwrap().objective = "New objective".into();
    host.seed_status(status);
    draw_settled(cx);
    assert!(height(cx) > collapsed);
}

#[gpui::test]
fn an_unanswered_stop_offers_force_terminate_behind_a_confirmation(cx: &mut TestAppContext) {
    let (host, mut status) = attach(cx);
    let session_id = Some(status.session_id.clone());
    status.preparing_turn = true;
    host.seed_status(status.clone());
    cx.run_until_parked();
    let (_composer, cx) = composer_view(&host.store, session_id, cx);
    let _ = host.drain_outgoing();
    let has_cmd =
        |f: fn(&Command) -> bool| !commands_matching(&host, |c| f(c).then_some(())).is_empty();
    click_draw(cx, "stop-turn");
    assert!(has_cmd(|c| matches!(c, Command::Interrupt { .. })));

    status.preparing_turn = false;
    status.activity.turn_running = true;
    status.stopping = true;
    status.stopping_since = Some(1);
    host.seed_status(status);
    draw(cx);
    assert!(cx.debug_bounds("force-terminate").is_none());

    cx.executor().advance_clock(crate::composer::UNANSWERED);
    draw(cx);
    let _ = host.drain_outgoing();
    click_draw(cx, "force-terminate");
    assert!(cx.update(|window, cx| crate::overlay::dialog_open(window, cx)));
    assert!(!has_cmd(|c| matches!(c, Command::ForceTerminate { .. })));
}

#[gpui::test]
fn a_chosen_option_is_the_answer_whatever_the_custom_field_holds(cx: &mut TestAppContext) {
    let (host, mut status) = attach(cx);
    let option = |label: &str| agent::UserInputOption {
        label: label.into(),
        description: String::new(),
    };
    status.activity.turn_running = true;
    status.pending_user_input = Some(tcode_core::session::PendingUserInput {
        request_id: "ask".into(),
        parent_item_id: None,
        questions: vec![UserInputQuestion {
            id: "color".into(),
            header: "Color".into(),
            question: "Which color?".into(),
            options: vec![option("Red"), option("Blue")],
            multi_select: false,
            prefill: Some("Red".into()),
            optional: false,
        }],
        delivery: agent::UserInputDelivery::Blocking,
    });
    let (_composer, cx) = composer_on(&host, status, cx);
    let _ = host.drain_outgoing();
    cx.simulate_keystrokes("2");
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(
        respond_user_inputs(&host),
        [serde_json::Map::from_iter([(
            "color".to_owned(),
            serde_json::json!("Blue")
        )])]
    );
}

#[gpui::test]
fn an_optional_question_is_submitted_empty(cx: &mut TestAppContext) {
    let (host, mut status) = attach(cx);
    let question = |id: &str, optional| UserInputQuestion {
        id: id.into(),
        header: id.into(),
        question: format!("{id}?"),
        options: Vec::new(),
        multi_select: false,
        prefill: None,
        optional,
    };
    status.activity.turn_running = true;
    status.pending_user_input = Some(tcode_core::session::PendingUserInput {
        request_id: "ask".into(),
        parent_item_id: None,
        questions: vec![question("region", false), question("note", true)],
        delivery: agent::UserInputDelivery::Blocking,
    });
    let (_composer, cx) = composer_on(&host, status, cx);
    let _ = host.drain_outgoing();
    let answer = |text: &str, cx: &mut VisualTestContext| {
        if !text.is_empty() {
            cx.simulate_input(text);
        }
        cx.simulate_keystrokes("enter");
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        respond_user_inputs(&host)
    };
    assert!(answer("", cx).is_empty());
    assert!(answer("eu-west", cx).is_empty());
    assert_eq!(
        answer("", cx),
        [serde_json::Map::from_iter([
            ("region".to_owned(), serde_json::json!("eu-west")),
            ("note".to_owned(), serde_json::json!("")),
        ])]
    );
}

#[gpui::test]
fn queue_edit_waits_for_host_removal_and_in_flight_actions_are_disabled(cx: &mut TestAppContext) {
    let (host, mut status) = attach(cx);
    let session_id = status.session_id.clone();
    status.queued_messages = vec![queued(
        7,
        false,
        "Keep this queued until the host accepts the edit",
        Some(u64::MAX),
    )];
    host.seed_status(status.clone());
    cx.run_until_parked();
    let (composer, cx) = cx.add_window_view(|window, cx| {
        Composer::new(host.store.clone(), Some(session_id), window, cx)
    });
    cx.simulate_resize(gpui::size(px(1024.), px(768.)));
    cx.update(|_, cx| cx.set_reduce_motion(true));
    draw(cx);
    let send = |cx: &mut VisualTestContext| {
        click_draw(cx, "send-message");
        sent_texts(&host)
    };
    for action in ["queue-drop-7", "queue-steer-7"] {
        click_draw(cx, action);
    }
    assert!(
        commands_matching(&host, |c| matches!(
            c,
            Command::DropQueued { .. } | Command::SteerQueued { .. }
        )
        .then_some(()))
        .is_empty()
    );
    status.queued_messages[0].editable = true;
    host.seed_status(status.clone());
    cx.run_until_parked();
    draw(cx);
    click_draw(cx, "queue-drop-7");
    assert!(
        !commands_matching(&host, |c| matches!(c, Command::DropQueued { id: 7, .. })
            .then_some(()))
        .is_empty()
    );
    assert!(cx.debug_bounds("queued-row-7").is_some());
    status.queued_messages.clear();
    host.seed_status(status.clone());
    cx.run_until_parked();
    draw(cx);
    assert!(cx.debug_bounds("queue-drop-7").is_none());
    assert_eq!(
        send(cx),
        ["Keep this queued until the host accepts the edit"]
    );

    let attachments = ["/host/attachments/shot.png", "/host/uploads/notes.txt"];
    let mut message = queued(9, true, "", None);
    message.attachments = attachments.map(String::from).to_vec();
    status.queued_messages.push(message);
    host.seed_status(status.clone());
    cx.run_until_parked();
    draw(cx);
    assert!(cx.debug_bounds("queued-attachments-9").is_some());
    click_draw(cx, "queue-drop-9");
    status.queued_messages.clear();
    host.seed_status(status.clone());
    cx.run_until_parked();
    draw(cx);
    let _ = host.drain_outgoing();
    click_draw(cx, "send-message");
    assert_eq!(
        sent_turns(&host),
        [(String::new(), attachments.map(PathBuf::from).to_vec())]
    );

    status
        .queued_messages
        .push(queued(8, true, "Queued text", None));
    host.seed_status(status.clone());
    cx.run_until_parked();
    draw(cx);
    click_draw(cx, "queue-drop-8");
    focus_composer(&composer, cx);
    cx.simulate_input("New draft while the drop is pending");
    cx.run_until_parked();
    status.queued_messages.clear();
    host.seed_status(status);
    cx.run_until_parked();
    draw(cx);
    assert_eq!(send(cx), ["New draft while the drop is pending"]);
}

#[gpui::test]
fn dragging_a_queued_row_moves_it_in_the_host_queue(cx: &mut TestAppContext) {
    let (host, mut status) = attach(cx);
    let session_id = Some(status.session_id.clone());
    status.queued_messages = (1..=3)
        .map(|id| queued(id, true, &format!("Queued {id}"), None))
        .collect();
    host.seed_status(status);
    cx.run_until_parked();
    let (_composer, cx) = composer_view(&host.store, session_id, cx);
    let left = gpui::MouseButton::Left;
    let drag = |cx: &mut VisualTestContext, id: u64, to: gpui::Point<gpui::Pixels>| {
        let start = cx
            .debug_bounds(format!("queued-row-{id}").leak())
            .unwrap()
            .center();
        cx.simulate_mouse_down(start, left, Modifiers::default());
        cx.simulate_mouse_move(
            start + gpui::point(px(0.), px(8.)),
            left,
            Modifiers::default(),
        );
        draw(cx);
        cx.simulate_mouse_move(to, left, Modifiers::default());
        draw(cx);
        cx.simulate_mouse_up(to, left, Modifiers::default());
        draw(cx);
    };
    let moves = || {
        commands_matching(&host, |cmd| match cmd {
            Command::MoveQueued { id, before, .. } => Some((*id, *before)),
            _ => None,
        })
    };

    let first = cx.debug_bounds("queued-row-1").unwrap();
    drag(cx, 3, gpui::point(first.center().x, first.top() + px(2.)));
    assert_eq!(moves(), [(3, Some(1))]);

    let last = cx.debug_bounds("queued-row-3").unwrap();
    drag(cx, 1, gpui::point(last.center().x, last.bottom() - px(2.)));
    assert_eq!(moves(), [(1, None)]);

    let second = cx.debug_bounds("queued-row-2").unwrap().center();
    drag(cx, 2, second);
    assert!(moves().is_empty(), "a row dropped in place stays");
}

#[gpui::test]
fn an_at_thread_is_written_into_the_message_as_a_link(cx: &mut TestAppContext) {
    let (host, mut status) = attach(cx);
    let session_id = status.session_id.clone();
    status.control = Some(tcode_protocol::ControlStatus {
        self_settle: None,
        tools_offered: true,
    });
    let mut other =
        tcode_core::project::SessionMeta::new(status.provider, std::env::temp_dir(), None);
    other.id = "release-thread".into();
    other.title = "Release notes".into();
    host.seed_index(Vec::new(), vec![other]);
    host.seed_status(status);
    cx.run_until_parked();
    let (_composer, cx) = composer_view(&host.store, Some(session_id), cx);
    cx.simulate_input("@release");
    draw_settled(cx);
    click_draw(cx, "menu-row-0");
    cx.simulate_input("go");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        sent_texts(&host),
        ["[@Release notes](tcode-thread://release-thread) go"]
    );
}

#[gpui::test]
fn settled_threads_a_title_names_are_offered_only_after_their_last_row_is_opened(
    cx: &mut TestAppContext,
) {
    let (host, mut status) = attach(cx);
    let session_id = status.session_id.clone();
    status.control = Some(tcode_protocol::ControlStatus {
        self_settle: None,
        tools_offered: true,
    });
    let thread = |id: &str, title: &str| {
        let mut meta =
            tcode_core::project::SessionMeta::new(status.provider, std::env::temp_dir(), None);
        meta.id = id.into();
        meta.title = title.into();
        meta
    };
    let mut settled = thread("release-plan", "Release plan");
    settled.settled_at = Some(1);
    host.seed_index(Vec::new(), vec![thread("release-thread", "Release notes")]);
    host.seed_status(status);
    cx.run_until_parked();
    let (composer, cx) = composer_view(&host.store, Some(session_id), cx);
    cx.simulate_input("@release");
    cx.run_until_parked();
    let (asked, _) = host
        .queries()
        .into_iter()
        .find(|(_, query)| matches!(query, Query::FindSettledSessions { .. }))
        .expect("asks the host for the settled threads the title names");
    host.reply_query(
        asked,
        Ok(QueryResponse::SettledSessions(
            tcode_protocol::SessionPage {
                sessions: vec![settled],
                ..Default::default()
            },
        )),
    );
    draw_settled(cx);

    let enter = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            window.dispatch_action(
                Box::new(gpui_base::input::Enter {
                    secondary: false,
                    shift: false,
                }),
                cx,
            )
        });
        draw_settled(cx);
    };
    cx.simulate_keystrokes("down");
    enter(cx);
    assert_eq!(
        composer.read_with(cx, |composer, cx| composer.input.read(cx).value()),
        "@release"
    );
    enter(cx);
    cx.simulate_input("go");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        sent_texts(&host),
        ["[@Release plan](tcode-thread://release-plan) go"]
    );
}

#[gpui::test]
fn an_at_agent_mention_inserts_an_agent_link_without_changing_the_threads_model(
    cx: &mut TestAppContext,
) {
    let (host, mut status) = attach(cx);
    let session_id = status.session_id.clone();
    status.provider = ProviderKind::ClaudeCode;
    status.control = Some(tcode_protocol::ControlStatus {
        self_settle: None,
        tools_offered: true,
    });
    let mut catalogs = std::collections::HashMap::new();
    catalogs.insert(
        ProviderKind::ClaudeCode,
        vec![ModelSpec {
            id: "claude-opus-4-5".into(),
            display_name: "Claude Opus 4.5".into(),
            is_default: true,
            options: Vec::new(),
            hears: false,
        }],
    );
    catalogs.insert(
        ProviderKind::Codex,
        vec![ModelSpec {
            id: "gpt-5.4".into(),
            display_name: "GPT-5.4".into(),
            is_default: true,
            options: Vec::new(),
            hears: false,
        }],
    );
    host.seed_settings(tcode_core::settings::Settings::default());
    host.push(
        Topic::Providers,
        ServerEvent::ProvidersReplaced(Box::new(tcode_protocol::ProvidersStatus {
            model_catalogs: catalogs,
            ..Default::default()
        })),
    );
    host.seed_status(status.clone());
    cx.run_until_parked();

    let (_composer, cx) = composer_view(&host.store, Some(session_id), cx);
    cx.simulate_input("@g");
    draw_settled(cx);
    assert!(cx.debug_bounds("menu-row-0").is_none());

    cx.simulate_input("pt");
    draw_settled(cx);
    click_draw(cx, "menu-row-0");
    cx.simulate_input("review");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    assert_eq!(
        sent_texts(&host),
        ["[@GPT-5.4](tcode-agent://codex/gpt-5.4) review"]
    );
    assert!(
        commands_matching(&host, |cmd| {
            matches!(cmd, Command::SetActiveModel { .. }).then_some(())
        })
        .is_empty()
    );

    status.control = Some(tcode_protocol::ControlStatus {
        self_settle: None,
        tools_offered: false,
    });
    host.seed_status(status);
    cx.run_until_parked();
    cx.simulate_input("@gpt");
    draw_settled(cx);
    assert!(cx.debug_bounds("menu-row-0").is_none());
}

#[gpui::test]
fn at_agent_mentions_respect_control_scope_and_collaborations(cx: &mut TestAppContext) {
    use tcode_core::collaboration::{Collaboration, CollaborationMember, ModelRef};
    use tcode_core::control::{AgentGrant, AgentScope, ModelGrant};

    let (host, mut status) = attach(cx);
    let session_id = status.session_id.clone();
    status.provider = ProviderKind::ClaudeCode;
    status.control = Some(tcode_protocol::ControlStatus {
        self_settle: None,
        tools_offered: true,
    });
    let mut catalogs = std::collections::HashMap::new();
    catalogs.insert(
        ProviderKind::ClaudeCode,
        vec![ModelSpec {
            id: "claude-opus-4-5".into(),
            display_name: "Claude Opus 4.5".into(),
            is_default: true,
            options: Vec::new(),
            hears: false,
        }],
    );
    catalogs.insert(
        ProviderKind::Codex,
        vec![
            ModelSpec {
                id: "gpt-5.4".into(),
                display_name: "GPT-5.4".into(),
                is_default: true,
                options: Vec::new(),
                hears: false,
            },
            ModelSpec {
                id: "gpt-5.4-mini".into(),
                display_name: "GPT-5.4 Mini".into(),
                is_default: false,
                options: Vec::new(),
                hears: false,
            },
        ],
    );
    let mut settings = tcode_core::settings::Settings::default();
    settings.control.agents = AgentScope::Only(vec![AgentGrant {
        profile_id: "codex".into(),
        models: ModelGrant::Only(vec!["gpt-5.4".into()]),
        acp_agents: Vec::new(),
    }]);
    host.seed_settings(settings.clone());
    host.push(
        Topic::Providers,
        ServerEvent::ProvidersReplaced(Box::new(tcode_protocol::ProvidersStatus {
            model_catalogs: catalogs,
            ..Default::default()
        })),
    );
    host.seed_status(status.clone());
    cx.run_until_parked();

    let (_composer, cx) = composer_view(&host.store, Some(session_id), cx);
    cx.simulate_input("@opus");
    draw_settled(cx);
    assert!(cx.debug_bounds("menu-row-0").is_none());

    cx.simulate_keystrokes("secondary-a backspace");
    cx.simulate_input("@mini");
    draw_settled(cx);
    assert!(cx.debug_bounds("menu-row-0").is_none());

    cx.simulate_keystrokes("secondary-a backspace");
    cx.simulate_input("@gpt");
    draw_settled(cx);
    click_draw(cx, "menu-row-0");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        sent_texts(&host),
        ["[@GPT-5.4](tcode-agent://codex/gpt-5.4)"]
    );

    settings.control.agents = AgentScope::Every;
    settings.collaborations = vec![Collaboration {
        id: "team".into(),
        name: "Team".into(),
        lead: ModelRef {
            provider: ProviderKind::ClaudeCode,
            profile_id: None,
            model: "claude-opus-4-5".into(),
        },
        lead_effort: None,
        kind: None,
        lead_mandate: String::new(),
        members: vec![CollaborationMember {
            id: "m1".into(),
            model: ModelRef {
                provider: ProviderKind::Codex,
                profile_id: None,
                model: "gpt-5.4-mini".into(),
            },
            mandate: String::new(),
            efforts: Vec::new(),
        }],
        favorite: false,
    }];
    host.seed_settings(settings);
    status.collaboration_id = Some("team".into());
    host.seed_status(status);
    cx.run_until_parked();

    cx.simulate_input("@opus");
    draw_settled(cx);
    assert!(cx.debug_bounds("menu-row-0").is_none());

    cx.simulate_keystrokes("secondary-a backspace");
    cx.simulate_input("@gpt");
    draw_settled(cx);
    click_draw(cx, "menu-row-0");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        sent_texts(&host),
        ["[@GPT-5.4 Mini](tcode-agent://codex/gpt-5.4-mini)"]
    );
}

#[gpui::test]
fn a_dual_thread_may_mention_any_agent_and_leaves_effort_to_its_scheme(cx: &mut TestAppContext) {
    use tcode_protocol::{DualSeat, DualStatus};

    let (host, mut status) = attach(cx);
    let model = |id: &str| agent::test_support::ev::model_spec(id, false);
    host.push(
        Topic::Providers,
        ServerEvent::ProvidersReplaced(Box::new(tcode_protocol::ProvidersStatus {
            model_catalogs: [(
                ProviderKind::Codex,
                vec![model("strong"), model("fast"), model("third")],
            )]
            .into(),
            ..Default::default()
        })),
    );
    host.seed_settings(tcode_core::settings::Settings {
        collaborations: vec![
            serde_json::from_value(serde_json::json!({
                "id": "pair", "name": "Pair", "kind": "dual",
                "lead": {"provider": "codex", "model": "strong"},
                "members": [{"id": "m1", "provider": "codex", "model": "fast"}],
            }))
            .unwrap(),
        ],
        ..Default::default()
    });
    let seat = |model: &str| DualSeat {
        provider: ProviderKind::Codex,
        profile_id: None,
        model: Some(model.into()),
        effort: None,
    };
    status.collaboration_id = Some("pair".into());
    status.dual = Some(DualStatus {
        role: agent::DualRole::Lead,
        lead: seat("strong"),
        executor: seat("fast"),
    });
    status.requested_model = Some("strong".into());
    status
        .provider_option_descriptors
        .push(agent::OptionDescriptor::Select {
            id: "effort".into(),
            label: "Effort".into(),
            options: vec![agent::SelectOption::new("high", "High")],
            default_value: Some("high".into()),
            role: agent::OptionRole::Effort,
            apply: Default::default(),
            recommended: None,
            permissive: None,
            minimum: None,
        });
    status.control = Some(tcode_protocol::ControlStatus {
        self_settle: None,
        tools_offered: true,
    });
    let (_composer, cx) = composer_on(&host, status, cx);

    assert!(cx.debug_bounds("traits-chip").is_none());
    assert!(cx.debug_bounds("permission-chip").is_some());
    cx.simulate_input("@third");
    draw_settled(cx);
    assert!(cx.debug_bounds("menu-row-0").is_some());
}

#[gpui::test]
fn a_mention_is_one_chip_the_caret_steps_over_and_one_backspace_takes(cx: &mut TestAppContext) {
    let (host, mut status) = attach(cx);
    let session_id = status.session_id.clone();
    status.control = Some(tcode_protocol::ControlStatus {
        self_settle: None,
        tools_offered: true,
    });
    let mut other =
        tcode_core::project::SessionMeta::new(status.provider, std::env::temp_dir(), None);
    other.id = "release-thread".into();
    other.title = "Release notes".into();
    host.seed_index(Vec::new(), vec![other]);
    host.seed_status(status);
    cx.run_until_parked();
    let (composer, cx) = composer_view(&host.store, Some(session_id), cx);
    cx.simulate_input("@release");
    draw_settled(cx);
    click_draw(cx, "menu-row-0");
    draw_settled(cx);

    let input = composer.read_with(cx, |composer, _| composer.input.clone());
    let chips = |cx: &mut VisualTestContext| {
        input.read_with(cx, |state, _| {
            state
                .tokens()
                .iter()
                .map(|span| {
                    (
                        span.range(),
                        span.token().id().to_string(),
                        span.token().label().to_string(),
                    )
                })
                .collect::<Vec<_>>()
        })
    };
    let written = "[@Release notes](tcode-thread://release-thread)";
    assert_eq!(
        chips(cx),
        [(
            0..written.len(),
            "tcode-thread://release-thread".to_owned(),
            "Release notes".to_owned(),
        )],
        "the written link shows as one chip"
    );

    cx.simulate_keystrokes("left left");
    assert_eq!(
        input.read_with(cx, |state, _| state.selected_range()),
        0..0,
        "the caret steps over the chip, never into it"
    );

    cx.simulate_keystrokes("right right backspace backspace");
    draw_settled(cx);
    assert_eq!(
        input.read_with(cx, |state, _| state.value().to_string()),
        "",
        "one backspace takes the whole chip"
    );
    assert!(chips(cx).is_empty());
}

#[gpui::test]
fn an_at_project_is_written_as_a_project_link(cx: &mut TestAppContext) {
    let (host, mut status) = attach(cx);
    let session_id = status.session_id.clone();
    status.control = Some(tcode_protocol::ControlStatus {
        self_settle: None,
        tools_offered: true,
    });
    host.seed_index(
        vec![tcode_core::project::Project {
            id: "app".into(),
            name: "Ledger".into(),
            ..tcode_core::project::Project::from_root(std::env::temp_dir().join("ledger"))
        }],
        Vec::new(),
    );
    host.seed_status(status);
    cx.run_until_parked();
    let (_composer, cx) = composer_view(&host.store, Some(session_id), cx);
    cx.simulate_input("@ledger");
    draw_settled(cx);
    click_draw(cx, "menu-row-0");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(sent_texts(&host), ["[@Ledger](tcode-project://app)"]);
}

#[gpui::test]
fn an_at_collaboration_is_written_as_the_preset_for_the_agent_to_dispatch(cx: &mut TestAppContext) {
    use tcode_core::collaboration::{Collaboration, CollaborationMember, ModelRef};

    let (host, mut status) = attach(cx);
    let session_id = status.session_id.clone();
    status.control = Some(tcode_protocol::ControlStatus {
        self_settle: None,
        tools_offered: true,
    });
    host.seed_settings(tcode_core::settings::Settings {
        collaborations: vec![Collaboration {
            id: "delivery".into(),
            name: "Delivery panel".into(),
            lead: ModelRef {
                provider: ProviderKind::ClaudeCode,
                profile_id: None,
                model: "claude-opus-4-5".into(),
            },
            lead_effort: None,
            kind: None,
            lead_mandate: String::new(),
            members: vec![CollaborationMember {
                id: "m1".into(),
                model: ModelRef {
                    provider: ProviderKind::Codex,
                    profile_id: None,
                    model: "gpt-5.4".into(),
                },
                mandate: String::new(),
                efforts: Vec::new(),
            }],
            favorite: false,
        }],
        ..tcode_core::settings::Settings::default()
    });
    host.seed_status(status);
    cx.run_until_parked();
    let (_composer, cx) = composer_view(&host.store, Some(session_id), cx);
    cx.simulate_input("@delivery");
    draw_settled(cx);
    click_draw(cx, "menu-row-0");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        sent_texts(&host),
        ["[@Delivery panel](tcode-agent://collab/delivery)"]
    );
}

#[gpui::test]
fn draft_composer_follows_host_edits_across_live_cached_and_committed_states(
    cx: &mut TestAppContext,
) {
    let mut env = two_accounts(cx, "draft-sync");
    let draft_id = env.session_id.clone();
    let store = env.live.store.clone();
    let project_id = store
        .read_with(cx, |store, cx| {
            store
                .session_status_for(Some(&draft_id), cx)
                .and_then(|s| s.project_id.clone())
        })
        .expect("draft project id");
    let (composer, cx) = composer_view(&store, Some(draft_id.clone()), cx);

    let set_remote = |env: &mut DraftHost, cx: &mut VisualTestContext, text: &str| {
        let link = env.live.driver.link.clone();
        env.live
            .driver
            .await_with_events(
                cx,
                link.command(Command::SetDraftText {
                    session_id: draft_id.clone(),
                    text: text.into(),
                }),
            )
            .unwrap();
        env.live.wait_until(cx, "host draft text", |cx| {
            store.read_with(cx, |store, cx| {
                store.draft_text_for(Some(&draft_id), cx) == Some(text)
            })
        });
        draw_settled(cx);
    };
    let switch_to = |env: &mut DraftHost, cx: &mut VisualTestContext, id: &str| {
        store.update(cx, |store, cx| store.show_alone(id.to_owned(), cx));
        composer.update(cx, |c, cx| c.set_session(Some(id.to_owned()), cx));
        env.live.wait_until(cx, "draft status", |cx| {
            store.read_with(cx, |store, cx| {
                store.session_status_for(Some(id), cx).is_some()
            })
        });
        draw_settled(cx);
    };

    for text in ["From remote", "From remote, edited"] {
        set_remote(&mut env, cx, text);
        assert_eq!(field_text(&composer, cx), text);
    }

    let link = env.live.driver.link.clone();
    let cwd = env.live.root().to_path_buf();
    let CommandResponse::SessionId(Some(other_id)) = env
        .live
        .driver
        .await_with_events(cx, link.command(Command::StartDraft { project_id, cwd }))
        .unwrap()
    else {
        panic!("expected second draft");
    };
    assert_ne!(other_id, draft_id);
    switch_to(&mut env, cx, &other_id);
    set_remote(&mut env, cx, "Edited while away");
    switch_to(&mut env, cx, &draft_id);
    assert_eq!(field_text(&composer, cx), "Edited while away");

    for text in ["", "Ready to send"] {
        set_remote(&mut env, cx, text);
        assert_eq!(field_text(&composer, cx), text);
    }
    let link = env.live.driver.link.clone();
    env.live
        .driver
        .await_with_events(
            cx,
            link.command(Command::SendTurn {
                session_id: draft_id.clone(),
                text: "Ready to send".into(),
                attachment_paths: Vec::new(),
            }),
        )
        .unwrap();
    env.live.wait_until(cx, "draft committed", |cx| {
        store.read_with(cx, |store, cx| {
            store
                .session_status_for(Some(&draft_id), cx)
                .is_some_and(|s| !s.draft)
        })
    });
    draw_settled(cx);
    assert_eq!(field_text(&composer, cx), "");
    env.live.shutdown(cx);
}

#[gpui::test]
fn draft_composer_ignores_stale_host_echoes_while_typing(cx: &mut TestAppContext) {
    let (host, mut status) = attach(cx);
    status.draft = true;
    let session_id = status.session_id.clone();
    let mut meta = tcode_core::project::SessionMeta::new(status.provider, status.cwd.clone(), None);
    meta.id = session_id.clone();
    meta.draft_text = Some(String::new());
    host.seed_index(Vec::new(), vec![meta.clone()]);
    host.seed_status(status);
    cx.run_until_parked();
    let (composer, cx) = composer_view(&host.store, Some(session_id), cx);

    let take_draft_saves = || {
        commands_matching(&host, |cmd| match cmd {
            Command::SetDraftText { text, .. } => Some(text.clone()),
            _ => None,
        })
    };
    let take_save_ids = || {
        host.commands()
            .into_iter()
            .filter_map(|(id, cmd)| match cmd {
                Command::SetDraftText { text, .. } => Some((id, text)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let upsert = |text: &str| {
        let mut updated = meta.clone();
        updated.draft_text = Some(text.into());
        host.push(
            Topic::Index,
            ServerEvent::IndexUpsertSession(Box::new(updated)),
        );
    };

    cx.simulate_input("h");
    let first = take_save_ids();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].1, "h");

    cx.simulate_input("ello");
    assert!(take_draft_saves().is_empty());

    cx.background_executor
        .advance_clock(DRAFT_SAVE_PAUSE + Duration::from_millis(50));
    cx.run_until_parked();
    let second = take_save_ids();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].1, "hello");

    host.ack(first[0].0, Ok(CommandResponse::Unit));
    host.ack(second[0].0, Ok(CommandResponse::Unit));
    cx.run_until_parked();
    for (remote_text, expected) in [
        ("h", "hello"),
        ("hello", "hello"),
        ("hello from peer", "hello from peer"),
    ] {
        upsert(remote_text);
        cx.run_until_parked();
        paint(cx);
        assert_eq!(field_text(&composer, cx), expected);
    }
}
