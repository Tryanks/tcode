use super::*;
use tcode_protocol::TcodePluginStatus;

fn plugins(cx: &TestAppContext) -> Vec<(&str, bool)> {
    cx.seen()
        .providers()
        .tcode_plugins
        .iter()
        .map(|TcodePluginStatus { id, on }| (id.as_str(), *on))
        .collect()
}

#[test]
fn the_terminal_follows_controls_switch_until_it_has_its_own() {
    for (stored, with_control_off, with_control_on) in [
        (r#"{"control":{"enabled":false}}"#, false, true),
        (
            r#"{"control":{"enabled":false},"tcode_plugins":{"terminal":true}}"#,
            true,
            true,
        ),
    ] {
        let cx = &mut TestAppContext::default();
        let store = TestStore::new("tcode-plugin-follows-control");
        std::fs::create_dir_all(store.root()).unwrap();
        std::fs::write(store.root().join("settings.json"), stored).unwrap();
        let (state, _providers) = controlled_host(cx, &store);
        state.subscribe(cx, Topic::Providers);
        assert_eq!(
            plugins(cx),
            [("visualize", true), ("terminal", with_control_off)],
            "{stored}"
        );
        state.patch(cx, SettingsPatch::ControlEnabled(true));
        cx.run_until_parked();
        assert_eq!(
            plugins(cx),
            [("visualize", true), ("terminal", with_control_on)],
            "{stored}"
        );
    }
}

#[test]
fn switched_off_is_refused_in_words_and_lists_no_tools() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-plugin-switched-off");
    let cwd = store.root().join("thread");
    store.thread_in("thread", ProviderKind::ClaudeCode, "p", &cwd, |_| {});
    let (state, providers) = controlled_host(cx, &store);
    let thread = first_turn(&state, cx, &providers, "thread", 0);
    for (id, server, tools, (called, arguments), refusal) in [
        (
            "terminal",
            agent::McpRegistration::SERVER_NAME_TERMINAL,
            &[
                "terminal_close",
                "terminal_list",
                "terminal_open",
                "terminal_read",
                "terminal_run",
                "terminal_type",
            ][..],
            ("terminal_list", serde_json::json!({})),
            "tcode_terminal is turned off in Tcode's settings",
        ),
        (
            "visualize",
            agent::McpRegistration::SERVER_NAME_VISUALIZE,
            &["visualize"][..],
            (
                "visualize",
                serde_json::json!({"title": "Overview", "html": "<p>hello</p>"}),
            ),
            "tcode_visualize is turned off in Tcode's settings",
        ),
    ] {
        let in_session = McpClient::connect_server(&thread.options, server);
        let clients = [
            ("without a session", in_session.without_session()),
            ("in a session", in_session),
        ];
        for (how, client) in &clients {
            assert_eq!(client.listed(), tools, "{how}");
        }

        state.patch(
            cx,
            SettingsPatch::TcodePlugin {
                id: id.into(),
                enabled: Some(false),
            },
        );
        for (how, client) in &clients {
            let answered = client.call_async(called, arguments.clone());
            assert_eq!(
                parse_mcp_reply(&cx.run_until_recv(&answered)),
                Err(refusal.into()),
                "{how}"
            );
            assert!(client.listed().is_empty(), "{id} {how}");
        }
    }
}

#[test]
fn a_plugin_this_tcode_does_not_have_is_refused_in_words_and_switches_nothing() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-plugin-unknown");
    let (state, _providers) = controlled_host(cx, &store);
    state.subscribe(cx, Topic::Providers);
    let patch = SettingsPatch::TcodePlugin {
        id: "later".into(),
        enabled: Some(true),
    };
    let refused = state
        .command(cx, Command::PatchSettings { patch })
        .unwrap_err();
    assert_eq!(
        (refused.code.as_str(), refused.message.as_str()),
        (
            "invalid_settings",
            "This version of Tcode has no such plugin."
        )
    );
    assert_eq!(plugins(cx), [("visualize", true), ("terminal", true)]);
}
