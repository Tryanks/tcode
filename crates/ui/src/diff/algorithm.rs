use std::ops::Range;

use imara_diff::{Algorithm, Diff, InternedInput};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineHunk {
    pub old: Range<u32>,
    pub new: Range<u32>,
}

pub fn line_diff(old: &str, new: &str, ignore_whitespace: bool) -> Vec<LineHunk> {
    if !ignore_whitespace {
        return compute_line_hunks(&InternedInput::new(
            imara_diff::sources::lines(old),
            imara_diff::sources::lines(new),
        ));
    }
    let strip = |text| {
        imara_diff::sources::lines(text).map(|line| {
            line.chars()
                .filter(|ch| !ch.is_whitespace())
                .collect::<String>()
        })
    };
    let mut input = InternedInput::default();
    input.update_before(strip(old));
    input.update_after(strip(new));
    compute_line_hunks(&input)
}

fn compute_line_hunks<T: AsRef<[u8]>>(input: &InternedInput<T>) -> Vec<LineHunk> {
    let mut diff = Diff::compute(Algorithm::Histogram, input);
    diff.postprocess_lines(input);
    diff.hunks()
        .map(|hunk| LineHunk {
            old: hunk.before,
            new: hunk.after,
        })
        .collect()
}
