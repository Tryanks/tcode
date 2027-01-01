use super::*;
use std::{cell::Cell, time::Duration};

/// Only the focused editor can own a blink timer. Track the insertion point
/// separately from the paint cache so a repaint never restarts the clock.
#[derive(Default)]
pub(super) struct Blink {
    interval: Duration,
    overridden: bool,
    anchor: Option<(NodeId, u64, TextHit)>,
    timer: Option<Timer>,
    elapsed: Rc<Cell<bool>>,
    pub(super) dimmed: bool,
}

impl App {
    /// Set the time between changes of caret visibility in built-in editors.
    /// Use `None` or zero for a steady caret. An explicit choice takes precedence
    /// over native settings for this window. Custom hosts start with blinking off.
    pub fn set_caret_blink(&mut self, interval: Option<Duration>) {
        self.blink.overridden = true;
        self.blink_interval(interval.unwrap_or_default());
    }

    #[cfg(feature = "native")]
    pub(crate) fn system_caret_blink(&mut self, interval: Duration) {
        if !self.blink.overridden {
            self.blink_interval(interval);
        }
    }

    fn blink_interval(&mut self, interval: Duration) {
        if self.blink.interval != interval && !self.rt.is_failed() {
            self.blink.interval = interval;
            self.sync_caret(true);
        }
    }

    fn blinking_caret(&self) -> Option<(NodeId, u64, TextHit)> {
        if self.blink.interval.is_zero() || !self.window_focused {
            return None;
        }
        let id = self.focus?;
        let t = self.tree.borrow();
        let n = t.nodes.get(id)?;
        let e = n.editor.as_ref()?.borrow();
        if e.options.read_only
            || !e.selection().is_empty()
            || e.marked_range().is_some()
            || e.options.caret_color.unwrap_or(n.inherited_color).a == 0
            || n.effective_opacity <= 0.
            || n.viewport.is_empty()
        {
            return None;
        }
        let window = self.window_info();
        if window.occluded || window.suspended {
            return None;
        }
        let hit = e.caret_hit();
        let caret = n
            .world
            .bounds(n.text_layout.caret_rect(hit).offset(n.padding - e.offset));
        let visible = n
            .viewport
            .intersection(window.visual_viewport())
            .intersection(caret);
        if visible.is_empty() {
            return None;
        }
        let center = Point::new(
            visible.x + visible.width * 0.5,
            visible.y + visible.height * 0.5,
        );
        n.clips
            .iter()
            .all(|c| c.contains(center))
            .then_some((id, e.revision, hit))
    }

    pub(super) fn sync_caret(&mut self, restart: bool) {
        let anchor = self.blinking_caret();
        let blink = &mut self.blink;
        if restart || blink.anchor != anchor {
            if let Some(timer) = blink.timer.take() {
                self.rt.run(self.rt.root(), |cx| timer.cancel(cx));
            }
            blink.elapsed.set(false);
            if blink.dimmed {
                self.repaint_caret();
            }
            self.blink.dimmed = false;
            self.blink.anchor = anchor;
        } else if blink.elapsed.replace(false) {
            blink.timer = None;
            blink.dimmed = !blink.dimmed;
            self.repaint_caret();
        }
        let blink = &mut self.blink;
        if anchor.is_some() && blink.timer.is_none() {
            let elapsed = blink.elapsed.clone();
            blink.timer = Some(self.rt.run(self.rt.root(), |cx| {
                cx.after(blink.interval, move |_| elapsed.set(true))
            }));
        }
    }

    fn repaint_caret(&self) {
        if let Some((id, _, _)) = self.blink.anchor {
            let mut tree = self.tree.borrow_mut();
            if tree.nodes.contains_key(id) {
                tree.repaint(id);
            }
        }
    }
}
