use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::backend::{RootInfo, RootObservation};
use crate::outline::{
    MAX_MODEL_BYTES, PAGE_BYTES, PREVIEW_BYTES, UiNode, assign_refs, assign_refs_from_previous,
    canonical_role, safe_prefix,
};

pub const OBSERVATION_CAPACITY: usize = 8;
pub const OUTPUT_CAPACITY: usize = 32;

const RECENT_ACTION_CAPACITY: usize = 8;
const CANDIDATE_TARGET_CAPACITY: usize = 64;
const DELTA_ENTRY_CAPACITY: usize = 16;
const DISPLAY_LABEL_MAX_CHARS: usize = 160;
const DISPLAY_LABEL_MAX_BYTES: usize = 200;

#[derive(Debug)]
pub struct Observation {
    pub state_id: String,
    pub root: RootInfo,
    pub tree: UiNode,
    pub window_only: bool,
    pub harness_annotation: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StableLabel {
    key: String,
    display: String,
}

#[derive(Debug, Default)]
struct HarnessHistory {
    observation_sequence: u64,
    initial_labels: Option<Vec<StableLabel>>,
    last_read: Option<Arc<Observation>>,
    recent_actions: VecDeque<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    Evicted(String),
    NeverIssued {
        state_id: String,
        newest: Option<String>,
    },
    UnknownElement(String),
    UnknownOutput(String),
    OutputOwnerMismatch {
        output_ref: String,
        expected: String,
        actual: Option<String>,
    },
    InvalidOffset(usize),
}

impl fmt::Display for StateError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Evicted(state_id) => write!(
                formatter,
                "state {state_id} was evicted from the observation cache; call observe_ui again"
            ),
            Self::NeverIssued {
                state_id,
                newest: Some(newest),
            } => write!(
                formatter,
                "state {state_id} was never issued by this server; the newest state is {newest}"
            ),
            Self::NeverIssued {
                state_id,
                newest: None,
            } => write!(
                formatter,
                "state {state_id} was never issued by this server, which has issued none yet; call observe_ui first"
            ),
            Self::UnknownElement(ref_id) => write!(
                formatter,
                "element ref {ref_id} is not owned by this state; call observe_ui again if the UI changed"
            ),
            Self::UnknownOutput(output_ref) => write!(
                formatter,
                "output continuation {output_ref} was evicted or does not exist; rerun the originating tool"
            ),
            Self::OutputOwnerMismatch {
                output_ref,
                expected,
                actual,
            } => write!(
                formatter,
                "output continuation {output_ref} belongs to state {}, not {expected}",
                actual.as_deref().unwrap_or("<none>")
            ),
            Self::InvalidOffset(offset) => write!(
                formatter,
                "byte offset {offset} is outside the text or splits a UTF-8 character"
            ),
        }
    }
}

impl std::error::Error for StateError {}

#[derive(Debug, Clone)]
struct OutputEntry {
    owner_state: Option<String>,
    text: Arc<str>,
    initial_offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputPage {
    pub output_ref: String,
    pub owner_state: Option<String>,
    pub text: String,
    pub offset: usize,
    pub next_offset: usize,
    pub total_bytes: usize,
    pub eof: bool,
}

static NEXT_STATE: AtomicU64 = AtomicU64::new(1);
static NEXT_OUTPUT: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Default)]
pub struct StateStore {
    observations: HashMap<String, Arc<Observation>>,
    observation_lru: VecDeque<String>,
    issued: Vec<String>,
    harness_histories: HashMap<String, HarnessHistory>,
    outputs: HashMap<String, OutputEntry>,
    output_lru: VecDeque<String>,
}

impl StateStore {
    pub fn last_read(&self, root: &RootInfo) -> Option<Arc<Observation>> {
        self.harness_histories
            .get(&root.identity())?
            .last_read
            .clone()
    }

