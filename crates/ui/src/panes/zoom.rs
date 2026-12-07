use gpui::{
    AnyElement, App, Bounds, ElementId, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Styled as _, Window, div, point, px,
};
use gpui_base::FocusTrapElement as _;
use gpui_base::motion::Interpolate as _;

use super::ThreadPanel;

const APPEAR: std::time::Duration = std::time::Duration::from_millis(200);

/// The pane zoomed over the whole chat column: it grows out of its slot until
/// it covers the column over [`APPEAR`], and shrinks back into its
/// slot as the zoom ends. The other panes stay where they are, drawn beneath
/// it and shielded, so they take no pointer and no drop; the dock's tree and
/// its shares never change for it.
///
/// gpui-base's zoom (`DockArea::set_zoomed_in`) draws the zoomed group alone
/// in the area's frame in place of the tree: it cannot keep the other panes
/// drawn beneath it, nor draw the group anywhere between its slot and the
/// frame. So the shell draws the pane over the dock itself, and the dock is
/// never zoomed.
///
/// The pane is drawn over the column from the frame the zoom starts until the
/// frame it is back in its slot, and laid out at the column's size all that
/// time, clipped to where it has grown, so it reflows once on the way in and
/// once on the way out. Its slot keeps a placeholder of the slot's size
/// meanwhile (`ThreadTabs::render_active_panel`). Being drawn under another
/// parent, the pane's own keyed state starts over in each of those two frames
/// (see `ThreadPanes`); the panes beneath it and its slot keep theirs.
///
/// The panes beneath stay laid out with their tab stops, so the pane is a
/// focus trap while it is drawn over them: Tab cycles inside it.
#[derive(Default)]
pub(crate) struct Zoom {
    current: Option<Zoomed>,
    generation: u64,
}

struct Zoomed {
    pane: Entity<ThreadPanel>,
    /// Zoomed in, or on its way in; otherwise on its way back to its slot.
    zoomed: bool,
    generation: u64,
    progress: f32,
    trap: FocusHandle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PaneZoom {
    pub(crate) overlaid: bool,
    pub(crate) beneath: bool,
}

impl Zoom {
    pub(crate) fn pane(&self) -> Option<&Entity<ThreadPanel>> {
        self.current.as_ref().map(|zoomed| &zoomed.pane)
    }

    pub(crate) fn is_zoomed(&self) -> bool {
        self.current.as_ref().is_some_and(|zoomed| zoomed.zoomed)
    }

    pub(crate) fn of(&self, pane: &Entity<ThreadPanel>) -> PaneZoom {
        PaneZoom {
            overlaid: self.pane() == Some(pane),
            beneath: self.pane().is_some_and(|zoomed| zoomed != pane),
        }
    }

    pub(crate) fn zoom_in(&mut self, pane: Entity<ThreadPanel>, cx: &App) {
        self.generation += 1;
        self.current = Some(Zoomed {
            pane,
            zoomed: true,
            generation: self.generation,
            progress: 0.,
            trap: cx.focus_handle(),
        });
    }

    pub(crate) fn toggle(&mut self) {
        if let Some(zoomed) = &mut self.current {
            zoomed.zoomed = !zoomed.zoomed;
        }
    }

    pub(crate) fn zoom_out(&mut self) {
        if let Some(zoomed) = &mut self.current {
            zoomed.zoomed = false;
        }
    }

    pub(crate) fn land(&mut self) {
        self.current = None;
    }

    pub(crate) fn sample(&mut self, window: &mut Window, cx: &mut App) {
        let Some(zoomed) = &mut self.current else {
            return;
        };
        let sample = crate::motion::appear(
            ElementId::NamedInteger("pane-zoom".into(), zoomed.generation),
            zoomed.zoomed,
            APPEAR,
            window,
            cx,
        );
        if sample.should_render() {
            zoomed.progress = sample.progress;
        } else {
            self.current = None;
        }
    }

    pub(crate) fn render(&self, area: Bounds<Pixels>, cx: &App) -> Option<AnyElement> {
        let zoomed = self.current.as_ref()?;
        let slot = zoomed.pane.read(cx).slot();
        let from = Bounds::new(slot.origin - area.origin, slot.size);
        let to = Bounds::new(point(px(0.), px(0.)), area.size);
        let at = from.interpolate(&to, zoomed.progress);
        Some(
            div()
                .absolute()
                .inset_0()
                .child(crate::motion::shield())
                .child(
                    div()
                        .debug_selector(|| "zoomed-pane".into())
                        .absolute()
                        .left(at.origin.x)
                        .top(at.origin.y)
                        .w(at.size.width)
                        .h(at.size.height)
                        .overflow_hidden()
                        .bg(crate::material::opaque_canvas(cx)
                            .blend(crate::material::content_surface(cx)))
                        .shadow_sm()
                        .child(
                            div()
                                .absolute()
                                .left(-at.origin.x)
                                .top(-at.origin.y)
                                .w(area.size.width)
                                .h(area.size.height)
                                .child(zoomed.pane.clone()),
                        )
                        .focus_trap("pane-zoom", &zoomed.trap),
                )
                .into_any_element(),
        )
    }
}
