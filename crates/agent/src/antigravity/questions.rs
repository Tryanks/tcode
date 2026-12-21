use serde_json::{Map, Value, json};

use crate::tool_output::value_strings;
use crate::{JsonValueExt as _, UserInputOption, UserInputQuestion};

pub(super) const METHOD: &str = "elicitation/create";

enum Kind {
    Text,
    Number,
    Boolean,
    Choice(Vec<(String, String)>),
    Choices(Vec<(String, String)>),
}

struct Field {
    key: String,
    kind: Kind,
    other: Option<String>,
}

pub(super) struct Form {
    pub(super) questions: Vec<UserInputQuestion>,
    fields: Vec<Field>,
}

fn titled_choices(entries: Option<&Value>) -> Option<Vec<(UserInputOption, String)>> {
    entries?
        .as_array()?
        .iter()
        .map(|entry| {
            let value = entry.str_at("const")?;
            let label = entry
                .str_at("title")
                .filter(|title| !title.is_empty())
                .unwrap_or(value);
            Some((
                UserInputOption {
                    label: label.to_owned(),
                    description: entry.str_at("description").unwrap_or_default().to_owned(),
                },
                value.to_owned(),
            ))
        })
        .collect()
}

fn plain_choices(entries: Option<&Value>) -> Option<Vec<(UserInputOption, String)>> {
    entries?
        .as_array()?
        .iter()
        .map(|entry| {
            let value = entry.as_str()?;
            Some((crate::elicitation::plain_option(value), value.to_owned()))
        })
        .collect()
}

fn choices(schema: &Value, titled: &str) -> Option<Vec<(UserInputOption, String)>> {
    match schema.get(titled) {
        Some(entries) => titled_choices(Some(entries)),
        None => plain_choices(schema.get("enum")),
    }
}

fn question_number(key: &str) -> Option<u64> {
    key.strip_prefix('q')?.parse().ok()
}

impl Form {
    pub(super) fn parse(params: &Value) -> Option<Self> {
        if params.str_at("mode") != Some("form") {
            return None;
        }
        let schema = params.get("requestedSchema")?;
        let properties = schema.get("properties")?.as_object()?;
        let required = value_strings(schema.get("required"));
        let free_text = |key: &str| {
            properties.get(key).is_some_and(|field| {
                field.str_at("type") == Some("string")
                    && field.get("oneOf").is_none()
                    && field.get("enum").is_none()
            })
        };
        let is_choice = |key: &str| {
            properties.get(key).is_some_and(|field| {
                field.get("oneOf").is_some()
                    || field.get("enum").is_some()
                    || field.str_at("type") == Some("array")
            })
        };
        let mut keys: Vec<&String> = properties
            .keys()
            .filter(|key| {
                !key.strip_suffix("_other")
                    .is_some_and(|choice| free_text(key) && is_choice(choice))
            })
            .collect();
        if keys.iter().all(|key| question_number(key).is_some()) {
            keys.sort_by_key(|key| question_number(key));
        }
        let message = params.str_at("message").unwrap_or_default();
        let (mut questions, mut fields) = (Vec::new(), Vec::new());
        for key in keys {
            let field = &properties[key.as_str()];
            let (kind, options) = match field.str_at("type")? {
                "string" if field.get("oneOf").is_some() || field.get("enum").is_some() => {
                    let (options, values) = split(choices(field, "oneOf")?);
                    (Kind::Choice(values), options)
                }
                "string" => (Kind::Text, Vec::new()),
                "number" | "integer" => (Kind::Number, Vec::new()),
                "boolean" => (
                    Kind::Boolean,
                    ["true", "false"]
                        .map(crate::elicitation::plain_option)
                        .to_vec(),
                ),
                "array" => {
                    let (options, values) = split(choices(field.get("items")?, "anyOf")?);
                    (Kind::Choices(values), options)
                }
                _ => return None,
            };
            let other = Some(format!("{key}_other")).filter(|other| {
                matches!(kind, Kind::Choice(_) | Kind::Choices(_)) && free_text(other)
            });
            let title = field.str_at("title").filter(|title| !title.is_empty());
            let description = field
                .str_at("description")
                .filter(|description| !description.is_empty());
            let (header, question) = match (title, description) {
                (Some(title), Some(description)) => (title, description),
                (Some(only), None) | (None, Some(only)) => ("", only),
                (None, None) => ("", message),
            };
            questions.push(UserInputQuestion {
                id: key.clone(),
                header: header.to_owned(),
                question: question.to_owned(),
                options,
                multi_select: matches!(kind, Kind::Choices(_)),
                prefill: None,
                optional: !required.contains(key),
            });
            fields.push(Field {
                key: key.clone(),
                kind,
                other,
            });
        }
        (!questions.is_empty()).then_some(Self { questions, fields })
    }

