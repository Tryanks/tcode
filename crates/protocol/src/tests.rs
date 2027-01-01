use std::path::PathBuf;

use agent::AgentEvent;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use tcode_core::{acp::AcpAgentPatch, settings::ProfileSettingsPatch};

use super::*;

#[test]
fn the_largest_pull_request_image_fits_one_network_line() {
    let (mime, validator) = ("image/png", Some("\"etag-of-an-invented-image\""));
    let limit = max_pull_request_media_bytes(mime, validator);
    let answer = |bytes: usize| {
        encode_line(&HostMessage::QueryResult {
            id: u64::MAX,
            result: Ok(QueryResponse::PullRequest {
                response: Box::new(PullRequestReadResponse::Media(PullRequestMedia::Image {
                    bytes: vec![0; bytes],
                    mime: mime.into(),
                    validator: validator.map(str::to_owned),
                    expires_at: u64::MAX,
                })),
                fresh_for: u64::MAX,
            }),
        })
        .unwrap()
        .len()
    };
    assert!(answer(limit) <= MAX_LINE_BYTES);
    assert!(answer(limit + 3) > MAX_LINE_BYTES);
}

#[test]
fn client_ndjson_preserves_ids_text_and_record_boundaries() {
    let message = ClientMessage {
        principal: None,
        key: None,
        id: u64::MAX,
        payload: ClientPayload::Command(Command::SendTurn {
            session_id: "session-1".into(),
            text: "第一行\n\"quoted\"".into(),
            attachment_paths: vec![PathBuf::from("/tmp/image.png")],
        }),
        group: None,
        reach: None,
    };
    let line = encode_line(&message).unwrap();
    assert!(line.ends_with('\n'));
    assert_eq!(line.lines().count(), 1);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&line).unwrap(),
        json!({
            "id": u64::MAX,
            "payload": {
                "type": "command",
                "content": {
                    "type": "send_turn",
                    "content": {
                        "session_id": "session-1",
                        "text": "第一行\n\"quoted\"",
                        "attachment_paths": ["/tmp/image.png"],
                    },
                },
            },
        })
    );
    assert_eq!(decode_client_line(&line).unwrap(), message);
}

#[test]
fn collaboration_templates_from_an_older_host_have_only_role_suggestions() {
    let line = r#"{"type":"query_result","content":{"id":7,"result":{"Ok":{"type":"collaboration_templates","content":{"version":1,"updatedAt":"2026-01-01","lead":"Decide.","roles":[{"name":"Editor","mandate":"Edit."}]}}}}}"#;
    let HostMessage::QueryResult {
        result: Ok(QueryResponse::CollaborationTemplates(mut templates)),
        ..
    } = decode_host_line(line).unwrap()
    else {
        panic!("expected collaboration templates");
    };
    assert!(templates.plans.is_empty());
    assert_eq!(templates.roles[0].mandate, "Edit.");
    templates
        .plans
        .push(tcode_core::collaboration::PlanTemplate {
            id: "general".into(),
            name: String::new(),
            lead: String::new(),
            members: vec![],
        });
    let mut wire: serde_json::Value = serde_json::from_str(line).unwrap();
    wire["content"]["result"]["Ok"]["content"]["plans"] =
        json!([{"id": "general", "lead": "", "members": []}]);
    assert_wire(
        &HostMessage::QueryResult {
            id: 7,
            result: Ok(QueryResponse::CollaborationTemplates(templates)),
        },
        wire,
        decode_host_line,
    );
}

#[test]
fn model_switches_have_a_literal_wire_and_a_v40_clients_whole_list_still_reads() {
    let edit = |command| ClientMessage {
        principal: None,
        key: Some("edit".into()),
        id: 7,
        payload: ClientPayload::Command(command),
        group: None,
        reach: None,
    };
    let profile = |patch| {
        edit(Command::UpdateProfileSettings {
            profile_id: "work".into(),
            patch,
        })
    };
    let wire = |kind: &str, content: serde_json::Value| {
        json!({
            "id": 7,
            "key": "edit",
            "payload": {"type": "command", "content": {"type": kind, "content": content}},
        })
    };
    for (message, wire) in [
        (
            profile(ProfileSettingsPatch::SetHiddenModels(vec!["opus".into()])),
            wire(
                "update_profile_settings",
                json!({"profile_id": "work", "patch": {"kind": "set_hidden_models", "value": ["opus"]}}),
            ),
        ),
        (
            profile(ProfileSettingsPatch::SetModelShown {
                model: "opus".into(),
                shown: false,
            }),
            wire(
                "update_profile_settings",
                json!({"profile_id": "work", "patch": {"kind": "set_model_shown", "value": {"model": "opus", "shown": false}}}),
            ),
        ),
        (
            edit(Command::UpdateAcpAgent {
                id: "demo".into(),
                patch: AcpAgentPatch::SetModelShown {
                    model: "pro".into(),
                    shown: true,
                },
            }),
            wire(
                "update_acp_agent",
                json!({"id": "demo", "patch": {"kind": "set_model_shown", "model": "pro", "shown": true}}),
            ),
        ),
    ] {
        assert_wire(&message, wire, |line| {
            decode_client_line(line).map_err(|_| ProtocolError::decode("refused"))
        });
    }
}

#[test]
fn cut_off_commands_have_a_literal_wire() {
    let wire = |kind: &str, content: serde_json::Value| json!({"id": 1, "payload": {"type": "command", "content": {"type": kind, "content": content}}});
    let ids = || vec!["child".to_owned(), "lead".to_owned()];
    for (command, wire) in [
        (
            Command::SuspendThreads {
                cause: tcode_core::project::CutOffCause::Restart,
            },
            wire("suspend_threads", json!({"cause": "restart"})),
        ),
        (
            Command::RestoreCutOff { session_ids: ids() },
            wire("restore_cut_off", json!({"session_ids": ["child", "lead"]})),
        ),
        (
            Command::DismissCutOff { session_ids: ids() },
            wire("dismiss_cut_off", json!({"session_ids": ["child", "lead"]})),
        ),
        (
            Command::PatchSettings {
                patch: SettingsPatch::ContinueOnRestart(true),
            },
            wire(
                "patch_settings",
                json!({"patch": {"type": "continue_on_restart", "content": true}}),
            ),
        ),
    ] {
        let message = ClientMessage {
            principal: None,
            key: None,
            id: 1,
            payload: ClientPayload::Command(command),
            group: None,
            reach: None,
        };
        assert_wire(&message, wire, |line| {
            decode_client_line(line).map_err(|_| ProtocolError::decode("refused"))
        });
    }
}

