use super::*;
use chrono::TimeZone;
use gpui::{Bounds, Hsla, Point};
use gpui_base::plot::{
    Curve, Plot, PlotAppear, PlotElement, PlotHover, TooltipState,
    scale::{Scale, ScaleLinear, ScalePoint},
    shape::Area,
};

struct Series {
    name: SharedString,
    color: Hsla,
    buckets: Vec<UsageTotals>,
}

impl Series {
    fn row(&self, amount: String, compact: bool, cx: &App) -> gpui::Div {
        kids!(
            h_flex().gap_2().w_full(),
            div().flex_none().size(px(8.)).rounded_full().bg(self.color),
            div().grow_min().child(fade_text(self.name.clone())),
            div().text_meta_mono(compact, cx).child(amount)
        )
    }
}

struct Trend {
    view: View,
    series: Vec<Series>,
    totals: Vec<(String, String)>,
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
        let totals: Vec<_> = boundaries
            .iter()
            .zip(&report.buckets)
            .map(|(&at, row)| (self.bucket_label(at, true), self.view.display(row)))
            .collect();
        let Some(last) = totals.len().checked_sub(1) else {
            return div();
        };
        let mut accounts = report.accounts.iter().collect::<Vec<_>>();
        accounts.sort_by(|a, b| {
            self.view
                .amount(&b.usage)
                .total_cmp(&self.view.amount(&a.usage))
        });
        let store = self.store.read(cx);
        let series: Vec<_> = accounts
            .iter()
            .enumerate()
            .map(|(rank, account)| Series {
                name: store
                    .provider_profile_display_name(&account.profile_id)
                    .into(),
                color: cx.theme().series(rank),
                buckets: account.buckets.clone(),
            })
            .collect();
        let ranking = v_flex().gap_1().children(
            series
                .iter()
                .zip(accounts)
                .map(|(line, account)| line.row(self.view.display(&account.usage), narrow, cx)),
        );
        let summary = kids!(
            v_flex().gap_2(),
            div()
                .text_title(cx)
                .text_size(px(30.))
                .line_height(px(36.))
                .child(self.view.display(&report.total)),
            div()
                .text_caption(cx)
                .child(ts!("sessions", count = report.total.sessions)),
            ranking
        );
        let ticks = if narrow { 2 } else { 6 };
        let labels = h_flex()
            .justify_between()
            .w_full()
            .text_caption(cx)
            .children((0..=ticks).map(|i| self.bucket_label(boundaries[i * last / ticks], false)));
        let height = px(140.).max(px(58. + 22. * series.len() as f32));
        let chart = Trend {
            view: self.view,
            series,
            totals,
            progress: 1.,
            pointer: None,
            generation: boundaries[0] + self.view as u64,
        };
        let plot = kids!(
            v_flex().gap_1(),
            div().w_full().h(height).child(chart),
            labels
        );
        if narrow {
            kids!(v_flex().w_full().gap_3(), summary.w_full(), plot.w_full())
        } else {
            kids!(
                h_flex().w_full().gap_6(),
                summary.w(px(234.)).flex_none(),
                plot.grow_min()
            )
        }
    }
}

impl Trend {
    fn scale(&self, bounds: Bounds<Pixels>) -> ScalePoint<usize> {
        ScalePoint::new(0..self.totals.len(), [0., bounds.size.width.into()])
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
        let view = self.view;
        let peak = self
            .series
            .iter()
            .flat_map(|line| &line.buckets)
            .map(|row| view.amount(row))
            .fold(0., f64::max);
        let y = ScaleLinear::new(
            [0., peak.max(f64::EPSILON)],
            [height, height * (1. - self.progress)],
        );
        for line in &self.series {
            let x = x.clone();
            let y = y.clone();
            Area::new()
                .data(line.buckets.iter().enumerate())
                .curve(Curve::Linear)
                .x(move |(i, _)| x.tick_at(*i))
                .y0(height)
                .y1(move |(_, row)| y.tick(&view.amount(row)))
                .stroke(line.color)
                .fill(line.color.opacity(0.16))
                .paint(&bounds, window);
        }
        if let Some((x, opacity)) = self.pointer {
            window.paint_quad(gpui::fill(
                Bounds::new(
                    bounds.origin + gpui::point(x, px(0.)),
                    gpui::size(px(1.), bounds.size.height),
                ),
                cx.theme().muted_foreground.opacity(opacity),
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
        let (date, total) = self.totals.get(state.index)?;
        let (x, opacity) = self.pointer?;
        let rows = self.series.iter().filter_map(|line| {
            let row = line.buckets.get(state.index)?;
            Some(line.row(self.view.display(row), false, cx))
        });
        let card = kids!(
            v_flex()
                .absolute()
                .top_1()
                .gap_1()
                .w(px(228.).min(bounds.size.width - px(8.)))
                .when(x < bounds.size.width / 2., |tip| tip.right_1())
                .opacity(opacity)
                .bg(cx.theme().popover)
                .border_1()
                .border_color(cx.theme().border)
                .rounded_md()
                .px_2()
                .py_1()
                .text_caption(cx),
            date.clone(),
            ..rows,
            kids!(
                h_flex()
                    .w_full()
                    .justify_between()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_1()
                    .text_color(cx.theme().foreground),
                t!("total"),
                div().text_meta_mono(false, cx).child(total.clone())
            )
        );
        Some(div().size_full().child(card).into_any_element())
    }
}
