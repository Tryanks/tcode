use std::{collections::HashMap, ops::Range, rc::Rc, time::Duration};

use crate::motion::Instant;

use crate::scene::RunStyle;

use super::nodes::{BlockNode, SegmentKind};

const STEP: Duration = Duration::from_millis(28);
const DRAIN: Duration = Duration::from_millis(160);
const MAX_BACKLOG: f32 = 1000.;
const WORD_QUICK: Duration = Duration::from_millis(120);
const WORD_SETTLE: Duration = Duration::from_millis(560);
const WORD_QUICK_SHARE: f32 = 0.7;
const ONE_SHOT_CHARS: usize = 512;

type LeafKey = (Vec<u32>, u32);

type LeafPlace = (LeafKey, usize);

pub(super) type Fades = Vec<(Range<usize>, f32)>;

fn opacity(elapsed: Duration) -> f32 {
    let progress = |over: Duration| (elapsed.as_secs_f32() / over.as_secs_f32()).min(1.);
    let ease = |t: f32| 1. - (1. - t).powi(3);
    WORD_QUICK_SHARE * ease(progress(WORD_QUICK))
        + (1. - WORD_QUICK_SHARE) * ease(progress(WORD_SETTLE))
}

const DRAIN_FLOOR: f32 = DRAIN.as_secs_f32() / STEP.as_secs_f32();

fn time_to_drain(backlog: f32) -> f32 {
    if backlog <= DRAIN_FLOOR {
        backlog * STEP.as_secs_f32()
    } else {
        DRAIN.as_secs_f32() * (1. + (backlog / DRAIN_FLOOR).ln())
    }
}

fn backlog_after(time: f32) -> f32 {
    if time <= DRAIN.as_secs_f32() {
        time.max(0.) / STEP.as_secs_f32()
    } else {
        DRAIN_FLOOR * (time / DRAIN.as_secs_f32() - 1.).exp()
    }
}

struct Segment {
    range: Range<usize>,
    order: u64,
    start: Option<Instant>,
}

#[derive(Default)]
pub(super) struct StreamFade {
    leaves: Vec<(LeafKey, Vec<Segment>)>,
    scheduled: u64,
    backlog: f32,
    paced_at: Option<Instant>,
}

impl StreamFade {
    pub(super) fn clear(&mut self) {
        self.leaves.clear();
        self.backlog = 0.;
        self.paced_at = None;
    }

    pub(super) fn is_empty(&self) -> bool {
        self.leaves.is_empty()
    }

    pub(super) fn drains_at(&self) -> Option<Instant> {
        let paced_at = self.paced_at.filter(|_| self.backlog > 0.)?;
        Some(paced_at + Duration::from_secs_f32(time_to_drain(self.backlog)))
    }

    fn pace(&mut self, now: Instant) {
        if let Some(paced_at) = self.paced_at {
            let elapsed = now.saturating_duration_since(paced_at).as_secs_f32();
            self.backlog = backlog_after(time_to_drain(self.backlog) - elapsed);
        }
        self.paced_at = Some(now);
    }

    pub(super) fn record(
        &mut self,
        old: &[BlockNode],
        new: &[BlockNode],
        first_block: usize,
        now: Instant,
    ) -> bool {
        let same = same_code_lines(old, new, first_block);
        let previous: HashMap<LeafKey, String> =
            leaf_texts(old, first_block, &same).into_iter().collect();
        let current = leaf_texts(new, first_block, &same);
        let shown: Vec<usize> = current
            .iter()
            .map(|(key, text)| {
                previous.get(key).map_or(0, |old| {
                    if text.starts_with(old.as_str()) {
                        old.len()
                    } else {
                        floor_boundary(text, old.len())
                    }
                })
            })
            .collect();
        let texts: HashMap<&LeafKey, &str> = current
            .iter()
            .map(|(key, text)| (key, text.as_str()))
            .collect();
        self.leaves.retain_mut(|(key, segments)| {
            if (key.0[0] as usize) < first_block || is_same(&same, key) {
                return true;
            }
            let Some(text) = texts.get(key) else {
                return false;
            };
            segments.retain_mut(|segment| {
                segment.range.start = floor_boundary(text, segment.range.start);
                segment.range.end = floor_boundary(text, segment.range.end);
                segment.range.start < segment.range.end
            });
            !segments.is_empty()
        });

        let added: usize = current
            .iter()
            .zip(&shown)
            .map(|((_, text), shown)| text[*shown..].chars().count())
            .sum();
        if added == 0 {
            return false;
        }
        let units: Vec<(usize, Range<usize>)> = current
            .iter()
            .zip(&shown)
            .enumerate()
            .filter(|(_, ((_, text), shown))| **shown < text.len())
            .flat_map(|(ix, ((_, text), shown))| {
                fade_units(text, *shown, text.len())
                    .into_iter()
                    .map(move |range| (ix, range))
            })
            .collect();

        self.pace(now);
        self.backlog = (self.backlog + units.len() as f32).min(MAX_BACKLOG);
        for (ix, range) in units {
            let key = &current[ix].0;
            let segment = Segment {
                range,
                order: self.scheduled,
                start: None,
            };
            self.scheduled += 1;
            match self.leaves.iter_mut().find(|(leaf, _)| leaf == key) {
                Some((_, segments)) => segments.push(segment),
                None => self.leaves.push((key.clone(), vec![segment])),
            }
        }
        added > ONE_SHOT_CHARS
    }