    pub fn insert_observation(&mut self, observed: RootObservation) -> Arc<Observation> {
        let RootObservation {
            root,
            mut tree,
            window_only,
            ..
        } = observed;
        let identity = root.identity();
        if let Some(previous) = self.last_read(&root) {
            assign_refs_from_previous(&previous.tree, &mut tree);
        } else {
            assign_refs(&mut tree);
        }

        let harness_annotation = self.record_harness_observation(&root, &tree, window_only);

        let state_id = format!("S{}", NEXT_STATE.fetch_add(1, Ordering::Relaxed));
        let observation = Arc::new(Observation {
            state_id: state_id.clone(),
            root,
            tree,
            window_only,
            harness_annotation,
        });
        if !window_only {
            self.harness_histories
                .entry(identity)
                .or_default()
                .last_read = Some(Arc::clone(&observation));
        }
        self.issued.push(state_id.clone());
        self.observations
            .insert(state_id.clone(), Arc::clone(&observation));
        touch(&mut self.observation_lru, &state_id);
        while self.observations.len() > OBSERVATION_CAPACITY {
            if let Some(evicted) = self.observation_lru.pop_front()
                && let Some(observation) = self.observations.remove(&evicted)
            {
                self.drop_harness_history_if_root_evicted(&observation.root.identity());
            }
        }
        observation
    }

    pub fn record_actions(
        &mut self,
        root: &RootInfo,
        descriptions: impl IntoIterator<Item = String>,
    ) {
        let history = self.harness_histories.entry(root.identity()).or_default();
        for description in descriptions {
            history.recent_actions.push_back(description);
            while history.recent_actions.len() > RECENT_ACTION_CAPACITY {
                history.recent_actions.pop_front();
            }
        }
    }

    fn record_harness_observation(
        &mut self,
        root: &RootInfo,
        tree: &UiNode,
        window_only: bool,
    ) -> String {
        let current_labels = (!window_only).then(|| stable_labels(tree));
        let candidate_targets = candidate_target_lines(tree);
        let history = self.harness_histories.entry(root.identity()).or_default();
        history.observation_sequence = history.observation_sequence.saturating_add(1);
        if history.initial_labels.is_none() {
            history.initial_labels.clone_from(&current_labels);
        }
        let previous_labels = history
            .last_read
            .as_ref()
            .map(|observation| stable_labels(&observation.tree));
        harness_annotation(
            root,
            history.observation_sequence,
            history.initial_labels.as_deref(),
            previous_labels.as_deref(),
            &history.recent_actions,
            &candidate_targets,
            current_labels.as_deref(),
        )
    }

    fn drop_harness_history_if_root_evicted(&mut self, identity: &str) {
        let root_remains = self
            .observations
            .values()
            .any(|observation| observation.root.identity() == identity);
        if !root_remains {
            self.harness_histories.remove(identity);
        }
    }

    pub fn get(&mut self, state_id: &str) -> Result<Arc<Observation>, StateError> {
        let observation = self.observations.get(state_id).cloned().ok_or_else(|| {
            if self.issued.iter().any(|issued| issued == state_id) {
                StateError::Evicted(state_id.to_string())
            } else {
                StateError::NeverIssued {
                    state_id: state_id.to_string(),
                    newest: self.issued.last().cloned(),
                }
            }
        })?;
        touch(&mut self.observation_lru, state_id);
        Ok(observation)
    }

    pub fn register_output(
        &mut self,
        owner_state: Option<&str>,
        text: impl Into<Arc<str>>,
        initial_offset: usize,
    ) -> String {
        let output_ref = format!("@o{}", NEXT_OUTPUT.fetch_add(1, Ordering::Relaxed));
        self.outputs.insert(
            output_ref.clone(),
            OutputEntry {
                owner_state: owner_state.map(str::to_owned),
                text: text.into(),
                initial_offset,
            },
        );
        touch(&mut self.output_lru, &output_ref);
        while self.outputs.len() > OUTPUT_CAPACITY {
            if let Some(evicted) = self.output_lru.pop_front() {
                self.outputs.remove(&evicted);
            }
        }
        output_ref
    }