#[test]
fn tcode_update_checks_have_a_literal_wire() {
    for (command, wire) in [
        (
            Command::CheckTcodeUpdate,
            json!({"type": "check_tcode_update"}),
        ),
        (
            Command::PatchSettings {
                patch: SettingsPatch::TcodeUpdateChecksDisabled(true),
            },
            json!({"type": "patch_settings", "content": {"patch": {"type": "tcode_update_checks_disabled", "content": true}}}),
        ),
        (
            Command::PatchSettings {
                patch: SettingsPatch::NetworkProxy(Some("http://127.0.0.1:7890".into())),
            },
            json!({"type": "patch_settings", "content": {"patch": {"type": "network_proxy", "content": "http://127.0.0.1:7890"}}}),
        ),
    ] {
        let message = ClientMessage {
            principal: None,
            key: None,
            id: 1,
            payload: ClientPayload::Command(command),
            group: None,
            reach: None,
        };
        let wire = json!({"id": 1, "payload": {"type": "command", "content": wire}});
        assert_wire(&message, wire, |line| {
            decode_client_line(line).map_err(|_| ProtocolError::decode("refused"))
        });
    }
}

#[test]
fn what_plugins_and_terminals_added_has_a_literal_wire_and_may_be_absent() {
    fn decode<T: DeserializeOwned>(line: &str) -> Result<T, ProtocolError> {
        serde_json::from_str(line).map_err(|error| ProtocolError::decode(error.to_string()))
    }
    let old: tcode_core::settings::Settings = decode(r#"{"browser":{"enabled":false}}"#).unwrap();
    assert_eq!(old.terminal_shell, None);
    assert_wire(
        &SettingsPatch::TerminalShell(Some(
            r#""C:\Program Files\PowerShell\7\pwsh.exe" -NoLogo"#.into(),
        )),
        json!({"type": "terminal_shell", "content": "\"C:\\Program Files\\PowerShell\\7\\pwsh.exe\" -NoLogo"}),
        decode,
    );
    assert_wire(
        &SettingsPatch::TerminalShell(None),
        json!({"type": "terminal_shell", "content": null}),
        decode,
    );
    assert_wire(
        &Query::TerminalShells,
        json!({"type": "terminal_shells"}),
        decode,
    );
    assert_wire(
        &QueryResponse::TerminalShells(TerminalShells {
            automatic: "/bin/zsh -l".into(),
            choices: vec!["/bin/zsh".into(), "/bin/bash".into()],
        }),
        json!({"type":"terminal_shells","content":{"automatic":"/bin/zsh -l","choices":["/bin/zsh","/bin/bash"]}}),
        decode,
    );
    for (enabled, wire) in [(Some(false), json!(false)), (None, json!(null))] {
        assert_wire(
            &SettingsPatch::TcodePlugin {
                id: "terminal".into(),
                enabled,
            },
            json!({"type": "tcode_plugin", "content": {"id": "terminal", "enabled": wire}}),
            decode,
        );
    }
    assert_wire(
        &TcodePluginStatus {
            id: "terminal".into(),
            on: true,
        },
        json!({"id": "terminal", "on": true}),
        decode,
    );

    let mut terminal = TerminalStatus {
        id: 7,
        title: "zsh".into(),
        exited: false,
        command: None,
        exit_code: None,
        used_by_model: false,
    };
    assert_wire(
        &terminal,
        json!({"id": 7, "title": "zsh", "exited": false}),
        decode,
    );
    terminal.exited = true;
    terminal.command = Some("npm test".into());
    terminal.exit_code = Some(3);
    terminal.used_by_model = true;
    let command_wire = json!({"id": 7, "title": "zsh", "exited": true, "command": "npm test", "exit_code": 3, "used_by_model": true});
    assert_wire(&terminal, command_wire.clone(), decode);

    let mut status = crate::test_support::session_status("t", agent::ProviderKind::ClaudeCode);
    let mut status_wire = serde_json::to_value(&status).unwrap();
    assert_eq!(status_wire["terminals"], json!([]));
    assert_eq!(status_wire.get("command_terminals"), None);
    assert_eq!(
        decode::<SessionStatus>(&status_wire.to_string()),
        Ok(status.clone())
    );
    status.command_terminals = vec![terminal];
    status_wire["command_terminals"] = json!([command_wire]);
    assert_wire(&status, status_wire, decode);

    let restart = |terminal_id, content: serde_json::Value| {
        let message = ClientMessage {
            principal: None,
            key: None,
            id: 1,
            payload: ClientPayload::Command(Command::RestartTerminal {
                session_id: "t".into(),
                terminal_id,
            }),
            group: None,
            reach: None,
        };
        let wire = json!({"id": 1, "payload": {"type": "command", "content": {"type": "restart_terminal", "content": content}}});
        assert_wire(&message, wire, |line| {
            decode_client_line(line).map_err(|_| ProtocolError::decode("refused"))
        });
    };
    restart(None, json!({"session_id": "t"}));
    restart(Some(7), json!({"session_id": "t", "terminal_id": 7}));

    let mut row = BackgroundTaskStatus {
        task: agent::BackgroundTask {
            id: "terminal:7".into(),
            name: "npm test".into(),
            kind: agent::BackgroundKind::Command,
            item_id: None,
            started_at: 5,
            started_reported: true,
        },
        listed: true,
        stopping_since: None,
        ended: false,
        terminal: None,
        label: None,
    };
    let mut wire = json!({
        "task": {"id": "terminal:7", "name": "npm test", "kind": "command", "started_at": 5, "started_reported": true},
        "listed": true,
    });
    assert_wire(&row, wire.clone(), decode);
    row.terminal = Some(7);
    wire["terminal"] = json!(7);
    assert_wire(&row, wire.clone(), decode);
    row.label = Some("CI on #7".into());
    wire["label"] = json!("CI on #7");
    assert_wire(&row, wire, decode);

    let mut action = agent::ControlAction {
        actor_thread_id: "a".into(),
        actor_title: "A".into(),
        actor_machine: None,
        action: "terminal_input".into(),
        detail: Some("7".into()),
        message_id: None,
        due: None,
        delivery: None,
        terminal: None,
        text: None,
        command: None,
        cut: None,
    };
    let mut wire = json!({"actor_thread_id": "a", "actor_title": "A", "action": "terminal_input", "detail": "7"});
    assert_wire(&action, wire.clone(), decode);
    action.terminal = Some(7);
    action.text = Some("y\r".into());
    action.cut = Some(12);
    wire["terminal"] = json!(7);
    wire["text"] = json!("y\r");
    wire["cut"] = json!(12);
    assert_wire(&action, wire.clone(), decode);
    action.action = "terminal_close".into();
    action.text = None;
    action.command = Some("npm test".into());
    wire["action"] = json!("terminal_close");
    wire.as_object_mut().unwrap().remove("text");
    wire["command"] = json!("npm test");
    assert_wire(&action, wire, decode);
}

#[test]
fn queued_attachments_have_a_literal_wire_and_a_v45_hosts_row_reads_as_having_none() {
    let mut row = QueuedMessageStatus {
        id: 3,
        editable: true,
        delivery_key: None,
        text: "look at these".into(),
        fire_at_unix_secs: None,
        space_held: false,
        origin: None,
        sender: None,
        message_id: None,
        pending: None,
        attachments: Vec::new(),
    };
    let decode = |line: &str| {
        serde_json::from_str(line).map_err(|error| ProtocolError::decode(error.to_string()))
    };
    let mut wire =
        json!({"id": 3, "editable": true, "text": "look at these", "fire_at_unix_secs": null});
    assert_wire(&row, wire.clone(), decode);
    row.attachments = vec!["/data/photo.jpg".into()];
    wire["attachments"] = json!(["/data/photo.jpg"]);
    assert_wire(&row, wire, decode);
}

#[test]
fn an_attachments_name_has_a_literal_wire_and_a_v45_client_sends_none() {
    for (name, wire) in [
        (None, json!({"dir": "/data", "bytes": "QQ==", "ext": "png"})),
        (
            Some("shot.png".into()),
            json!({"dir": "/data", "bytes": "QQ==", "ext": "png", "name": "shot.png"}),
        ),
    ] {
        let message = ClientMessage {
            principal: None,
            key: None,
            id: 1,
            payload: ClientPayload::Query(Query::SaveAttachment {
                dir: "/data".into(),
                bytes: b"A".to_vec(),
                ext: "png".into(),
                name,
            }),
            group: None,
            reach: None,
        };
        let wire = json!({"id": 1, "payload": {"type": "query", "content": {"type": "save_attachment", "content": wire}}});
        assert_wire(&message, wire, |line| {
            decode_client_line(line).map_err(|_| ProtocolError::decode("refused"))
        });
    }
}

#[test]
fn a_grant_for_chosen_apps_has_a_literal_wire_and_a_v46_host_reports_none() {
    use tcode_core::permissions::{ComputerUsePermissions, PermissionStatus};
    let decode = |line: &str| {
        serde_json::from_str(line).map_err(|error| ProtocolError::decode(error.to_string()))
    };
    let mut status = PermissionStatus {
        accessibility: true,
        screen_recording: true,
        accessibility_selected_apps: false,
    };
    let mut wire =
        json!({"platform": "mac_os", "status": {"accessibility": true, "screen_recording": true}});
    assert_wire(&ComputerUsePermissions::MacOs(status), wire.clone(), decode);
    status.accessibility_selected_apps = true;
    wire["status"]["accessibility_selected_apps"] = json!(true);
    assert_wire(&ComputerUsePermissions::MacOs(status), wire, decode);
}

#[test]
fn v40_acp_snapshots_show_all_models() {
    let settings = r#"{"type":"event","content":{"topic":{"type":"settings"},"event":{
        "type":"settings_snapshot","content":{"acp_agents":{"demo":{
            "id":"demo","name":"Demo","launch":{"kind":"custom","command":"demo","args":[],"env":[]},
            "enabled":true,"env":[],"launch_args":null
        }}}
    }}}"#;
    let providers = r#"{"type":"event","content":{"topic":{"type":"providers"},"event":{
        "type":"providers_replaced","content":{
            "model_catalogs":{},"models_loading":{},"provider_versions":{},"update_run":null,
            "acp_models":{"demo":[{"id":"pro","display_name":"Pro","is_default":true,"options":[]}]},
            "tcode_update":{"current":"0.6.1","update_available":false,"checking":false,"way":{}},
            "provider_snapshots":{},"provider_usage":{},"usage_checking":[],"acp_marketplace_items":[],
            "acp_registry_loaded":false,"acp_installing":[],"providers_checking":false,
            "secret_names":{},"plugins":[],"harnesses":[]
        }
    }}}"#;
    let HostMessage::Event(EventEnvelope {
        event: ServerEvent::SettingsSnapshot(settings),
        ..
    }) = decode_host_line(settings).unwrap()
    else {
        panic!()
    };
    assert!(settings.acp_agents["demo"].hidden_models.is_empty());
    let HostMessage::Event(EventEnvelope {
        event: ServerEvent::ProvidersReplaced(status),
        ..
    }) = decode_host_line(providers).unwrap()
    else {
        panic!()
    };
    assert_eq!(status.acp_models["demo"][0].id, "pro");
    assert!(status.tcode_plugins.is_empty());
    let mut wire = serde_json::to_value(&status).unwrap();
    assert_eq!(wire.get("tcode_plugins"), None);
    wire["tcode_plugins"] = json!([{"id": "terminal", "on": false}]);
    let listed: ProvidersStatus = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(
        listed.tcode_plugins,
        [TcodePluginStatus {
            id: "terminal".into(),
            on: false
        }]
    );
    assert_eq!(serde_json::to_value(&listed).unwrap(), wire);
}

