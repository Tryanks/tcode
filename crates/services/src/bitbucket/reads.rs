use super::api::{Api, PAGE_LIMIT, Request};
use crate::forge::ForgeError;
use serde_json::Value;
use std::collections::HashMap;
use tcode_core::{
    pull_request::{
        ChecksState, Mergeability, PullRequestAuthor, PullRequestKey, PullRequestMergeMethod,
        PullRequestSnapshot, PullRequestState,
    },
    pull_request_watch::{CheckStatus, PullRequestCheck, PullRequestRemark},
    session::ReviewSide,
};
use tcode_protocol::{
    PullRequestActor, PullRequestCapabilities, PullRequestComment, PullRequestMergeState,
    PullRequestPermissions, PullRequestReviewAnchor, PullRequestReviewState,
    PullRequestReviewThread, PullRequestReviewVerdict, PullRequestReviewer,
    PullRequestReviewerKind, PullRequestReviewerState,
};

pub(super) const MAX_PAGES: usize = 10;
pub(super) const PULL_REQUEST: &str = "pr";
const COMMENT_FIELDS: &str = "values.id,values.parent.id,values.inline,values.content.raw,values.user.uuid,values.user.nickname,values.user.display_name,values.user.links.avatar.href,values.created_on,values.updated_on,values.deleted,values.pending,values.resolution.created_on,values.links.html.href,values.links.code.href";

pub(super) fn capabilities() -> PullRequestCapabilities {
    PullRequestCapabilities {
        reply: true,
        resolve: true,
        reactions: false,
        labels: false,
        request_changes: true,
        draft: true,
        reopen: false,
        auto_merge: false,
        update_branch: false,
        update_merge: false,
        revert: false,
        host_viewed_marks: false,
        merge_message: false,
    }
}

pub(super) struct Pr<'a> {
    pub(super) api: &'a Api,
    pub(super) key: &'a PullRequestKey,
}

impl Pr<'_> {
    pub(super) fn repository_path(&self, rest: &str) -> String {
        format!("/repositories/{}{rest}", self.key.repository)
    }
    pub(super) fn path(&self, rest: &str) -> String {
        self.repository_path(&format!("/pullrequests/{}{rest}", self.key.number))
    }
    pub(super) fn get(&self, path: String, operation: &'static str) -> Result<Value, ForgeError> {
        self.api.send(Request::get(path, operation))?.json()
    }
    pub(super) fn pr(&self) -> Result<Value, ForgeError> {
        self.get(self.path("?fields=-rendered"), "PullRequest")
    }
    pub(super) fn checks(&self, head: &str) -> Result<Vec<PullRequestCheck>, ForgeError> {
        if !head.bytes().all(|b| b.is_ascii_hexdigit()) || head.is_empty() {
            return Ok(Vec::new());
        }
        let page = self.get(
            self.repository_path(&format!(
                "/commit/{head}/statuses?pagelen={PAGE_LIMIT}&fields=values.key,values.name,values.state,values.url"
            )),
            "Statuses",
        )?;
        Ok(checks(&page))
    }
    pub(super) fn ended_at(&self, pr: &Value) -> Result<Option<String>, ForgeError> {
        let Some(state) = pr["state"].as_str() else {
            return Ok(None);
        };
        let page = self.get(
            self.path(&format!(
                "/activity?pagelen={PAGE_LIMIT}&fields=values.update.state,values.update.date"
            )),
            "Activity",
        )?;
        Ok(ended_at(&page, state))
    }
    pub(super) fn conflicts(&self) -> Result<Mergeability, ForgeError> {
        Ok(conflicts(&self.get(self.path("/conflicts"), "Conflicts")?))
    }
    pub(super) fn comments(&self) -> Result<(Vec<Value>, bool), ForgeError> {
        let (rows, next) = self.api.list(
            &self.path(&format!(
                "/comments?pagelen={PAGE_LIMIT}&fields={COMMENT_FIELDS},next"
            )),
            "Comments",
            MAX_PAGES,
        )?;
        Ok((rows, next.is_none()))
    }
}

