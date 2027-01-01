use crate::scene::{Control, canvas};
use crate::ui_prelude::*;
use fuju::{PanOrigin, Placement, Point, PointerEvents, PopupMode};

pub(crate) struct MiddleAutoscroll;

impl Control for MiddleAutoscroll {
    fn compose(self, _: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let theme = cx.theme();
        let colors = (theme.foreground.opacity(0.7), theme.popover, theme.border);
        Widget::retained(None, move |branch, key, page, text| {
            let page = page.clone();
            branch.bind_by(
                key,
                (colors, text.clone()),
                PartialEq::eq,
                move |ui, properties| {
                    let origin = ui.window().middle_scroll();
                    ui.compose(
                        move |rx: &fuju::Rx| (origin.get(rx), properties.cloned(rx)),
                        move |branch, (origin, ((ink, surface, border), text))| {
                            if let Some(PanOrigin {
                                position,
                                horizontal,
                                vertical,
                                ..
                            }) = origin
                            {
                                let at = position - Point::new(15., 15.);
                                let marker = canvas(move |canvas| {
                                    let mut path = fuju::Path::new();
                                    if vertical {
                                        path.move_to(Point::new(10., 8.))
                                            .line_to(Point::new(14., 4.))
                                            .line_to(Point::new(18., 8.));
                                        path.move_to(Point::new(10., 20.))
                                            .line_to(Point::new(14., 24.))
                                            .line_to(Point::new(18., 20.));
                                    }
                                    if horizontal {
                                        path.move_to(Point::new(8., 10.))
                                            .line_to(Point::new(4., 14.))
                                            .line_to(Point::new(8., 18.));
                                        path.move_to(Point::new(20., 10.))
                                            .line_to(Point::new(24., 14.))
                                            .line_to(Point::new(20., 18.));
                                    }
                                    canvas.path(path, ink, 1.5);
                                    canvas.fill(fuju::Rect::new(12., 12., 4., 4.), ink, 2.);
                                })
                                .test_id(|| "middle-autoscroll-marker".to_owned())
                                .popup(crate::overlay::floating(
                                    PopupMode::Passive,
                                    Placement::At(at),
                                ))
                                .pointer_events(PointerEvents::None)
                                .size(30.)
                                .pill()
                                .background(surface)
                                .border(1.)
                                .border_color(border);
                                marker.widget().place(0, branch, &text, &page);
                            }
                        },
                    );
                },
            );
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Component, Interactive as _, Scroller};
    use crate::scroll::ScrollableElement as _;
    use crate::test_frames::Driver;
    use crate::widgets::input::{Input, InputState};

    struct Page {
        scroll: Scroller,
        field: Model<InputState>,
    }

    impl Component for Page {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            block()
                .width(300.)
                .height(300.)
                .horizontal()
                .child(MiddleAutoscroll)
                .child(
                    block()
                        .id("long")
                        .width(150.)
                        .fill_height()
                        .overflow_y_scroll_area()
                        .track_scroll(&self.scroll)
                        .child(
                            block()
                                .test_id(|| "field".into())
                                .child(Input::new(&self.field)),
                        )
                        .child(block().height(3000.).fixed()),
                )
                .child(
                    block()
                        .id("short")
                        .width(150.)
                        .fill_height()
                        .overflow_y_scroll_area()
                        .child(block().height(50.).fixed()),
                )
        }
    }

    fn hold_middle(cx: &mut Driver, at: Point, to: Point) {
        cx.press(at, fuju::Button::Middle, fuju::Modifiers::default());
        cx.move_to(to, fuju::Modifiers::default());
        next_frame(cx);
    }
    fn release_middle(cx: &mut Driver, at: Point) {
        cx.release(at, fuju::Button::Middle, fuju::Modifiers::default());
    }
    fn next_frame(cx: &mut Driver) {
        cx.advance(std::time::Duration::from_millis(16));
    }

    fn marked(cx: &mut Driver) -> bool {
        cx.bounds("middle-autoscroll-marker").is_some()
    }

    #[test]
    fn holding_the_middle_button_scrolls_the_area_under_the_press() {
        let cx = &mut crate::test_frames::Driver::new();
        cx.with_client(crate::test_client::init);
        let (page, cx) = cx.mount(|window, cx| Page {
            scroll: Scroller::new(),
            field: cx.model(|cx| InputState::new(window, cx)),
        });
        crate::test_frames::draw_settled(cx);
        let offset = |cx: &mut Driver| page.read_with(cx, |page, _| page.scroll.offset().y);

        let fits = fuju::Point::new(225., 150.);
        hold_middle(cx, fits, fuju::Point::new(225., 250.));
        assert!(
            !marked(cx),
            "a press over content that fits started an autoscroll"
        );
        release_middle(cx, fuju::Point::new(225., 250.));

        let field = cx.bounds("field").expect("the field is drawn").center();
        hold_middle(cx, field, fuju::Point::new(field.x, field.y + 150.));
        assert!(!marked(cx), "a press in a field started an autoscroll");
        release_middle(cx, fuju::Point::new(field.x, field.y + 150.));

        let press = fuju::Point::new(75., 150.);
        let below = fuju::Point::new(75., 250.);
        hold_middle(cx, press, below);
        assert!(marked(cx), "no marker where the autoscroll started");
        let scrolled = offset(cx);
        assert!(scrolled > 0., "the area did not scroll down");

        release_middle(cx, below);
        next_frame(cx);
        assert_eq!(
            offset(cx),
            scrolled,
            "the area went on scrolling after release"
        );
    }
}