#[test]
fn host_responses_preserve_errors_and_correlation() {
    let error = ProtocolError::new("not_found", "missing session");
    for (message, kind) in [
        (
            HostMessage::Ack {
                id: 7,
                result: Err(error.clone()),
            },
            "ack",
        ),
        (
            HostMessage::QueryResult {
                id: 7,
                result: Err(error),
            },
            "query_result",
        ),
    ] {
        let line = encode_line(&message).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&line).unwrap(),
            json!({
                "type": kind,
                "content": {
                    "id": 7,
                    "result": {"Err": {"code": "not_found", "message": "missing session"}},
                },
            })
        );
        assert_eq!(decode_host_line(&line).unwrap(), message);
    }
}

#[test]
fn event_envelopes_keep_stored_record_shape_and_optional_request_id() {
    let mut envelope = EventEnvelope {
        request_id: None,
        topic: Topic::SessionEvents {
            session_id: "session-1".into(),
        },
        event: ServerEvent::SessionEvent(tcode_core::session::StoredEvent {
            origin: None,
            author: None,
            sender: None,
            delivery: None,
            ts: Some(123),
            event: AgentEvent::TurnStarted {
                turn_id: "turn-1".into(),
            },
            elided: None,
        }),
    };
    let expected = json!({
        "topic": {"type": "session_events", "content": {"session_id": "session-1"}},
        "event": {
            "type": "session_event",
            "content": {"ts": 123, "event": {"type": "turn_started", "turn_id": "turn-1"}},
        },
    });
    assert_eq!(serde_json::to_value(&envelope).unwrap(), expected);
    assert_eq!(
        serde_json::from_value::<EventEnvelope>(expected).unwrap(),
        envelope
    );

    if let ServerEvent::SessionEvent(record) = &mut envelope.event {
        record.author = Some(tcode_core::session::Author {
            device_id: "d".into(),
            name: "Alice".into(),
        });
    }
    assert_eq!(
        serde_json::to_value(&envelope).unwrap()["event"]["content"]["author"],
        json!({"device_id":"d","name":"Alice"})
    );
    envelope.request_id = Some(42);
    let message = HostMessage::Event(envelope);
    let line = encode_line(&message).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&line).unwrap()["content"]["request_id"],
        42
    );
    assert_eq!(decode_host_line(&line).unwrap(), message);
}