pub(super) fn text(raw: &Value, field: &str) -> Option<String> {
    raw[field].as_str().map(str::to_owned)
}

pub(super) fn head(pr: &Value) -> Option<String> {
    text(&pr["source"]["commit"], "hash")
}

pub(super) fn state(pr: &Value) -> Option<PullRequestState> {
    match pr["state"].as_str()? {
        "OPEN" => Some(PullRequestState::Open),
        "MERGED" => Some(PullRequestState::Merged),
        "DECLINED" | "SUPERSEDED" => Some(PullRequestState::Closed),
        _ => None,
    }
}

fn check_status(state: &str) -> CheckStatus {
    match state {
        "SUCCESSFUL" => CheckStatus::Success,
        "FAILED" => CheckStatus::Failure,
        "STOPPED" => CheckStatus::Cancelled,
        "INPROGRESS" => CheckStatus::Pending,
        _ => CheckStatus::Neutral,
    }
}

pub(super) fn checks(page: &Value) -> Vec<PullRequestCheck> {
    let mut checks: Vec<(String, PullRequestCheck)> = Vec::new();
    for status in page["values"].as_array().into_iter().flatten() {
        let Some(name) = text(status, "name")
            .filter(|name| !name.is_empty())
            .or_else(|| text(status, "key"))
        else {
            continue;
        };
        let key = text(status, "key").unwrap_or_else(|| name.clone());
        let check = PullRequestCheck {
            name,
            status: check_status(status["state"].as_str().unwrap_or_default()),
            url: text(status, "url"),
            required: None,
        };
        match checks.iter_mut().find(|(held, _)| *held == key) {
            Some((_, held)) => *held = check,
            None => checks.push((key, check)),
        }
    }
    checks.into_iter().map(|(_, check)| check).collect()
}

pub(super) fn checks_state(checks: &[PullRequestCheck]) -> Option<ChecksState> {
    if checks.is_empty() {
        None
    } else if checks.iter().any(|check| check.status.failed()) {
        Some(ChecksState::Failing)
    } else if checks
        .iter()
        .any(|check| check.status == CheckStatus::Pending)
    {
        Some(ChecksState::Pending)
    } else {
        Some(ChecksState::Passing)
    }
}

pub(super) fn conflicts(page: &Value) -> Mergeability {
    match page["values"].as_array() {
        Some(paths) if paths.is_empty() => Mergeability::Clean,
        Some(_) => Mergeability::Conflicting,
        None => Mergeability::Unknown,
    }
}

pub(super) fn merge_state(
    pr: &Value,
    mergeability: Mergeability,
    checks: &[PullRequestCheck],
) -> PullRequestMergeState {
    if pr["draft"].as_bool() == Some(true) {
        PullRequestMergeState::Draft
    } else if state(pr) != Some(PullRequestState::Open) {
        PullRequestMergeState::Unknown
    } else {
        match mergeability {
            Mergeability::Conflicting => PullRequestMergeState::Dirty,
            Mergeability::Pending | Mergeability::Unknown => PullRequestMergeState::Unknown,
            Mergeability::Clean
                if checks
                    .iter()
                    .any(|check| check.status != CheckStatus::Success) =>
            {
                PullRequestMergeState::Unstable
            }
            Mergeability::Clean => PullRequestMergeState::Clean,
        }
    }
}

pub(super) fn login(user: &Value) -> Option<String> {
    text(user, "nickname")
        .or_else(|| text(user, "display_name"))
        .filter(|login| !login.is_empty())
}

pub(super) fn actor(user: &Value) -> Option<PullRequestActor> {
    Some(PullRequestActor {
        login: login(user)?,
        avatar_url: text(&user["links"]["avatar"], "href"),
    })
}

