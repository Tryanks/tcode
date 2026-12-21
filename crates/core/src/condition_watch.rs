use std::path::PathBuf;

use regex::Regex;

use crate::pull_request_watch::PendingWake;

pub const MIN_INTERVAL_SECS: u64 = 5;
pub const DEFAULT_INTERVAL_SECS: u64 = 30;
pub const DEFAULT_MAX_CONSECUTIVE_ERRORS: u32 = 8;
pub const MAX_CAPTURED_OUTPUT_BYTES: usize = 64 * 1024;
pub const MAX_SUMMARY_CHARS: usize = 240;
pub const MAX_WAKE_OUTPUT_CHARS: usize = 2048;

pub const CONDITION_WATCH_PREFIX: &str = "[control] watch ";

crate::serde_types! {
    pub enum ConditionWatchMode @copy @default @eq @schema @snake {
        #[default]
        Poll,
        Exit,
    }

    pub enum ConditionWatchOutcome @copy @eq @schema @snake {
        Matched,
        Failed,
        TimedOut,
    }

    pub struct ConditionMatcher @default @eq @schema {
        ? exit_code: Option<i32>,
        ? stdout_contains: Option<String>,
        ? stderr_contains: Option<String>,
        ? stdout_regex: Option<String>,
        ? stderr_regex: Option<String>,
        ? output_changed: bool,
    }

    pub struct ConditionWatch @eq {
        id: String,
        command: String,
        cwd: PathBuf,
        ? label: Option<String>,
        ? mode: ConditionWatchMode,
        interval_secs: u64,
        until: ConditionMatcher,
        ? fail_when: Option<ConditionMatcher>,
        ? max_attempts: Option<u32>,
        ? timeout_secs: Option<u64>,
        max_consecutive_errors: u32,
        started_at_ms: u64,
        ? deadline_ms: Option<u64>,
        ? attempts: u32,
        ? consecutive_errors: u32,
        ? baseline_output: Option<String>,
        ? last_checked_at_ms: Option<u64>,
        ? last_exit_code: Option<i32>,
        ? last_summary: Option<String>,
        ? paused: bool,
        ? pending_wake: Option<PendingWake>,
    }
}

impl ConditionWatchOutcome {
    pub fn wire_name(self) -> &'static str {
        match self {
            Self::Matched => "matched",
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "matched" => Some(Self::Matched),
            "failed" => Some(Self::Failed),
            "timed_out" => Some(Self::TimedOut),
            _ => None,
        }
    }
}

impl ConditionMatcher {
    pub fn default_success() -> Self {
        Self {
            exit_code: Some(0),
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.exit_code.is_none()
            && self.stdout_contains.is_none()
            && self.stderr_contains.is_none()
            && self.stdout_regex.is_none()
            && self.stderr_regex.is_none()
            && !self.output_changed
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.is_empty() {
            return Err("condition matcher must specify at least one predicate".into());
        }
        if let Some(pattern) = &self.stdout_regex {
            Regex::new(pattern).map_err(|error| format!("invalid stdout_regex: {error}"))?;
        }
        if let Some(pattern) = &self.stderr_regex {
            Regex::new(pattern).map_err(|error| format!("invalid stderr_regex: {error}"))?;
        }
        Ok(())
    }

    pub fn matches(&self, output: &CommandOutput, baseline: Option<&str>) -> bool {
        if self.is_empty() {
            return false;
        }
        if let Some(expected) = self.exit_code
            && output.exit_code != Some(expected)
        {
            return false;
        }
        if let Some(needle) = &self.stdout_contains
            && !output.stdout.contains(needle)
        {
            return false;
        }
        if let Some(needle) = &self.stderr_contains
            && !output.stderr.contains(needle)
        {
            return false;
        }
        if let Some(pattern) = &self.stdout_regex
            && !Regex::new(pattern).is_ok_and(|regex| regex.is_match(&output.stdout))
        {
            return false;
        }
        if let Some(pattern) = &self.stderr_regex
            && !Regex::new(pattern).is_ok_and(|regex| regex.is_match(&output.stderr))
        {
            return false;
        }
        if self.output_changed {
            let Some(baseline) = baseline else {
                return false;
            };
            if output.fingerprint() == baseline {
                return false;
            }
        }
        true
    }
}

impl ConditionWatch {
    pub fn display_label(&self) -> &str {
        self.label
            .as_deref()
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .unwrap_or(&self.command)
    }