fn assert_binary_wire<T>(message: T, pointer: &str)
where
    T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let value = serde_json::to_value(&message).unwrap();
    assert_eq!(value.pointer(pointer).unwrap(), "AP8KGw==");
    assert_eq!(serde_json::from_value::<T>(value).unwrap(), message);
}

#[test]
fn binary_payloads_use_base64() {
    let bytes = vec![0, 0xff, b'\n', b'\x1b'];
    assert_binary_wire(
        Command::TerminalInput {
            terminal_id: 9,
            bytes: bytes.clone(),
        },
        "/content/bytes",
    );
    assert_binary_wire(
        Query::SaveAttachment {
            dir: PathBuf::from("/tmp/attachments"),
            bytes: bytes.clone(),
            ext: "png".into(),
            name: None,
        },
        "/content/bytes",
    );
    assert_binary_wire(
        Query::Machine(crate::MachineRequest::MoveChunk {
            move_id: "move".into(),
            part: "code".into(),
            offset: 0,
            bytes: bytes.clone(),
        }),
        "/content/content/bytes",
    );
    assert_binary_wire(
        Command::DictationAudio {
            dictation_id: "d".into(),
            pcm: bytes.clone(),
        },
        "/content/pcm",
    );
    assert_binary_wire(QueryResponse::FileBytes(bytes), "/content");
}

#[test]
fn terminal_frame_wire_shape_omits_defaults() {
    use crate::terminal::{
        CellWidth, CursorShape, TerminalCell, TerminalColor, TerminalCursor, TerminalFrame,
        TerminalLink, TerminalModes, TerminalRow, TerminalStyle,
    };

    let frame = TerminalFrame {
        cols: 4,
        rows: 2,
        modes: TerminalModes {
            mode: 0b1_0000_0001_0001,
            keyboard: 1,
            modify_other_keys: Some(2),
        },
        cursor: Some(TerminalCursor {
            row: 1,
            col: 2,
            shape: CursorShape::Beam,
            blinking: true,
        }),
        styles: vec![
            TerminalStyle::default(),
            TerminalStyle {
                fg: TerminalColor::Rgb { r: 1, g: 2, b: 3 },
                bg: TerminalColor::Indexed(9),
                underline_color: None,
                flags: 0b110,
            },
        ],
        visible: vec![
            TerminalRow {
                cells: vec![
                    TerminalCell {
                        text: "中".into(),
                        width: CellWidth::Wide,
                        style: 1,
                        link: None,
                    },
                    TerminalCell {
                        width: CellWidth::Spacer,
                        ..TerminalCell::default()
                    },
                    TerminalCell {
                        text: "e\u{301}".into(),
                        link: Some(TerminalLink {
                            uri: "https://example.com".into(),
                            id: None,
                        }),
                        ..TerminalCell::default()
                    },
                ],
                wrapped: true,
            },
            TerminalRow::default(),
        ],
        history: vec![TerminalRow::default()],
        lines_evicted: 7,
        title: "zsh".into(),
        working_directory: Some(PathBuf::from("/tmp/project")),
        exited: false,
        exit_code: None,
    };
    let event = ServerEvent::TerminalFrame {
        terminal_id: 3,
        frame: Box::new(frame.clone()),
    };
    assert_eq!(
        serde_json::to_value(&event).unwrap(),
        json!({
            "type": "terminal_frame",
            "content": {
                "terminal_id": 3,
                "frame": {
                    "cols": 4,
                    "rows": 2,
                    "modes": {"mode": 4113, "keyboard": 1, "modify_other_keys": 2},
                    "cursor": {"row": 1, "col": 2, "shape": "beam", "blinking": true},
                    "styles": [
                        {"fg": {"type": "foreground"}, "bg": {"type": "background"}},
                        {
                            "fg": {"type": "rgb", "content": {"r": 1, "g": 2, "b": 3}},
                            "bg": {"type": "indexed", "content": 9},
                            "flags": 6,
                        },
                    ],
                    "visible": [
                        {
                            "cells": [
                                {"text": "中", "width": "wide", "style": 1},
                                {"width": "spacer"},
                                {"text": "e\u{301}", "link": {"uri": "https://example.com"}},
                            ],
                            "wrapped": true,
                        },
                        {},
                    ],
                    "history": [{}],
                    "lines_evicted": 7,
                    "title": "zsh",
                    "working_directory": "/tmp/project",
                },
            },
        })
    );
    assert_eq!(
        serde_json::from_value::<ServerEvent>(json!({
            "type": "terminal_frame",
            "content": {"terminal_id": 3, "frame": serde_json::to_value(&frame).unwrap()},
        }))
        .unwrap(),
        event
    );
}

