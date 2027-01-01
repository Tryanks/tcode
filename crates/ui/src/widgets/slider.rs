use crate::scene::{Control, Skin, fraction};
use crate::ui_prelude::*;
use fuju::{AccessAction, Button, Event, Point, Rect, Role, ValueRange};
use fuju::{BoxShadow, Color};

type SetLevel = Box<dyn FnMut(usize, &mut ClientUi)>;

pub(crate) struct SliderState {
    max: usize,
    value: usize,
    bounds: Rect,
    dragging: bool,
    changed: SetLevel,
}

impl SliderState {
    pub(crate) fn new(
        max: usize,
        value: usize,
        changed: impl FnMut(usize, &mut ClientUi) + 'static,
    ) -> Self {
        Self {
            max,
            value,
            bounds: Rect::default(),
            dragging: false,
            changed: Box::new(changed),
        }
    }
    pub(crate) fn value(&self) -> usize {
        self.value
    }

    fn point(&self, p: Point) -> usize {
        let width = (self.bounds.width - END_INSET * 2.).max(1.);
        let offset = (p.x - self.bounds.x - END_INSET) / width;
        (self.max as f32 * offset.clamp(0., 1.)).round() as usize
    }

    fn handle(&mut self, event: &Event, cx: &mut ModelCx<Self>) {
        let before = self.dragging;
        let value = match event {
            Event::PointerDown {
                button: Button::Primary,
                position,
                ..
            } => {
                self.dragging = true;
                cx.capture_pointer();
                self.point(*position)
            }
            Event::PointerMove(position) if self.dragging => self.point(*position),
            Event::PointerUp {
                button: Button::Primary,
                position,
                ..
            } if self.dragging => {
                self.dragging = false;
                self.point(*position)
            }
            Event::PointerCancel if self.dragging => {
                self.dragging = false;
                self.value
            }
            Event::Key {
                key, down: true, ..
            } => match key.as_str() {
                "ArrowRight" | "ArrowUp" => self.value + 1,
                "ArrowLeft" | "ArrowDown" => self.value.saturating_sub(1),
                "Home" => 0,
                "End" => self.max,
                _ => return,
            },
            Event::Access(AccessAction::SetNumber(value)) => value.round() as usize,
            _ => return,
        }
        .min(self.max);
        cx.stop_propagation();
        if self.value != value {
            self.value = value;
            (self.changed)(value, cx);
            cx.changed();
        } else if before != self.dragging {
            cx.changed();
        }
    }
}

const TRACK_HEIGHT: f32 = 24.;
const THUMB_SIZE: f32 = 28.;
const THUMB_PRESSED_SIZE: f32 = 32.;
const TICK_SIZE: f32 = 4.;
const END_INSET: f32 = TRACK_HEIGHT / 2. + 1.;

pub struct Slider {
    state: Model<SliderState>,
    style: Skin,
    fill: Option<Color>,
    disabled: bool,
    accessibility_label: Option<SmolStr>,
}

impl Slider {
    pub(crate) fn read_only(range: ValueRange, theme: &crate::theme::Theme) -> Block {
        let share = if range.max > range.min {
            ((range.value - range.min) / (range.max - range.min)).clamp(0., 1.) as f32
        } else {
            0.
        };
        Self::range(range)
            .disabled(true)
            .height(8.)
            .pill()
            .background(theme.muted)
            .clip()
            .child(
                block()
                    .fill_height()
                    .width(fraction(share))
                    .pill()
                    .background(theme.primary),
            )
    }

    fn range(range: ValueRange) -> Block {
        let mut slider = block().role(Role::Slider);
        slider.accessibility().range = Some(range);
        slider
    }