    pub fn bound_model_text(&mut self, owner_state: Option<&str>, text: String) -> String {
        if text.len() <= MAX_MODEL_BYTES {
            return text;
        }
        let (preview, offset) = safe_prefix(&text, PREVIEW_BYTES);
        let preview = preview.to_string();
        let output_ref = self.register_output(owner_state, Arc::<str>::from(text), offset);
        format!(
            "{preview}\n\n[output truncated: use read_text with ref {output_ref} and offset {offset}]"
        )
    }

    pub fn read_output(
        &mut self,
        output_ref: &str,
        state_id: Option<&str>,
        offset: Option<usize>,
    ) -> Result<OutputPage, StateError> {
        let entry = self
            .outputs
            .get(output_ref)
            .cloned()
            .ok_or_else(|| StateError::UnknownOutput(output_ref.to_string()))?;
        if let Some(expected) = state_id
            && entry.owner_state.as_deref() != Some(expected)
        {
            return Err(StateError::OutputOwnerMismatch {
                output_ref: output_ref.to_string(),
                expected: expected.to_string(),
                actual: entry.owner_state,
            });
        }
        touch(&mut self.output_lru, output_ref);
        page(
            output_ref,
            entry.owner_state,
            &entry.text,
            offset.unwrap_or(entry.initial_offset),
        )
    }

    pub fn page_element_text(
        &mut self,
        state_id: &str,
        ref_id: &str,
        offset: usize,
    ) -> Result<OutputPage, StateError> {
        let observation = self.get(state_id)?;
        let node = observation
            .tree
            .find(ref_id)
            .ok_or_else(|| StateError::UnknownElement(ref_id.to_string()))?;
        let text: Arc<str> = Arc::from(node.text());
        if text.len().saturating_sub(offset) > PAGE_BYTES {
            let output_ref = self.register_output(Some(state_id), Arc::clone(&text), offset);
            self.read_output(&output_ref, Some(state_id), Some(offset))
        } else {
            page(ref_id, Some(state_id.to_string()), &text, offset)
        }
    }
}

pub(crate) fn harness_action_description(
    action_name: &str,
    target_ref: Option<&str>,
    tree: &UiNode,
) -> String {
    let mut description = action_name.to_string();
    if let Some(ref_id) = target_ref {
        description.push(' ');
        description.push_str(&truncate_plain(ref_id, 32));
        if let Some(node) = tree.find(ref_id)
            && let Some(label) = candidate_label(node)
        {
            description.push_str(" \"");
            description.push_str(&display_label(&label));
            description.push('"');
        }
    }
    description
}

fn harness_annotation(
    root: &RootInfo,
    observation_sequence: u64,
    initial_labels: Option<&[StableLabel]>,
    previous_labels: Option<&[StableLabel]>,
    recent_actions: &VecDeque<String>,
    candidate_targets: &[String],
    current_labels: Option<&[StableLabel]>,
) -> String {
    let mut lines = vec![
        "<computer_use_harness>".to_string(),
        format!("observation_sequence: {observation_sequence}"),
        format!("root: pid={} window_id={}", root.pid, root.window_id),
        "<recent_actions>".to_string(),
    ];
    if recent_actions.is_empty() {
        lines.push("none".to_string());
    } else {
        lines.extend(recent_actions.iter().map(|action| format!("- {action}")));
    }
    lines.push("</recent_actions>".to_string());
    lines.push("<candidate_targets>".to_string());
    if candidate_targets.is_empty() {
        lines.push("none".to_string());
    } else {
        lines.extend(candidate_targets.iter().cloned());
    }
    lines.push("</candidate_targets>".to_string());
    lines.push("<state_delta since=\"previous\">".to_string());
    lines.extend(harness_delta_lines(current_labels, previous_labels));
    lines.push("</state_delta>".to_string());
    lines.push("<state_delta since=\"initial\">".to_string());
    lines.extend(harness_delta_lines(current_labels, initial_labels));
    lines.push("</state_delta>".to_string());
    lines.push("</computer_use_harness>".to_string());
    lines.join("\n")
}

