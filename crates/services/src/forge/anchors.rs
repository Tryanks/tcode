use super::{Anchoring, Moved};
use std::borrow::Borrow;
use tcode_core::{pull_request::PullRequestReviewDraftComment, session::ReviewSide};
use tcode_protocol::{PullRequestFile, PullRequestFileText, PullRequestFiles};

pub(crate) fn parse_hunk_header(header: &str) -> Option<(u32, u32, u32, u32)> {
    let mut ranges = header.strip_prefix("@@ ")?.split_whitespace();
    let parse = |range: Option<&str>, sign: char| -> Option<(u32, u32)> {
        let (first, count) = range?
            .strip_prefix(sign)?
            .split_once(',')
            .unwrap_or((range?.strip_prefix(sign)?, "1"));
        Some((first.parse().ok()?, count.parse().ok()?))
    };
    let (old_first, old_count) = parse(ranges.next(), '-')?;
    let (new_first, new_count) = parse(ranges.next(), '+')?;
    Some((old_first, old_count, new_first, new_count))
}

pub(crate) fn anchoring(
    files: &PullRequestFiles,
    head: &str,
    path: &str,
    side: ReviewSide,
    lines: (u32, u32),
) -> Anchoring {
    if files.head != head {
        return Anchoring::Moved;
    }
    if crate::github::pull_request_actions::in_hunks(&files.files, path, side, lines) {
        Anchoring::InDiff
    } else {
        Anchoring::OutsideDiff
    }
}

pub(crate) fn reanchor<B: Borrow<PullRequestFileText>, E>(
    base: &str,
    head: String,
    files: &[PullRequestFile],
    comments: &[PullRequestReviewDraftComment],
    text: impl Fn(&str, &str) -> Result<B, E>,
) -> Result<(String, Vec<Moved>), E> {
    let lines = |revision: &str, comment: &PullRequestReviewDraftComment| {
        let content = text(revision, &comment.path)?;
        Ok::<_, E>(match content.borrow() {
            PullRequestFileText::Text(text) => {
                let lines: Vec<_> = text.lines().collect();
                lines
                    .get(comment.start_line as usize - 1..comment.end_line as usize)
                    .map(|lines| lines.join("\n"))
            }
            _ => None,
        })
    };
    let mut moved = Vec::new();
    for comment in comments {
        let revision = match comment.side {
            ReviewSide::Old => base,
            ReviewSide::New => &head,
        };
        let kept = comment.placed
            && crate::github::pull_request_actions::in_hunks(
                files,
                &comment.path,
                comment.side,
                (comment.start_line, comment.end_line),
            )
            && (comment.revision == revision || {
                let before = lines(&comment.revision, comment)?;
                before.is_some() && before == lines(revision, comment)?
            });
        moved.push((comment.id, kept.then(|| revision.to_owned())));
    }
    Ok((head, moved))
}
