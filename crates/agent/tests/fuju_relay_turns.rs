use agent::{ProviderKind, RewindMode};
use serde_json::{Value, json};

#[test]
fn former_harness_controls_in_the_fuju_chat_match_the_harness() {
    let controls: Value =
        serde_json::from_str(include_str!("../../../fuju/Tcode/Assets/relay-turns.json")).unwrap();
    let mut expected = json!({});
    for provider in ProviderKind::NATIVE.into_iter().chain([ProviderKind::Acp]) {
        let caps = provider.caps();
        let mut entry = json!({});
        for (key, available) in [
            ("fork", caps.fork_at),
            (
                "rewind",
                caps.rewind
                    .is_some_and(|control| control.offers(RewindMode::Conversation, 1, false)),
            ),
            (
                "rewindFirst",
                caps.rewind
                    .is_some_and(|control| control.offers(RewindMode::Conversation, 0, false)),
            ),
            ("relayed", caps.relayed_history),
        ] {
            if available {
                entry[key] = json!(true);
            }
        }
        expected[json!(provider).as_str().unwrap()] = entry;
    }
    assert_eq!(controls, expected);
}