#[test]
fn terminal_delta_wire_shape_carries_only_what_changed() {
    use crate::terminal::{
        TerminalCell, TerminalDelta, TerminalHistoryUpdate, TerminalModes, TerminalRow,
        TerminalRowUpdate, TerminalStyle,
    };

    let delta = TerminalDelta {
        cols: 80,
        rows: 24,
        modes: TerminalModes::default(),
        cursor: None,
        lines_evicted: 0,
        styles: vec![TerminalStyle::default()],
        scrolled: 1,
        rows_replaced: vec![TerminalRowUpdate {
            index: 5,
            row: TerminalRow {
                cells: vec![TerminalCell {
                    text: "y".into(),
                    ..TerminalCell::default()
                }],
                wrapped: false,
            },
        }],
        history: Some(TerminalHistoryUpdate::Appended(
            vec![TerminalRow::default()],
        )),
        title: None,
        working_directory: None,
        exit: None,
        bell: true,
        clipboard: None,
    };
    let event = ServerEvent::TerminalDelta {
        terminal_id: 3,
        delta: Box::new(delta.clone()),
    };
    assert_eq!(
        serde_json::to_value(&event).unwrap(),
        json!({
            "type": "terminal_delta",
            "content": {
                "terminal_id": 3,
                "delta": {
                    "cols": 80,
                    "rows": 24,
                    "modes": {"mode": 0, "keyboard": 0},
                    "styles": [{"fg": {"type": "foreground"}, "bg": {"type": "background"}}],
                    "scrolled": 1,
                    "rows_replaced": [{"index": 5, "row": {"cells": [{"text": "y"}]}}],
                    "history": {"type": "appended", "content": [{}]},
                    "bell": true,
                },
            },
        })
    );
    assert_eq!(
        serde_json::from_value::<ServerEvent>(serde_json::to_value(&event).unwrap()).unwrap(),
        event
    );
}

#[test]
fn applying_a_delta_replaces_rows_and_trims_history_at_the_cap() {
    use crate::terminal::{
        HISTORY_LIMIT, TerminalCell, TerminalColor, TerminalDelta, TerminalFrame,
        TerminalHistoryUpdate, TerminalRow, TerminalRowUpdate, TerminalStyle,
    };

    let red = TerminalStyle {
        fg: TerminalColor::Indexed(1),
        ..TerminalStyle::default()
    };
    let blue = TerminalStyle {
        fg: TerminalColor::Indexed(4),
        ..TerminalStyle::default()
    };
    let row = |text: String, style| TerminalRow {
        cells: vec![TerminalCell {
            text,
            style,
            ..TerminalCell::default()
        }],
        wrapped: false,
    };
    let mut frame = TerminalFrame {
        cols: 2,
        rows: 2,
        styles: vec![TerminalStyle::default(), blue],
        visible: vec![row("unchanged".into(), 1), TerminalRow::default()],
        history: (0..HISTORY_LIMIT)
            .map(|index| row(format!("old-{index}"), 0))
            .collect(),
        ..TerminalFrame::default()
    };
    frame.apply(&TerminalDelta {
        cols: 2,
        rows: 2,
        styles: vec![TerminalStyle::default(), red],
        rows_replaced: vec![TerminalRowUpdate {
            index: 1,
            row: TerminalRow {
                cells: vec![TerminalCell {
                    text: "x".into(),
                    style: 1,
                    ..TerminalCell::default()
                }],
                wrapped: false,
            },
        }],
        history: Some(TerminalHistoryUpdate::Appended(vec![row("new".into(), 0)])),
        ..TerminalDelta::default()
    });

    assert_eq!(frame.visible[0].cells[0].text, "unchanged");
    assert_eq!(frame.style(&frame.visible[0].cells[0]), blue);
    assert_eq!(frame.visible[1].cells[0].text, "x");
    assert_eq!(frame.style(&frame.visible[1].cells[0]), red);
    assert_eq!(frame.history.len(), HISTORY_LIMIT);
    assert_eq!(frame.history[0].cells[0].text, "old-1");
    assert_eq!(
        frame.history[HISTORY_LIMIT - 2].cells[0].text,
        format!("old-{}", HISTORY_LIMIT - 1)
    );
    assert_eq!(
        frame.history[HISTORY_LIMIT - 1].cells[0].text,
        "new",
        "the newest scrollback row is kept and the oldest dropped"
    );
}

fn assert_wire<T>(value: &T, wire: serde_json::Value, decode: fn(&str) -> Result<T, ProtocolError>)
where
    T: Serialize + PartialEq + std::fmt::Debug,
{
    assert_eq!(serde_json::to_value(value).unwrap(), wire);
    assert_eq!(&decode(&encode_line(value).unwrap()).unwrap(), value);
}

