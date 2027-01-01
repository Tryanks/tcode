//! Keep only complete paragraphs. A change inside a line can affect the
//! paragraph direction, shaping on either side and every following wrap.
use super::*;
use crate::text::RunKey;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

pub(crate) struct Revision {
    text: Arc<str>,
    width: f32,
    options: TextOptions,
    history: Option<Box<History>>,
    pub painted: Range<usize>,
    pub margin: f32,
}

// Very long wrapped paragraphs can have thousands of unchanged lines.
// Reuse only identical requests. Keep one bounded history per long view,
// and never send an unmasked password through it.
#[derive(Default)]
struct History {
    runs: HashMap<RunKey, (TextMetrics, bool)>,
    bytes: usize,
}

struct Measuring<'a> {
    system: &'a dyn TextSystem,
    history: RefCell<Box<History>>,
}

impl TextSystem for Measuring<'_> {
    fn measure(&self, text: &str, font: &Font) -> TextMetrics {
        if text.is_empty() || text.len() > 2048 {
            return self.system.measure(text, font);
        }
        let key = RunKey::new(&Arc::from(text), font);
        if let Some((hit, used)) = self.history.borrow_mut().runs.get_mut(&key) {
            *used = true;
            return hit.clone();
        }
        let result = self.system.measure(text, font);
        let mut history = self.history.borrow_mut();
        let bytes = text.len() + size_of_val(result.carets.as_slice());
        if history.bytes + bytes <= 4 * 1024 * 1024 && history.runs.len() < 4096 {
            history.bytes += bytes;
            history.runs.insert(key, (result.clone(), true));
        }
        result
    }
}

impl Revision {
    pub fn new(text: Arc<str>, width: f32, options: TextOptions) -> Self {
        Self {
            text,
            width,
            options,
            history: None,
            painted: 0..0,
            margin: 0.,
        }
    }
    pub fn typeset(
        mut self,
        previous: &mut Option<Box<Self>>,
        layout: &mut Rc<TextLayout>,
        system: &dyn TextSystem,
        font: &Font,
        spans: &[TextSpan],
    ) {
        if let Some(p) = previous.as_mut()
            && p.options == self.options
            && p.text == self.text
        {
            if p.width == self.width {
                return;
            }
            // A trial width cannot change the break points or glyphs of an
            // unwrapped document. Keep any earlier geometry snapshot intact.
            if !self.options.wrap && !self.options.ellipsis && self.options.max_lines == usize::MAX
            {
                let out = Rc::make_mut(layout);
                for line in &mut out.lines {
                    line.position(
                        self.width,
                        self.options,
                        !wrap::fits(line.metrics.width, self.width),
                    );
                }
                out.truncated = !wrap::fits(out.size.width, self.width);
                p.width = self.width;
                return;
            }
        }
        let measure = (self.text.len() > 4096 && self.options.wrap).then(|| Measuring {
            system,
            history: RefCell::new(
                previous
                    .as_mut()
                    .and_then(|p| p.history.take())
                    .unwrap_or_default(),
            ),
        });
        let system = measure.as_ref().map_or(system, |m| m as &dyn TextSystem);
        if !previous
            .as_ref()
            .is_some_and(|old| self.reflow(old, layout, system, font, spans))
        {
            *layout = Rc::new(TextLayout::styled(
                system,
                &self.text,
                font,
                self.width,
                self.options,
                spans,
            ));
        }
        if layout.lines.len() > 1 || self.text.len() > 256 {
            self.painted = 0..layout.lines.len();
            self.margin = spans.iter().fold(2. * font.size, |margin, span| {
                let size = span.style.font.as_ref().unwrap_or(font).size;
                margin.max(2. * size + span.style.rise.unwrap_or_default().abs())
            });
            self.history = measure.map(|m| {
                // Drop stale measurements without periodically throwing away
                // the whole stable prefix when the budget fills.
                let mut history = m.history.into_inner();
                history.runs.retain(|_, (_, used)| std::mem::take(used));
                history.bytes = history
                    .runs
                    .iter()
                    .map(|(k, (v, _))| k.text.len() + size_of_val(v.carets.as_slice()))
                    .sum();
                history
            });
            match previous.as_deref_mut() {
                Some(old) => *old = self,
                None => *previous = Some(Box::new(self)),
            }
        } else {
            *previous = None;
        }
    }
    fn reflow(
        &self,
        previous: &Self,
        layout: &mut Rc<TextLayout>,
        system: &dyn TextSystem,
        font: &Font,
        spans: &[TextSpan],
    ) -> bool {
        if previous.width != self.width
            || previous.options != self.options
            || objects::Replacements::needed(&self.text, spans)
            || objects::Replacements::needed(&previous.text, spans)
        {
            return false;
        }
        if layout.truncated || layout.lines.len() < 2 || self.options.max_lines != usize::MAX {
            return false;
        }
        let old = &previous.text;
        let new = &self.text;
        let mut shared = if new.starts_with(old.as_ref()) {
            old.len()
        } else {
            old.bytes()
                .zip(new.bytes())
                .take_while(|(a, b)| a == b)
                .count()
        };
        // Inserting LF after CR changes the start of the next paragraph.
        if shared > 0 && old.as_bytes()[shared - 1] == b'\r' {
            shared -= 1;
        }
        let lines = &layout.lines;
        let wrapped = |i: usize| i > 0 && lines[i - 1].range.end == lines[i].range.start;
        let mut head = lines.partition_point(|l| l.range.start <= shared) - 1;
        while wrapped(head) {
            head -= 1;
        }
        let start = lines[head].range.start;
        let mut tail = lines.len();
        let mut stop = new.len();
        // Spans use absolute offsets. A displaced suffix may have new styles.
        if spans.is_empty() || old.len() == new.len() {
            let suffix = old
                .bytes()
                .rev()
                .zip(new.bytes().rev())
                .take(old.len().min(new.len()) - shared)
                .take_while(|(a, b)| a == b)
                .count();
            tail = lines.partition_point(|l| l.range.start <= old.len() - suffix);
            while tail < lines.len() && wrapped(tail) {
                tail += 1;
            }
            if let Some(line) = lines.get(tail) {
                stop -= old.len() - line.range.start;
            }
        }
        if head == 0 && tail == lines.len() {
            return false;
        }
        // An application may still hold the last TextGeometry snapshot.
        let out = Rc::make_mut(layout);
        let suffix = out.lines.split_off(tail);
        out.lines.truncate(head);
        out.size.width = out.lines.iter().fold(0_f32, |w, l| w.max(l.metrics.width));
        out.size.height = out.lines.last().map_or(0., |l| l.top + l.height);
        let mut styles = SpanSweep::new(spans, new, start..stop);
        let mut pos = start;
        let last = suffix.is_empty().then_some((stop - start, 0));
        for (end, skip) in paragraph_breaks(&new[start..stop]).chain(last) {
            let end = start + end;
            let p = Paragraph::new(system, &new[pos..end], pos, font, self.options, &mut styles);
            p.layout(out, self.width, skip > 0);
            pos = end + skip;
        }
        for mut line in suffix {
            let rebase = |i| new.len() - (old.len() - i);
            line.range = rebase(line.range.start)..rebase(line.range.end);
            for run in &mut line.runs {
                run.range = rebase(run.range.start)..rebase(run.range.end);
            }
            line.top = out.size.height;
            line.baseline =
                line.top + (line.height + line.metrics.ascent - line.metrics.descent) / 2.;
            out.size.width = out.size.width.max(line.metrics.width);
            out.size.height += line.height;
            out.lines.push(line);
        }
        true
    }
}