    pub(super) fn frame(&mut self, now: Instant, reduce_motion: bool) -> Option<Rc<FadeFrame>> {
        if reduce_motion || self.leaves.is_empty() {
            self.clear();
            return None;
        }
        self.pace(now);
        let (scheduled, backlog) = (self.scheduled, self.backlog);
        let mut leaves = Vec::with_capacity(self.leaves.len());
        let mut reached: Option<(u64, LeafPlace)> = None;
        let mut waiting: Option<(u64, LeafPlace)> = None;
        self.leaves.retain_mut(|(key, segments)| {
            let mut fades = Vec::with_capacity(segments.len());
            let mut leaf_reached = None;
            let mut leaf_waiting = None;
            segments.retain_mut(|segment| {
                if segment.start.is_none() && (scheduled - segment.order) as f32 >= backlog {
                    segment.start = Some(now);
                }
                let place = (segment.order, segment.range.start);
                let Some(start) = segment.start else {
                    leaf_waiting = leaf_waiting.min(Some(place)).or(Some(place));
                    fades.push((segment.range.clone(), 1.));
                    return true;
                };
                leaf_reached = leaf_reached.max(Some(place));
                let elapsed = now.saturating_duration_since(start);
                if elapsed >= WORD_SETTLE {
                    return false;
                }
                fades.push((segment.range.clone(), (1. - opacity(elapsed)).clamp(0., 1.)));
                true
            });
            if let Some((order, offset)) = leaf_reached
                && reached.as_ref().is_none_or(|(last, _)| order > *last)
            {
                reached = Some((order, (key.clone(), offset)));
            }
            if let Some((order, offset)) = leaf_waiting
                && waiting.as_ref().is_none_or(|(first, _)| order < *first)
            {
                waiting = Some((order, (key.clone(), offset)));
            }
            if fades.is_empty() {
                return false;
            }
            fades.sort_by_key(|(range, _)| range.start);
            leaves.push((key.clone(), fades));
            true
        });
        let frontier = waiting.map(|(_, first)| reached.map_or(first, |(_, last)| last));
        (!leaves.is_empty()).then(|| Rc::new(FadeFrame { leaves, frontier }))
    }
}

pub(super) struct FadeFrame {
    leaves: Vec<(LeafKey, Fades)>,
    frontier: Option<LeafPlace>,
}

impl FadeFrame {
    pub(super) fn frontier(&self) -> Option<(&[u32], u32, usize)> {
        let ((path, line), offset) = self.frontier.as_ref()?;
        Some((path, *line, *offset))
    }

    pub(super) fn run(&self, path: &[u32], line: u32, base: usize, len: usize) -> Fades {
        let Some((_, fades)) = self
            .leaves
            .iter()
            .find(|((leaf, leaf_line), _)| *leaf_line == line && leaf.as_slice() == path)
        else {
            return Vec::new();
        };
        let end = base + len;
        fades
            .iter()
            .filter(|(range, _)| range.start < end && range.end > base)
            .map(|(range, fade)| {
                (
                    range.start.max(base) - base..range.end.min(end) - base,
                    *fade,
                )
            })
            .collect()
    }
}

pub(super) fn on_chars(text: &str, fades: Fades) -> Fades {
    let mut whole: Fades = Vec::with_capacity(fades.len());
    for (range, fade) in fades {
        let mut start = range.start.min(text.len());
        while !text.is_char_boundary(start) {
            start -= 1;
        }
        let mut end = range.end.min(text.len());
        while !text.is_char_boundary(end) {
            end += 1;
        }
        if start == end {
            continue;
        }
        match whole.last_mut() {
            Some((last, last_fade)) if start < last.end => {
                last.end = last.end.max(end);
                *last_fade = last_fade.max(fade);
            }
            _ => whole.push((start..end, fade)),
        }
    }
    whole
}

pub(super) fn fade_highlights(
    highlights: &[(Range<usize>, RunStyle)],
    fades: &[(Range<usize>, f32)],
) -> Vec<(Range<usize>, RunStyle)> {
    fn at<T: Copy>(runs: &mut &[(Range<usize>, T)], pos: usize) -> (Option<T>, usize) {
        while let Some(((range, value), rest)) = runs.split_first() {
            if range.start > pos {
                return (None, range.start);
            }
            if range.end > pos {
                return (Some(*value), range.end);
            }
            *runs = rest;
        }
        (None, usize::MAX)
    }

    let mut text = highlights;
    let mut opacity = fades;
    let mut output: Vec<(Range<usize>, RunStyle)> = Vec::with_capacity(text.len() + opacity.len());
    let mut start = 0;
    loop {
        let (style, text_end) = at(&mut text, start);
        let (fade, fade_end) = at(&mut opacity, start);
        let end = text_end.min(fade_end);
        if end == usize::MAX {
            return output;
        }
        if style.is_some() || fade.is_some() {
            let mut style = style.unwrap_or_default();
            if let Some(fade) = fade {
                style.alpha = Some(((1. - fade.clamp(0., 1.)) * 255.).round() as u8);
            }
            if let Some((previous, value)) = output.last_mut()
                && previous.end == start
                && *value == style
            {
                previous.end = end;
            } else {
                output.push((start..end, style));
            }
        }
        start = end;
    }
}