#[test]
fn command_output_subscription_uses_its_documented_wire_shape() {
    use crate::terminal::{TerminalDelta, TerminalFrame};

    let topic = Topic::CommandOutput {
        session_id: "session-1".into(),
        item_id: "cmd-1".into(),
        cols: 40,
    };
    let topic_wire = json!({"type": "command_output", "content": {"session_id": "session-1", "item_id": "cmd-1", "cols": 40}});
    let request = ClientMessage {
        principal: None,
        key: None,
        id: 11,
        payload: ClientPayload::Subscribe(Subscription::new(topic.clone())),
        group: None,
        reach: None,
    };
    assert_wire(
        &request,
        json!({"id": 11, "payload": {"type": "subscribe", "content": {"topic": topic_wire, "after": null}}}),
        |line| decode_client_line(line).map_err(|_| ProtocolError::decode("refused")),
    );

    for (event, event_wire) in [
        (
            ServerEvent::CommandOutputReplaced(Box::new(TerminalFrame {
                cols: 40,
                rows: 1,
                ..TerminalFrame::default()
            })),
            json!({"type": "command_output_replaced", "content": {"cols": 40, "rows": 1, "modes": {"mode": 0, "keyboard": 0}, "styles": [], "visible": [], "title": ""}}),
        ),
        (
            ServerEvent::CommandOutputDelta(Box::new(TerminalDelta {
                cols: 40,
                rows: 16,
                scrolled: 1,
                ..TerminalDelta::default()
            })),
            json!({"type": "command_output_delta", "content": {"cols": 40, "rows": 16, "modes": {"mode": 0, "keyboard": 0}, "scrolled": 1}}),
        ),
    ] {
        let msg = HostMessage::Event(EventEnvelope {
            request_id: None,
            topic: topic.clone(),
            event,
        });
        assert_wire(
            &msg,
            json!({"type": "event", "content": {"topic": topic_wire, "event": event_wire}}),
            decode_host_line,
        );
    }
}

#[test]
fn scope_subscriptions_and_provider_choices_have_literal_wire_contracts() {
    for (topic, wire) in [
        (Topic::Scope, json!({"type":"scope"})),
        (
            Topic::SpaceIndex {
                space_id: "s".into(),
            },
            json!({"type":"space_index","content":{"space_id":"s"}}),
        ),
        (Topic::Hosting, json!({"type":"hosting"})),
    ] {
        let wire = json!({"id":1,"principal":{"type":"full"},"payload":{"type":"subscribe","content":{"topic":wire,"after":null}}});
        let request = ClientMessage {
            id: 1,
            key: None,
            principal: Some(Principal::Full),
            payload: ClientPayload::Subscribe(Subscription {
                known_index: None,
                topic,
                after: None,
            }),
            group: None,
            reach: None,
        };
        assert_eq!(serde_json::to_value(&request).unwrap(), wire);
        assert_eq!(decode_client_line(&wire.to_string()).unwrap(), request);
    }
    let scope = Scope::Space {
        space_id: "s".into(),
        space_name: "Shared".into(),
        projects: vec![],
        providers: vec![ScopedProviderChoice {
            provider: agent::ProviderKind::Codex,
            profile_id: Some("codex".into()),
            name: "Codex".into(),
            models: vec![agent::ModelSpec {
                id: "model".into(),
                display_name: "Model".into(),
                is_default: true,
                options: vec![],
                hears: false,
            }],
        }],
        policy: SpacePolicy::new_space(),
    };
    let scope_wire = json!({"type":"space","content":{"space_id":"s","space_name":"Shared","projects":[],"providers":[{"provider":"codex","profile_id":"codex","name":"Codex","models":[{"id":"model","display_name":"Model","is_default":true,"options":[]}]}],
        "policy":{"agents":{"type":"only","content":[]},"approval":"no_unrestricted","terminals":false,"git_remote":false,"preview":false,"computer_use":false,"editor":false}}});
    for (event, wire) in [
        (
            ServerEvent::ScopeSnapshot {
                scope: Scope::Full,
                host_unix_ms: 1_700_000_000_000,
                view_only: false,
                home: None,
            },
            json!({"type":"scope_snapshot","content":{"scope":{"type":"full"},"host_unix_ms":1_700_000_000_000_u64}}),
        ),
        (
            ServerEvent::ScopeSnapshot {
                scope: scope.clone(),
                host_unix_ms: 1_700_000_000_000,
                view_only: false,
                home: None,
            },
            json!({"type":"scope_snapshot","content":{"scope":scope_wire.clone(),"host_unix_ms":1_700_000_000_000_u64}}),
        ),
    ] {
        let response = HostMessage::Event(EventEnvelope {
            request_id: Some(1),
            topic: Topic::Scope,
            event,
        });
        let wire = json!({"type":"event","content":{"request_id":1,"topic":{"type":"scope"},"event":wire}});
        assert_eq!(serde_json::to_value(&response).unwrap(), wire);
        assert_eq!(decode_host_line(&wire.to_string()).unwrap(), response);
    }
}