pub(super) fn ended_at(activity: &Value, state: &str) -> Option<String> {
    activity["values"]
        .as_array()?
        .iter()
        .map(|row| &row["update"])
        .filter(|update| update["state"].as_str() == Some(state))
        .filter_map(|update| text(update, "date"))
        .max()
}

pub(super) fn snapshot(
    pr: &Value,
    checks: &[PullRequestCheck],
    ended_at: Option<String>,
    synced_at: u64,
) -> Option<PullRequestSnapshot> {
    let state = state(pr)?;
    let ended_at = ended_at.filter(|_| state != PullRequestState::Open);
    let updated_at = text(pr, "updated_on")?;
    Some(PullRequestSnapshot {
        state,
        title: text(pr, "title")?,
        head_branch: text(&pr["source"]["branch"], "name")?,
        base_branch: text(&pr["destination"]["branch"], "name")?,
        is_draft: pr["draft"].as_bool().unwrap_or(false),
        updated_at: Some(updated_at),
        synced_at,
        merged_at: ended_at
            .clone()
            .filter(|_| state == PullRequestState::Merged),
        closed_at: ended_at,
        author: login(&pr["author"]).map(|login| PullRequestAuthor {
            login,
            avatar_url: text(&pr["author"]["links"]["avatar"], "href"),
        }),
        // Only the diffstat counts lines, one more read per file page.
        additions: None,
        deletions: None,
        changed_files: None,
        review_decision: None,
        checks_state: checks_state(checks),
        mergeability: Mergeability::Unknown,
    })
}

pub(super) fn merge_strategy(method: PullRequestMergeMethod) -> &'static str {
    match method {
        PullRequestMergeMethod::Merge => "merge_commit",
        PullRequestMergeMethod::Squash => "squash",
        PullRequestMergeMethod::Rebase => "rebase_fast_forward",
    }
}

