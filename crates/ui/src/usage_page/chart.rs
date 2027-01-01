use super::report::Sheet;
use super::*;
use crate::motion::{self, Curve};
use crate::scene::{Control, canvas};
use chrono::TimeZone;
use fuju::{Color, Point, Rect};

struct Series {
    name: SmolStr,
    color: Color,
    buckets: Vec<UsageTotals>,
}

impl Series {
    fn row(&self, amount: String, compact: bool, cx: &ClientUi) -> crate::scene::Block {
        kids!(
            hstack().gap(8.0).fill_width(),
            block().fixed().size(8.).pill().background(self.color),
            block().grow_min().child(fade_text(self.name.clone())),
            block().text_meta_mono(compact, cx).child(amount)
        )
    }
}

struct Trend {
    view: View,
    series: Vec<Series>,
    totals: Vec<(String, String)>,
    generation: u64,
}

impl UsagePage {
    pub(super) fn bucket_label(&self, at: u64, detailed: bool) -> String {
        let start = Local.timestamp_millis_opt(at as i64).unwrap();
        let format = match (self.period, self.step, detailed) {
            (Period::Hours, _, true) => "%m/%d %H:%M",
            (Period::Hours, _, false) => "%H:%M",
            (Period::All, Step::Week, true) => {
                let last = start + chrono::Days::new(6);
                return format!("{} – {}", start.format("%Y/%m/%d"), last.format("%m/%d"));
            }
            (Period::All, Step::Day, true) => "%Y/%m/%d",
            (Period::All, Step::Week | Step::Month, _) => "%Y/%m",
            _ => "%m/%d",
        };
        start.format(format).to_string()
    }

    pub(super) fn trend(&self, sheet: &Sheet, narrow: bool, cx: &ClientUi) -> crate::scene::Block {
        let boundaries = sheet.boundaries;
        let totals: Vec<_> = boundaries
            .iter()
            .zip(&sheet.buckets)
            .map(|(&at, row)| (self.bucket_label(at, true), self.view.display(row)))
            .collect();
        let Some(last) = totals.len().checked_sub(1) else {
            return block();
        };
        let mut lines = sheet.lines.iter().collect::<Vec<_>>();
        lines.sort_by(|a, b| {
            self.view
                .amount(b.usage)
                .total_cmp(&self.view.amount(a.usage))
        });
        let series: Vec<_> = lines
            .iter()
            .enumerate()
            .map(|(rank, line)| Series {
                name: line.name.clone(),
                color: cx.theme().series(rank),
                buckets: line.buckets.to_vec(),
            })
            .collect();
        let ranking = vstack().gap(4.0).children(
            series
                .iter()
                .zip(lines)
                .map(|(series, line)| series.row(self.view.display(line.usage), narrow, cx)),
        );
        let summary = kids!(
            vstack().gap(8.0),
            block()
                .text_title(cx)
                .text_size(30.)
                .line_height(36.)
                .child(self.view.display(&sheet.total)),
            block()
                .text_caption(cx)
                .child(ts!("sessions", count = sheet.total.sessions)),
            ranking
        );
        let ticks = if narrow { 2 } else { 6 };
        let labels = hstack()
            .justify_between()
            .fill_width()
            .text_caption(cx)
            .children((0..=ticks).map(|i| self.bucket_label(boundaries[i * last / ticks], false)));
        let height = 140.0_f32.max(58. + 22. * series.len() as f32);
        let chart = Trend {
            view: self.view,
            series,
            totals,
            generation: boundaries[0] + self.view as u64,
        };
        let plot = kids!(
            vstack().gap(4.0),
            block().fill_width().height(height).child(chart),
            labels
        );
        if narrow {
            kids!(
                vstack().fill_width().gap(12.0),
                summary.fill_width(),
                plot.fill_width()
            )
        } else {
            kids!(
                hstack().fill_width().gap(24.0),
                summary.width(234.).fixed(),
                plot.grow_min()
            )
        }
    }
}

#[derive(Default)]
struct Hover {
    index: usize,
    width: f32,
    active: bool,
}

fn tick(index: usize, last: usize) -> f32 {
    if last == 0 {
        0.5
    } else {
        index as f32 / last as f32
    }
}

