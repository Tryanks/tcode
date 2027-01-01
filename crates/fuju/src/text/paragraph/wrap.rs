//! Choose breaks in logical order. A system shaper may search every fallback
//! run when asked for a caret, so bound the text used to estimate a wrap.
//! Visible lines are always shaped as complete lines.
use super::*;

pub(super) fn fits(x: f32, limit: f32) -> bool {
    x <= limit + 0.000_976_562_5 + limit * 0.000_001
}

struct Stop {
    end: usize,
    advance: f32,
    allowed: bool,
}

fn width(runs: &[TextRun]) -> f32 {
    runs.iter().map(|r| r.metrics.width).sum()
}

impl Paragraph<'_> {
    pub(super) fn layout(&self, out: &mut TextLayout, width_limit: f32, more: bool) {
        let len = self.text.len();
        let fits = |x| fits(x, width_limit);
        const BLOCK: usize = 384;
        let mut measured = 0;
        let mut stops = Vec::new();
        let mut breaks = unicode_linebreak::linebreaks(self.text)
            .map(|(i, _)| i)
            .peekable();
        let mut add = |runs: &[TextRun], stops: &mut Vec<Stop>| {
            // Never use the visual gap across a bidi boundary as a word width.
            let first = stops.len();
            for run in runs {
                for (i, g) in run.text.grapheme_indices(true) {
                    let next = i + g.len();
                    stops.push(Stop {
                        end: run.range.start - self.start + next,
                        advance: (run.metrics.x(next) - run.metrics.x(i)).abs(),
                        allowed: false,
                    });
                }
            }
            stops[first..].sort_unstable_by_key(|s| s.end);
            for stop in &mut stops[first..] {
                while let Some(pos) = breaks.next_if(|&pos| pos <= stop.end) {
                    stop.allowed = pos == stop.end;
                }
            }
        };
        if len <= BLOCK || !width_limit.is_finite() || !self.options.wrap {
            let full = self.shape(0..len);
            let overflow = !fits(width(&full));
            if !overflow || !self.options.wrap || len == 0 {
                let clip = overflow || (more && out.lines.len() + 1 == self.options.max_lines);
                self.push(out, 0..len, full, width_limit, clip);
                return;
            }
            add(&full, &mut stops);
            measured = len;
        }

        let mut start = 0;
        let mut index = 0;
        while start < len {
            let mut at = index;
            let mut legal = index;
            let mut length = 0.;
            loop {
                if at == stops.len() && measured < len {
                    let end = block_end(&self.text[measured..], BLOCK) + measured;
                    add(&self.shape(measured..end), &mut stops);
                    measured = end;
                }
                let Some(stop) = stops.get(at) else { break };
                if at > index && !fits(length + stop.advance) {
                    break;
                }
                length += stop.advance;
                at += 1;
                if stop.allowed {
                    legal = at;
                }
            }
            if at < stops.len() && legal > index {
                at = legal;
            }
            let mut end = stops[at - 1].end;
            let mut runs = self.shape(start..end);
            // Breaking a ligature or joining script can increase the width.
            // Always allow one oversized grapheme so layout makes progress.
            while at > index + 1 && !fits(width(&runs)) {
                at -= 1;
                if let Some(i) = stops[index..at].iter().rposition(|s| s.allowed) {
                    at = index + i + 1;
                }
                end = stops[at - 1].end;
                runs = self.shape(start..end);
            }
            let last = out.lines.len() + 1 == self.options.max_lines;
            let clip = last && (more || end < len);
            self.push(out, start..end, runs, width_limit, clip);
            if last {
                break;
            }
            start = end;
            index = at;
        }
    }
}

/// Prefer a word boundary. When a token is longer than the block keep
/// the whole grapheme, including combining marks and emoji sequences.
fn block_end(text: &str, target: usize) -> usize {
    if text.len() <= target {
        return text.len();
    }
    let mut word = None;
    for (i, g) in text.grapheme_indices(true) {
        let end = i + g.len();
        if g.chars().all(char::is_whitespace) {
            word = Some(end);
        }
        if end >= target {
            return word.filter(|&w| w >= target / 2).unwrap_or(end);
        }
    }
    text.len()
}
