use super::super::*;
use fuju::{Point, Rect, Touch};
const CHOICE_GAP: f32 = 8.;

pub(in super::super) struct SteerGesture {
    position: Point,
    bounds: Rect,
    revealed: bool,
    _hold: Task<()>,
}

impl SteerGesture {
    pub(in super::super) fn armed(&self) -> bool {
        self.position.y < self.bounds.y - CHOICE_GAP
    }

    fn queues(&self) -> bool {
        !self.armed() && self.position.y <= self.bounds.bottom()
    }
}

impl Composer {
    pub(in super::super) fn render_steer_gesture(&self, cx: &mut ModelCx<Self>) -> Widget {
        let composer = cx.owner();
        let touch = block()
            .fill_abs()
            .on_input(false, move |event, info, window, cx| {
                let fuju::Event::Touch { phase, .. } = *event else {
                    return;
                };
                composer.update(cx, |this, cx| {
                    match phase {
                        Touch::Start => this.begin_steer_gesture(info.bounds, info.position, cx),
                        Touch::Move => this.move_steer_gesture(info.position, cx),
                        Touch::End | Touch::Cancel => {
                            this.end_steer_gesture(phase, info.position, window, cx)
                        }
                    }
                    cx.stop_propagation();
                });
            });
        let choices = self.steer_gesture.as_ref().map(|gesture| Choices {
            bounds: gesture.bounds,
            armed: gesture.armed(),
            queues: gesture.queues(),
            revealed: gesture.revealed,
        });
        kids!(
            block().fill_abs(),
            touch,
            crate::motion::Sampled::new(move |window, cx| {
                let revealed = crate::motion::shown(
                    "steer-choices",
                    choices.filter(|choices| choices.revealed).map(|_| ()),
                    window,
                    cx,
                );
                match (choices.filter(|choices| choices.revealed), revealed) {
                    (Some(choices), Some(shown)) => {
                        render_steer_choices(choices, shown.progress(), window, cx)
                    }
                    _ => crate::scene::block().widget(),
                }
            })
        )
        .widget()
    }

    fn begin_steer_gesture(&mut self, bounds: Rect, position: Point, cx: &mut ModelCx<Self>) {
        let hold = fuju::GestureSettings::default().long_press;
        let hold = cx.spawn(async move |this, cx| {
            cx.clock().sleep(hold).await;
            _ = this.update(cx, |this, cx| {
                this.update_steer_gesture(cx, |gesture| gesture.revealed = true);
            });
        });
        self.steer_gesture = Some(SteerGesture {
            position,
            bounds,
            revealed: false,
            _hold: hold,
        });
        cx.changed();
    }

    fn move_steer_gesture(&mut self, position: Point, cx: &mut ModelCx<Self>) {
        self.update_steer_gesture(cx, |gesture| {
            gesture.position = position;
            gesture.revealed |= position.y < gesture.bounds.y;
        });
    }

    fn update_steer_gesture(
        &mut self,
        cx: &mut ModelCx<Self>,
        change: impl FnOnce(&mut SteerGesture),
    ) {
        let Some(gesture) = self.steer_gesture.as_mut() else {
            return;
        };
        let was_armed = gesture.armed();
        change(gesture);
        let armed = gesture.armed();
        if armed && !was_armed {
            cx.haptic(crate::session::Haptic::LongPress);
        }
        cx.changed();
    }

    fn end_steer_gesture(
        &mut self,
        phase: Touch,
        position: Point,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let Some(mut gesture) = self.steer_gesture.take() else {
            return;
        };
        cx.changed();
        if phase == Touch::Cancel {
            return;
        }
        gesture.position = position;
        let steer = gesture.armed();
        if steer || gesture.queues() {
            let input = self.input.clone();
            self.submit(&input, steer, window, cx);
        }
    }
}

#[derive(Clone, Copy)]
struct Choices {
    bounds: Rect,
    armed: bool,
    queues: bool,
    revealed: bool,
}

fn render_steer_choices(
    gesture: Choices,
    progress: f32,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let choices = vstack()
        .gap(CHOICE_GAP)
        .children([true, false].map(|steer| {
            let id = if steer {
                "steer-gesture-steer"
            } else {
                "steer-gesture-queue"
            };
            let selected = if steer { gesture.armed } else { gesture.queues };
            let label = tr!(if steer {
                "mobile.steer"
            } else {
                "mobile.queue"
            });
            let hint = tr!(match (steer, selected) {
                (true, true) => "mobile.release_to_steer",
                (false, true) => "mobile.release_to_queue",
                (true, false) => "mobile.steer",
                (false, false) => "mobile.queue",
            });
            let glide =
                |part: &'static str, color: Color, window: &mut Surface, cx: &mut ClientUi| {
                    crate::motion::step((id, part), color, window, cx)
                };
            let theme = cx.theme().clone();
            let pick = |on: Color, off: Color| if selected { on } else { off };
            let border = glide("border", pick(theme.primary, theme.border), window, cx);
            let fill = glide("fill", pick(theme.primary, theme.popover), window, cx);
            let glyph = glide(
                "glyph",
                pick(theme.primary_foreground, theme.foreground),
                window,
                cx,
            );
            let hint_color = glide("hint", pick(theme.primary, theme.foreground), window, cx);
            let content = kids!(
                block().fill().center(),
                block()
                    .size(40.)
                    .pill()
                    .border(1.)
                    .border_color(border)
                    .background(fill)
                    .ink(glyph)
                    .shadow_lg()
                    .center()
                    .child(Icon::new(IconName::ArrowUp).size(18.)),
                crate::material::overlay_contour(block(), cx)
                    .absolute()
                    .right(52.)
                    .pad_x(cx.theme().tokens.spacing.sm)
                    .pad_y(cx.theme().tokens.spacing.xs)
                    .round(crate::material::radius_chip(cx))
                    .single_line()
                    .text_xs_tok(cx)
                    .ink(hint_color)
                    .child(fade_text(hint))
            )
            .widget();
            let content = block()
                .fill()
                .when(steer, |el| el.top((52. * (1. - progress)).max(0.)))
                .opacity(progress)
                .child(content)
                .widget();
            crate::material::accessible_clickable(block(), id, Role::Button, label, cx)
                .dbg(id)
                .width(gesture.bounds.width)
                .height(gesture.bounds.height)
                .child(content)
                .widget()
        }));
    block()
        .popup(fuju::PopupOptions {
            mode: fuju::PopupMode::Passive,
            placement: fuju::Placement::At(Point::new(
                gesture.bounds.x,
                gesture.bounds.y - gesture.bounds.height - CHOICE_GAP,
            )),
            ..Default::default()
        })
        .child(choices)
        .widget()
}