    pub fn active(&self) -> bool {
        self.pending_wake.as_ref().is_none_or(|wake| !wake.last)
    }

    pub fn timed_out(&self, now_ms: u64) -> bool {
        self.deadline_ms.is_some_and(|deadline| now_ms >= deadline)
    }

    pub fn is_due(&self, now_ms: u64) -> bool {
        if self.paused || self.pending_wake.is_some() {
            return false;
        }
        if self.attempts == 0 {
            return true;
        }
        match self.mode {
            ConditionWatchMode::Poll => self.last_checked_at_ms.is_none_or(|at| {
                now_ms.saturating_sub(at) >= self.interval_secs.saturating_mul(1000)
            }),
            ConditionWatchMode::Exit => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

impl CommandOutput {
    pub fn fingerprint(&self) -> String {
        let mut hash: u64 = 0xcbf29ce484222325;
        for byte in self
            .stdout
            .as_bytes()
            .iter()
            .chain(std::iter::once(&0))
            .chain(self.stderr.as_bytes().iter())
        {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        format!("{}:{}:{hash:016x}", self.stdout.len(), self.stderr.len())
    }

    pub fn summary(&self) -> String {
        let line = self
            .stdout
            .lines()
            .chain(self.stderr.lines())
            .map(str::trim)
            .find(|line| !line.is_empty());
        match (self.exit_code, line) {
            (Some(code), Some(line)) => {
                truncate_chars(&format!("exit {code}: {line}"), MAX_SUMMARY_CHARS)
            }
            (Some(code), None) => format!("exit {code}"),
            (None, Some(line)) => truncate_chars(line, MAX_SUMMARY_CHARS),
            (None, None) => "no output".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckEvaluation {
    Continue,
    Fire {
        outcome: ConditionWatchOutcome,
        reason: String,
    },
}

pub fn evaluate_attempt(
    watch: &mut ConditionWatch,
    result: Result<CommandOutput, String>,
    now_ms: u64,
) -> CheckEvaluation {
    watch.attempts = watch.attempts.saturating_add(1);
    watch.last_checked_at_ms = Some(now_ms);
    match result {
        Err(error) => {
            watch.consecutive_errors = watch.consecutive_errors.saturating_add(1);
            watch.last_exit_code = None;
            watch.last_summary = Some(truncate_chars(&error, MAX_SUMMARY_CHARS));
            if watch.mode == ConditionWatchMode::Exit
                || watch.consecutive_errors >= watch.max_consecutive_errors
            {
                return CheckEvaluation::Fire {
                    outcome: ConditionWatchOutcome::Failed,
                    reason: format!(
                        "check failed {} times in a row: {error}",
                        watch.consecutive_errors
                    ),
                };
            }
        }
        Ok(output) => {
            watch.consecutive_errors = 0;
            watch.last_exit_code = output.exit_code;
            watch.last_summary = Some(output.summary());
            let baseline = watch.baseline_output.as_deref();
            if watch
                .fail_when
                .as_ref()
                .is_some_and(|matcher| matcher.matches(&output, baseline))
            {
                return CheckEvaluation::Fire {
                    outcome: ConditionWatchOutcome::Failed,
                    reason: format!(
                        "failure condition matched ({})",
                        exit_label(output.exit_code)
                    ),
                };
            }
            if watch.until.matches(&output, baseline) {
                return CheckEvaluation::Fire {
                    outcome: ConditionWatchOutcome::Matched,
                    reason: format!("condition matched ({})", exit_label(output.exit_code)),
                };
            }
            if watch.baseline_output.is_none() {
                watch.baseline_output = Some(output.fingerprint());
            }
            if watch.mode == ConditionWatchMode::Exit {
                return CheckEvaluation::Fire {
                    outcome: ConditionWatchOutcome::Failed,
                    reason: format!(
                        "command ended without matching condition ({})",
                        exit_label(output.exit_code)
                    ),
                };
            }
        }
    }
    if watch.timed_out(now_ms) {
        return CheckEvaluation::Fire {
            outcome: ConditionWatchOutcome::TimedOut,
            reason: "timeout elapsed before condition matched".into(),
        };
    }
    if watch.max_attempts.is_some_and(|max| watch.attempts >= max) {
        return CheckEvaluation::Fire {
            outcome: ConditionWatchOutcome::TimedOut,
            reason: format!("reached max_attempts ({})", watch.attempts),
        };
    }
    CheckEvaluation::Continue
}

pub fn format_wake_message(
    watch: &ConditionWatch,
    outcome: ConditionWatchOutcome,
    reason: &str,
    stdout: Option<&str>,
    stderr: Option<&str>,
    truncated: bool,
) -> String {
    let label = serde_json::to_string(watch.display_label()).unwrap_or_default();
    let mut message = format!(
        "{CONDITION_WATCH_PREFIX}{} ({label}) {}: {reason} (attempt {})",
        watch.id,
        outcome.wire_name(),
        watch.attempts
    );
    if let Some(stdout) = stdout.map(str::trim).filter(|text| !text.is_empty()) {
        message.push_str("\nstdout: ");
        message.push_str(&truncate_chars(stdout, MAX_WAKE_OUTPUT_CHARS));
    }
    if let Some(stderr) = stderr.map(str::trim).filter(|text| !text.is_empty()) {
        message.push_str("\nstderr: ");
        message.push_str(&truncate_chars(stderr, MAX_WAKE_OUTPUT_CHARS));
    }
    if truncated {
        message.push_str("\n(output truncated)");
    }
    message
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConditionWatchNotice {
    pub id: String,
    pub label: String,
    pub outcome: ConditionWatchOutcome,
    pub body: String,
}

pub fn parse_message(text: &str) -> Option<ConditionWatchNotice> {
    let rest = text.strip_prefix(CONDITION_WATCH_PREFIX)?;
    let (id, after_id) = rest.split_once(" (")?;
    if id.is_empty() || id.contains(char::is_whitespace) {
        return None;
    }
    let mut labels = serde_json::Deserializer::from_str(after_id).into_iter::<String>();
    let label = labels.next()?.ok()?;
    let after_label = after_id[labels.byte_offset()..].strip_prefix(") ")?;
    let (outcome_raw, body) = after_label.split_once(": ")?;
    let outcome = ConditionWatchOutcome::parse(outcome_raw)?;
    Some(ConditionWatchNotice {
        id: id.to_owned(),
        label,
        outcome,
        body: body.to_owned(),
    })
}

pub fn valid_request_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-'))
}

pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let kept: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{kept}…")
    } else {
        kept
    }
}

fn exit_label(code: Option<i32>) -> String {
    match code {
        Some(code) => format!("exit code {code}"),
        None => "no exit code".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_watch(until: ConditionMatcher) -> ConditionWatch {
        ConditionWatch {
            id: "w1".into(),
            command: "echo ok".into(),
            cwd: PathBuf::from("/tmp"),
            label: Some("Job \"alpha\") matched: fake".into()),
            mode: ConditionWatchMode::Poll,
            interval_secs: 5,
            until,
            fail_when: None,
            max_attempts: None,
            timeout_secs: None,
            max_consecutive_errors: 3,
            started_at_ms: 0,
            deadline_ms: None,
            attempts: 0,
            consecutive_errors: 0,
            baseline_output: None,
            last_checked_at_ms: None,
            last_exit_code: None,
            last_summary: None,
            paused: false,
            pending_wake: None,
        }
    }

    fn output(code: i32, stdout: &str, stderr: &str) -> CommandOutput {
        CommandOutput {
            exit_code: Some(code),
            stdout: stdout.into(),
            stderr: stderr.into(),
            truncated: false,
        }
    }

    #[test]
    fn output_changed_waits_for_baseline_then_fires_on_change() {
        let mut watch = sample_watch(ConditionMatcher {
            output_changed: true,
            ..Default::default()
        });
        assert_eq!(
            evaluate_attempt(&mut watch, Ok(output(0, "pending", "")), 100),
            CheckEvaluation::Continue
        );
        assert_eq!(
            evaluate_attempt(&mut watch, Ok(output(0, "pending", "")), 6_000),
            CheckEvaluation::Continue
        );
        assert!(matches!(
            evaluate_attempt(&mut watch, Ok(output(0, "done", "")), 12_000),
            CheckEvaluation::Fire {
                outcome: ConditionWatchOutcome::Matched,
                ..
            }
        ));
    }

    #[test]
    fn wake_message_round_trips_labels_with_quotes_and_delimiters() {
        let mut watch = sample_watch(ConditionMatcher::default_success());
        watch.attempts = 2;
        let text = format_wake_message(
            &watch,
            ConditionWatchOutcome::Matched,
            "condition matched (exit code 0)",
            Some("Succeeded"),
            None,
            false,
        );
        let parsed = parse_message(&text).unwrap();
        assert_eq!(parsed.id, "w1");
        assert_eq!(parsed.label, "Job \"alpha\") matched: fake");
        assert_eq!(parsed.outcome, ConditionWatchOutcome::Matched);
        assert!(parsed.body.contains("Succeeded"));
    }

    #[test]
    fn regex_validation_rejects_invalid_patterns() {
        let matcher = ConditionMatcher {
            stdout_regex: Some("[unclosed".into()),
            ..Default::default()
        };
        assert!(matcher.validate().is_err());
    }

    #[test]
    fn consecutive_errors_fire_failed_and_reset_on_command_output() {
        let mut watch = sample_watch(ConditionMatcher::default_success());
        watch.max_consecutive_errors = 2;
        assert_eq!(
            evaluate_attempt(&mut watch, Err("spawn failed".into()), 100),
            CheckEvaluation::Continue
        );
        assert_eq!(watch.consecutive_errors, 1);
        assert_eq!(
            evaluate_attempt(&mut watch, Ok(output(1, "still running", "")), 6_000),
            CheckEvaluation::Continue
        );
        assert_eq!(watch.consecutive_errors, 0);
        assert_eq!(
            evaluate_attempt(&mut watch, Err("spawn failed".into()), 12_000),
            CheckEvaluation::Continue
        );
        assert!(matches!(
            evaluate_attempt(&mut watch, Err("spawn failed".into()), 18_000),
            CheckEvaluation::Fire {
                outcome: ConditionWatchOutcome::Failed,
                ..
            }
        ));
    }

    #[test]
    fn max_attempts_and_deadline_fire_timed_out() {
        let mut watch = sample_watch(ConditionMatcher::default_success());
        watch.max_attempts = Some(2);
        assert_eq!(
            evaluate_attempt(&mut watch, Ok(output(1, "pending", "")), 100),
            CheckEvaluation::Continue
        );
        assert!(matches!(
            evaluate_attempt(&mut watch, Ok(output(1, "pending", "")), 6_000),
            CheckEvaluation::Fire {
                outcome: ConditionWatchOutcome::TimedOut,
                ..
            }
        ));

        let mut timed = sample_watch(ConditionMatcher::default_success());
        timed.deadline_ms = Some(5_000);
        assert!(matches!(
            evaluate_attempt(&mut timed, Ok(output(1, "pending", "")), 5_000),
            CheckEvaluation::Fire {
                outcome: ConditionWatchOutcome::TimedOut,
                ..
            }
        ));
    }
}
