use super::*;

#[gpui::test]
fn project_choice_reuses_drafts_and_focuses_only_on_desktop(cx: &mut TestAppContext) {
    let _g = locale();
    for (mobile, compact, projects) in [
        (false, false, 2),
        (true, false, 2),
        (true, true, 2),
        (true, true, 1),
    ] {
        new_thread_from_projects(cx, mobile, compact, projects);
    }
}

#[gpui::test]
fn a_fallback_draft_leaves_a_phone_on_its_threads(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx) = mount(cx);
    as_mobile(cx);
    resize(cx, 393.);
    let p = project("project", "Project", PANES_CWD, 0);
    send_events(
        &host,
        vec![
            ev_settings(Default::default()),
            ev_index(Vec::new(), vec![p]),
        ],
    );
    await_restore_update(&shell, cx, |store, _| store.index_hydrated());
    draw(cx);
    ack_draft_matching(&host, "draft-1", |p| {
        matches!(p, ClientPayload::Command(Command::StartDraft { .. }))
    });
    await_restore_update(&shell, cx, |store, _| store.is_thread_open("draft-1"));
    draw(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("draft-1".into())]);
    shell.read_with(cx, |shell, cx| {
        assert_eq!(shell.destination(cx), Destination::Threads)
    });
}

#[gpui::test]
fn an_empty_column_opens_the_remembered_projects_draft(cx: &mut TestAppContext) {
    let _g = locale();
    let p = |id: &str| crate::store::tests::project_at(id, std::path::Path::new(PANES_CWD));
    for (projects, asked) in [
        (
            vec![p("first"), p("remembered")],
            vec![Some("remembered".to_owned())],
        ),
        (Vec::new(), vec![None]),
    ] {
        let (shell, host, cx) = mount(cx);
        send_events(
            &host,
            vec![
                ev_settings(tcode_core::settings::Settings {
                    last_project_id: Some("remembered".into()),
                    ..Default::default()
                }),
                ev_index(Vec::new(), projects),
            ],
        );
        await_restore_update(&shell, cx, |store, _| store.index_hydrated());
        draw(cx);
        let drafted: Vec<Option<String>> = sent(&host)
            .into_iter()
            .filter_map(|p| match p {
                ClientPayload::Command(Command::StartDraft { project_id, .. }) => {
                    Some(Some(project_id))
                }
                ClientPayload::Command(Command::StartScratchDraft) => Some(None),
                _ => None,
            })
            .collect();
        assert_eq!(drafted, asked);
        assert_eq!(pane_threads(&shell, cx), [None]);
    }
}

#[gpui::test]
fn deleting_the_shown_drafts_project_opens_another_projects_draft(cx: &mut TestAppContext) {
    use crate::store::tests::{project_at, scratch_root, thread};
    let _g = locale();
    let root = scratch_root("remove-shown-draft-project");
    let disk = tcode_services::store::SessionStore::open_at(root.clone()).expect("open test store");
    for p in ["doomed", "kept"] {
        disk.upsert_project(&project_at(p, &root))
            .expect("persist project");
    }
    disk.upsert_meta(&thread(&root, "kept-thread", "kept", None))
        .expect("persist session");
    let (shell, store, host, mut driver, cx) = mount_on_host(cx, disk, None);
    let shows_draft_of = |p: &'static str| {
        let store = store.clone();
        move |cx: &TestAppContext| {
            store.read_with(cx, |s, cx| {
                s.sole_status(cx)
                    .is_some_and(|st| st.draft && st.project_id.as_deref() == Some(p))
            })
        }
    };
    store.update(cx, |s, cx| s.start_draft("doomed".into(), root.clone(), cx));
    driver.wait_until(cx, "draft for the doomed project", shows_draft_of("doomed"));
    store.update(cx, |s, _| s.delete_project("doomed".into()));
    driver.wait_until(cx, "kept project's draft", shows_draft_of("kept"));
    let draft = store.read_with(cx, |s, _| s.sole_thread());
    assert_eq!(pane_threads(&shell, cx), [draft]);
    driver.shutdown(cx, &host);
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui::test]
fn batch_archive_without_a_visible_parent_reopens_the_standing_draft(cx: &mut TestAppContext) {
    use crate::store::tests::{archived, project_at, scratch_root, thread};
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let root = scratch_root("archive-to-draft");
    let disk = tcode_services::store::SessionStore::open_at(root.clone()).expect("open test store");
    disk.upsert_project(&project_at("other", &root.join("other")))
        .expect("persist project");
    disk.upsert_project(&project_at("p", &root))
        .expect("persist project");
    for meta in [
        thread(&root, "parent", "p", None),
        thread(&root, "child", "p", Some("parent")),
    ] {
        disk.upsert_meta(&meta).expect("persist session");
    }
    let (shell, store, host, mut driver, cx) = mount_on_host(cx, disk, None);

    driver.wait_until(cx, "launch draft", |cx| {
        store.read_with(cx, |store, _| store.sole_thread().is_some())
    });
    store.update(cx, |store, cx| {
        store.start_draft("p".into(), root.clone(), cx)
    });
    driver.wait_until(cx, "draft for the last project", |cx| {
        store.read_with(cx, |store, cx| {
            store
                .sole_status(cx)
                .is_some_and(|status| status.draft && status.project_id.as_deref() == Some("p"))
        })
    });
    let draft_id = store
        .read_with(cx, |store, _| store.sole_thread())
        .expect("draft shown");
    store.update(cx, |store, cx| {
        store.open_tab_for(&draft_id, RightTab::Diff, cx)
    });

    store.update(cx, |store, cx| store.show_thread("child".into(), cx));
    driver.wait_until(cx, "child shown", |cx| {
        store.read_with(cx, |store, cx| {
            store
                .sole_status(cx)
                .is_some_and(|status| status.session_id == "child")
        })
    });

    store.update(cx, |store, _| store.archive_session("parent".into()));
    driver.wait_until(cx, "the standing draft reopened", |cx| {
        store.read_with(cx, |store, _| {
            store.sole_thread().as_deref() == Some(draft_id.as_str())
        })
    });
    assert_eq!(pane_threads(&shell, cx), [Some(draft_id.clone())]);
    store.read_with(cx, |store, _| {
        assert!(
            store.panel_state_for(Some(&draft_id)).right_panel_open,
            "the reopened draft lost the state the user left in it"
        );
    });
    assert!(archived(cx, &store, "parent"));
    assert!(archived(cx, &store, "child"));

    driver.shutdown(cx, &host);
    let _ = std::fs::remove_dir_all(&root);
}