pub(crate) fn harness_beside(outline: &str, annotation: &str) -> String {
    let parts = annotation
        .split_once("<candidate_targets>\n")
        .and_then(|(before, rest)| {
            let (targets, after) = rest.split_once("</candidate_targets>\n")?;
            Some((before, targets, after))
        });
    let Some((before, targets, after)) = parts else {
        return annotation.to_owned();
    };
    let shown: HashSet<&str> = outline
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    let repeated = targets
        .lines()
        .filter_map(|line| line.strip_prefix("- @e"))
        .filter_map(|line| line.split(' ').next())
        .all(|number| shown.contains(format!("@e{number}").as_str()));
    if repeated && !targets.contains("- ... ") {
        format!("{before}{after}")
    } else {
        annotation.to_owned()
    }
}

fn stable_labels(root: &UiNode) -> Vec<StableLabel> {
    fn visit(node: &UiNode, seen: &mut HashSet<String>, labels: &mut Vec<StableLabel>) {
        if let Some(display) = stable_label(node) {
            let key = display.to_lowercase();
            if seen.insert(key.clone()) {
                labels.push(StableLabel { key, display });
            }
        }
        for child in &node.children {
            visit(child, seen, labels);
        }
    }

    let mut seen = HashSet::new();
    let mut labels = Vec::new();
    visit(root, &mut seen, &mut labels);
    labels
}

fn stable_label(node: &UiNode) -> Option<String> {
    choose_label(&node.title, &node.description, None)
}

fn candidate_label(node: &UiNode) -> Option<String> {
    choose_label(&node.title, &node.description, Some(&node.value))
}

fn choose_label(title: &str, description: &str, value: Option<&str>) -> Option<String> {
    let title = normalize_label(title);
    let description = normalize_label(description);
    let value = value.map(normalize_label).unwrap_or_default();
    let description_is_richer = !description.is_empty()
        && (title.is_empty()
            || description.chars().count() > title.chars().count().saturating_add(8)
            || description.to_lowercase().contains(&title.to_lowercase()));
    let selected = if description_is_richer {
        description
    } else if !title.is_empty() {
        title
    } else if !description.is_empty() {
        description
    } else {
        value
    };
    (!selected.is_empty()).then_some(selected)
}