    pub(crate) fn new(state: &Model<SliderState>) -> Self {
        Self {
            state: state.clone(),
            style: Skin::default(),
            fill: None,
            disabled: false,
            accessibility_label: None,
        }
    }
    pub fn aria_label(mut self, label: impl Into<SmolStr>) -> Self {
        self.accessibility_label = Some(label.into());
        self
    }
    pub fn fill(mut self, color: impl Into<Color>) -> Self {
        self.fill = Some(color.into());
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

crate::impl_styled!(Slider => style);

impl Control for Slider {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let state = self.state.read(cx);
        let steps = state.max;
        let value = state.value;
        let dragging = state.dragging;
        let ratio = |i: usize| i as f32 / steps.max(1) as f32;
        let target = ratio(value);
        let entity_id = self.state.id();
        let motion_id = |name: &'static str| ViewKey::from((name, entity_id));
        let filled = crate::motion::transition(
            motion_id("slider-fill"),
            target,
            crate::motion::Curve::new(if dragging {
                std::time::Duration::ZERO
            } else {
                crate::motion::STEP
            }),
            window,
            cx,
        );
        let raised = window.local(("slider-thumb-raised", entity_id), cx, |_, _| false);
        let thumb_size = crate::motion::step(
            motion_id("slider-thumb-size"),
            if (*raised.read(cx) || dragging) && !self.disabled {
                THUMB_PRESSED_SIZE
            } else {
                THUMB_SIZE
            },
            window,
            cx,
        );

        let opacity = crate::motion::step(
            motion_id("slider-dim"),
            if self.disabled { 0.6 } else { 1. },
            window,
            cx,
        );
        let theme = cx.theme();
        let fill = self.fill.unwrap_or(theme.primary);
        let foreground = theme.foreground;
        let ticks = (0..=steps).map(|index| {
            let at = ratio(index);
            block()
                .absolute()
                .top((TRACK_HEIGHT - TICK_SIZE) / 2.)
                .left(fraction(at))
                .margin_left(-TICK_SIZE / 2.)
                .size(TICK_SIZE)
                .pill()
                .background(if at <= filled {
                    fuju::Color::hsla(0., 0., 1., 0.3)
                } else {
                    foreground.opacity(0.35)
                })
        });
        let rail = || {
            block()
                .absolute()
                .top(0.0)
                .bottom(0.0)
                .left(END_INSET)
                .right(END_INSET)
        };

        let layout = self.state.clone();
        let state = self.state;
        let focus = crate::motion::focus_ring::handle(&entity_id.into(), window, cx);
        let slider = Self::range(ValueRange::new(0., steps as f64, value as f64, 1.))
            .id(entity_id)
            .on_layout(move |bounds, _, cx| layout.update(cx, |state, _| state.bounds = bounds))
            .when(!self.disabled, |this| {
                this.focus_target(&focus)
                    .pointer()
                    .on_input(false, move |event, _, _, cx| {
                        state.update(cx, |state, cx| state.handle(event, cx))
                    })
            })
            .when_some(self.accessibility_label, |this, label| {
                this.aria_label(label)
            })
            .disabled(self.disabled)
            .fill_width()
            .height(THUMB_SIZE)
            .refine_style(&self.style)
            .opacity(opacity)
            .child(kids!(
                block()
                    .disabled(self.disabled)
                    .fill()
                    .horizontal()
                    .items_center()
                    .when(!self.disabled, |this| this.pointer()),
                kids!(
                    block()
                        .fill_width()
                        .height(TRACK_HEIGHT)
                        .pill()
                        .clip()
                        .background(foreground.opacity(0.1)),
                    rail().child(
                        block()
                            .absolute()
                            .top(0.0)
                            .bottom(0.0)
                            .left(-END_INSET)
                            .right(fraction(1. - filled))
                            .corners(fuju::Corners::new(END_INSET, 0., 0., END_INSET))
                            .background(fill),
                    ),
                    rail().children(ticks)
                ),
                block()
                    .absolute()
                    .top(0.0)
                    .bottom(0.0)
                    .left(END_INSET)
                    .right(END_INSET)
                    .child(
                        block()
                            .disabled(self.disabled)
                            .absolute()
                            .top((THUMB_SIZE - thumb_size) / 2.)
                            .left(fraction(filled))
                            .margin_left(-thumb_size / 2.)
                            .size(thumb_size)
                            .pill()
                            .border(0.5)
                            .border_color(foreground.opacity(0.15))
                            .background(fuju::Color::WHITE)
                            .shadow(vec![BoxShadow {
                                color: fuju::Color::hsla(0., 0., 0., 0.1),
                                offset: fuju::Point::new(0., 0.),
                                blur: 2.,
                                spread: 0.,
                                inset: false,
                            }])
                            .when(!self.disabled, |this| {
                                this.on_hover(move |hovered, _, cx| {
                                    raised.update(cx, |raised, cx| {
                                        if *raised != *hovered {
                                            *raised = *hovered;
                                            cx.changed();
                                        }
                                    })
                                })
                            }),
                    )
            ));
        crate::motion::focus_ring::Ringed::new(
            slider,
            &focus,
            fuju::Corners::all(THUMB_SIZE / 2.),
            cx,
        )
    }
}