    pub(super) fn reply(&self, answers: Option<Map<String, Value>>) -> (Value, Vec<String>) {
        let Some(answers) = answers else {
            return (json!({ "action": "cancel" }), Vec::new());
        };
        let (mut content, mut unsent) = (Map::new(), Vec::new());
        for field in &self.fields {
            let given: Vec<String> = value_strings(answers.get(&field.key))
                .into_iter()
                .filter(|text| !text.is_empty())
                .collect();
            let value_of = |values: &[(String, String)], label: &str| {
                values
                    .iter()
                    .find(|(known, _)| known == label)
                    .map(|(_, value)| value.clone())
            };
            let mut typed = Vec::new();
            match &field.kind {
                Kind::Text => {
                    if let Some(text) = given.first() {
                        content.insert(field.key.clone(), json!(text));
                    }
                }
                Kind::Number => {
                    if let Some(text) = given.first() {
                        match serde_json::from_str::<serde_json::Number>(text.trim()) {
                            Ok(number) => {
                                content.insert(field.key.clone(), Value::Number(number));
                            }
                            Err(_) => unsent.push(field.key.clone()),
                        }
                    }
                }
                Kind::Boolean => match given.first().map(String::as_str) {
                    Some("true") => {
                        content.insert(field.key.clone(), json!(true));
                    }
                    Some("false") => {
                        content.insert(field.key.clone(), json!(false));
                    }
                    Some(_) => unsent.push(field.key.clone()),
                    None => {}
                },
                Kind::Choice(values) => {
                    if let Some(answer) = given.first() {
                        match value_of(values, answer) {
                            Some(value) => {
                                content.insert(field.key.clone(), json!(value));
                            }
                            None => typed.push(answer.clone()),
                        }
                    }
                }
                Kind::Choices(values) => {
                    let mut selected = Vec::new();
                    for answer in &given {
                        match value_of(values, answer) {
                            Some(value) => selected.push(value),
                            None => typed.push(answer.clone()),
                        }
                    }
                    if !selected.is_empty() {
                        content.insert(field.key.clone(), json!(selected));
                    }
                }
            }
            if typed.is_empty() {
                continue;
            }
            match &field.other {
                Some(other) => {
                    content.insert(other.clone(), json!(typed.join("\n")));
                }
                None => unsent.push(field.key.clone()),
            }
        }
        (json!({ "action": "accept", "content": content }), unsent)
    }
}

fn split(choices: Vec<(UserInputOption, String)>) -> (Vec<UserInputOption>, Vec<(String, String)>) {
    let values = choices
        .iter()
        .map(|(option, value)| (option.label.clone(), value.clone()))
        .collect();
    (
        choices.into_iter().map(|(option, _)| option).collect(),
        values,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask_question() -> Value {
        json!({
            "sessionId": "0b0e6c0e-0000-4000-8000-000000000001",
            "mode": "form",
            "message": "The agent has 3 questions.",
            "requestedSchema": {"type": "object", "properties": {
                "q1": {"type": "string", "title": "Which target?", "oneOf": [
                    {"const": "1", "title": "staging"},
                    {"const": "2", "title": "production"}
                ]},
                "q10": {"type": "string", "title": "Ship it?", "oneOf": [{"const": "1", "title": "Yes"}]},
                "q10_other": {"type": "string", "title": "Other", "description": "Optional free-form answer"},
                "q1_other": {"type": "string", "title": "Other", "description": "Optional free-form answer"},
                "q2": {"type": "array", "title": "Which checks?", "items": {"anyOf": [
                    {"const": "1", "title": "Types"},
                    {"const": "2", "title": "Unit tests"},
                    {"const": "3", "title": "Fuzzing"}
                ]}},
                "q2_other": {"type": "string", "title": "Other", "description": "Optional free-form answer"}
            }}
        })
    }

    fn answers(value: Value) -> Option<Map<String, Value>> {
        value.as_object().cloned()
    }

    /// Shape: agy's `ask_question` over ACP `elicitation/create` (`CreateElicitationRequest`,
    /// agent-client-protocol-schema 1.25.0 `v1/elicitation.rs`), with the `qN` / `qN_other`
    /// fields pingdotgg/t3code records for agy 1.5.26+ in `AntigravityProtocol.test.ts`.
    #[test]
    fn a_question_form_is_asked_in_order_and_answered_by_option_value_or_typed_text() {
        let form = Form::parse(&ask_question()).unwrap();
        let asked: Vec<_> = form
            .questions
            .iter()
            .map(|q| (q.id.as_str(), q.question.as_str(), q.multi_select))
            .collect();
        assert_eq!(
            asked,
            [
                ("q1", "Which target?", false),
                ("q2", "Which checks?", true),
                ("q10", "Ship it?", false)
            ]
        );
        assert_eq!(
            form.questions[0]
                .options
                .iter()
                .map(|option| option.label.as_str())
                .collect::<Vec<_>>(),
            ["staging", "production"]
        );

        let (reply, unsent) = form.reply(answers(json!({
            "q1": "production",
            "q2": ["Types", "Fuzzing", "and a smoke test"],
            "q10": "Only after review"
        })));
        assert_eq!(
            reply,
            json!({"action": "accept", "content": {
                "q1": "2",
                "q2": ["1", "3"],
                "q2_other": "and a smoke test",
                "q10_other": "Only after review"
            }})
        );
        assert!(unsent.is_empty());
        assert_eq!(form.reply(None).0, json!({"action": "cancel"}));
    }

    #[test]
    fn a_form_with_a_field_that_cannot_be_asked_is_not_asked_in_part() {
        let mut params = ask_question();
        params["requestedSchema"]["properties"]["q3"] = json!({"type": "object"});
        assert!(Form::parse(&params).is_none());
        let mut url = ask_question();
        url["mode"] = json!("url");
        assert!(Form::parse(&url).is_none());
    }
}