fn normalize_label(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn candidate_target_lines(root: &UiNode) -> Vec<String> {
    fn visit(node: &UiNode, lines: &mut Vec<String>) {
        if lines.len() >= CANDIDATE_TARGET_CAPACITY {
            return;
        }
        if node.is_interactive() {
            let label = candidate_label(node)
                .map(|label| display_label(&label))
                .unwrap_or_default();
            lines.push(format!(
                "- {} {} \"{label}\"",
                node.ref_id,
                canonical_role(&node.role)
            ));
        }
        for child in &node.children {
            visit(child, lines);
            if lines.len() >= CANDIDATE_TARGET_CAPACITY {
                break;
            }
        }
    }

    let mut lines = Vec::new();
    visit(root, &mut lines);
    let total = crate::outline::interactive_count(root);
    if total > lines.len() {
        lines.push(format!("- ... {} more", total - lines.len()));
    }
    lines
}

fn harness_delta_lines(
    current: Option<&[StableLabel]>,
    baseline: Option<&[StableLabel]>,
) -> Vec<String> {
    let Some(current) = current else {
        return vec!["elements were not read.".to_string()];
    };
    let Some(baseline) = baseline else {
        return vec!["initial observation for this root.".to_string()];
    };
    let current_keys: HashSet<_> = current.iter().map(|label| label.key.as_str()).collect();
    let baseline_keys: HashSet<_> = baseline.iter().map(|label| label.key.as_str()).collect();
    let added: Vec<_> = current
        .iter()
        .filter(|label| !baseline_keys.contains(label.key.as_str()))
        .collect();
    let removed: Vec<_> = baseline
        .iter()
        .filter(|label| !current_keys.contains(label.key.as_str()))
        .collect();
    if added.is_empty() && removed.is_empty() {
        return vec!["no stable label changes.".to_string()];
    }

    let mut lines = Vec::new();
    lines.extend(
        added
            .iter()
            .take(DELTA_ENTRY_CAPACITY)
            .map(|label| format!("+ \"{}\"", display_label(&label.display))),
    );
    if added.len() > DELTA_ENTRY_CAPACITY {
        lines.push(format!("+ ... {} more", added.len() - DELTA_ENTRY_CAPACITY));
    }
    lines.extend(
        removed
            .iter()
            .take(DELTA_ENTRY_CAPACITY)
            .map(|label| format!("- \"{}\"", display_label(&label.display))),
    );
    if removed.len() > DELTA_ENTRY_CAPACITY {
        lines.push(format!(
            "- ... {} more",
            removed.len() - DELTA_ENTRY_CAPACITY
        ));
    }
    lines
}

fn display_label(value: &str) -> String {
    let mut output = String::new();
    let mut chars = value.chars().peekable();
    let mut truncated = false;
    for (count, ch) in chars.by_ref().enumerate() {
        if count >= DISPLAY_LABEL_MAX_CHARS {
            truncated = true;
            break;
        }
        let escaped = match ch {
            '\\' => "\\\\".to_string(),
            '"' => "\\\"".to_string(),
            other if other.is_control() => " ".to_string(),
            other => other.to_string(),
        };
        if output.len() + escaped.len() > DISPLAY_LABEL_MAX_BYTES.saturating_sub('…'.len_utf8()) {
            truncated = true;
            break;
        }
        output.push_str(&escaped);
    }
    if chars.peek().is_some() {
        truncated = true;
    }
    if truncated {
        output.push('…');
    }
    output
}

fn truncate_plain(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let ellipsis = '…';
    let mut end = max_bytes
        .saturating_sub(ellipsis.len_utf8())
        .min(value.len());
    while !value.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    let mut output = value[..end].to_string();
    if max_bytes >= ellipsis.len_utf8() {
        output.push(ellipsis);
    }
    output
}

fn page(
    output_ref: &str,
    owner_state: Option<String>,
    text: &str,
    offset: usize,
) -> Result<OutputPage, StateError> {
    if offset > text.len() || !text.is_char_boundary(offset) {
        return Err(StateError::InvalidOffset(offset));
    }
    let remaining = &text[offset..];
    let (content, consumed) = safe_prefix(remaining, PAGE_BYTES);
    let next_offset = offset + consumed;
    Ok(OutputPage {
        output_ref: output_ref.to_string(),
        owner_state,
        text: content.to_string(),
        offset,
        next_offset,
        total_bytes: text.len(),
        eof: next_offset == text.len(),
    })
}

fn touch(lru: &mut VecDeque<String>, key: &str) {
    if let Some(index) = lru.iter().position(|candidate| candidate == key) {
        lru.remove(index);
    }
    lru.push_back(key.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outline::Frame;

    fn root(window_id: u32) -> RootInfo {
        RootInfo {
            app_name: "Test".into(),
            pid: 42,
            title: format!("Window {window_id}"),
            window_id,
            frame: Frame {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 100.0,
            },
            ..RootInfo::default()
        }
    }

    fn read(window_id: u32, tree: UiNode) -> RootObservation {
        RootObservation {
            root: root(window_id),
            tree,
            window_only: false,
            text_sparse: false,
            screenshot: None,
            screenshot_mime: "image/jpeg",
        }
    }

    #[test]
    fn bounded_output_continuation_round_trips_without_mutation() {
        let original = "0123456789α中文😀\n".repeat(4_000);
        let mut store = StateStore::default();
        let visible = store.bound_model_text(Some("S9"), original.clone());
        assert!(visible.len() <= MAX_MODEL_BYTES);
        let output_ref = visible
            .split_whitespace()
            .find(|part| part.starts_with("@o"))
            .unwrap();
        assert!(matches!(
            store.read_output(output_ref, Some("other-state"), None),
            Err(StateError::OutputOwnerMismatch { .. })
        ));
        let split_character = original
            .char_indices()
            .find(|(_, ch)| ch.len_utf8() > 1)
            .unwrap()
            .0
            + 1;
        for offset in [split_character, original.len() + 1] {
            assert!(
                matches!(store.read_output(output_ref, Some("S9"), Some(offset)), Err(StateError::InvalidOffset(actual)) if actual == offset)
            );
        }
        let mut rebuilt = visible
            .split("\n\n[output truncated")
            .next()
            .unwrap()
            .to_string();
        assert!(rebuilt.len() <= PREVIEW_BYTES);
        let mut offset = rebuilt.len();
        loop {
            let page = store
                .read_output(output_ref, Some("S9"), Some(offset))
                .unwrap();
            assert!(page.text.len() <= PAGE_BYTES);
            assert!(page.next_offset > page.offset || page.eof);
            rebuilt.push_str(&page.text);
            if page.eof {
                break;
            }
            offset = page.next_offset;
        }
        assert_eq!(rebuilt, original);

        store
            .read_output(output_ref, Some("S9"), Some(offset))
            .unwrap();
    }

    #[test]
    fn harness_observations_keep_deltas_targets_and_recent_actions() {
        let mut store = StateStore::default();
        let observation_tree = |label: &str| UiNode {
            role: "window".into(),
            title: "Test".into(),
            enabled: true,
            children: vec![
                UiNode {
                    role: "button".into(),
                    title: "Save".into(),
                    enabled: true,
                    ..UiNode::default()
                },
                UiNode {
                    role: "group".into(),
                    description: "Action group".into(),
                    actions: vec!["press".into()],
                    enabled: true,
                    ..UiNode::default()
                },
                UiNode {
                    role: "static_text".into(),
                    title: label.into(),
                    enabled: true,
                    ..UiNode::default()
                },
            ],
            ..UiNode::default()
        };
        let first = store.insert_observation(read(1, observation_tree("Removed")));
        assert!(first.harness_annotation.contains(
            "<state_delta since=\"previous\">\ninitial observation for this root.\n</state_delta>"
        ));
        assert!(
            first
                .harness_annotation
                .contains("<recent_actions>\nnone\n</recent_actions>")
        );
        store.record_actions(&root(1), (0..11).map(|index| format!("press @e{index}")));
        let second = store.insert_observation(read(1, observation_tree("Added")));
        let annotation = &second.harness_annotation;
        assert!(annotation.contains(
            "<recent_actions>\n- press @e3\n- press @e4\n- press @e5\n- press @e6\n- press @e7\n- press @e8\n- press @e9\n- press @e10\n</recent_actions>"
        ));
        for observation in [&first, &second] {
            let button_ref = &observation.tree.children[0].ref_id;
            let action_ref = &observation.tree.children[1].ref_id;
            assert!(!button_ref.is_empty());
            assert!(!action_ref.is_empty());
            assert_ne!(button_ref, action_ref);
            assert!(observation.harness_annotation.contains(&format!(
                "<candidate_targets>\n- {button_ref} button \"Save\"\n- {action_ref} group \"Action group\"\n</candidate_targets>"
            )));
        }
        for baseline in ["previous", "initial"] {
            assert!(annotation.contains(&format!(
                "<state_delta since=\"{baseline}\">\n+ \"Added\"\n- \"Removed\"\n</state_delta>"
            )));
        }
        let unchanged = store.insert_observation(read(1, observation_tree("Added")));
        assert!(unchanged.harness_annotation.contains(
            "<state_delta since=\"previous\">\nno stable label changes.\n</state_delta>"
        ));
    }

    #[test]
    fn targets_the_shown_outline_already_lists_are_not_repeated_beside_it() {
        let mut store = StateStore::default();
        let tree = UiNode {
            role: "window".into(),
            title: "Test".into(),
            enabled: true,
            children: vec![
                UiNode {
                    role: "button".into(),
                    title: "Save".into(),
                    enabled: true,
                    ..UiNode::default()
                },
                UiNode {
                    role: "button".into(),
                    description: "close button".into(),
                    actions: vec!["press".into()],
                    enabled: true,
                    ..UiNode::default()
                },
            ],
            ..UiNode::default()
        };
        let observation = store.insert_observation(read(1, tree));
        let annotation = &observation.harness_annotation;
        let outline = crate::outline::render_folded(&observation.tree);
        let close = &observation.tree.children[1].ref_id;
        assert!(
            outline.contains(&format!("{close} button \"close button\" [press]")),
            "{outline}"
        );

        let beside = harness_beside(&outline, annotation);
        assert!(
            !beside.contains("candidate_targets")
                && beside.contains("<recent_actions>")
                && beside.contains("<state_delta since=\"previous\">"),
            "{beside}"
        );
        let first_line = outline.lines().next().unwrap();
        assert_eq!(&harness_beside(first_line, annotation), annotation);
    }

    #[test]
    fn a_window_only_observation_neither_hides_nor_replaces_the_elements_last_read() {
        let button = UiNode {
            role: "button".into(),
            title: "Save".into(),
            enabled: true,
            ..UiNode::default()
        };
        let window = |children| UiNode {
            role: "window".into(),
            title: "Test".into(),
            enabled: true,
            children,
            ..UiNode::default()
        };
        let mut filler = button.clone();
        filler.title = "Old".into();
        let mut store = StateStore::default();
        store.insert_observation(read(1, window(vec![filler])));
        let before = store.insert_observation(read(1, window(vec![button.clone()])));
        for _ in 0..OBSERVATION_CAPACITY {
            let visual = store.insert_observation(RootObservation {
                window_only: true,
                ..read(1, window(Vec::new()))
            });
            assert!(visual.harness_annotation.contains(
                "<state_delta since=\"previous\">\nelements were not read.\n</state_delta>"
            ));
        }
        let after = store.insert_observation(read(1, window(vec![button])));
        assert_eq!(
            after.tree.children[0].ref_id,
            before.tree.children[0].ref_id
        );
        assert_ne!(after.tree.children[0].ref_id, "@e2");
        assert!(after.harness_annotation.contains(
            "<state_delta since=\"previous\">\nno stable label changes.\n</state_delta>"
        ));
    }

    #[test]
    fn a_state_id_never_issued_is_told_from_an_evicted_one() {
        let mut store = StateStore::default();
        assert!(matches!(
            store.get("S1").unwrap_err(),
            StateError::NeverIssued { newest: None, .. }
        ));
        let first = store.insert_observation(read(1, UiNode::default()));
        let mut newest = String::new();
        for _ in 0..OBSERVATION_CAPACITY {
            newest = store
                .insert_observation(read(1, UiNode::default()))
                .state_id
                .clone();
        }
        assert_eq!(
            store.get(&first.state_id).unwrap_err(),
            StateError::Evicted(first.state_id.clone())
        );
        let guessed = format!("{newest}0");
        let error = store.get(&guessed).unwrap_err().to_string();
        assert!(
            error.contains(&guessed) && error.contains("never issued") && error.contains(&newest),
            "{error}"
        );
    }
}
