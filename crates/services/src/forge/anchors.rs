use super::{Anchoring, Moved};
use std::borrow::Borrow;
use tcode_core::{pull_request::PullRequestReviewDraftComment, session::ReviewSide};
use tcode_protocol::{PullRequestFile, PullRequestFileText, PullRequestFiles, PullRequestPatch};

pub(crate) fn in_hunks(
    files: &[PullRequestFile],
    path: &str,
    side: ReviewSide,
    (start, end): (u32, u32),
) -> bool {
    let Some(PullRequestPatch::Hunks(hunks)) = files
        .iter()
        .find(|file| file.path == path)
        .map(|file| &file.patch)
    else {
        return false;
    };
    hunks.lines().filter_map(parse_hunk_header).any(
        |(old_first, old_count, new_first, new_count)| {
            let (first, count) = match side {
                ReviewSide::Old => (old_first, old_count),
                ReviewSide::New => (new_first, new_count),
            };
            count > 0 && first <= start && end < first + count
        },
    )
}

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

pub(crate) fn find_hunk_line<'a, T>(
    hunks: &'a str,
    side: ReviewSide,
    target: u32,
    mut map: impl FnMut(Option<u32>, Option<u32>, &'a str) -> Option<T>,
) -> Option<T> {
    let (mut old, mut new) = (0u32, 0u32);
    for raw in hunks.lines() {
        if raw.starts_with("@@ ") {
            let (old_first, _, new_first, _) = parse_hunk_header(raw)?;
            old = old_first;
            new = new_first;
            continue;
        }
        let (on_old, on_new, pair) = match raw.chars().next() {
            Some('\\') => continue,
            Some('-') => (true, false, (Some(old), None)),
            Some('+') => (false, true, (None, Some(new))),
            _ => (true, true, (Some(old), Some(new))),
        };
        let at = match side {
            ReviewSide::Old if on_old => Some(old),
            ReviewSide::New if on_new => Some(new),
            _ => None,
        };
        old += u32::from(on_old);
        new += u32::from(on_new);
        if at == Some(target) {
            return map(pair.0, pair.1, raw);
        }
    }
    None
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
    if in_hunks(&files.files, path, side, lines) {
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
            && in_hunks(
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
