use crate::ui_prelude::*;
use std::rc::Rc;
use std::time::Duration;

use crate::session::{ModelId, Subscription, Task};
use fuju::Rect;

use crate::widgets::Tooltip;

const TAPPED_STAYS: Duration = Duration::from_secs(3);

pub(crate) type TooltipBuilder = Rc<dyn Fn(&mut Surface, &mut ClientUi) -> Tooltip>;

#[derive(Default)]
pub(crate) struct TooltipOwner {
    pub(crate) hovered: std::cell::Cell<Option<usize>>,
}

struct Request {
    owner: (ModelId, usize),
    trigger_bounds: Rect,
    build: TooltipBuilder,
}

struct Shown {
    id: usize,
    owner: (ModelId, usize),
    trigger_bounds: Rect,
    tooltip: Tooltip,
}

pub(crate) struct TooltipHost {
    enabled: bool,
    shown: Option<Shown>,
    leaving: Vec<Shown>,
    owner: Option<(ModelId, Subscription)>,
    had_recent_tooltip: bool,
    epoch: usize,
    next_id: usize,
    show_task: Option<Task<()>>,
    hide_task: Option<Task<()>>,
}

impl TooltipHost {
    pub(crate) fn new(_: &mut Surface, cx: &mut ModelCx<Self>) -> Self {
        Self {
            enabled: !crate::window_seam::is_mobile(cx),
            shown: None,
            leaving: Vec::new(),
            owner: None,
            had_recent_tooltip: false,
            epoch: 0,
            next_id: 0,
            show_task: None,
            hide_task: None,
        }
    }

    pub(crate) fn of(_: &Surface, cx: &ClientUi) -> Option<Model<Self>> {
        cx.try_global::<crate::session::WeakModel<Self>>()?
            .upgrade()
    }

    pub(crate) fn request_show(
        &mut self,
        owner: &Model<TooltipOwner>,
        part: usize,
        trigger_bounds: Rect,
        build: TooltipBuilder,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        if !self.enabled {
            return;
        }
        self.hide_task = None;
        self.adopt(owner, cx);
        let request = Request {
            owner: (owner.id(), part),
            trigger_bounds,
            build,
        };
        let show_delay = Duration::from_millis(500);
        if self.shown.is_some() || self.had_recent_tooltip || show_delay.is_zero() {
            self.show_task = None;
            self.show(request, window, cx);
            return;
        }
        let epoch = self.next_epoch();
        self.show_task = Some(
            cx.spawn_in_after(window, show_delay, move |this, window, cx| {
                if this.epoch == epoch {
                    this.show(request, window, cx);
                }
            }),
        );
    }

    pub(crate) fn show_for_tap(
        &mut self,
        owner: &Model<TooltipOwner>,
        trigger_bounds: Rect,
        build: TooltipBuilder,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        self.hide(cx);
        self.adopt(owner, cx);
        let request = Request {
            owner: (owner.id(), 0),
            trigger_bounds,
            build,
        };
        self.show(request, window, cx);
        let epoch = self.next_epoch();
        self.hide_task = Some(cx.spawn_in_after(window, TAPPED_STAYS, move |this, _, cx| {
            if this.epoch == epoch {
                this.leave();
                cx.changed();
            }
        }));
    }

    pub(crate) fn request_hide(
        &mut self,
        owner: &Model<TooltipOwner>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        if !self.owns(owner.id()) {
            return;
        }
        self.show_task = None;
        if self.shown.is_none() {
            return;
        }
        let epoch = self.next_epoch();
        let grace_period = Duration::from_millis(120);
        self.had_recent_tooltip = true;
        self.hide_task = Some(cx.spawn_in_after(window, grace_period, move |this, _, cx| {
            if this.epoch == epoch {
                this.leave();
                this.had_recent_tooltip = false;
                cx.changed();
            }
        }));
    }

    pub(crate) fn hide(&mut self, cx: &mut ModelCx<Self>) {
        let changed = self.shown.is_some()
            || self.had_recent_tooltip
            || self.show_task.is_some()
            || self.hide_task.is_some();
        self.leave();
        self.owner = None;
        self.had_recent_tooltip = false;
        self.show_task = None;
        self.hide_task = None;
        if changed {
            cx.changed();
        }
    }

    fn owns(&self, owner: ModelId) -> bool {
        self.owner.as_ref().is_some_and(|(id, _)| *id == owner)
    }

    fn adopt(&mut self, owner: &Model<TooltipOwner>, cx: &mut ModelCx<Self>) {
        let id = owner.id();
        if self.owns(id) {
            return;
        }
        let released = cx.observe_release(owner, move |this, _, cx| {
            if this.owns(id) {
                this.hide(cx);
            }
        });
        self.owner = Some((id, released));
    }

    fn next_epoch(&mut self) -> usize {
        self.epoch += 1;
        self.epoch
    }

    fn show(&mut self, request: Request, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if self
            .shown
            .as_ref()
            .is_some_and(|shown| shown.owner == request.owner)
        {
            return;
        }
        self.leave();
        let tooltip = (request.build)(window, cx);
        self.next_id += 1;
        self.shown = Some(Shown {
            id: self.next_id,
            owner: request.owner,
            trigger_bounds: request.trigger_bounds,
            tooltip,
        });
        cx.changed();
    }

    fn leave(&mut self) {
        self.leaving.extend(self.shown.take());
    }

    fn layer(
        shown: &Shown,
        progress: f32,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> impl IntoWidget + use<> {
        block()
            .popup(fuju::PopupOptions {
                margin: 8.,
                gap: 4.,
                align: fuju::PopupAlign::Center,
                ..super::floating(
                    fuju::PopupMode::Passive,
                    fuju::Placement::Relative {
                        side: fuju::Side::Bottom,
                        bounds: Some(shown.trigger_bounds),
                    },
                )
            })
            .max_width((window.viewport_size().width - 16.).max(0.))
            .id(("tcode-tooltip", shown.id))
            .dbg("tooltip-surface")
            .child(shown.tooltip.surface(progress, window, cx))
    }
}

impl Component for TooltipHost {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let presence = |shown: &Shown, present: bool, window: &mut Surface, cx: &mut ClientUi| {
            crate::motion::appear(
                crate::scene::ViewKey::from(("tcode-tooltip-presence", shown.id)),
                present,
                window,
                cx,
            )
        };
        let mut leaving = Vec::with_capacity(self.leaving.len());
        for shown in std::mem::take(&mut self.leaving) {
            let sample = presence(&shown, false, window, cx);
            if sample.should_render() {
                leaving.push((shown, sample.progress));
            }
        }
        let mut layers = Vec::with_capacity(leaving.len() + 1);
        for (shown, progress) in &leaving {
            layers.push(Self::layer(shown, *progress, window, cx).widget());
        }
        self.leaving = leaving.into_iter().map(|(shown, _)| shown).collect();
        if let Some(shown) = self.shown.as_ref() {
            let progress = presence(shown, true, window, cx).progress;
            layers.push(Self::layer(shown, progress, window, cx).widget());
        }
        block().absolute().size(0.).children(layers)
    }
}