impl Control for Trend {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let last = self.totals.len().saturating_sub(1);
        let hover = window.local(("usage-hover", self.generation), cx, |_, _| {
            Hover::default()
        });
        let (index, width, active) = {
            let state = hover.read(cx);
            (state.index.min(last), state.width, state.active)
        };
        let progress = motion::appear(("usage-plot", self.generation), true, window, cx).progress;
        let shown = motion::appear("usage-tip", active, window, cx);
        let opacity = shown.progress;
        let pointer = shown.should_render().then(|| {
            motion::transition("usage-pointer", tick(index, last), Curve::STEP, window, cx)
        });
        let card = pointer.and_then(|x| self.tooltip(index, x, width, opacity, cx));
        let ink = cx.theme().muted_foreground.opacity(opacity);
        let peak = self
            .series
            .iter()
            .flat_map(|line| &line.buckets)
            .map(|row| self.view.amount(row))
            .fold(f64::EPSILON, f64::max);
        let plot = canvas(move |canvas| {
            let width = canvas.size.width;
            let height = canvas.size.height;
            for line in &self.series {
                let mut edge = fuju::Path::new();
                let mut area = fuju::Path::new();
                area.move_to(Point::new(0., height));
                for (index, row) in line.buckets.iter().enumerate() {
                    let x = tick(index, last) * width;
                    let y = height * (1. - progress * (self.view.amount(row) / peak) as f32);
                    let p = Point::new(x, y);
                    if index == 0 {
                        edge.move_to(p);
                    } else {
                        edge.line_to(p);
                    }
                    area.line_to(p);
                    if last == 0 {
                        canvas.fill(Rect::new(x - 2., y - 2., 4., 4.), line.color, 2.);
                    }
                }
                area.line_to(Point::new(width, height)).close();
                canvas.path(area, line.color.opacity(0.16), 0.);
                canvas.path(edge, line.color, 1.5);
            }
            if let Some(t) = pointer {
                canvas.fill(
                    Rect::new((width * t).min(width - 1.), 0., 1., height),
                    ink,
                    0.,
                );
            }
        });
        plot.fill()
            .clip()
            .id("usage-trend")
            .aria_label(tr!("usage.title"))
            .on_input(false, move |event, info, _, cx| {
                let active = match event {
                    fuju::Event::PointerMove(_)
                    | fuju::Event::PointerDown { .. }
                    | fuju::Event::Touch {
                        phase: fuju::Touch::Start | fuju::Touch::Move,
                        ..
                    } => true,
                    fuju::Event::PointerLeave
                    | fuju::Event::Hover(false)
                    | fuju::Event::PointerCancel
                    | fuju::Event::Touch {
                        phase: fuju::Touch::End | fuju::Touch::Cancel,
                        ..
                    } => false,
                    _ => return,
                };
                hover.update(cx, |state, cx| {
                    let x = (info.position.x - info.bounds.x) / info.bounds.width.max(1.);
                    let index = if active {
                        (x.clamp(0., 1.) * last as f32).round() as usize
                    } else {
                        state.index
                    };
                    if state.index != index
                        || state.active != active
                        || state.width != info.bounds.width
                    {
                        state.index = index;
                        state.active = active;
                        state.width = info.bounds.width;
                        cx.changed();
                    }
                });
            })
            .children(card)
    }
}

impl Trend {
    fn tooltip(
        &self,
        index: usize,
        x: f32,
        width: f32,
        opacity: f32,
        cx: &ClientUi,
    ) -> Option<Widget> {
        let (date, total) = self.totals.get(index)?;
        let rows = self.series.iter().filter_map(|line| {
            let row = line.buckets.get(index)?;
            Some(line.row(self.view.display(row), false, cx))
        });
        let card = kids!(
            vstack()
                .absolute()
                .top(4.0)
                .gap(4.0)
                .width((width - 8.).clamp(0., 228.))
                .when(x < 0.5, |tip| tip.right(4.))
                .when(x >= 0.5, |tip| tip.left(4.))
                .pointer_events(fuju::PointerEvents::None)
                .opacity(opacity)
                .background(cx.theme().popover)
                .border(1.)
                .border_color(cx.theme().border)
                .round(6.)
                .pad_x(8.0)
                .pad_y(4.0)
                .text_caption(cx),
            date.clone(),
            ..rows,
            kids!(
                hstack()
                    .fill_width()
                    .justify_between()
                    .border_top(1.)
                    .border_color(cx.theme().border)
                    .pad_top(4.0)
                    .ink(cx.theme().foreground),
                t!("total"),
                block().text_meta_mono(false, cx).child(total.clone())
            )
        );
        Some(card.widget())
    }
}
