use crate::ui_prelude::*;
use agent::{
    FileChangeKind, ModelSpec, OptionDescriptor, ProviderCommand, ProviderCommandKind,
    UserInputQuestion,
};
use chrono::{DateTime, Local, LocalResult, NaiveTime, TimeZone as _};

use crate::composer_trigger::ComposerTrigger;
use tcode_core::fuzzy::fuzzy_score;

pub(super) enum SlashIntent {
    Model,
    Compact,
    Goal(GoalIntent),
    SideQuestion(Option<String>),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum GoalIntent {
    Set(String),
    Clear,
    Pause,
    Resume,
    Edit,
}

pub(super) fn goal_offered(state: &crate::store::ComposerState) -> Option<agent::GoalControl> {
    let control = state.goal_control?;
    (!state.conversation_read_only && (control.live || !state.turn_running && !state.stopping))
        .then_some(control)
}

pub(super) fn parse_goal(text: &str, control: agent::GoalControl) -> Option<GoalIntent> {
    let rest = text.trim().strip_prefix("/goal")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    Some(match rest.trim() {
        "" | "edit" => GoalIntent::Edit,
        "clear" => GoalIntent::Clear,
        "pause" if control.pause => GoalIntent::Pause,
        "resume" if control.pause => GoalIntent::Resume,
        objective => GoalIntent::Set(objective.to_owned()),
    })
}

pub(super) fn side_questions_offered(state: &crate::store::ComposerState) -> bool {
    !state.conversation_read_only && state.side_questions
}

pub(super) fn parse_side_question(text: &str) -> Option<Option<String>> {
    let rest = text.trim().strip_prefix("/btw")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let question = rest.trim();
    Some((!question.is_empty()).then(|| question.to_owned()))
}

pub(super) fn compact_offered(state: &crate::store::ComposerState) -> bool {
    !state.conversation_read_only
        && !state.turn_running
        && !state.stopping
        && state.manual_compaction
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LaterError {
    MissingTime,
    MissingMessage,
    InvalidTime,
    SkippedTime { hour: u32, minute: u32 },
}

pub(super) fn parse_later(
    text: &str,
    now: DateTime<Local>,
) -> Option<Result<(u64, String), LaterError>> {
    let text = text.trim();
    let rest = text.strip_prefix("/later")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim_start();
    if rest.is_empty() {
        return Some(Err(LaterError::MissingTime));
    }
    let split = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let time_spec = &rest[..split];
    let message = rest[split..].trim();
    if message.is_empty() {
        return Some(Err(LaterError::MissingMessage));
    }

    let delay = if let Some((hour, minute)) = parse_wall_clock(time_spec) {
        next_wall_clock(now, hour, minute).map(|at| at - now)
    } else {
        parse_relative(time_spec)
            .filter(|duration| now.checked_add_signed(*duration).is_some())
            .ok_or(LaterError::InvalidTime)
    };
    Some(delay.and_then(|delay| {
        u64::try_from(delay.num_seconds())
            .map(|secs| (secs, message.to_string()))
            .map_err(|_| LaterError::InvalidTime)
    }))
}

pub(super) fn parse_wall_clock(spec: &str) -> Option<(u32, u32)> {
    let (hour, minute) = spec.split_once(':')?;
    if hour.is_empty()
        || hour.len() > 2
        || minute.len() != 2
        || !hour.bytes().all(|byte| byte.is_ascii_digit())
        || !minute.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let hour = hour.parse().ok()?;
    let minute = minute.parse().ok()?;
    (hour < 24 && minute < 60).then_some((hour, minute))
}

fn next_wall_clock(
    now: DateTime<Local>,
    hour: u32,
    minute: u32,
) -> Result<DateTime<Local>, LaterError> {
    let time = NaiveTime::from_hms_opt(hour, minute, 0).ok_or(LaterError::InvalidTime)?;
    let today = now.date_naive();
    for date in [Some(today), today.succ_opt()].into_iter().flatten() {
        let wall_clock = date.and_time(time);
        match Local.from_local_datetime(&wall_clock) {
            LocalResult::Single(at) if at > now => return Ok(at),
            LocalResult::Ambiguous(first, second) => {
                if let Some(at) = [first, second].into_iter().filter(|at| *at > now).min() {
                    return Ok(at);
                }
            }
            LocalResult::None if wall_clock > now.naive_local() => {
                return Err(LaterError::SkippedTime { hour, minute });
            }
            _ => {}
        }
    }
    Err(LaterError::InvalidTime)
}

pub(super) fn parse_relative(spec: &str) -> Option<chrono::Duration> {
    let (digits, unit_seconds) = if let Some(digits) = spec.strip_suffix("min") {
        (digits, 60_i64)
    } else if let Some(digits) = spec.strip_suffix('s') {
        (digits, 1_i64)
    } else {
        (spec.strip_suffix('h')?, 3_600_i64)
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let count: i64 = digits.parse().ok()?;
    if count < 1 {
        return None;
    }
    count
        .checked_mul(unit_seconds)
        .and_then(chrono::Duration::try_seconds)
}

pub(super) fn slash_command(
    text: &str,
    compact_offered: bool,
    goal_offered: Option<agent::GoalControl>,
    side_questions_offered: bool,
) -> Option<SlashIntent> {
    match text.trim() {
        "/model" => Some(SlashIntent::Model),
        "/compact" if compact_offered => Some(SlashIntent::Compact),
        text => goal_offered
            .and_then(|control| parse_goal(text, control))
            .map(SlashIntent::Goal)
            .or_else(|| {
                side_questions_offered
                    .then(|| parse_side_question(text))
                    .flatten()
                    .map(SlashIntent::SideQuestion)
            }),
    }
}

pub(crate) type ComposerDestination = String;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum MenuIcon {
    Mention(tcode_core::mention::MentionRef),
    Command,
    Skill,
    Fold,
}

#[derive(Clone, PartialEq)]
pub(super) enum MenuAccept {
    InsertMention {
        target: tcode_core::mention::MentionRef,
        label: String,
    },
    InsertSkill(String),
    InsertCommand(String),
    InsertLater,
    InsertGoal,
    InsertSideQuestion,
    OpenModelPicker,
    ShowSettled,
}

#[derive(Clone, PartialEq)]
pub(super) struct MenuRow {
    pub(super) primary: String,
    pub(super) secondary: String,
    pub(super) machine: Option<String>,
    pub(super) icon: MenuIcon,
    pub(super) accept: MenuAccept,
    pub(super) group: Option<&'static str>,
}

pub(super) fn filter_provider_commands<'a>(
    commands: &'a [ProviderCommand],
    kind: ProviderCommandKind,
    trigger: &ComposerTrigger,
) -> Vec<&'a ProviderCommand> {
    let query = &trigger.query;
    let mut matched: Vec<(i32, usize, &ProviderCommand)> = commands
        .iter()
        .enumerate()
        .filter(|(_, command)| command.kind == kind && (trigger.range.start == 0 || command.inline))
        .filter_map(|(index, command)| {
            fuzzy_score(query, &command.name).map(|score| (score, index, command))
        })
        .collect();
    if !query.is_empty() {
        matched.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    }
    matched.into_iter().map(|(_, _, command)| command).collect()
}

#[derive(Clone, Default)]
pub(crate) struct OptionStates {
    running: Vec<agent::OptionSelection>,
    requested: Vec<agent::OptionSelection>,
    unconfirmed: Vec<String>,
    harness: &'static str,
}

impl OptionStates {
    pub(crate) fn of(state: &crate::store::ComposerState) -> Self {
        Self {
            running: state.active_option_selections.clone(),
            requested: state.requested_option_selections.clone(),
            unconfirmed: state.unconfirmed_options.clone(),
            harness: state
                .provider
                .map_or("", |provider| provider.display_name()),
        }
    }