pub(super) fn surround_opacity(fades: &[(Range<usize>, f32)], len: usize) -> f32 {
    let mut covered = 0;
    let mut fade_out = 1f32;
    for (range, fade) in fades {
        if range.start > covered {
            return 1.;
        }
        covered = range.end;
        fade_out = fade_out.min(*fade);
    }
    if fades.is_empty() || covered < len {
        return 1.;
    }
    1. - fade_out
}

fn leaf_texts(
    blocks: &[BlockNode],
    first_block: usize,
    same: &[(Vec<u32>, u32)],
) -> Vec<(LeafKey, String)> {
    let mut texts = Vec::new();
    for (offset, block) in blocks.iter().enumerate() {
        block.for_each_segment_at(first_block + offset, &mut |path, line, text, kind| {
            if kind == SegmentKind::Code && is_same_line(same, path, line) {
                return;
            }
            texts.push(((path.to_vec(), line), text.to_string()));
        });
    }
    texts
}

fn same_code_lines(
    old: &[BlockNode],
    new: &[BlockNode],
    first_block: usize,
) -> Vec<(Vec<u32>, u32)> {
    fn children(node: &BlockNode) -> Option<&[BlockNode]> {
        match node {
            BlockNode::Root { children }
            | BlockNode::Blockquote { children }
            | BlockNode::List { children, .. }
            | BlockNode::ListItem { children, .. }
            | BlockNode::Directive { children, .. } => Some(children),
            _ => None,
        }
    }
    fn walk(
        old: &BlockNode,
        new: &BlockNode,
        path: &mut Vec<u32>,
        same: &mut Vec<(Vec<u32>, u32)>,
    ) {
        match (old, new) {
            (BlockNode::CodeBlock(old), BlockNode::CodeBlock(new))
                if old.formula.text().is_none() && new.formula.text().is_none() =>
            {
                let (old, new) = (old.prepared(), new.prepared());
                let lines = (0..old.lines.len().min(new.lines.len()))
                    .take_while(|&ix| old.line(ix) == new.line(ix))
                    .count();
                if lines > 0 {
                    same.push((path.clone(), lines as u32));
                }
            }
            _ => {
                if let (Some(old), Some(new)) = (children(old), children(new)) {
                    for (ix, (old, new)) in old.iter().zip(new).enumerate() {
                        path.push(ix as u32);
                        walk(old, new, path, same);
                        path.pop();
                    }
                }
            }
        }
    }
    let mut same = Vec::new();
    for (offset, (old, new)) in old.iter().zip(new).enumerate() {
        walk(
            old,
            new,
            &mut vec![(first_block + offset) as u32],
            &mut same,
        );
    }
    same
}

fn is_same_line(same: &[(Vec<u32>, u32)], path: &[u32], line: u32) -> bool {
    same.iter()
        .any(|(at, lines)| line < *lines && at.as_slice() == path)
}

fn is_same(same: &[(Vec<u32>, u32)], (path, line): &LeafKey) -> bool {
    is_same_line(same, path, *line)
}

fn floor_boundary(text: &str, ix: usize) -> usize {
    let mut ix = ix.min(text.len());
    while !text.is_char_boundary(ix) {
        ix -= 1;
    }
    ix
}

fn fade_units(text: &str, start: usize, end: usize) -> Vec<Range<usize>> {
    let mut units = Vec::new();
    let mut unit_start = start;
    let mut unit_has_glyph = false;
    let mut previous = text[..start].chars().next_back();
    for (ix, c) in text[start..end].char_indices() {
        let position = start + ix;
        let starts_unit = unit_has_glyph
            && !c.is_whitespace()
            && (is_cjk(c) || previous.is_some_and(|p| p.is_whitespace() || is_cjk(p)));
        if starts_unit {
            units.push(unit_start..position);
            unit_start = position;
            unit_has_glyph = false;
        }
        unit_has_glyph |= !c.is_whitespace();
        previous = Some(c);
    }
    if unit_start < end {
        units.push(unit_start..end);
    }
    units
}

fn is_cjk(c: char) -> bool {
    matches!(
        u32::from(c),
        0x3040..=0x30FF // Hiragana, Katakana
            | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
            | 0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0xAC00..=0xD7AF // Hangul syllables
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0x20000..=0x2FA1F // CJK Unified Ideographs Extensions B and later
    )
}
