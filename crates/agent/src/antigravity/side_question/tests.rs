#![cfg(unix)]

use super::*;
use crate::LaunchEnv;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;

const AGY: &str = r#"#!/bin/sh
set -eu
if [ "$1" = conversations ]; then
    printf '%s\n' "$*" >> "$0.clean"
    exit 0
fi
test "$*" = 'acp --agent tcode-btw --include-default-customizations=false --disable-telemetry'
grep -Fxq 'excludeDefaultComponents: true' .agents/agents/tcode-btw.md
grep -Fxq 'tools: []' .agents/agents/tcode-btw.md
receive() {
    IFS= read -r line || exit 0
    printf '%s\n' "$line" >> "$0.wire"
}
chunk() {
    printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"%s","content":{"type":"text","text":"%s"}}}}\n' "$1" "$2" "$3"
}
while receive; do
    id=$(printf '%s\n' "$line" | sed -E 's/.*"id":("[^"]+"|[0-9]+).*/\1/')
    case "$line" in
        *'"initialize"'*) result='{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"fork":{},"close":{}}}}' ;;
        *'"session/fork"'*) result=$(printf '{"sessionId":"%s"}' "$FORK") ;;
        *'"session/set_config_option"'*) result='{"configOptions":[]}' ;;
        *'"session/prompt"'*)
            chunk "$FORK" agent_message_chunk "first "
            chunk main agent_message_chunk unrelated
            chunk "$FORK" agent_thought_chunk thinking
            printf '{"jsonrpc":"2.0","id":"permission","method":"session/request_permission","params":{"sessionId":"%s","toolCall":{"toolCallId":"write"},"options":[]}}\n' "$FORK"
            receive
            chunk "$FORK" agent_message_chunk second
            result=$(printf '{"stopReason":"%s"}' "$STOP") ;;
        *'"session/close"'*) result='{}' ;;
        *) exit 1 ;;
    esac
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;

#[test]
fn side_question_isolates_the_answer_and_discards_the_fork_even_on_failure() {
    const FORK: &str = "e2eb3c20-6168-40c4-86c2-77785ea39d41";
    for (parent, stop) in [
        ("main", "end_turn"),
        ("main", "refusal"),
        (FORK, "end_turn"),
    ] {
        let dir = crate::test_support::TempDir::new("agy-side-question");
        let agy = dir.join("agy");
        fs::write(&agy, AGY).unwrap();
        fs::set_permissions(&agy, fs::Permissions::from_mode(0o700)).unwrap();
        let env = LaunchEnv {
            env: vec![("FORK".into(), FORK.into()), ("STOP".into(), stop.into())],
            ..Default::default()
        };
        let result = smol::block_on(ask(
            Invocation {
                binary: Some(agy.clone()),
                env,
                extra_args: [
                    "--process-per-session",
                    "--agent",
                    "default",
                    "--add-dir=/tmp",
                    "--dangerously-skip-permissions",
                    "--disable-telemetry",
                ]
                .map(String::from)
                .into(),
            },
            acp::SessionId::new(parent),
            vec![(acp::SessionConfigId::new("model"), "gemini".into())],
            "Why?".into(),
        ));
        let wire = fs::read_to_string(agy.with_extension("wire")).unwrap();
        if parent == FORK {
            assert!(result.is_err());
            assert!(!wire.contains("session/prompt"));
            assert!(!wire.contains("session/close"));
            assert!(!agy.with_extension("clean").exists());
            continue;
        }
        if stop == "end_turn" {
            assert_eq!(result.unwrap().text.as_deref(), Some("first second"));
        } else {
            assert!(matches!(result, Err(AgentError::Provider(_))));
        }
        let messages: Vec<_> = wire.lines().map(crate::test_support::j).collect();
        let [_, fork, setting, prompt, permission, close] = messages.as_slice() else {
            panic!("unexpected ACP conversation: {wire}");
        };
        assert_eq!(fork["params"]["sessionId"], "main");
        assert_eq!(fork["params"]["_meta"]["disableBuiltInTools"], true);
        assert_eq!(setting["params"]["sessionId"], FORK);
        assert_eq!(setting["params"]["value"], "gemini");
        assert_eq!(prompt["params"]["sessionId"], FORK);
        assert_eq!(prompt["params"]["prompt"][0]["text"], "Why?");
        assert_eq!(permission["result"]["outcome"]["outcome"], "cancelled");
        assert_eq!(close["method"], "session/close");
        assert_eq!(close["params"]["sessionId"], FORK);
        let cleanup = fs::read_to_string(agy.with_extension("clean")).unwrap();
        assert_eq!(cleanup.trim(), format!("conversations clean --yes {FORK}"));
    }
}