    fn find<'a>(
        selections: &'a [agent::OptionSelection],
        id: &str,
    ) -> Option<&'a serde_json::Value> {
        selections
            .iter()
            .find(|selection| selection.id == id)
            .map(|selection| &selection.value)
    }

    pub(crate) fn running(&self, id: &str) -> Option<&serde_json::Value> {
        Self::find(&self.running, id)
    }

    pub(crate) fn pending(&self, id: &str) -> Option<&serde_json::Value> {
        Self::find(&self.requested, id).filter(|value| Some(*value) != self.running(id))
    }

    pub(crate) fn unconfirmed(&self, id: &str) -> bool {
        self.unconfirmed.iter().any(|option| option == id)
    }

    pub(crate) fn shown(&self, id: &str) -> Option<&serde_json::Value> {
        self.pending(id).or_else(|| self.running(id))
    }

    pub(crate) fn shown_str(&self, id: &str) -> Option<&str> {
        self.shown(id).and_then(serde_json::Value::as_str)
    }

    pub(crate) fn shown_selections(
        &self,
        descriptors: &[OptionDescriptor],
    ) -> Vec<agent::OptionSelection> {
        descriptors
            .iter()
            .filter_map(|descriptor| {
                let id = descriptor.id();
                Some(agent::OptionSelection {
                    id: id.to_owned(),
                    value: self.shown(id)?.clone(),
                })
            })
            .collect()
    }

    pub(crate) fn any_pending(&self, descriptors: &[OptionDescriptor]) -> bool {
        descriptors
            .iter()
            .any(|descriptor| self.pending(descriptor.id()).is_some())
    }

    pub(crate) fn unconfirmed_note(&self, id: &str) -> Option<std::borrow::Cow<'static, str>> {
        self.unconfirmed(id).then(|| match self.running(id) {
            Some(_) => tr!("composer.option_sent", harness = self.harness),
            None => tr!("composer.option_unknown", harness = self.harness),
        })
    }
}

