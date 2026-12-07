use crate::tool_output::{parse_user_input_options, value_strings};
use crate::{JsonValueExt as _, UserInputOption, UserInputQuestion};
use serde_json::{Map, Value, json};

pub(crate) struct FormField {
    pub key: String,
    pub kind: FormFieldKind,
    pub required: bool,
}

pub(crate) enum FormFieldKind {
    Text,
    Number,
    Integer,
    Boolean,
    Choice(Vec<(String, String)>),
    Choices(Vec<(String, String)>),
    UrlAck,
}

pub(crate) fn plain_option(label: impl Into<String>) -> UserInputOption {
    UserInputOption {
        label: label.into(),
        description: String::new(),
    }
}

fn str_or<'a>(v: &'a Value, key: &str, non_empty: bool) -> Option<&'a str> {
    v.str_at(key).filter(|s| !non_empty || !s.is_empty())
}

fn enum_choices(schema: &Value, codex: bool, is_array: bool) -> Option<Vec<(String, String)>> {
    let base = if is_array {
        schema.get("items")?
    } else {
        schema
    };
    if let Some(node) = base.get(if is_array { "anyOf" } else { "oneOf" }) {
        let out: Option<Vec<_>> = node
            .as_array()?
            .iter()
            .map(|e| {
                Some((
                    str_or(e, "title", codex)?.to_owned(),
                    e.str_at("const")?.to_owned(),
                ))
            })
            .collect();
        return if out.is_none() && codex {
            Some(Vec::new())
        } else {
            out
        };
    }
    let vals = base.get("enum")?;
    if codex {
        let wire = value_strings(Some(vals));
        let names = if is_array {
            Vec::new()
        } else {
            value_strings(base.get("enumNames"))
        };
        let pairs: Vec<_> = if names.len() == wire.len() {
            names.into_iter().zip(wire).collect()
        } else {
            wire.into_iter().map(|s| (s.clone(), s)).collect()
        };
        return Some(pairs.into_iter().filter(|(l, _)| !l.is_empty()).collect());
    }
    let names = (!is_array)
        .then(|| base.get("enumNames").and_then(Value::as_array))
        .flatten();
    vals.as_array()?
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let s = v.as_str()?;
            let label = names
                .and_then(|n| n.get(i))
                .and_then(Value::as_str)
                .unwrap_or(s);
            Some((label.to_owned(), s.to_owned()))
        })
        .collect()
}

pub(crate) fn parse_form(
    params: &Value,
    codex_server: Option<&str>,
) -> Option<(Vec<UserInputQuestion>, Vec<FormField>)> {
    let codex = codex_server.is_some();
    if !codex && !matches!(params.str_at("mode"), None | Some("form")) {
        return None;
    }
    let root = params.get(if codex {
        "requestedSchema"
    } else {
        "requested_schema"
    })?;
    let props = root
        .get("properties")?
        .as_object()
        .filter(|p| codex || !p.is_empty())?;
    let keys: Vec<&str> = match (!codex)
        .then(|| params.array_at("property_order"))
        .flatten()
    {
        Some(order) => order.iter().filter_map(Value::as_str).collect(),
        None => props.keys().map(String::as_str).collect(),
    };
    let required = value_strings(root.get("required"));
    let msg = str_or(params, "message", true);
    let prefix = (!codex).then(|| {
        format!(
            "{}: {}",
            params.str_at("mcp_server_name").unwrap_or_default(),
            params.str_at("message").unwrap_or_default()
        )
    });
    let (mut questions, mut fields) = (Vec::new(), Vec::new());
    for key in keys {
        let Some(schema) = props.get(key) else {
            if codex { continue } else { return None }
        };
        let kind = match schema.str_at("type") {
            Some("string") if schema.get("oneOf").is_some() || schema.get("enum").is_some() => {
                FormFieldKind::Choice(enum_choices(schema, codex, false)?)
            }
            Some("string") => FormFieldKind::Text,
            Some("number") => FormFieldKind::Number,
            Some("integer") => {
                if codex {
                    FormFieldKind::Integer
                } else {
                    FormFieldKind::Number
                }
            }
            Some("boolean") => FormFieldKind::Boolean,
            Some("array") if let Some(c) = enum_choices(schema, codex, true) => {
                FormFieldKind::Choices(c)
            }
            _ if codex => {
                log::debug!("codex: dropping unsupported elicitation field {key}");
                continue;
            }
            _ => return None,
        };
        let prefill = (!codex)
            .then(|| match (&kind, schema.get("default")) {
                (FormFieldKind::Text, Some(Value::String(s))) => Some(s.clone()),
                (FormFieldKind::Number, Some(Value::Number(n))) => Some(n.to_string()),
                (FormFieldKind::Boolean, Some(Value::Bool(b))) => Some(b.to_string()),
                (FormFieldKind::Choice(c), Some(Value::String(d))) => {
                    c.iter().find(|(_, v)| v == d).map(|(l, _)| l.clone())
                }
                _ => None,
            })
            .flatten();
        let options = match &kind {
            FormFieldKind::Boolean => if codex {
                ["Yes", "No"]
            } else {
                ["true", "false"]
            }
            .into_iter()
            .map(plain_option)
            .collect(),
            FormFieldKind::Choice(c) | FormFieldKind::Choices(c) => {
                c.iter().map(|(l, _)| plain_option(l)).collect()
            }
            _ => Vec::new(),
        };
        let title = str_or(schema, "title", codex).unwrap_or(key);
        let desc = str_or(schema, "description", codex);
        let question = match (&prefix, desc) {
            (Some(p), Some(d)) => format!("{p}\n\n{d}"),
            (Some(p), None) => p.clone(),
            (None, _) => desc.or(msg).unwrap_or(key).to_owned(),
        };
        let is_req = required.iter().any(|item| item == key);
        questions.push(UserInputQuestion {
            id: key.to_owned(),
            header: codex_server.map_or_else(|| title.to_owned(), |s| format!("{s}: {title}")),
            question,
            options,
            multi_select: matches!(kind, FormFieldKind::Choices(_)),
            optional: !is_req,
            prefill,
        });
        fields.push(FormField {
            key: key.to_owned(),
            kind,
            required: is_req,
        });
    }
    Some((questions, fields))
}

