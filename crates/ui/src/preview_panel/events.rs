use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use preview_mcp::page::{self, ConsoleEntry, Envelope, Message};
use serde_json::{Map, Value};

use super::ReplyTx;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LoadError {
    pub(crate) url: String,
    pub(crate) code: String,
    pub(crate) message: String,
}

impl LoadError {
    pub(crate) fn to_json(&self) -> Value {
        serde_json::json!({
            "url": self.url,
            "code": self.code,
            "message": self.message,
        })
    }

    pub(crate) fn describe(&self) -> String {
        format!(
            "navigation to {} failed: {} ({})",
            self.url, self.message, self.code
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Event {
    #[cfg(target_os = "windows")]
    Unavailable(String),
    Started,
    Finished,
    Failed(LoadError),
    Message(String),
    #[cfg_attr(
        not(any(target_os = "windows", target_os = "android")),
        allow(dead_code)
    )]
    Console(ConsoleEntry),
    #[cfg_attr(target_os = "android", allow(dead_code))]
    NewWindow(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Source {
    Engine,
    Script,
}

#[derive(Debug, Clone, serde::Serialize)]
struct Logged<T> {
    #[serde(flatten)]
    entry: T,
    source: Source,
}

const RECENT: usize = 5;

pub(crate) type Answer = async_channel::Sender<Result<Value, String>>;

const NO_PAGE: &str = "the preview has no page loaded yet; call preview_open with a URL";
const NO_AGENT: &str = "this page has no page agent (it is not an HTML document); \
                        preview_evaluate and preview_screenshot still work";
const NO_AGENT_TO_AWAIT: &str = "this page has no page agent (it is not an HTML document), so a \
                                 promise cannot be awaited here; return a plain value";
const NAVIGATED: &str = "the page navigated before the call was answered; call it again";

const ACTION_LIMIT: Duration = Duration::from_secs(5);
const ARRIVAL_LIMIT: Duration = Duration::from_secs(10);
const LAST_LOOK: Duration = Duration::from_secs(1);

pub(crate) type LogicalUrl = Box<dyn Fn(&str) -> String>;

pub(crate) struct WaitFor {
    pub(crate) selector: Option<String>,
    pub(crate) text: Option<String>,
    pub(crate) url_includes: Option<String>,
    pub(crate) logical: LogicalUrl,
    pub(crate) deadline: Instant,
}

struct Wait {
    conditions: WaitFor,
    dom_met: bool,
    pending: Vec<String>,
    last_look: bool,
}

impl Wait {
    fn has_dom(&self) -> bool {
        self.conditions.selector.is_some() || self.conditions.text.is_some()
    }

    fn unmet(&self, url: Option<&str>) -> Vec<String> {
        let mut unmet = if self.dom_met {
            Vec::new()
        } else {
            self.pending.clone()
        };
        if let Some(needle) = &self.conditions.url_includes
            && !url.is_some_and(|url| (self.conditions.logical)(url).contains(needle))
        {
            unmet.push("urlIncludes".into());
        }
        unmet
    }

    fn timed_out(&self, url: Option<&str>, text: Option<&str>) -> String {
        let mut message = format!(
            "preview_wait_for timed out; unmet conditions: {}",
            self.unmet(url).join(", ")
        );
        if let Some(url) = url {
            message.push_str("\nurl: ");
            message.push_str(&(self.conditions.logical)(url));
        }
        if let Some(text) = text {
            message.push_str("\npage text: ");
            message.push_str(if text.is_empty() { "(none)" } else { text });
        }
        message
    }
}

enum Kind {
    Ask,
    Act { acted: Option<Map<String, Value>> },
    Arrive { acted: Option<Map<String, Value>> },
    Promise { timeout: Duration },
    Wait(Wait),
}

impl Kind {
    fn acted(&mut self) -> Option<Map<String, Value>> {
        match self {
            Self::Act { acted } | Self::Arrive { acted } => acted.take(),
            _ => None,
        }
    }
}

pub(crate) struct Evaluation {
    pub(crate) js: String,
    pub(crate) timeout: Duration,
    pub(crate) reply: ReplyTx,
}

pub(crate) struct Evaluating {
    pub(crate) evaluation: Evaluation,
    pub(crate) doc: Option<String>,
}

struct Call {
    method: &'static str,
    args: Value,
    sent_to: Option<String>,
    answer: Answer,
    kind: Kind,
}

impl Call {
    fn wait(&self) -> Option<&Wait> {
        match &self.kind {
            Kind::Wait(wait) => Some(wait),
            _ => None,
        }
    }

    fn await_arrival(&mut self) {
        let acted = self.kind.acted();
        self.method = "arrived";
        self.args = serde_json::json!({ "text": acted.is_some() });
        self.sent_to = None;
        self.kind = Kind::Arrive { acted };
    }
}

fn with(acted: Option<Map<String, Value>>, value: Value) -> Value {
    let mut answer = acted.unwrap_or_default();
    if let Value::Object(value) = value {
        answer.extend(value);
    }
    Value::Object(answer)
}

#[derive(Default)]
#[must_use]
pub(crate) struct Outcome {
    pub(crate) scripts: Vec<String>,
    pub(crate) evaluations: Vec<Evaluating>,
    pub(crate) timers: Vec<(u64, Duration)>,
    pub(crate) user_acted: bool,
    pub(crate) changed: bool,
}

pub(crate) struct PageEvents {
    nonce: String,
    load_error: Option<LoadError>,
    doc: Option<String>,
    url: Option<String>,
    navigating: bool,
    next_call: u64,
    calls: HashMap<u64, Call>,
    deferred: Vec<Evaluation>,
    console: Console,
}

#[derive(Default)]
struct Console {
    entries: usize,
    warnings: usize,
    errors: usize,
    recent_errors: VecDeque<Logged<ConsoleEntry>>,
}

impl Console {
    fn record(&mut self, logged: Logged<ConsoleEntry>) {
        self.entries += 1;
        match logged.entry.level.as_str() {
            "warn" => self.warnings += 1,
            "error" => {
                self.errors += 1;
                if self.recent_errors.len() == RECENT {
                    self.recent_errors.pop_front();
                }
                self.recent_errors.push_back(logged);
            }
            _ => {}
        }
    }
}

impl PageEvents {
    pub(crate) fn new(nonce: String, loading: bool) -> Self {
        Self {
            nonce,
            load_error: None,
            doc: None,
            url: None,
            navigating: loading,
            next_call: 0,
            calls: HashMap::new(),
            deferred: Vec::new(),
            console: Console::default(),
        }
    }

    pub(crate) fn load_error(&self) -> Option<&LoadError> {
        self.load_error.as_ref()
    }

    pub(crate) fn settled(&self) -> bool {
        self.doc.is_some() && !self.navigating
    }

    pub(crate) fn navigating(&self) -> bool {
        self.navigating
    }

    pub(crate) fn navigate(&mut self, now: Instant) -> Outcome {
        self.handle(Event::Started, now)
    }

    pub(crate) fn navigate_to(&mut self, url: &str, now: Instant) -> Outcome {
        let within = |current: &String| {
            let base = |url: &str| {
                let base = url.split_once('#').map_or(url, |(base, _)| base);
                base.trim_end_matches('/').to_owned()
            };
            url.contains('#') && url != current && base(url) == base(current)
        };
        if self.settled() && self.load_error.is_none() && self.url.as_ref().is_some_and(within) {
            return Outcome::default();
        }
        self.navigate(now)
    }

    pub(crate) fn stopped(&mut self, now: Instant) -> Outcome {
        self.handle(Event::Finished, now)
    }

    pub(crate) fn handle(&mut self, event: Event, now: Instant) -> Outcome {
        let navigating = self.navigating;
        let mut outcome = Outcome::default();
        match event {
            Event::Started => {
                outcome.changed = self.load_error.take().is_some();
                self.navigating = true;
                self.console = Console::default();
            }
            Event::Finished => {
                self.navigating = false;
                self.flush(&mut outcome, now);
            }
            Event::Failed(error) => {
                self.navigating = false;
                let failure = error.describe();
                self.load_error = Some(error);
                outcome.changed = true;
                let ended: Vec<u64> = self
                    .calls
                    .iter()
                    .filter(|(_, call)| match &call.kind {
                        Kind::Wait(_) | Kind::Arrive { .. } => true,
                        Kind::Act { acted } => acted.is_some(),
                        Kind::Ask | Kind::Promise { .. } => false,
                    })
                    .map(|(id, _)| *id)
                    .collect();
                for id in ended {
                    if let Some(mut call) = self.calls.remove(&id) {
                        let _ = call.answer.try_send(match call.kind.acted() {
                            Some(acted) => Ok(with(
                                Some(acted),
                                serde_json::json!({ "load_error": failure }),
                            )),
                            None => Err(failure.clone()),
                        });
                    }
                }
                self.flush(&mut outcome, now);
            }
            Event::Message(raw) => self.message(&raw, &mut outcome, now),
            Event::Console(entry) => self.console.record(Logged {
                entry,
                source: Source::Engine,
            }),
            #[cfg(target_os = "windows")]
            Event::Unavailable(_) => {}
            Event::NewWindow(_) => {}
        }
        outcome.changed |= navigating != self.navigating;
        outcome
    }

    fn message(&mut self, raw: &str, outcome: &mut Outcome, now: Instant) {
        let Some(envelope) = Envelope::parse(raw) else {
            log::debug!("preview: unreadable page agent message {raw:.200}");
            return;
        };
        if envelope.nonce != self.nonce {
            log::debug!("preview: dropped a page message without the agent's nonce");
            return;
        }
        match envelope.message {
            Message::Ready { url } => {
                self.url = Some(url);
                if self.doc.as_deref() != Some(envelope.doc.as_str()) {
                    self.doc = Some(envelope.doc.clone());
                    self.replaced(&envelope.doc);
                }
                self.navigating = false;
                self.check_urls();
                self.flush(outcome, now);
            }
            Message::Reply {
                id,
                ok,
                value,
                error,
            } => self.reply(id, ok, value, error),
            Message::Acted { id, value } => {
                if let Some(Call {
                    kind: Kind::Act { acted },
                    ..
                }) = self.calls.get_mut(&id)
                    && let Value::Object(value) = value
                {
                    *acted = Some(value);
                    outcome.timers.push((id, ACTION_LIMIT));
                }
            }
            Message::Input { .. } => outcome.user_acted = true,
            Message::Url { url } => {
                if self.doc.as_deref() == Some(envelope.doc.as_str()) {
                    self.url = Some(url);
                    self.check_urls();
                }
            }
            Message::Console(entry) => self.console.record(Logged {
                entry,
                source: Source::Script,
            }),
        }
    }

    fn replaced(&mut self, doc: &str) {
        let stale: Vec<u64> = self
            .calls
            .iter()
            .filter(|(_, call)| call.sent_to.as_deref().is_some_and(|to| to != doc))
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            let Some(mut call) = self.calls.remove(&id) else {
                continue;
            };
            match &mut call.kind {
                Kind::Wait(wait) => {
                    wait.dom_met = false;
                    call.sent_to = None;
                    self.calls.insert(id, call);
                }
                Kind::Act { acted: Some(_) } | Kind::Arrive { .. } => {
                    call.await_arrival();
                    self.calls.insert(id, call);
                }
                Kind::Ask | Kind::Act { acted: None } | Kind::Promise { .. } => {
                    let _ = call.answer.try_send(Err(NAVIGATED.into()));
                }
            }
        }
    }

    fn reply(&mut self, id: u64, ok: bool, value: Value, error: Option<String>) {
        let Some(mut call) = self.calls.remove(&id) else {
            return;
        };
        let failed = |otherwise: &str| Err(error.unwrap_or_else(|| otherwise.into()));
        match &mut call.kind {
            Kind::Ask | Kind::Promise { .. } => {
                let _ = call.answer.try_send(if ok {
                    Ok(value)
                } else {
                    failed("the page agent failed")
                });
            }
            Kind::Act { .. } | Kind::Arrive { .. } if ok && self.navigating => {
                call.await_arrival();
                self.calls.insert(id, call);
            }
            Kind::Act { acted } | Kind::Arrive { acted } => {
                let acted = acted.take();
                let _ = call.answer.try_send(if ok {
                    Ok(with(acted, value))
                } else {
                    failed("the page agent failed")
                });
            }
            Kind::Wait(_) if !ok => {
                let _ = call.answer.try_send(failed("the wait failed"));
            }
            Kind::Wait(wait) => {
                wait.pending = strings(&value["pending"]);
                wait.dom_met = wait.pending.is_empty();
                let url = self.url.as_deref();
                if wait.unmet(url).is_empty() {
                    let _ = call.answer.try_send(Ok(self.matched()));
                } else if !wait.dom_met || wait.last_look {
                    let _ = call
                        .answer
                        .try_send(Err(wait.timed_out(url, value["text"].as_str())));
                } else {
                    self.calls.insert(id, call);
                }
            }
        }
    }

    fn matched(&self) -> Value {
        serde_json::json!({ "url": self.url })
    }

    fn check_urls(&mut self) {
        let met: Vec<u64> = self
            .calls
            .iter()
            .filter(|(_, call)| {
                call.wait().is_some_and(|wait| {
                    wait.conditions.url_includes.is_some()
                        && (wait.dom_met || !wait.has_dom())
                        && wait.unmet(self.url.as_deref()).is_empty()
                })
            })
            .map(|(id, _)| *id)
            .collect();
        for id in met {
            if let Some(call) = self.calls.remove(&id) {
                let _ = call.answer.try_send(Ok(self.matched()));
            }
        }
    }

    fn no_document(&self, otherwise: &str) -> String {
        self.load_error
            .as_ref()
            .map_or_else(|| otherwise.to_owned(), LoadError::describe)
    }

    fn flush(&mut self, outcome: &mut Outcome, now: Instant) {
        if self.navigating {
            return;
        }
        self.deferred
            .retain(|evaluation| !evaluation.reply.is_closed());
        for evaluation in self.deferred.drain(..) {
            outcome.evaluations.push(Evaluating {
                evaluation,
                doc: self.doc.clone(),
            });
        }
        let waiting: Vec<u64> = self
            .calls
            .iter()
            .filter(|(_, call)| call.sent_to.is_none())
            .map(|(id, _)| *id)
            .collect();
        for id in waiting {
            self.send(id, outcome, now);
        }
    }

    fn send(&mut self, id: u64, outcome: &mut Outcome, now: Instant) {
        let Some(doc) = self.doc.clone() else {
            if let Some(mut call) = self.calls.remove(&id) {
                let _ = call.answer.try_send(match &mut call.kind {
                    Kind::Arrive { acted } => Ok(with(acted.take(), Value::Null)),
                    _ => Err(self.no_document(NO_AGENT)),
                });
            }
            return;
        };
        let Some(call) = self.calls.get_mut(&id) else {
            return;
        };
        let args = match call.wait() {
            Some(wait) if !wait.has_dom() && !wait.last_look => {
                call.sent_to = Some(doc);
                return;
            }
            Some(wait) => {
                let remaining = wait.conditions.deadline.saturating_duration_since(now);
                serde_json::json!({
                    "selector": wait.conditions.selector,
                    "text": wait.conditions.text,
                    "timeoutMs": remaining.as_millis() as u64,
                    "last": wait.last_look,
                })
            }
            None => call.args.clone(),
        };
        call.sent_to = Some(doc);
        outcome.scripts.push(page::call(id, call.method, &args));
    }

    fn register(
        &mut self,
        method: &'static str,
        args: Value,
        answer: Answer,
        kind: Kind,
        now: Instant,
    ) -> (u64, Outcome) {
        self.next_call += 1;
        let id = self.next_call;
        let mut outcome = Outcome::default();
        if self.doc.is_none() && !self.navigating {
            let _ = answer.try_send(Err(self.no_document(NO_PAGE)));
            return (id, outcome);
        }
        self.calls.insert(
            id,
            Call {
                method,
                args,
                sent_to: None,
                answer,
                kind,
            },
        );
        if !self.navigating {
            self.send(id, &mut outcome, now);
        }
        (id, outcome)
    }

    pub(crate) fn call(
        &mut self,
        method: &'static str,
        args: Value,
        answer: Answer,
        now: Instant,
    ) -> (u64, Outcome) {
        self.register(method, args, answer, Kind::Ask, now)
    }

    pub(crate) fn act(
        &mut self,
        method: &'static str,
        args: Value,
        answer: Answer,
        now: Instant,
    ) -> (u64, Outcome) {
        self.register(method, args, answer, Kind::Act { acted: None }, now)
    }

    pub(crate) fn arrive(&mut self, answer: Answer, now: Instant) -> (u64, Outcome) {
        if !self.navigating {
            let known = match &self.load_error {
                Some(error) => Some(Err(error.describe())),
                None if self.doc.is_none() => Some(Ok(with(None, Value::Null))),
                None => None,
            };
            if let Some(known) = known {
                let _ = answer.try_send(known);
                return (0, Outcome::default());
            }
        }
        let kind = Kind::Arrive { acted: None };
        let args = serde_json::json!({ "text": false });
        let (id, mut outcome) = self.register("arrived", args, answer, kind, now);
        outcome.timers.push((id, ARRIVAL_LIMIT));
        (id, outcome)
    }

    pub(crate) fn promise(
        &mut self,
        event: &str,
        doc: Option<&str>,
        timeout: Duration,
        answer: Answer,
        now: Instant,
    ) -> (u64, Outcome) {
        let refusal = match doc {
            None => Some(NO_AGENT_TO_AWAIT),
            Some(_) if self.doc.as_deref() != doc => Some(NAVIGATED),
            Some(_) => None,
        };
        if let Some(refusal) = refusal {
            let _ = answer.try_send(Err(refusal.into()));
            return (0, Outcome::default());
        }
        self.next_call += 1;
        let id = self.next_call;
        self.calls.insert(
            id,
            Call {
                method: "settled",
                args: serde_json::json!({ "event": event }),
                sent_to: None,
                answer,
                kind: Kind::Promise { timeout },
            },
        );
        let mut outcome = Outcome::default();
        self.send(id, &mut outcome, now);
        outcome.timers.push((id, timeout));
        (id, outcome)
    }

    pub(crate) fn wait(
        &mut self,
        conditions: WaitFor,
        answer: Answer,
        now: Instant,
    ) -> (u64, Outcome) {
        let wait = Wait {
            pending: [
                conditions.selector.as_ref().map(|_| "selector".to_owned()),
                conditions.text.as_ref().map(|_| "text".to_owned()),
            ]
            .into_iter()
            .flatten()
            .collect(),
            dom_met: false,
            last_look: false,
            conditions,
        };
        if let Some(error) = &self.load_error
            && self.doc.is_none()
        {
            let _ = answer.try_send(Err(error.describe()));
            return (0, Outcome::default());
        }
        if !wait.has_dom() && wait.unmet(self.url.as_deref()).is_empty() && !self.navigating {
            let _ = answer.try_send(Ok(self.matched()));
            return (0, Outcome::default());
        }
        let timeout = wait.conditions.deadline.saturating_duration_since(now);
        let (id, mut outcome) = self.register("wait", Value::Null, answer, Kind::Wait(wait), now);
        outcome.timers.push((id, timeout));
        (id, outcome)
    }

    pub(crate) fn forget(&mut self, id: u64) {
        self.calls.remove(&id);
    }

    pub(crate) fn expire(&mut self, id: u64, now: Instant) -> Outcome {
        let mut outcome = Outcome::default();
        let Some(mut call) = self.calls.remove(&id) else {
            return outcome;
        };
        let _ = call.answer.try_send(match &mut call.kind {
            Kind::Wait(wait) if !wait.last_look && !self.navigating && self.doc.is_some() => {
                wait.last_look = true;
                call.sent_to = None;
                self.next_call += 1;
                let id = self.next_call;
                self.calls.insert(id, call);
                self.send(id, &mut outcome, now);
                outcome.timers.push((id, LAST_LOOK));
                return outcome;
            }
            Kind::Wait(wait) => Err(wait.timed_out(self.url.as_deref(), None)),
            Kind::Promise { timeout } => Err(format!(
                "preview_evaluate timed out after {} ms: the promise has not settled; \
                 pass a larger timeoutMs",
                timeout.as_millis()
            )),
            Kind::Ask => Err("the page agent did not answer".into()),
            Kind::Act { acted } | Kind::Arrive { acted } => Ok(with(
                acted.take(),
                if self.navigating {
                    serde_json::json!({ "loading": true })
                } else {
                    Value::Null
                },
            )),
        });
        outcome
    }

    pub(crate) fn evaluate(&mut self, evaluation: Evaluation) -> Outcome {
        let mut outcome = Outcome::default();
        if self.navigating {
            self.deferred.push(evaluation);
        } else {
            outcome.evaluations.push(Evaluating {
                evaluation,
                doc: self.doc.clone(),
            });
        }
        outcome
    }

    pub(crate) fn close(&mut self) {
        for (_, call) in self.calls.drain() {
            let _ = call
                .answer
                .try_send(Err("preview browser was closed".into()));
        }
        for evaluation in self.deferred.drain(..) {
            let _ = evaluation
                .reply
                .try_send(Err("preview browser was closed".into()));
        }
    }

    pub(crate) fn console(&self) -> Option<Value> {
        let Console {
            entries,
            warnings,
            errors,
            recent_errors,
        } = &self.console;
        if *entries == 0 {
            return None;
        }
        let mut console = Map::from_iter([("entries".to_owned(), Value::from(*entries))]);
        if *warnings > 0 {
            console.insert("warnings".into(), (*warnings).into());
        }
        if *errors > 0 {
            console.insert("errors".into(), (*errors).into());
            console.insert("recentErrors".into(), serde_json::json!(recent_errors));
        }
        Some(Value::Object(console))
    }
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(any(target_os = "android", test))]
pub(super) fn android_event(kind: i32, url: String, code: i32, message: String) -> Option<Event> {
    match kind {
        0 => Some(Event::Started),
        1 => Some(Event::Finished),
        3..=6 => {
            let domain = match kind {
                3 => "WebView",
                4 => "HTTP",
                5 => "SSL",
                _ => "Android",
            };
            Some(Event::Failed(LoadError {
                url,
                code: format!("{domain} {code}"),
                message,
            }))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at() -> Instant {
        static AT: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *AT.get_or_init(Instant::now)
    }

    fn message(doc: &str, body: Value) -> Event {
        let mut body = body;
        body["n"] = "nonce".into();
        body["doc"] = doc.into();
        Event::Message(body.to_string())
    }

    fn ready(doc: &str, url: &str) -> Event {
        message(doc, json!({"t": "ready", "url": url}))
    }

    fn sent_ids(outcome: &Outcome) -> Vec<u64> {
        outcome
            .scripts
            .iter()
            .map(|script| {
                let rest = script
                    .strip_prefix("globalThis.__tcodePage && globalThis.__tcodePage.call(")
                    .unwrap();
                rest[..rest.find(',').unwrap()].parse().unwrap()
            })
            .collect()
    }

    fn page_on(url: &str) -> PageEvents {
        let mut page = PageEvents::new("nonce".into(), true);
        let _ = page.handle(ready("d1", url), at());
        let _ = page.handle(Event::Finished, at());
        page
    }

    #[test]
    fn loading_controls_are_notified_when_either_ready_or_finished_arrives_first() {
        for [first, second] in [
            [ready("d2", "http://localhost/b"), Event::Finished],
            [Event::Finished, ready("d2", "http://localhost/b")],
        ] {
            let mut page = page_on("http://localhost/a");
            assert!(page.handle(Event::Started, at()).changed);
            assert!(page.navigating());
            assert!(page.handle(first, at()).changed);
            assert!(!page.navigating());
            assert!(!page.handle(second, at()).changed);
            assert!(page.settled());
        }
    }

    #[test]
    fn calls_during_a_navigation_go_to_the_next_document() {
        let mut page = page_on("http://localhost/a");
        let _ = page.navigate(at());
        let (answer, answered) = async_channel::bounded(1);
        let (id, outcome) = page.call("snapshot", json!({}), answer, at());
        assert!(outcome.scripts.is_empty());

        let outcome = page.handle(ready("d2", "http://localhost/b"), at());
        assert_eq!(sent_ids(&outcome), [id]);
        let _ = page.handle(
            message(
                "d2",
                json!({"t": "reply", "id": id, "ok": true, "value": {"title": "B"}}),
            ),
            at(),
        );
        assert_eq!(answered.try_recv().unwrap(), Ok(json!({"title": "B"})));
    }

    #[test]
    fn a_navigation_within_the_document_does_not_hold_back_calls() {
        let mut page = page_on("http://localhost/#/orders");
        for (url, waits) in [
            ("http://localhost#/users", false),
            ("http://localhost/#/orders", true),
        ] {
            let _ = page.navigate_to(url, at());
            let (answer, _answered) = async_channel::bounded(1);
            let (_, outcome) = page.call("snapshot", json!({}), answer, at());
            assert_eq!(outcome.scripts.is_empty(), waits, "{url}");
        }
    }

    #[test]
    fn a_new_document_fails_calls_and_rearms_waits() {
        let mut page = page_on("http://localhost/a");
        let (click, clicked) = async_channel::bounded(1);
        let (_, _) = page.act("click", json!({"ref": "e1"}), click, at());
        let (wait, waited) = async_channel::bounded(1);
        let (wait_id, _) = page.wait(
            WaitFor {
                selector: None,
                text: Some("Saved".into()),
                url_includes: None,
                logical: Box::new(str::to_owned),
                deadline: at() + std::time::Duration::from_secs(30),
            },
            wait,
            at(),
        );

        let _ = page.handle(Event::Started, at());
        let outcome = page.handle(ready("d2", "http://localhost/saved"), at());
        assert_eq!(clicked.try_recv().unwrap(), Err(NAVIGATED.into()));
        assert_eq!(sent_ids(&outcome), [wait_id]);
        let _ = page.handle(
            message(
                "d2",
                json!({"t": "reply", "id": wait_id, "ok": true, "value": {"pending": []}}),
            ),
            at(),
        );
        assert_eq!(
            waited.try_recv().unwrap(),
            Ok(json!({"url": "http://localhost/saved"}))
        );
    }

    #[test]
    fn url_waits_follow_navigations_and_load_errors_end_waits() {
        let mut page = page_on("http://localhost/");
        let (wait, waited) = async_channel::bounded(1);
        let _ = page.wait(
            WaitFor {
                selector: None,
                text: None,
                url_includes: Some("/done".into()),
                logical: Box::new(str::to_owned),
                deadline: at() + std::time::Duration::from_secs(30),
            },
            wait,
            at(),
        );
        let _ = page.handle(
            message("d1", json!({"t": "url", "url": "http://localhost/#step"})),
            at(),
        );
        assert!(waited.try_recv().is_err());
        let _ = page.handle(ready("d2", "http://localhost/done"), at());
        assert_eq!(
            waited.try_recv().unwrap().unwrap()["url"],
            "http://localhost/done"
        );

        let (wait, waited) = async_channel::bounded(1);
        let _ = page.wait(
            WaitFor {
                selector: Some("#never".into()),
                text: None,
                url_includes: None,
                logical: Box::new(str::to_owned),
                deadline: at() + std::time::Duration::from_secs(30),
            },
            wait,
            at(),
        );
        let failure = LoadError {
            url: "https://localhost:8443/".into(),
            code: "NSURLErrorDomain -1202".into(),
            message: "The certificate for this server is invalid.".into(),
        };
        let outcome = page.handle(Event::Failed(failure), at());
        assert!(outcome.changed);
        assert_eq!(
            waited.try_recv().unwrap(),
            Err("navigation to https://localhost:8443/ failed: \
                 The certificate for this server is invalid. (NSURLErrorDomain -1202)"
                .into())
        );
    }

    #[test]
    fn only_the_agent_reports_user_input() {
        let mut page = page_on("http://localhost/");
        let forged = json!({"t": "input", "generation": 1, "n": "guess", "doc": "d1"});
        assert!(
            !page
                .handle(Event::Message(forged.to_string()), at())
                .user_acted
        );
        assert!(
            page.handle(message("d1", json!({"t": "input", "generation": 1})), at())
                .user_acted
        );
    }

    #[test]
    fn the_console_report_counts_every_entry_and_omits_what_is_zero() {
        let mut page = page_on("http://localhost/");
        assert_eq!(page.console(), None);
        let console =
            |level: &str| message("d1", json!({"t": "console", "level": level, "text": "x"}));
        for _ in 0..1000 {
            let _ = page.handle(console("log"), at());
        }
        assert_eq!(page.console(), Some(json!({"entries": 1000})));
        let _ = page.handle(console("error"), at());
        assert_eq!(
            page.console(),
            Some(json!({
                "entries": 1001,
                "errors": 1,
                "recentErrors": [{"level": "error", "text": "x", "source": "script"}],
            }))
        );
    }

    fn reply(doc: &str, id: u64, value: Value) -> Event {
        message(
            doc,
            json!({"t": "reply", "id": id, "ok": true, "value": value}),
        )
    }

    fn clicked_link(
        page: &mut PageEvents,
    ) -> (u64, async_channel::Receiver<Result<Value, String>>) {
        let (answer, answered) = async_channel::bounded(1);
        let (id, _) = page.act("click", json!({"ref": "e1"}), answer, at());
        let acted = json!({"t": "acted", "id": id, "value": {"target": {"role": "link"}}});
        let outcome = page.handle(message("d1", acted), at());
        assert_eq!(outcome.timers, [(id, ACTION_LIMIT)]);
        (id, answered)
    }

    #[test]
    fn an_action_that_navigates_answers_with_where_it_led() {
        let mut page = page_on("http://localhost/a");
        let (id, answered) = clicked_link(&mut page);
        let _ = page.handle(Event::Started, at());
        let _ = page.handle(
            reply(
                "d1",
                id,
                json!({"target": {"role": "link"}, "changed": "nothing"}),
            ),
            at(),
        );
        assert!(answered.try_recv().is_err(), "the page is still on its way");
        let _ = page.handle(ready("d2", "http://localhost/hop"), at());
        let _ = page.handle(Event::Started, at());
        let outcome = page.handle(ready("d3", "http://localhost/b"), at());
        assert_eq!(sent_ids(&outcome), [id]);
        let there = json!({"url": "http://localhost/b", "title": "B", "text": "Welcome"});
        let _ = page.handle(reply("d3", id, there), at());
        assert_eq!(
            answered.try_recv().unwrap(),
            Ok(json!({
                "target": {"role": "link"},
                "url": "http://localhost/b",
                "title": "B",
                "text": "Welcome",
            }))
        );
    }

    #[test]
    fn an_action_is_answered_though_its_navigation_hangs_or_fails() {
        let mut page = page_on("http://localhost/a");
        let (id, answered) = clicked_link(&mut page);
        let _ = page.handle(Event::Started, at());
        let _ = page.expire(id, at());
        assert_eq!(
            answered.try_recv().unwrap(),
            Ok(json!({"target": {"role": "link"}, "loading": true}))
        );

        let mut page = page_on("http://localhost/a");
        let (_, answered) = clicked_link(&mut page);
        let _ = page.handle(Event::Started, at());
        let failure = LoadError {
            url: "http://dead.invalid/".into(),
            code: "DNS".into(),
            message: "no such host".into(),
        };
        let _ = page.handle(Event::Failed(failure.clone()), at());
        let answer = answered.try_recv().unwrap().unwrap();
        assert_eq!(answer["target"], json!({"role": "link"}));
        assert_eq!(answer["load_error"], failure.describe());

        let (arrival, arrived) = async_channel::bounded(1);
        let _ = page.arrive(arrival, at());
        assert_eq!(arrived.try_recv().unwrap(), Err(failure.describe()));
    }

    #[test]
    fn a_wait_that_times_out_shows_the_page_it_was_left_with() {
        let mut page = page_on("http://127.0.0.1:61000/login");
        let (answer, answered) = async_channel::bounded(1);
        let (id, _) = page.wait(
            WaitFor {
                selector: None,
                text: None,
                url_includes: Some("/home".into()),
                logical: Box::new(|url| url.replace("127.0.0.1:61000", "localhost:5173")),
                deadline: at() + Duration::from_secs(1),
            },
            answer,
            at(),
        );
        let outcome = page.expire(id, at());
        let [look] = sent_ids(&outcome)[..] else {
            panic!("the page is asked what it shows");
        };
        let _ = page.handle(
            reply("d1", look, json!({"pending": [], "text": "Wrong password"})),
            at(),
        );
        assert_eq!(
            answered.try_recv().unwrap(),
            Err(
                "preview_wait_for timed out; unmet conditions: urlIncludes\n\
                 url: http://localhost:5173/login\n\
                 page text: Wrong password"
                    .into()
            )
        );
    }

    #[test]
    fn a_promise_is_awaited_in_its_own_document_up_to_the_limit() {
        let mut page = page_on("http://localhost/");
        let limit = Duration::from_millis(1500);
        let promised = |page: &mut PageEvents, doc| {
            let (answer, answered) = async_channel::bounded(1);
            let (id, outcome) = page.promise("settled-1", doc, limit, answer, at());
            (id, outcome, answered)
        };

        let (id, outcome, answered) = promised(&mut page, Some("d1"));
        assert_eq!(
            (sent_ids(&outcome), &outcome.timers[..]),
            (vec![id], &[(id, limit)][..])
        );
        let _ = page.handle(reply("d1", id, json!({"rows": 3})), at());
        assert_eq!(answered.try_recv().unwrap(), Ok(json!({"rows": 3})));

        let (id, _, answered) = promised(&mut page, Some("d1"));
        let _ = page.expire(id, at());
        let error = answered.try_recv().unwrap().unwrap_err();
        assert!(error.contains("timed out after 1500 ms"), "{error}");

        let (_, _, answered) = promised(&mut page, Some("d0"));
        assert_eq!(answered.try_recv().unwrap(), Err(NAVIGATED.into()));
    }

    #[test]
    fn android_failure_survives_error_document_finish() {
        let mut page = page_on("https://example.com/");
        for (kind, code, expected) in [(3, -2, "WebView -2"), (4, 503, "HTTP 503"), (5, 3, "SSL 3")]
        {
            for event in [
                android_event(0, "https://dead.invalid/".into(), 0, String::new()),
                android_event(kind, "https://dead.invalid/".into(), code, "failure".into()),
                android_event(1, "https://dead.invalid/".into(), 0, String::new()),
            ] {
                let _ = page.handle(event.unwrap(), at());
            }
            assert_eq!(
                page.load_error().unwrap().to_json(),
                json!({"url": "https://dead.invalid/", "code": expected, "message": "failure"})
            );
        }
        let _ = page.handle(
            android_event(0, "https://example.com/".into(), 0, String::new()).unwrap(),
            at(),
        );
        assert_eq!(page.load_error(), None);
    }
}