#[test]
fn a_record_from_a_later_version_reads_as_unreadable_beside_the_records_this_one_knows() {
    let later = json!({"ts": 5, "event": {"type": "hologram", "depth": 3}});
    let line = json!({"type": "event", "content": {
        "topic": {"type": "session_events", "content": {"session_id": "session-1"}},
        "event": {"type": "session_snapshot", "content": {
            "from": 0, "end": 2, "total": 2, "total_turns": 1, "truncated": false,
            "records": [later, {"ts": 6, "event": {"type": "turn_started", "turn_id": "turn-1"}}],
        }},
    }});
    let HostMessage::Event(EventEnvelope {
        event: ServerEvent::SessionSnapshot { records, .. },
        ..
    }) = decode_host_line(&line.to_string()).unwrap()
    else {
        panic!("not a snapshot");
    };
    assert_eq!(
        records,
        [
            tcode_core::session::StoredEvent {
                origin: None,
                author: None,
                sender: None,
                delivery: None,
                ts: Some(5),
                event: AgentEvent::UnreadableRecord {
                    line: later.to_string()
                },
                elided: None,
            },
            tcode_core::session::StoredEvent {
                origin: None,
                author: None,
                sender: None,
                delivery: None,
                ts: Some(6),
                event: AgentEvent::TurnStarted {
                    turn_id: "turn-1".into()
                },
                elided: None,
            },
        ]
    );

    let live = json!({"type": "event", "content": {
        "topic": {"type": "session_events", "content": {"session_id": "session-1"}},
        "event": {"type": "session_event", "content": later},
    }});
    let HostMessage::Event(EventEnvelope {
        event: ServerEvent::SessionEvent(record),
        ..
    }) = decode_host_line(&live.to_string()).unwrap()
    else {
        panic!("not a live record");
    };
    assert_eq!(record, records[0]);
}