pub(super) fn merge_methods(pr: &Value) -> Vec<PullRequestMergeMethod> {
    let branch = &pr["destination"]["branch"];
    let method = |strategy: &str| {
        [
            PullRequestMergeMethod::Merge,
            PullRequestMergeMethod::Squash,
            PullRequestMergeMethod::Rebase,
        ]
        .into_iter()
        .find(|method| merge_strategy(*method) == strategy)
    };
    let mut methods: Vec<_> = branch["merge_strategies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|strategy| method(strategy.as_str()?))
        .collect();
    if let Some(default) = branch["default_merge_strategy"].as_str().and_then(method)
        && let Some(at) = methods.iter().position(|method| *method == default)
    {
        methods[..=at].rotate_right(1);
    }
    methods
}

fn second(at: &str) -> &str {
    at.get(..19).unwrap_or(at)
}

/// When the text changed after it was written. Resolving a thread stamps `updated_on` too, at
/// the resolution's own time.
fn edited_at(comment: &Value) -> Option<String> {
    let created = comment["created_on"].as_str()?;
    let updated = comment["updated_on"].as_str()?;
    let resolved = comment["resolution"]["created_on"].as_str();
    (second(updated) != second(created) && resolved.map(second) != Some(second(updated)))
        .then(|| updated.to_owned())
}

fn shown(comment: &Value) -> bool {
    comment["deleted"].as_bool() != Some(true) && comment["pending"].as_bool() != Some(true)
}

fn comment(raw: &Value, viewer: Option<&str>) -> Option<PullRequestComment> {
    Some(PullRequestComment {
        id: raw["id"].as_u64()?.to_string(),
        author: actor(&raw["user"]),
        body: text(&raw["content"], "raw").unwrap_or_default(),
        created_at: text(raw, "created_on")?,
        edited_at: edited_at(raw),
        url: text(&raw["links"]["html"], "href"),
        review_state: None,
        reactions: Vec::new(),
        viewer_can_update: viewer.is_some() && raw["user"]["uuid"].as_str() == viewer,
        viewer_can_react: false,
    })
}

fn compared(raw: &Value) -> Option<(String, String)> {
    let link = raw["links"]["code"]["href"].as_str()?;
    let spec = link.split('?').next()?.rsplit(':').next()?;
    let (new, old) = spec.split_once("..")?;
    let hex =
        |revision: &str| !revision.is_empty() && revision.bytes().all(|b| b.is_ascii_hexdigit());
    (hex(new) && hex(old)).then(|| (new.to_owned(), old.to_owned()))
}

fn anchor(raw: &Value) -> Option<PullRequestReviewAnchor> {
    let inline = &raw["inline"];
    let line = |field: &str| {
        inline[field]
            .as_u64()
            .filter(|line| *line > 0)
            .and_then(|line| u32::try_from(line).ok())
    };
    let (new, old) = compared(raw)?;
    let (side, end, start, revision) = match line("to") {
        Some(end) => (ReviewSide::New, end, line("start_to"), new),
        None => (ReviewSide::Old, line("from")?, line("start_from"), old),
    };
    Some(PullRequestReviewAnchor {
        revision,
        path: text(inline, "path")?,
        side,
        start_line: start.filter(|start| *start <= end).unwrap_or(end),
        end_line: end,
    })
}

fn roots(comments: &[Value]) -> HashMap<u64, u64> {
    let parents: HashMap<u64, u64> = comments
        .iter()
        .filter_map(|comment| Some((comment["id"].as_u64()?, comment["parent"]["id"].as_u64()?)))
        .collect();
    let known: std::collections::HashSet<u64> = comments
        .iter()
        .filter_map(|comment| comment["id"].as_u64())
        .collect();
    known
        .iter()
        .map(|id| {
            let mut root = *id;
            for _ in 0..comments.len() {
                match parents.get(&root) {
                    Some(parent) if known.contains(parent) => root = *parent,
                    _ => break,
                }
            }
            (*id, root)
        })
        .collect()
}

pub(super) struct Conversation {
    pub(super) description: PullRequestComment,
    pub(super) comments: Vec<PullRequestComment>,
    pub(super) threads: Vec<PullRequestReviewThread>,
    pub(super) permissions: PullRequestPermissions,
    pub(super) reviewers: Vec<PullRequestReviewerState>,
}

pub(super) fn conversation(
    pr: &Value,
    raw: &[Value],
    viewer: Option<&str>,
    signed_in: bool,
) -> Conversation {
    let roots = roots(raw);
    let by_id: HashMap<u64, &Value> = raw
        .iter()
        .filter_map(|comment| Some((comment["id"].as_u64()?, comment)))
        .collect();
    let mut comments = Vec::new();
    let mut threads: Vec<PullRequestReviewThread> = Vec::new();
    for item in raw {
        let Some(id) = item["id"].as_u64() else {
            continue;
        };
        let root_id = roots.get(&id).copied().unwrap_or(id);
        let root = by_id.get(&root_id).copied().unwrap_or(item);
        if !root["inline"].is_object() {
            if shown(item) {
                comments.extend(comment(item, viewer));
            }
            continue;
        }
        let thread_id = root_id.to_string();
        let index = match threads.iter().position(|thread| thread.id == thread_id) {
            Some(index) => index,
            None => {
                threads.push(PullRequestReviewThread {
                    id: thread_id,
                    path: text(&root["inline"], "path").unwrap_or_default(),
                    resolved: root["resolution"].is_object(),
                    outdated: false,
                    anchor: anchor(root),
                    diff_hunk: None,
                    comments: Vec::new(),
                    total_comments: 0,
                    replies_after: None,
                    viewer_can_reply: signed_in,
                    viewer_can_resolve: signed_in,
                });
                threads.len() - 1
            }
        };
        if shown(item)
            && let Some(comment) = comment(item, viewer)
        {
            threads[index].comments.push(comment);
            threads[index].total_comments += 1;
        }
    }
    threads.retain(|thread| !thread.comments.is_empty());
    for thread in &mut threads {
        thread
            .comments
            .sort_by(|left, right| left.created_at.cmp(&right.created_at));
    }
    comments.sort_by(|left, right| left.created_at.cmp(&right.created_at));
    let author = pr["author"]["uuid"].as_str();
    let description = PullRequestComment {
        id: PULL_REQUEST.into(),
        author: actor(&pr["author"]),
        body: text(pr, "description").unwrap_or_default(),
        created_at: text(pr, "created_on").unwrap_or_default(),
        edited_at: None,
        url: text(&pr["links"]["html"], "href"),
        review_state: None,
        reactions: Vec::new(),
        viewer_can_update: signed_in,
        viewer_can_react: false,
    };
    let verdicts = match (signed_in, viewer.is_some() && viewer == author) {
        (false, _) => Vec::new(),
        (true, true) => vec![PullRequestReviewVerdict::Comment],
        (true, false) => vec![
            PullRequestReviewVerdict::Comment,
            PullRequestReviewVerdict::Approve,
            PullRequestReviewVerdict::RequestChanges,
        ],
    };
    Conversation {
        description,
        comments,
        threads,
        permissions: PullRequestPermissions {
            update: signed_in,
            verdicts,
            label: false,
            request_reviewers: signed_in,
        },
        reviewers: reviewers(pr),
    }
}

fn vote(participant: &Value) -> Option<PullRequestReviewState> {
    match participant["state"].as_str()? {
        "approved" => Some(PullRequestReviewState::Approved),
        "changes_requested" => Some(PullRequestReviewState::ChangesRequested),
        _ => None,
    }
}

pub(super) fn user_reviewer(user: &Value) -> Option<PullRequestReviewer> {
    Some(PullRequestReviewer {
        id: text(user, "uuid")?,
        login: login(user)?,
        kind: PullRequestReviewerKind::User,
    })
}

pub(super) fn reviewers(pr: &Value) -> Vec<PullRequestReviewerState> {
    let participants: Vec<&Value> = pr["participants"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    let vote_of = |uuid: &str| {
        participants
            .iter()
            .find(|participant| participant["user"]["uuid"].as_str() == Some(uuid))
            .and_then(|participant| vote(participant))
    };
    let mut states: Vec<PullRequestReviewerState> = pr["reviewers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|user| {
            let reviewer = user_reviewer(user)?;
            Some(PullRequestReviewerState {
                verdict: vote_of(&reviewer.id),
                avatar_url: text(&user["links"]["avatar"], "href"),
                reviewer,
            })
        })
        .collect();
    for participant in &participants {
        let (Some(verdict), Some(reviewer)) =
            (vote(participant), user_reviewer(&participant["user"]))
        else {
            continue;
        };
        if states.iter().any(|known| known.reviewer.id == reviewer.id) {
            continue;
        }
        states.push(PullRequestReviewerState {
            reviewer,
            avatar_url: text(&participant["user"]["links"]["avatar"], "href"),
            verdict: Some(verdict),
        });
    }
    states
}

fn remark(raw: &Value) -> Option<PullRequestRemark> {
    shown(raw).then_some(())?;
    Some(PullRequestRemark {
        id: raw["id"].as_u64()?.to_string(),
        author: login(&raw["user"]),
        body: text(&raw["content"], "raw").unwrap_or_default(),
        created_at: text(raw, "created_on")?,
        edited_at: edited_at(raw),
        url: text(&raw["links"]["html"], "href"),
        path: text(&raw["inline"], "path"),
        review_state: None,
    })
}

fn vote_remark(raw: &Value, state: &str) -> Option<PullRequestRemark> {
    let at = text(raw, "date")?;
    Some(PullRequestRemark {
        id: format!("{state}:{}:{at}", raw["user"]["uuid"].as_str()?),
        author: login(&raw["user"]),
        body: String::new(),
        created_at: at,
        edited_at: None,
        url: None,
        path: None,
        review_state: Some(state.to_owned()),
    })
}

pub(super) fn remarks(activity: &[Value]) -> Vec<PullRequestRemark> {
    activity
        .iter()
        .filter_map(|entry| {
            if entry["comment"].is_object() {
                remark(&entry["comment"])
            } else if entry["approval"].is_object() {
                vote_remark(&entry["approval"], "APPROVED")
            } else if entry["changes_requested"].is_object() {
                vote_remark(&entry["changes_requested"], "CHANGES_REQUESTED")
            } else {
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_activity_dates_the_update_to_the_state_the_pull_request_is_in() {
        let activity = json!({ "values": [
            { "approval": { "date": "2026-03-04T10:00:00.000000+00:00" } },
            { "update": { "state": "MERGED", "date": "2026-03-04T09:30:00.123456+00:00" } },
            { "update": { "state": "OPEN", "date": "2026-03-02T08:00:00.000000+00:00" } },
            { "update": { "state": "OPEN", "date": "2026-03-01T08:00:00.000000+00:00" } }
        ] });
        assert_eq!(
            ended_at(&activity, "MERGED").as_deref(),
            Some("2026-03-04T09:30:00.123456+00:00")
        );
        assert_eq!(ended_at(&activity, "DECLINED"), None);
        let pr = json!({
            "state": "MERGED", "title": "Parser", "updated_on": "2026-03-04T09:30:01+00:00",
            "source": { "branch": { "name": "parser" } },
            "destination": { "branch": { "name": "main" } }
        });
        let snapshot = snapshot(&pr, &[], ended_at(&activity, "MERGED"), 1).unwrap();
        assert_eq!(
            (snapshot.merged_at.as_deref(), snapshot.closed_at.as_deref()),
            (
                Some("2026-03-04T09:30:00.123456+00:00"),
                Some("2026-03-04T09:30:00.123456+00:00")
            )
        );
    }

    #[test]
    fn the_destination_branch_names_the_merge_methods() {
        let pr = |strategies: Value, default: &str| {
            json!({ "destination": { "branch": {
                "name": "main",
                "merge_strategies": strategies,
                "default_merge_strategy": default,
            } } })
        };
        assert_eq!(
            merge_methods(&pr(
                json!([
                    "merge_commit",
                    "squash",
                    "fast_forward",
                    "rebase_fast_forward"
                ]),
                "rebase_fast_forward"
            )),
            [
                PullRequestMergeMethod::Rebase,
                PullRequestMergeMethod::Merge,
                PullRequestMergeMethod::Squash,
            ]
        );
        assert_eq!(
            merge_methods(&pr(json!(["squash", "squash_fast_forward"]), "squash")),
            [PullRequestMergeMethod::Squash]
        );
    }

    /// The conflicts page is Bitbucket's one word on mergeability, taken at the first read
    /// (#729): a path in it is a conflict, an empty page is clean.
    ///
    /// Shape: `paginated_file_conflicts`, the answer `/pullrequests/{id}/conflicts` redirects to
    /// (Bitbucket Cloud OpenAPI, GET /repositories/{workspace}/{repo_slug}/file-conflicts/{spec},
    /// whose documented example this follows). Content is invented.
    #[test]
    fn a_conflicts_page_with_a_path_is_a_conflict() {
        let conflicting = json!({
            "pagelen": 500, "page": 1, "size": 1,
            "values": [{"path": "src/lib.rs", "scenario": "content",
                        "message": "File modified in both source and destination"}],
        });
        let clean = json!({"pagelen": 500, "page": 1, "size": 0, "values": []});
        assert_eq!(conflicts(&conflicting), Mergeability::Conflicting);
        assert_eq!(conflicts(&clean), Mergeability::Clean);
    }
}
