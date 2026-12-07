use serde::Deserialize;
use serde_json::Value;

const AGENT: &str = include_str!("agent.js");
const HOOKS: &str = include_str!("hooks.js");

pub struct Transport<'a> {
    pub post: &'a str,
    pub page_world: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Scripts {
    pub agent: String,
    pub hooks: Option<String>,
}

pub fn scripts(transport: &Transport<'_>, nonce: &str, console: bool) -> Scripts {
    if transport.page_world {
        let config = serde_json::json!({ "nonce": nonce });
        let hooks = if console { HOOKS } else { "null" };
        return Scripts {
            agent: format!("{AGENT}(({}), {config}, {hooks});", transport.post),
            hooks: None,
        };
    }
    let event = format!("tcode-{nonce}");
    let config = serde_json::json!({
        "nonce": nonce,
        "hooksEvent": console.then_some(event.as_str()),
    });
    let event = Value::String(event);
    Scripts {
        agent: format!("{AGENT}(({}), {config}, null);", transport.post),
        hooks: console.then(|| {
            format!(
                "(function () {{\n\
                 const dispatch = EventTarget.prototype.dispatchEvent;\n\
                 const Custom = CustomEvent;\n\
                 const stringify = JSON.stringify;\n\
                 const emit = (entry) => {{ try {{ dispatch.call(window, new Custom({event}, {{ detail: stringify(entry) }})); }} catch (_) {{}} }};\n\
                 {HOOKS}(emit);\n\
                 }})();"
            )
        }),
    }
}

pub fn call(id: u64, method: &str, args: &Value) -> String {
    format!(
        "globalThis.__tcodePage && globalThis.__tcodePage.call({id}, {}, {args}); void 0;",
        Value::String(method.to_owned())
    )
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Envelope {
    #[serde(rename = "n")]
    pub nonce: String,
    pub doc: String,
    #[serde(flatten)]
    pub message: Message,
}

impl Envelope {
    pub fn parse(raw: &str) -> Option<Self> {
        serde_json::from_str(raw).ok()
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Message {
    Ready {
        url: String,
    },
    Reply {
        id: u64,
        ok: bool,
        #[serde(default)]
        value: Value,
        #[serde(default)]
        error: Option<String>,
    },
    Input {
        generation: u64,
    },
    Url {
        url: String,
    },
    Console(ConsoleEntry),
}

#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
pub struct ConsoleEntry {
    pub level: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
}

pub fn evaluate(expression: &str) -> String {
    format!("(() => {{ return ({expression}); }})()")
}

pub fn parse_result(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn call_arguments_stay_data() {
        let hostile = "\"});alert(1);//\n</script>";
        let script = call(7, "click", &json!({ "selector": hostile }));
        assert!(!script.contains(hostile), "{script}");
        let args = script
            .strip_prefix("globalThis.__tcodePage && globalThis.__tcodePage.call(7, \"click\", ")
            .and_then(|rest| rest.strip_suffix("); void 0;"))
            .expect(&script);
        assert_eq!(
            serde_json::from_str::<Value>(args).unwrap(),
            json!({ "selector": hostile })
        );
    }

    #[test]
    fn agent_messages_parse() {
        let cases = [
            (
                r#"{"t":"ready","url":"http://localhost:5173/","n":"k","doc":"d1"}"#,
                Message::Ready {
                    url: "http://localhost:5173/".into(),
                },
            ),
            (
                r#"{"t":"reply","id":3,"ok":true,"value":{"ok":true},"n":"k","doc":"d1"}"#,
                Message::Reply {
                    id: 3,
                    ok: true,
                    value: json!({"ok": true}),
                    error: None,
                },
            ),
            (
                r#"{"t":"reply","id":4,"ok":false,"error":"no element matches selector","n":"k","doc":"d1"}"#,
                Message::Reply {
                    id: 4,
                    ok: false,
                    value: Value::Null,
                    error: Some("no element matches selector".into()),
                },
            ),
            (
                r#"{"t":"input","generation":1,"n":"k","doc":"d1"}"#,
                Message::Input { generation: 1 },
            ),
            (
                r#"{"t":"url","url":"http://localhost:5173/#settings","n":"k","doc":"d1"}"#,
                Message::Url {
                    url: "http://localhost:5173/#settings".into(),
                },
            ),
            (
                r#"{"t":"console","level":"error","text":"boom","location":"http://x/app.js:3","n":"k","doc":"d1"}"#,
                Message::Console(ConsoleEntry {
                    level: "error".into(),
                    text: "boom".into(),
                    location: Some("http://x/app.js:3".into()),
                }),
            ),
            (
                r#"{"t":"console","level":"error","text":"Unhandled promise rejection: x","n":"k","doc":"d1"}"#,
                Message::Console(ConsoleEntry {
                    level: "error".into(),
                    text: "Unhandled promise rejection: x".into(),
                    location: None,
                }),
            ),
        ];
        for (raw, message) in cases {
            let envelope = Envelope::parse(raw).expect(raw);
            assert_eq!(
                (envelope.nonce.as_str(), envelope.doc.as_str()),
                ("k", "d1")
            );
            assert_eq!(envelope.message, message, "{raw}");
        }
    }
}