pub(crate) fn parse_url(params: &Value, server: &str) -> (Vec<UserInputQuestion>, Vec<FormField>) {
    let q = UserInputQuestion {
        id: "url".into(),
        header: format!("{server}: open link"),
        question: format!(
            "{}\n\n{}",
            params.str_at("message").unwrap_or_default(),
            params.str_at("url").unwrap_or_default()
        ),
        options: vec![plain_option("I've opened the link"), plain_option("Cancel")],
        multi_select: false,
        optional: false,
        prefill: None,
    };
    (
        vec![q],
        vec![FormField {
            key: "url".into(),
            kind: FormFieldKind::UrlAck,
            required: false,
        }],
    )
}

fn decode_answer(field: &FormField, answer: &Value, strict: bool) -> Option<Value> {
    let texts = value_strings(Some(answer));
    let first = texts.iter().find(|s| !s.is_empty())?;
    let pick = |c: &[(String, String)], s: &str| {
        if c.is_empty() && strict {
            return Some(json!(s));
        }
        c.iter()
            .find(|(l, _)| l == s)
            .map(|(_, v)| json!(v))
            .or_else(|| (!strict).then(|| json!(s)))
    };
    match &field.kind {
        FormFieldKind::Text => Some(json!(first)),
        FormFieldKind::Number if !strict => Some(
            serde_json::from_str::<serde_json::Number>(first.trim())
                .map_or_else(|_| json!(first), Value::Number),
        ),
        FormFieldKind::Number => first
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number),
        FormFieldKind::Integer => first.parse::<i64>().ok().map(|n| json!(n)),
        FormFieldKind::Boolean if !strict => Some(match first.as_str() {
            "true" => json!(true),
            "false" => json!(false),
            o => json!(o),
        }),
        FormFieldKind::Boolean => match first.to_ascii_lowercase().as_str() {
            "yes" | "true" => Some(json!(true)),
            "no" | "false" => Some(json!(false)),
            _ => None,
        },
        FormFieldKind::Choice(c) => pick(c, first),
        FormFieldKind::Choices(c) if strict => texts
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| pick(c, s))
            .collect::<Option<Vec<_>>>()
            .map(Value::Array),
        FormFieldKind::Choices(c) => Some(Value::Array(
            texts
                .iter()
                .map(|s| pick(c, s).unwrap_or_else(|| json!(s)))
                .collect(),
        )),
        FormFieldKind::UrlAck => None,
    }
}

pub(crate) fn encode_claude_content(
    fields: &[FormField],
    answers: &Map<String, Value>,
) -> Map<String, Value> {
    fields
        .iter()
        .filter_map(|f| {
            Some((
                f.key.clone(),
                decode_answer(f, answers.get(&f.key)?, false)?,
            ))
        })
        .collect()
}

pub(crate) fn encode_codex_result(
    fields: &[FormField],
    answers: &Map<String, Value>,
) -> Result<Value, Vec<String>> {
    if let [f] = fields
        && matches!(f.kind, FormFieldKind::UrlAck)
    {
        let ok = answers.get(&f.key).is_some_and(|v| {
            value_strings(Some(v))
                .iter()
                .any(|s| !s.is_empty() && s != "Cancel")
        });
        return Ok(json!({ "action": if ok { "accept" } else { "cancel" } }));
    }
    let (mut content, mut unusable) = (Map::new(), Vec::new());
    for f in fields {
        let Some(ans) = answers
            .get(&f.key)
            .filter(|a| value_strings(Some(a)).iter().any(|t| !t.is_empty()))
        else {
            if f.required {
                unusable.push(f.key.clone());
            }
            continue;
        };
        match decode_answer(f, ans, true) {
            Some(v) => {
                content.insert(f.key.clone(), v);
            }
            None => unusable.push(f.key.clone()),
        }
    }
    if answers.is_empty() {
        Ok(json!({ "action": "decline" }))
    } else if unusable.is_empty() {
        Ok(json!({ "action": "accept", "content": content }))
    } else {
        Err(unusable)
    }
}

pub(crate) fn ask_user_questions(input: &Value) -> Vec<UserInputQuestion> {
    input
        .array_at("questions")
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, q)| {
            let text = q.str_at("question");
            UserInputQuestion {
                id: text
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| format!("q-{i}"), str::to_owned),
                header: q
                    .str_at("header")
                    .map_or_else(|| format!("Question {}", i + 1), str::to_owned),
                question: text.unwrap_or("").to_owned(),
                options: parse_user_input_options(q),
                multi_select: q.flag("multiSelect"),
                optional: false,
                prefill: None,
            }
        })
        .collect()
}
