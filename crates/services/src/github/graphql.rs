use serde_json::{Value, json};
use std::collections::BTreeMap;
use tcode_core::pull_request::PullRequestKey;

#[derive(Debug, Clone)]
pub struct Document {
    pub query: String,
    pub variables: BTreeMap<String, Value>,
}
pub type Variables = BTreeMap<String, (String, Value)>;

pub struct AliasItem {
    pub key: usize,
    pub variables: Variables,
}

pub fn aliases(
    operation: &str,
    name: &str,
    prefix: &str,
    items: &[AliasItem],
    shared: &Variables,
    field: impl Fn(&BTreeMap<String, String>) -> String,
    within: impl Fn(String) -> String,
) -> Option<Document> {
    if items.is_empty() {
        return None;
    }
    let mut declarations = Vec::new();
    let mut variables = BTreeMap::new();
    for (name, (kind, value)) in shared {
        declarations.push(format!("${name}: {kind}"));
        variables.insert(name.clone(), value.clone());
    }
    let fields: Vec<_> = items
        .iter()
        .map(|item| {
            let alias = format!("{prefix}{}", item.key);
            let mut placeholders = BTreeMap::new();
            for (name, (kind, value)) in &item.variables {
                let variable = format!("{alias}_{name}");
                declarations.push(format!("${variable}: {kind}"));
                variables.insert(variable.clone(), value.clone());
                placeholders.insert(name.clone(), format!("${variable}"));
            }
            format!("{alias}: {}", field(&placeholders))
        })
        .collect();
    let parameters = if declarations.is_empty() {
        String::new()
    } else {
        format!("({})", declarations.join(", "))
    };
    Some(Document {
        query: format!(
            "{operation} {name}{parameters} {{\n{}\n}}",
            within(fields.join("\n"))
        ),
        variables,
    })
}

pub fn aliased<'a>(
    response: &'a Value,
    prefix: &str,
    count: usize,
) -> Vec<Result<&'a Value, super::GitHubError>> {
    let errors = response["errors"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    (0..count)
        .map(|index| {
            let alias = format!("{prefix}{index}");
            let own: Vec<_> = errors
                .iter()
                .filter(|error| {
                    error.get("path").is_none_or(Value::is_null)
                        || error["path"][0].as_str() == Some(alias.as_str())
                })
                .collect();
            if own.is_empty() {
                return Ok(&response["data"][&alias]);
            }
            if own.iter().all(|error| error["type"] == "NOT_FOUND") {
                return Err(super::GitHubError::NotFound);
            }
            Err(super::GitHubError::Response {
                status: 200,
                messages: own
                    .iter()
                    .filter_map(|error| error["message"].as_str().map(str::to_owned))
                    .collect(),
            })
        })
        .collect()
}

pub fn pr_aliases<'a>(
    name: &str,
    prefix: &str,
    keys: impl IntoIterator<Item = &'a PullRequestKey>,
    selection: impl FnOnce(usize) -> String,
) -> Result<(Document, usize), super::GitHubError> {
    let items: Option<Vec<_>> = keys
        .into_iter()
        .enumerate()
        .map(|(index, key)| {
            let repo = super::repository::Repository::from_key(key)?;
            Some(AliasItem {
                key: index,
                variables: Variables::from([
                    ("owner".into(), ("String!".into(), json!(repo.owner))),
                    ("name".into(), ("String!".into(), json!(repo.name))),
                    ("number".into(), ("Int!".into(), json!(key.number))),
                ]),
            })
        })
        .collect();
    let items = items.ok_or(super::GitHubError::InvalidInput)?;
    let count = items.len();
    let body = selection(count);
    aliases(
        "query",
        name,
        prefix,
        &items,
        &Variables::new(),
        |v| {
            format!(
                "repository(owner: {}, name: {}) {{ pullRequest(number: {}) {{ {body} }} }}",
                v["owner"], v["name"], v["number"]
            )
        },
        |fields| fields,
    )
    .ok_or(super::GitHubError::InvalidInput)
    .map(|doc| (doc, count))
}

pub fn nodes(connection: &Value) -> impl Iterator<Item = &Value> {
    connection["nodes"].as_array().into_iter().flatten()
}

pub fn next_cursor(connection: &Value) -> Option<String> {
    connection["pageInfo"]["endCursor"]
        .as_str()
        .filter(|_| connection["pageInfo"]["hasNextPage"].as_bool() == Some(true))
        .map(str::to_owned)
}

#[derive(Debug)]
pub struct Pages<T> {
    pub pages: Vec<T>,
    pub truncated: bool,
}

pub fn pages<T, E>(
    max_pages: usize,
    mut read: impl FnMut(Option<&str>) -> Result<T, E>,
    next_cursor: impl Fn(&T) -> Option<String>,
) -> Result<Pages<T>, E> {
    let mut pages = Vec::new();
    let mut after = None;
    loop {
        let page = read(after.as_deref())?;
        let next = next_cursor(&page);
        pages.push(page);
        match next {
            Some(next) if pages.len() < max_pages => after = Some(next),
            next => {
                return Ok(Pages {
                    pages,
                    truncated: next.is_some(),
                });
            }
        }
    }
}