#[test]
fn what_a_later_host_sends_past_this_version_reaches_its_waiter_or_its_topic_as_unreadable() {
    let code = |message: HostMessage| match message {
        HostMessage::Ack {
            id,
            result: Err(error),
        } => ("ack", id, error.code),
        HostMessage::QueryResult {
            id,
            result: Err(error),
        } => ("query_result", id, error.code),
        HostMessage::Event(EventEnvelope {
            request_id,
            topic: Topic::Providers,
            event: ServerEvent::Unreadable(error),
        }) => ("providers", request_id.unwrap_or(0), error.code),
        other => panic!("read as {other:?}"),
    };
    for (line, read) in [
        (
            json!({"type": "query_result", "content": {"id": 7, "result": {"Ok": {"type": "hologram", "content": {"depth": 3}}}}}),
            ("query_result", 7),
        ),
        (
            json!({"type": "ack", "content": {"id": 8, "result": {"Ok": {"type": "hologram"}}}}),
            ("ack", 8),
        ),
        (
            json!({"type": "event", "content": {"request_id": 9, "topic": {"type": "providers"},
                "event": {"type": "providers_replaced", "content": {"model_catalogs": "moved"}}}}),
            ("providers", 9),
        ),
    ] {
        let (kind, id, code) = code(decode_host_line(&line.to_string()).unwrap());
        assert_eq!(
            ((kind, id), code.as_str()),
            (read, ProtocolError::UNREADABLE_REPLY)
        );
    }
    assert_eq!(
        decode_host_line(r#"{"type":"hologram","content":{"id":1}}"#)
            .unwrap_err()
            .code,
        "decode_error"
    );
}

#[test]
fn a_request_this_host_does_not_know_is_answered_unsupported_under_its_own_id() {
    assert_eq!(
        decode_client_line(
            r#"{"id":12,"payload":{"type":"command","content":{"type":"teleport","content":{"to":"mars"}}}}"#
        )
        .map_err(|refusal| serde_json::to_value(refusal).unwrap()["content"]["result"]["Err"]["code"].clone()),
        Err(json!("unsupported"))
    );
    let refusal =
        decode_client_line(r#"{"id":13,"payload":{"type":"query","content":{"type":"teleport"}}}"#)
            .unwrap_err();
    assert!(
        matches!(&*refusal, HostMessage::QueryResult { id: 13, result: Err(error) } if error.is_from_a_version_gap()),
        "{refusal:?}"
    );
    assert!(matches!(
        *decode_client_line("{not json").unwrap_err(),
        HostMessage::Ack { id: 0, result: Err(error) } if error.code == "decode_error"
    ));
}

#[test]
fn an_event_reads_around_the_parts_a_later_version_added_and_names_them() {
    let known = encode_line(&HostMessage::Event(EventEnvelope {
        request_id: None,
        topic: Topic::ProjectMoves,
        event: ServerEvent::ProjectMovesReplaced(ProjectMovesState {
            moving: vec![ProjectMoveStatus {
                move_id: "m1".into(),
                project_id: "p1".into(),
                machine: "desk".into(),
                phase: MovePhase::SendingCode,
                done: 1,
                total: 2,
                commit_unknown: false,
                paused: None,
            }],
            ended: Vec::new(),
        }),
    }))
    .unwrap();
    let mut later: serde_json::Value = serde_json::from_str(&known).unwrap();
    let moving = later["content"]["event"]["content"]["moving"]
        .as_array_mut()
        .unwrap();
    let mut by_drone = moving[0].clone();
    by_drone["phase"] = json!("airlifting");
    by_drone["move_id"] = json!("m2");
    moving.insert(0, by_drone);
    moving[1]["paused"] = json!({"type": "weather", "content": {"wind": 9}});

    let (message, set_aside) = read_host_line(&later.to_string()).unwrap();
    assert_eq!(message, decode_host_line(&known).unwrap());
    assert_eq!(set_aside, ["content.moving.0", "content.moving.0.paused"]);
}

#[test]
fn usage_is_requested_with_client_boundaries_and_progress_arrives_on_providers() {
    for (payload, expected) in [
        (
            ClientPayload::Command(Command::ScanUsage),
            json!({"type":"command","content":{"type":"scan_usage"}}),
        ),
        (
            ClientPayload::Query(Query::UsageReport {
                boundaries_ms: vec![100, 200],
            }),
            json!({"type":"query","content":{"type":"usage_report","content":{"boundaries_ms":[100,200]}}}),
        ),
    ] {
        let message = ClientMessage {
            id: 1,
            key: None,
            principal: None,
            payload,
            group: None,
            reach: None,
        };
        assert_wire(&message, json!({"id":1,"payload":expected}), |line| {
            decode_client_line(line).map_err(|_| ProtocolError::decode("refused"))
        });
    }
    let status = ProvidersStatus {
        usage_scan: Some(UsageScan {
            sources: vec![
                UsageSource {
                    provider: agent::ProviderKind::ClaudeCode,
                    profile_id: Some("work".into()),
                    status: UsageSourceStatus::Scanning,
                },
                UsageSource {
                    provider: agent::ProviderKind::Acp,
                    profile_id: None,
                    status: UsageSourceStatus::Unavailable(UsageUnavailable::NoLogLocation),
                },
            ],
            completed_at: None,
        }),
        ..Default::default()
    };
    let event = HostMessage::Event(EventEnvelope {
        request_id: None,
        topic: Topic::Providers,
        event: ServerEvent::ProvidersReplaced(Box::new(status)),
    });
    let wire = serde_json::to_value(event).unwrap();
    assert_eq!(
        wire["content"]["event"]["content"]["usage_scan"],
        json!({"sources":[
            {"provider":"claude_code","profile_id":"work","status":{"type":"scanning"}},
            {"provider":"acp","status":{"type":"unavailable","content":"no_log_location"}}
        ]})
    );
    let totals = UsageTotals {
        cost: None,
        tokens: tcode_core::usage::UsageTokens {
            output: Some(4),
            reasoning: Some(0),
            ..Default::default()
        },
        sessions: 1,
    };
    let provider = agent::ProviderKind::Codex;
    let result = HostMessage::QueryResult {
        id: 1,
        result: Ok(QueryResponse::UsageReport(Box::new(UsageReport {
            pricing: None,
            total: totals.clone(),
            accounts: vec![AccountUsage {
                provider,
                profile_id: "codex".into(),
                usage: totals.clone(),
                buckets: vec![totals.clone()],
            }],
            models: vec![ModelUsage {
                provider,
                model_provider: None,
                model: Some("m".into()),
                usage: totals.clone(),
            }],
            projects: vec![ProjectUsage {
                project_id: None,
                usage: totals.clone(),
            }],
            buckets: vec![totals],
        }))),
    };
    let sum = json!({"tokens":{"output":4,"reasoning":0},"sessions":1});
    assert_wire(
        &result,
        json!({"type":"query_result","content":{"id":1,"result":{"Ok":{"type":"usage_report","content":{
            "total":sum, "accounts":[{"provider":"codex","profile_id":"codex","usage":sum,"buckets":[sum]}],
            "models":[{"provider":"codex","model":"m","usage":sum}],
            "projects":[{"usage":sum}], "buckets":[sum]
        }}}}}),
        decode_host_line,
    );
}

#[test]
fn usage_prices_patch_one_model_and_reports_distinguish_missing_prices_from_zero() {
    use tcode_core::settings::{Settings, UsagePrice};
    use tcode_core::usage::UsageCost;

    let mut settings: Settings = serde_json::from_str("{}").unwrap();
    let price = UsagePrice {
        input: 3.0,
        output: 15.0,
        cache_read: Some(0.0),
        cache_write: None,
    };
    let value = json!({"input":3.0,"output":15.0,"cache_read":0.0});
    for (usd_per_million, literal) in [(Some(price), value.clone()), (None, json!(null))] {
        let patch = SettingsPatch::UsagePrice {
            model: "m".into(),
            usd_per_million,
        };
        settings.apply(patch.clone()).unwrap();
        let saved = serde_json::to_value(&settings).unwrap();
        if usd_per_million.is_some() {
            assert_eq!(saved["usage_prices_per_million_usd"], json!({"m":value}));
        } else {
            assert!(saved.get("usage_prices_per_million_usd").is_none());
        }
        assert_wire(
            &ClientMessage {
                principal: None,
                key: None,
                id: 1,
                payload: ClientPayload::Command(Command::PatchSettings { patch }),
                group: None,
                reach: None,
            },
            json!({"id":1,"payload":{"type":"command","content":{"type":"patch_settings","content":{
                "patch":{"type":"usage_price","content":{"model":"m","usd_per_million":literal}}
            }}}}),
            |line| decode_client_line(line).map_err(|_| ProtocolError::decode("refused")),
        );
    }
    let report = UsageReport {
        pricing: Some(UsagePricing {
            fetched_at: Some(123),
            failed: true,
        }),
        total: UsageTotals {
            tokens: tcode_core::usage::UsageTokens {
                output: Some(10),
                ..Default::default()
            },
            sessions: 1,
            cost: Some(UsageCost {
                output_usd: 0.01,
                unsplit_usd: 0.2,
                unpriced_records: 1,
                unpriced_tokens: 4,
                ..Default::default()
            }),
        },
        ..Default::default()
    };
    assert_wire(
        &HostMessage::QueryResult {
            id: 1,
            result: Ok(QueryResponse::UsageReport(Box::new(report))),
        },
        json!({"type":"query_result","content":{"id":1,"result":{"Ok":{"type":"usage_report","content":{
            "pricing":{"fetched_at":123,"failed":true},
            "total":{"tokens":{"output":10},"sessions":1,"cost":{
                "input_usd":0.0,"cache_read_usd":0.0,"cache_write_usd":0.0,"output_usd":0.01,
                "unsplit_usd":0.2,"unpriced_records":1,"unpriced_tokens":4
            }},
            "accounts":[], "models":[], "projects":[], "buckets":[]
        }}}}}),
        decode_host_line,
    );
}

#[test]
fn a_group_that_is_closed_adds_nothing_to_what_another_group_allows() {
    let own = crate::MachineRoles::fresh();
    let closed = own.towards(crate::GroupAccess {
        choice: crate::GroupChoice::Closed,
        custom: None,
    });
    let reading = own.towards(crate::GroupAccess {
        choice: crate::GroupChoice::Custom,
        custom: Some(crate::MachineRoles {
            inbound: crate::Inbound::ReadOnly,
            view_only: true,
            invisible: true,
            ..Default::default()
        }),
    });
    assert!(closed.invisible);
    assert!(!reading.invisible);
    assert_eq!(closed.most_open(reading), reading);
    assert_eq!(reading.most_open(closed), reading);
    let open = reading.most_open(own.towards(Default::default()));
    assert_eq!(open.inbound, crate::Inbound::All);
    assert!(!open.view_only && open.accept_projects && open.accept_updates);
}
