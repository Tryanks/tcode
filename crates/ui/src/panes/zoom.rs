use crate::motion::Interpolate as _;
use crate::session::Focus;
use crate::ui_prelude::*;
use fuju::Rect;

use super::ThreadPanel;

#[derive(Default)]
pub(crate) struct Zoom {
    current: Option<Zoomed>,
    generation: u64,
}

struct Zoomed {
    pane: Model<ThreadPanel>,
    zoomed: bool,
    generation: u64,
    progress: f32,
    trap: Focus,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PaneZoom {
    pub(crate) overlaid: bool,
    pub(crate) beneath: bool,
}

impl Zoom {
    pub(crate) fn pane(&self) -> Option<&Model<ThreadPanel>> {
        self.current.as_ref().map(|zoomed| &zoomed.pane)
    }

    pub(crate) fn is_zoomed(&self) -> bool {
        self.current.as_ref().is_some_and(|zoomed| zoomed.zoomed)
    }

    pub(crate) fn of(&self, pane: &Model<ThreadPanel>) -> PaneZoom {
        PaneZoom {
            overlaid: self.pane() == Some(pane),
            beneath: self.pane().is_some_and(|zoomed| zoomed != pane),
        }
    }

    pub(crate) fn zoom_in(&mut self, pane: Model<ThreadPanel>, cx: &ClientUi) {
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

    pub(crate) fn sample(&mut self, window: &mut Surface, cx: &mut ClientUi) {
        let Some(zoomed) = &mut self.current else {
            return;
        };
        let sample = crate::motion::appear(
            ViewKey::Indexed("pane-zoom".into(), zoomed.generation),
            zoomed.zoomed,
            window,
            cx,
        );
        if sample.should_render() {
            zoomed.progress = sample.progress;
        } else {
            self.current = None;
        }
    }

    pub(crate) fn render(&self, area: Rect, cx: &ClientUi) -> Option<Widget> {
        let zoomed = self.current.as_ref()?;
        let slot = zoomed.pane.read(cx).slot();
        let from = Rect::at(slot.origin() - area.origin(), slot.size());
        let to = Rect::at(fuju::Point::new(0., 0.), area.size());
        let at = from.interpolate(to, zoomed.progress);
        Some(
            kids!(
                block().fill_abs(),
                crate::motion::shield(),
                block()
                    .dbg("zoomed-pane")
                    .absolute()
                    .left(at.x)
                    .top(at.y)
                    .width(at.width)
                    .height(at.height)
                    .clip()
                    .background(
                        crate::material::opaque_canvas(cx)
                            .blend(crate::material::content_surface(cx))
                    )
                    .shadow_small()
                    .child(
                        block()
                            .absolute()
                            .left(-at.x)
                            .top(-at.y)
                            .width(area.width)
                            .height(area.height)
                            .child(zoomed.pane.clone()),
                    )
                    .id("pane-zoom")
                    .tab_scope(&zoomed.trap)
            )
            .widget(),
        )
    }
}