pub(super) fn select_value_label(options: &[agent::SelectOption], value: &str) -> String {
    options
        .iter()
        .find(|option| option.value == value)
        .map_or_else(|| value.to_owned(), |option| option.label.clone())
}

pub(super) fn traits_chip_label(spec: &ModelSpec, states: &OptionStates) -> Option<String> {
    if spec.options.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    for descriptor in &spec.options {
        match descriptor {
            OptionDescriptor::Select {
                id, label, options, ..
            } => {
                let part = states
                    .shown_str(id)
                    .map(|value| select_value_label(options, value))
                    .unwrap_or_else(|| label.clone());
                parts.push(part);
            }
            OptionDescriptor::Boolean {
                id, label, role, ..
            } => {
                let Some(on) = states.shown(id).and_then(serde_json::Value::as_bool) else {
                    parts.push(label.clone());
                    continue;
                };
                if *role == agent::OptionRole::Speed {
                    parts.push(tr_s!(if on {
                        "composer.trait_fast"
                    } else {
                        "composer.trait_normal"
                    }));
                } else {
                    let state = tr!(if on { "composer.on" } else { "composer.off" });
                    parts.push(format!("{label} {state}"));
                }
            }
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
}

pub(crate) fn user_input_answered(
    question: &UserInputQuestion,
    selections: &std::collections::HashMap<String, Vec<String>>,
) -> bool {
    selections
        .get(&question.id)
        .is_some_and(|selected| question.optional || !selected.is_empty())
}

pub(crate) fn user_input_all_answered(
    questions: &[UserInputQuestion],
    selections: &std::collections::HashMap<String, Vec<String>>,
) -> bool {
    questions
        .iter()
        .all(|question| user_input_answered(question, selections))
}

pub(crate) fn next_unanswered_question(
    questions: &[UserInputQuestion],
    selections: &std::collections::HashMap<String, Vec<String>>,
    from: usize,
) -> Option<usize> {
    let total = questions.len();
    if total == 0 {
        return None;
    }
    (1..=total)
        .map(|step| (from + step) % total)
        .find(|&i| !user_input_answered(&questions[i], selections))
}

pub(crate) fn assemble_user_input_answers(
    questions: &[UserInputQuestion],
    selections: &std::collections::HashMap<String, Vec<String>>,
) -> serde_json::Map<String, serde_json::Value> {
    let mut map = serde_json::Map::new();
    for question in questions {
        let selected = selections.get(&question.id).cloned().unwrap_or_default();
        let value = if question.multi_select {
            serde_json::Value::Array(
                selected
                    .into_iter()
                    .map(serde_json::Value::String)
                    .collect(),
            )
        } else {
            serde_json::Value::String(selected.into_iter().next().unwrap_or_default())
        };
        map.insert(question.id.clone(), value);
    }
    map
}

pub(crate) fn toggle_user_input_option(
    selections: &mut std::collections::HashMap<String, Vec<String>>,
    question: &UserInputQuestion,
    label: String,
) {
    let entry = selections.entry(question.id.clone()).or_default();
    if question.multi_select {
        if let Some(pos) = entry.iter().position(|l| l == &label) {
            entry.remove(pos);
        } else {
            entry.push(label);
        }
    } else {
        *entry = vec![label];
    }
}

pub(crate) fn record_typed_user_input(
    selections: &mut std::collections::HashMap<String, Vec<String>>,
    question: &UserInputQuestion,
    text: String,
) {
    let entry = selections.entry(question.id.clone()).or_default();
    if question.multi_select {
        entry.push(text);
    } else {
        *entry = vec![text];
    }
}

pub(crate) fn submit_typed_user_input(
    selections: &mut std::collections::HashMap<String, Vec<String>>,
    question: &UserInputQuestion,
    text: &str,
) -> bool {
    let text = text.trim();
    if !text.is_empty() {
        record_typed_user_input(selections, question, text.to_owned());
    } else if question.optional {
        selections.insert(question.id.clone(), Vec::new());
    } else {
        return false;
    }
    true
}

pub(crate) fn question_prefill(questions: &[UserInputQuestion], index: usize) -> &str {
    questions
        .get(index)
        .and_then(|question| question.prefill.as_deref())
        .unwrap_or_default()
}

pub(crate) enum UserInputStep {
    Send(serde_json::Map<String, serde_json::Value>),
    Question(usize),
}

pub(crate) fn user_input_step(
    questions: &[UserInputQuestion],
    selections: &std::collections::HashMap<String, Vec<String>>,
    at: usize,
) -> Option<UserInputStep> {
    if user_input_all_answered(questions, selections) {
        Some(UserInputStep::Send(assemble_user_input_answers(
            questions, selections,
        )))
    } else {
        next_unanswered_question(questions, selections, at).map(UserInputStep::Question)
    }
}

pub(super) fn current_model_name(catalog: &[ModelSpec], model: Option<&str>) -> String {
    match model {
        Some(id) => catalog
            .iter()
            .find(|m| m.id == id)
            .map(|m| m.display_name.clone())
            .unwrap_or_else(|| id.to_string()),
        None => tr_s!("composer.default_model"),
    }
}

pub(super) fn current_model_name_resolved(
    resolved: &[tcode_core::provider_models::ResolvedModel],
    catalog: &[ModelSpec],
    model: Option<&str>,
) -> String {
    let Some(id) = model else {
        return tr_s!("composer.default_model");
    };
    resolved
        .iter()
        .find(|m| m.id == id)
        .map(|m| m.name.clone())
        .unwrap_or_else(|| current_model_name(catalog, Some(id)))
}

pub(super) fn file_change_kind_label(kind: FileChangeKind) -> std::borrow::Cow<'static, str> {
    match kind {
        FileChangeKind::Create => tr!("diff.created"),
        FileChangeKind::Modify => tr!("diff.modified"),
        FileChangeKind::Delete => tr!("diff.deleted"),
        FileChangeKind::Rename => tr!("diff.renamed"),
        FileChangeKind::Changed => tr!("diff.changed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Timelike as _;

    fn local_time(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(year, month, day, hour, minute, 0)
            .single()
            .unwrap()
    }

    fn parsed_later(text: &str, now: DateTime<Local>) -> (DateTime<Local>, String) {
        let (delay, message) = parse_later(text, now).unwrap().unwrap();
        (now + chrono::Duration::seconds(delay as i64), message)
    }

    #[test]
    fn later_parses_schedules_and_rejects_invalid_or_overflowing_input() {
        let now = local_time(2026, 8, 8, 12, 0);
        let (later_today, message) = parsed_later("/later 23:59 continue here", now);
        assert_eq!(later_today.date_naive(), now.date_naive());
        assert_eq!((later_today.hour(), later_today.minute()), (23, 59));
        assert_eq!(message, "continue here");

        let (tomorrow, message) = parsed_later("/later 5:10 first line\nsecond line", now);
        assert_eq!(tomorrow.date_naive(), now.date_naive().succ_opt().unwrap());
        assert_eq!((tomorrow.hour(), tomorrow.minute()), (5, 10));
        assert_eq!(message, "first line\nsecond line");
        let (same_time_tomorrow, _) = parsed_later("/later 12:00 next day", now);
        assert_eq!(
            same_time_tomorrow.date_naive(),
            now.date_naive().succ_opt().unwrap()
        );

        for (command, seconds, message) in [
            ("/later 5min multi word", 300, "multi word"),
            ("/later 30s soon", 30, "soon"),
            ("/later 2h much later", 7_200, "much later"),
        ] {
            let (fire_at, parsed_message) = parsed_later(command, now);
            assert_eq!((fire_at - now).num_seconds(), seconds);
            assert_eq!(parsed_message, message);
        }
        for (command, error) in [
            ("/later", LaterError::MissingTime),
            ("/later 5min", LaterError::MissingMessage),
            ("/later 25:00 x", LaterError::InvalidTime),
            ("/later 5:99 x", LaterError::InvalidTime),
            ("/later abc x", LaterError::InvalidTime),
            ("/later 0s x", LaterError::InvalidTime),
            ("/later -1h x", LaterError::InvalidTime),
            ("/later 9223372036854775s x", LaterError::InvalidTime),
            ("/later 9223372036854775807s x", LaterError::InvalidTime),
            ("/later 9223372036854775807h x", LaterError::InvalidTime),
            ("/later 999999999999999999999min x", LaterError::InvalidTime),
        ] {
            assert_eq!(parse_later(command, now), Some(Err(error)), "{command}");
        }
        assert_eq!(parse_later("/laters 5min x", now), None);
    }

    #[test]
    fn goal_subcommands_follow_what_the_harness_can_do() {
        let [claude, codex] = [agent::ProviderKind::ClaudeCode, agent::ProviderKind::Codex]
            .map(|provider| provider.caps().goals.unwrap());
        let goal = |text, control| parse_goal(text, control);
        assert_eq!(
            goal("/goal  ship the strip ", codex),
            Some(GoalIntent::Set("ship the strip".into()))
        );
        assert_eq!(goal("/goal clear", claude), Some(GoalIntent::Clear));
        assert_eq!(goal("/goal", claude), Some(GoalIntent::Edit));
        assert_eq!(goal("/goal pause", codex), Some(GoalIntent::Pause));
        assert_eq!(goal("/goal resume", codex), Some(GoalIntent::Resume));
        assert_eq!(
            goal("/goal pause", claude),
            Some(GoalIntent::Set("pause".into()))
        );
        assert_eq!(goal("/goals", codex), None);
        assert_eq!(goal("ship /goal", codex), None);
    }

    #[test]
    fn user_input_answers_assemble_one_string_or_a_list_per_question() {
        let q = |id: &str, multi_select| UserInputQuestion {
            id: id.into(),
            header: id.into(),
            question: id.into(),
            options: ["A", "B"]
                .map(|l| agent::UserInputOption {
                    label: l.into(),
                    description: String::new(),
                })
                .to_vec(),
            multi_select,
            prefill: None,
            optional: false,
        };
        let questions = vec![q("q1", false), q("q2", true)];
        let selections = std::collections::HashMap::from([
            ("q1".to_string(), vec!["A".to_string()]),
            ("q2".to_string(), vec!["X".to_string(), "Y".to_string()]),
        ]);

        let answers = assemble_user_input_answers(&questions, &selections);
        assert_eq!(answers["q1"], serde_json::json!("A"));
        assert_eq!(answers["q2"], serde_json::json!(["X", "Y"]));

        let answers = assemble_user_input_answers(&questions, &std::collections::HashMap::new());
        assert_eq!(answers["q1"], serde_json::json!(""));
        assert_eq!(answers["q2"], serde_json::json!([]));
    }
}
