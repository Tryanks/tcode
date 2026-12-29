use super::*;
use chrono::TimeZone;
use gpui::{Bounds, Point};
use gpui_base::plot::{
    Curve, Plot, PlotAppear, PlotElement, PlotHover, TooltipState,
    scale::{Scale, ScaleLinear, ScalePoint},
    shape::Area,
};

struct Trend {
    points: Vec<(String, f64, String)>,
    progress: f32,
    pointer: Option<(Pixels, f32)>,
    generation: u64,
}

impl UsagePage {
    pub(super) fn bucket_label(&self, at: u64, detailed: bool) -> String {
        let format = match (self.period, detailed) {
            (Period::Hours, true) => "%m/%d %H:%M",
            (Period::Hours, false) => "%H:%M",
            _ => "%m/%d",
        };
        Local
            .timestamp_millis_opt(at as i64)
            .unwrap()
            .format(format)
            .to_string()
    }

    pub(super) fn trend(&self, report: &UsageReport, narrow: bool, cx: &App) -> gpui::Div {
        let boundaries = &self.history.boundaries;
        let points: Vec<_> = boundaries
            .iter()
            .zip(&report.buckets)
            .map(|(&at, row)| {
                (
                    self.bucket_label(at, true),
                    self.view.amount(row),
                    self.view.display(row),
                )
            })
            .collect();
        if points.is_empty() {
            return div();
        }
        let last = points.len() - 1;
        let ticks = if narrow { 2 } else { 6 };
        let labels = h_flex()
            .justify_between()
            .w_full()
            .text_caption(cx)
            .children((0..=ticks).map(|i| self.bucket_label(boundaries[i * last / ticks], false)));
        let chart = Trend {
            points,
            progress: 1.,
            pointer: None,
            generation: boundaries[0] + self.view as u64,
        };
        kids!(
            v_flex().w_full().gap_1(),
            div().w_full().h(px(112.)).child(chart),
            labels
        )
    }
}

impl Trend {
    fn scale(&self, bounds: Bounds<Pixels>) -> ScalePoint<usize> {
        ScalePoint::new(0..self.points.len(), [0., bounds.size.width.into()])
    }
}

impl IntoElement for Trend {
    type Element = PlotElement<Self>;
    fn into_element(self) -> Self::Element {
        PlotElement::new(self)
    }
}

impl Plot for Trend {
    fn id(&self) -> Option<ElementId> {
        Some("usage-trend".into())
    }
    fn accessibility_label(&self) -> Option<SharedString> {
        Some(tr!("usage.title").into())
    }
    fn appear_generation(&self) -> Option<u64> {
        Some(self.generation)
    }
    fn appear(&mut self, appear: PlotAppear, _: &mut Window, _: &mut App) {
        self.progress = appear.progress();
    }
    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let height = f32::from(bounds.size.height);
        let x = self.scale(bounds);
        let peak = self.points.iter().map(|p| p.1).fold(0., f64::max);
        let y = ScaleLinear::new(
            [0., peak.max(f64::EPSILON)],
            [height, height * (1. - self.progress)],
        );
        let color = cx.theme().series(0);
        Area::new()
            .data(self.points.iter().enumerate())
            .curve(Curve::Linear)
            .x(move |(i, _)| x.tick_at(*i))
            .y0(height)
            .y1(move |(_, p)| y.tick(&p.1))
            .stroke(color)
            .fill(color.opacity(0.16))
            .paint(&bounds, window);
        if let Some((x, opacity)) = self.pointer {
            window.paint_quad(gpui::fill(
                Bounds::new(
                    bounds.origin + gpui::point(x, px(0.)),
                    gpui::size(px(1.), bounds.size.height),
                ),
                color.opacity(opacity),
            ));
        }
    }
    fn tooltip_state(
        &self,
        pos: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _: &App,
    ) -> Option<TooltipState> {
        let scale = self.scale(bounds);
        let index = scale.nearest_index(pos.x.into());
        Some(TooltipState::new(
            index,
            gpui::point(px(scale.tick_at(index)?), pos.y),
            vec![],
        ))
    }
    fn hover(&mut self, hover: Option<&PlotHover>, window: &mut Window, cx: &mut App) {
        self.pointer = hover.map(|h| {
            (
                h.glide("usage-pointer", h.state().cross_line.x, window, cx),
                h.progress(),
            )
        });
    }
    fn tooltip(
        &self,
        state: &TooltipState,
        _: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let (date, _, amount) = self.points.get(state.index)?;
        let (x, opacity) = self.pointer?;
        Some(
            div()
                .absolute()
                .top_1()
                .when(x < bounds.size.width / 2., |tip| tip.right_1())
                .opacity(opacity)
                .bg(cx.theme().popover)
                .border_1()
                .border_color(cx.theme().border)
                .rounded_md()
                .px_2()
                .py_1()
                .text_caption(cx)
                .child(format!("{date} · {amount}"))
                .into_any_element(),
        )
    }
}
