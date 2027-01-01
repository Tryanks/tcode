use crate::motion::STEP;
use crate::ui_prelude::*;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use crate::motion::Instant;

use crate::scene::{ImageFit, fraction};
use crate::session::Task;
use fuju::Role;
use mermaid_rs_renderer::{
    LayoutConfig, Theme, compute_layout, measure_svg_dimensions, parse_mermaid_strict, render_svg,
};

use super::{
    fitted_image::{MAX_HEIGHT, fit},
    menu_target::MenuTarget,
    nodes::{BlockNode, CodeBlock},
    state::{MarkdownState, PendingContextTarget},
};
use crate::{
    html::raster, html::raster::Picture, motion::CrossFade, motion::GlideState, motion::SizeGlide,
    recent_cache::RecentCache, widgets::copy::action_button, widgets::copy::copy_button,
};

pub(super) fn is_mermaid(lang: Option<&str>) -> bool {
    !cfg!(target_family = "wasm") && lang.is_some_and(|lang| lang.eq_ignore_ascii_case("mermaid"))
}

const REST: Duration = Duration::from_millis(150);

fn swap_interval() -> Duration {
    STEP + REST
}

enum Raster {
    Drawn(Arc<crate::scene::Frames>, fuju::Size),
    Empty,
    Failed(String),
}

fn draw(source: &str, dark: bool, whole: bool) -> Raster {
    let mut theme = if dark { Theme::dark() } else { Theme::modern() };
    theme.background = "transparent".to_string();
    let config = LayoutConfig::default();
    let parsed = match parse_mermaid_strict(source) {
        Ok(parsed) => parsed,
        Err(error) => return Raster::Failed(error.to_string()),
    };
    let layout = compute_layout(&parsed.graph, &theme, &config);
    if !whole && layout.nodes.is_empty() && layout.edges.is_empty() {
        return Raster::Empty;
    }
    let dimensions = measure_svg_dimensions(&layout, &config, None);
    let svg = render_svg(&layout, &theme, &config);
    let shown = (MAX_HEIGHT / dimensions.height).min(1.);
    let scale = raster::scale(fuju::Size::new(dimensions.width, dimensions.height), shown);
    match raster::rasterize(svg.as_bytes(), scale) {
        Ok((image, size)) => Raster::Drawn(Arc::new(image), size),
        Err(error) => Raster::Failed(error),
    }
}

thread_local! {
    static FINALS: RefCell<Finals> = RefCell::new(Finals::default());
}

#[derive(Clone)]
enum Outcome {
    Drawn(Picture),
    Empty,
    Failed(SmolStr),
}

impl Outcome {
    fn new(raster: Raster, _: &mut ClientUi) -> Self {
        match raster {
            Raster::Drawn(image, size) => Self::Drawn(Picture::new(image, size)),
            Raster::Empty => Self::Empty,
            Raster::Failed(message) => Self::Failed(message.into()),
        }
    }
}

struct Finals {
    entries: raster::Recent<(SmolStr, bool), Outcome>,
    sizes: RecentCache<(SmolStr, bool), fuju::Size>,
}

impl Default for Finals {
    fn default() -> Self {
        Self {
            entries: raster::Recent::new(|outcome| match outcome {
                Outcome::Drawn(picture) => picture.bytes(),
                Outcome::Empty | Outcome::Failed(_) => 0,
            }),
            sizes: RecentCache::new(FINAL_SIZES_CAPACITY),
        }
    }
}

const FINAL_SIZES_CAPACITY: usize = 512;

impl Finals {
    fn get(&mut self, key: &(SmolStr, bool)) -> Option<Outcome> {
        self.entries.get(key)
    }

    fn insert(&mut self, key: (SmolStr, bool), outcome: Outcome) {
        if let Outcome::Drawn(picture) = &outcome {
            self.sizes
                .get_or_insert_with(key.clone(), || picture.size());
        }
        self.entries.insert(key, outcome);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layer {
    Source,
    Diagram,
}

#[derive(Clone, Copy)]
struct Swap {
    at: Instant,
    from: Option<fuju::Size>,
    from_layer: Layer,
}

#[derive(Clone, PartialEq)]
struct Attempt {
    source: SmolStr,
    dark: bool,
    whole: bool,
}

struct Shown {
    picture: Picture,
    source: SmolStr,
    dark: bool,
}

struct Ready {
    attempt: Attempt,
    drawn: Result<Picture, SmolStr>,
    snap: bool,
}

#[derive(Default)]
pub(super) struct Slot {
    shown: Option<Shown>,
    leaving: Option<Picture>,
    failed: Option<SmolStr>,
    generation: u64,
    swap: Option<Swap>,
    last_swap: Option<Instant>,
    ready: Option<Ready>,
    tried: Option<Attempt>,
    in_flight: Option<Task<()>>,
    timer: Option<(Instant, Task<()>)>,
    built: bool,
    opening: bool,
    reserve: Option<fuju::Size>,
    glide: GlideState,
}

impl Slot {
    fn layer(&self, showing_source: bool) -> Layer {
        if self.shown.is_some() && self.failed.is_none() && !showing_source {
            Layer::Diagram
        } else {
            Layer::Source
        }
    }

    fn finish_swap(&mut self) {
        self.swap = None;
        self.leaving = None;
        if self.failed.is_some() {
            self.shown = None;
        }
    }

    fn accept(&mut self, attempt: Attempt, outcome: Outcome, snap: bool) {
        let drawn = match outcome {
            Outcome::Drawn(picture) => {
                let newer = attempt.whole
                    || self.shown.as_ref().is_none_or(|shown| {
                        shown.dark != attempt.dark || shown.source.len() < attempt.source.len()
                    });
                if !newer {
                    return;
                }
                Ok(picture)
            }
            Outcome::Failed(message) if attempt.whole => Err(message),
            Outcome::Empty | Outcome::Failed(_) => return,
        };
        self.ready = Some(Ready {
            attempt,
            drawn,
            snap,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn sync(
        &mut self,
        path: &str,
        code: &CodeBlock,
        env: &Env<'_>,
        frame: &mut Frame,
        cx: &mut ModelCx<MarkdownState>,
    ) {
        let source = code.prepared().text.clone();
        let showing_source = env.sources.contains(path);
        if self.tried.as_ref().is_some_and(|tried| {
            !source.starts_with(tried.source.strip_suffix('\n').unwrap_or(&tried.source))
        }) {
            *self = Slot {
                built: self.built,
                glide: self.glide.clone(),
                ..Slot::default()
            };
            frame.remeasure.push(path.to_string());
        }

        if let Some(swap) = self.swap {
            frame.remeasure.push(path.to_string());
            if env.now.saturating_duration_since(swap.at) >= STEP {
                self.finish_swap();
            } else {
                frame.moving = true;
            }
        }

        let whole = code.closed || !env.streaming;
        let candidate = if whole {
            Some(source.clone())
        } else if code.open_line {
            complete_statements(source.strip_suffix('\n').unwrap_or(&source)).map(SmolStr::new)
        } else {
            Some(source.clone()).filter(|source| !source.is_empty())
        };
        if let Some(candidate) = candidate {
            let attempt = Attempt {
                source: candidate,
                dark: env.dark,
                whole,
            };
            if self.tried.as_ref() != Some(&attempt) {
                let key = (attempt.source.clone(), attempt.dark);
                let at_once = whole
                    .then(|| FINALS.with(|finals| finals.borrow_mut().get(&key)))
                    .flatten();
                match at_once {
                    Some(outcome) => {
                        self.in_flight = None;
                        self.tried = Some(attempt.clone());
                        self.accept(attempt, outcome, env.burst);
                    }
                    None if self.in_flight.is_none() => {
                        let opening = whole && !self.built;
                        if opening {
                            self.opening = true;
                            self.reserve =
                                FINALS.with(|finals| finals.borrow().sizes.get(&key).copied());
                        }
                        self.tried = Some(attempt.clone());
                        self.in_flight = Some(spawn(path, attempt, env.burst || opening, cx));
                    }
                    None => {}
                }
            }
        }

        if let Some(ready) = &self.ready {
            let wait = if ready.attempt.whole {
                STEP
            } else {
                swap_interval()
            };
            let due = self.last_swap.map_or(env.now, |at| at + wait);
            let theme_changed = self
                .shown
                .as_ref()
                .is_some_and(|shown| shown.dark != ready.attempt.dark);
            if env.now >= due || theme_changed || !self.glide.painted() {
                self.promote(path, showing_source, env, frame);
            } else if self.timer.as_ref().is_none_or(|(at, _)| *at < due) {
                self.timer = Some((due, wake(due - env.now, cx)));
            }
        }
        self.built = true;
    }

    fn promote(&mut self, path: &str, showing_source: bool, env: &Env<'_>, frame: &mut Frame) {
        let Some(ready) = self.ready.take() else {
            return;
        };
        self.opening = false;
        self.reserve = None;
        if self.swap.is_some() {
            self.finish_swap();
        }
        let from_layer = self.layer(showing_source);
        let retheme = self
            .shown
            .as_ref()
            .is_some_and(|shown| shown.dark != ready.attempt.dark);
        let animate = !env.still && (!ready.snap || retheme) && self.glide.painted();
        match ready.drawn {
            Ok(picture) => {
                let replaced = self.shown.replace(Shown {
                    picture,
                    source: ready.attempt.source,
                    dark: ready.attempt.dark,
                });
                self.failed = None;
                self.generation += 1;
                self.leaving = replaced
                    .filter(|_| from_layer == Layer::Diagram)
                    .map(|replaced| replaced.picture);
            }
            Err(message) => self.failed = Some(message),
        }
        self.last_swap = Some(env.now);
        self.timer = None;
        frame.remeasure.push(path.to_string());
        if animate {
            self.swap = Some(Swap {
                at: env.now,
                from: self.glide.begin(),
                from_layer,
            });
            frame.moving = true;
        } else {
            self.finish_swap();
        }
    }
}

fn spawn(path: &str, attempt: Attempt, snap: bool, cx: &mut ModelCx<MarkdownState>) -> Task<()> {
    let raster = crate::session::blocking({
        let (source, dark, whole) = (attempt.source.clone(), attempt.dark, attempt.whole);
        move || draw(&source, dark, whole)
    });
    let path = path.to_string();
    cx.spawn(async move |this, cx| {
        let raster = raster.await;
        let _ = this.update(cx, |state, cx| {
            state.diagrams.drawn(&path, attempt, raster, snap, cx);
        });
    })
}

fn wake(delay: Duration, cx: &mut ModelCx<MarkdownState>) -> Task<()> {
    cx.spawn_after(delay, |_, cx| cx.changed())
}

fn complete_statements(source: &str) -> Option<&str> {
    let header = source
        .trim_start()
        .split(|c: char| c.is_whitespace() || c == ';')
        .next()
        .unwrap_or_default();
    let flowchart = header == "graph" || header.starts_with("flowchart");
    let end = source
        .rfind('\n')
        .into_iter()
        .chain(flowchart.then(|| source.rfind(';')).flatten())
        .max()?;
    Some(&source[..=end])
}

pub(super) struct Env<'a> {
    pub(super) streaming: bool,
    pub(super) dark: bool,
    pub(super) now: Instant,
    pub(super) still: bool,
    pub(super) burst: bool,
    pub(super) sources: &'a HashSet<String>,
}

#[derive(Default)]
pub(super) struct Frame {
    pub(super) remeasure: Vec<String>,
    pub(super) moving: bool,
}

#[derive(Default)]
pub(super) struct Diagrams {
    slots: HashMap<String, Slot>,
}

impl Diagrams {
    pub(super) fn sync(
        &mut self,
        root: &BlockNode,
        env: &Env<'_>,
        cx: &mut ModelCx<MarkdownState>,
    ) -> Frame {
        let mut frame = Frame::default();
        let mut fences = HashSet::new();
        if let BlockNode::Root { children } = root {
            for (ix, block) in children.iter().enumerate() {
                block.for_each_code_block_at(ix, &mut |path, code| {
                    if !is_mermaid(code.lang.as_deref()) {
                        return;
                    }
                    self.slots
                        .entry(path.clone())
                        .or_default()
                        .sync(&path, code, env, &mut frame, cx);
                    fences.insert(path);
                });
            }
        }
        self.slots.retain(|path, _| fences.contains(path));
        frame
    }

    fn drawn(
        &mut self,
        path: &str,
        attempt: Attempt,
        raster: Raster,
        snap: bool,
        cx: &mut ModelCx<MarkdownState>,
    ) {
        let outcome = Outcome::new(raster, cx);
        if attempt.whole {
            let key = (attempt.source.clone(), attempt.dark);
            FINALS.with(|finals| finals.borrow_mut().insert(key, outcome.clone()));
        }
        if let Some(slot) = self.slots.get_mut(path)
            && slot.tried.as_ref() == Some(&attempt)
        {
            slot.in_flight = None;
            slot.accept(attempt, outcome, snap);
        }
        cx.changed();
    }

    pub(super) fn opening(&self) -> bool {
        self.slots
            .values()
            .any(|slot| slot.opening && slot.in_flight.is_some())
    }

    pub(super) fn toggle(&mut self, path: &str, showing_source: bool, now: Instant, still: bool) {
        let Some(slot) = self.slots.get_mut(path) else {
            return;
        };
        let from_layer = slot.layer(showing_source);
        slot.finish_swap();
        if !still && slot.glide.painted() {
            slot.swap = Some(Swap {
                at: now,
                from: slot.glide.begin(),
                from_layer,
            });
        }
    }
}

pub(super) fn block(
    code: &CodeBlock,
    path: &str,
    is_last: bool,
    lines: impl FnOnce(&mut ClientUi) -> Widget,
    view: &Model<MarkdownState>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let source = code.prepared().text.clone();
    let whole_code = source.strip_suffix('\n').unwrap_or(&source).to_string();
    let state = view.read(cx);
    let showing_source = state.diagram_sources.contains(path);
    let copied = state.copied.is(path);
    let streaming = state.streaming;
    let slot = state.diagrams.slots.get(path);
    let shown = slot.and_then(|slot| slot.shown.as_ref().map(|shown| shown.picture.clone()));
    let leaving = slot.and_then(|slot| slot.leaving.clone());
    let failed = slot.and_then(|slot| slot.failed.clone());
    let layer = slot.map_or(Layer::Source, |slot| slot.layer(showing_source));
    let swap = slot.and_then(|slot| slot.swap);
    let generation = slot.map_or(0, |slot| slot.generation);
    let glide = slot.map(|slot| slot.glide.clone()).unwrap_or_default();
    let reserve = slot
        .and_then(|slot| slot.reserve)
        .filter(|_| layer == Layer::Source && shown.is_none() && failed.is_none());
    let now = cx.clock().now();
    let progress = swap.map_or(1., |swap| {
        crate::motion::Curve::new(STEP).progress(now.saturating_duration_since(swap.at))
    });

    let layer_fade = swap
        .filter(|swap| swap.from_layer != layer)
        .map(|_| progress);
    let shows = |of: Layer| of == layer || layer_fade.is_some();
    let mut layers = Vec::new();
    if shows(Layer::Source) {
        let failure = failed.as_ref().map(|message| {
            let text = tr_s!("markdown.mermaid_error_detail", message = message);
            let path = path.to_string();
            crate::scene::block()
                .pad_top(8.0)
                .text_secondary(false, cx)
                .child(text)
                .dbg(format!("markdown-mermaid-error-{path}"))
        });
        let code = kids!(
            crate::scene::block()
                .fill_width()
                .pad(super::render::CODE_BLOCK_PADDING),
            lines(cx),
            ..failure
        );
        let code = match reserve {
            Some(size) => kids!(
                crate::scene::block().fill_width().clip(),
                crate::scene::block()
                    .fill_width()
                    .pad(12.0)
                    .child(Fitted::<Block> {
                        intrinsic: size,
                        blend: None,
                        image: None,
                    }),
                code.absolute().top(0.0).left(0.0)
            )
            .widget(),
            None => code.widget(),
        };
        layers.push((0, code));
    }
    if shows(Layer::Diagram)
        && let Some(current) = shown.clone()
    {
        let replacing = leaving
            .filter(|_| swap.is_some_and(|swap| swap.from_layer == Layer::Diagram))
            .filter(|_| layer == Layer::Diagram);
        let blend = replacing
            .as_ref()
            .map(|previous| (previous.size(), current.size(), progress));
        let place = |generation: u64| (generation % 2) as usize;
        let mut opacity = vec![0.; 2];
        opacity[place(generation)] = if replacing.is_some() { progress } else { 1. };
        let mut pictures = vec![(
            place(generation),
            picture(&current, blend, path, place(generation), cx),
        )];
        if let Some(previous) = &replacing {
            let at = place(generation + 1);
            opacity[at] = 1. - progress;
            pictures.push((at, picture(previous, blend, path, at, cx)));
        }
        let diagram = crate::scene::block().fill_width().pad(12.0).child(
            CrossFade::sampled(
                ss!("markdown-mermaid-pictures-{path}"),
                place(generation),
                opacity,
            )
            .span()
            .render(pictures),
        );
        let diagram = {
            let path = path.to_string();
            diagram.dbg(format!("markdown-mermaid-{path}"))
        };
        layers.push((1, diagram.widget()));
    }
    let layer_opacity = match (layer, layer_fade) {
        (Layer::Source, Some(progress)) => vec![progress, 1. - progress],
        (Layer::Diagram, Some(progress)) => vec![1. - progress, progress],
        (Layer::Source, None) => vec![1., 0.],
        (Layer::Diagram, None) => vec![0., 1.],
    };
    let faces = CrossFade::sampled(
        ss!("markdown-mermaid-layers-{path}"),
        match layer {
            Layer::Source => 0,
            Layer::Diagram => 1,
        },
        layer_opacity,
    )
    .span()
    .render(layers);

    let compact = crate::window_seam::window_is_compact(window, cx);
    let hover = view.read(cx).hover.clone();
    let buttons = view.read(cx).motion();
    let hover_key = ss!("markdown-mermaid-group-{path}");
    let reveal = hover.reveal(&hover_key, window, cx);
    let drawing = (layer == Layer::Source && shown.is_none() && failed.is_none() && streaming)
        .then(|| {
            let label = crate::scene::block()
                .pad_x(8.0)
                .text_secondary(false, cx)
                .child(fade_text(tr!("markdown.mermaid_drawing")));
            let path = path.to_string();
            label.dbg(format!("markdown-mermaid-drawing-{path}"))
        });
    let toggle = (shown.is_some() && failed.is_none()).then(|| {
        let (icon, label) = if showing_source {
            (IconName::Network, tr!("markdown.mermaid_show_diagram"))
        } else {
            (IconName::Code, tr!("markdown.mermaid_show_source"))
        };
        let (view, path) = (view.clone(), path.to_string());
        let selector = format!("markdown-mermaid-toggle-{path}");
        let button = action_button(
            format!("mermaid-toggle-{path}"),
            icon,
            label.into_owned(),
            cx,
        )
        .touch(compact)
        .motion(&buttons)
        .on_activate(move |_, _, cx| {
            cx.stop_propagation();
            view.update(cx, |state, cx| {
                state.set_diagram_source(&path, !showing_source, cx)
            });
        });
        button.dbg(selector)
    });
    let copy = {
        let (view, path, code) = (view.clone(), path.to_string(), whole_code.clone());
        copy_button(
            &format!("mermaid-{path}"),
            copied,
            compact,
            move |_, _, cx| {
                cx.stop_propagation();
                view.update(cx, |state, cx| {
                    state.copy_code(path.clone(), code.clone(), cx)
                });
            },
            cx,
        )
        .motion(&buttons)
    };
    let pinned = super::math::actions_pinned(view, path, compact, window, cx);
    let actions = kids!(
        hstack()
            .id(ss!("markdown-mermaid-actions-{path}"))
            .on_hover(hover.on_hover(hover_key.clone()))
            .absolute()
            .top(4.0)
            .right(4.0)
            .items_center()
            .round(crate::material::radius_card(cx))
            .background(cx.theme().muted),
        ..drawing,
        ..toggle,
        copy
    )
    .when(layer == Layer::Diagram, |actions| {
        actions.opacity(reveal + (1. - reveal) * pinned)
    });
    let card = kids!(
        crate::scene::block()
            .fill_width()
            .round(super::render::CODE_BLOCK_RADIUS)
            .background(cx.theme().muted),
        SizeGlide::new(&glide, faces).gliding(swap.and_then(|swap| swap.from), progress),
        actions
    );
    let picture = (layer == Layer::Diagram)
        .then(|| shown.as_ref().map(Picture::image))
        .flatten();
    let drawn = picture.is_some();
    let block = crate::scene::block()
        .id(SmolStr::from(path.to_string()))
        .on_hover(hover.on_hover(hover_key))
        .fill_width()
        .when(!is_last, |block| block.pad_bottom(super::render::BLOCK_GAP))
        .child(card);
    MenuTarget::new(
        block,
        view.clone(),
        PendingContextTarget::Diagram {
            code: whole_code,
            picture,
        },
    )
    .long_press(drawn)
    .widget()
}

fn picture(
    picture: &Picture,
    blend: Option<(fuju::Size, fuju::Size, f32)>,
    path: &str,
    place: usize,
    cx: &mut ClientUi,
) -> Widget {
    let label: SmolStr = tr!("markdown.mermaid_diagram").into();
    let source = picture.source();
    let viewer = source.clone();
    let viewer_label = label.clone();
    let image = crate::material::accessible_clickable(
        crate::scene::picture(source),
        ss!("markdown-mermaid-picture-{path}-{place}"),
        Role::Button,
        label,
        cx,
    )
    .object_fit(ImageFit::Contain)
    .pointer()
    .on_activate(move |_, window, cx| {
        cx.stop_propagation();
        crate::image_viewer::open(viewer.clone(), viewer_label.to_string(), window, cx);
    });
    Fitted {
        intrinsic: picture.size(),
        blend,
        image: Some(image),
    }
    .widget()
}

struct Fitted<E> {
    intrinsic: fuju::Size,
    blend: Option<(fuju::Size, fuju::Size, f32)>,
    image: Option<E>,
}

impl<E> Fitted<E> {
    fn size_at(&self, width: Option<f32>) -> fuju::Size {
        let scale = |of: fuju::Size| {
            if of.width <= 0.0 {
                return 1.;
            }
            fit(of, width).width / of.width
        };
        let fitted = scale(self.intrinsic);
        let scale = match self.blend {
            Some((from, to, progress)) => {
                (scale(from) + (scale(to) - scale(from)) * progress).min(fitted)
            }
            None => fitted,
        };
        fuju::Size::new(self.intrinsic.width * scale, self.intrinsic.height * scale)
    }
}

impl<E: IntoWidget> crate::scene::Control for Fitted<E> {
    fn compose(self, _: &mut Surface, _: &mut ClientUi) -> impl IntoWidget {
        let sizing = Fitted::<()> {
            intrinsic: self.intrinsic,
            blend: self.blend,
            image: None,
        };
        crate::scene::block()
            .max_width(fraction(1.))
            .layout_children(sizing)
            .child(self.image)
    }
}

impl fuju::Element for Fitted<()> {
    fn layout(&mut self, limits: fuju::Limits, children: &mut fuju::LayoutChildren) -> fuju::Size {
        let size = limits.constrain(self.size_at(Some(limits.max.width)));
        if !children.is_empty() {
            let fitted = self.size_at(Some(size.width));
            children.measure(0, fuju::Limits::tight(fitted));
            children.place(0, fitted.into());
        }
        size
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::scene::{Component, IntoWidget};
    use crate::session::{Model, ModelCx, Surface};
    use crate::test_frames::Driver;

    use super::*;
    use crate::markdown::MarkdownView;
    use crate::test_frames::{draw, draw_settled};

    const FRAME: Duration = Duration::from_millis(16);

    const FLOWCHART: &str = "flowchart TD
    A[User sends message] --> B[Start session]
";

    struct Root {
        markdown: Model<MarkdownState>,
    }

    impl Component for Root {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            crate::scene::block()
                .width(600.)
                .vertical()
                .child(MarkdownView::new(&self.markdown).selectable(true))
                .child(crate::scene::block().height(20.))
        }
    }

    fn open<'a>(
        text: &str,
        streaming: bool,
        cx: &'a mut Driver,
    ) -> (Model<MarkdownState>, &'a mut Driver) {
        cx.with_client(crate::test_client::init);
        cx.with_client(crate::markdown::init);
        let text = text.to_string();
        let (root, cx) = cx.mount(|_, cx| Root {
            markdown: cx.model(|cx| {
                let mut state = MarkdownState::new(&text, cx);
                state.set_streaming(streaming, cx);
                state
            }),
        });
        cx.resize(fuju::Size::new(800., 2400.));
        draw(cx);
        let markdown = root.read_with(cx, |root, _| root.markdown.clone());
        wait_for_diagrams(&markdown, cx);
        (markdown, cx)
    }

    fn push(markdown: &Model<MarkdownState>, text: &str, cx: &mut Driver) {
        markdown.update(cx, |state, cx| state.push_str(text, cx));
    }

    fn wait_for_diagrams(markdown: &Model<MarkdownState>, cx: &mut Driver) {
        cx.until(|cx| {
            markdown.read_with(cx, |state, _| {
                state
                    .diagrams
                    .slots
                    .values()
                    .all(|slot| slot.in_flight.is_none())
                    .then_some(())
            })
        });
        draw(cx);
    }

    fn frame(cx: &mut Driver) {
        cx.advance(FRAME);
        draw(cx);
    }

    fn frames(markdown: &Model<MarkdownState>, count: usize, cx: &mut Driver) {
        for _ in 0..count {
            frame(cx);
            wait_for_diagrams(markdown, cx);
        }
    }

    fn diagram_shown(cx: &mut Driver) -> bool {
        cx.bounds("markdown-mermaid-root-0").is_some()
    }

    fn code_shown(cx: &mut Driver) -> bool {
        cx.bounds("markdown-code-line-0").is_some()
    }

    fn shown_source(markdown: &Model<MarkdownState>, cx: &mut Driver) -> Option<String> {
        markdown.read_with(cx, |state, _| {
            state
                .diagrams
                .slots
                .get("root-0")
                .and_then(|slot| slot.shown.as_ref().map(|shown| shown.source.to_string()))
        })
    }

    #[test]
    fn a_statement_still_being_written_leaves_the_diagram_shown() {
        let cx = &mut crate::test_frames::Driver::new();
        let (markdown, cx) = open("", true, cx);
        push(
            &markdown,
            "```mermaid\nsequenceDiagram\n    participant U as User\n    participant C as Client\n    U->>C: Type prompt\n",
            cx,
        );
        frames(&markdown, 30, cx);
        assert!(diagram_shown(cx) && !code_shown(cx), "the diagram is drawn");
        push(
            &markdown,
            "    loop Streaming\n        C-->>U: Text delta\n        U-->>C: Timeline update\n",
            cx,
        );
        frames(&markdown, 30, cx);
        assert!(
            diagram_shown(cx) && !code_shown(cx),
            "the diagram stays, never its code nor nothing"
        );
        assert!(
            !shown_source(&markdown, cx).unwrap().contains("loop"),
            "the unfinished loop is not drawn"
        );
        push(&markdown, "    end\n", cx);
        frames(&markdown, 30, cx);
        assert!(diagram_shown(cx));
        assert!(
            shown_source(&markdown, cx).unwrap().contains("loop"),
            "the loop joins the diagram"
        );
    }

    #[test]
    fn the_whole_source_is_drawn_when_the_fence_closes_or_the_reply_ends() {
        let cx = &mut crate::test_frames::Driver::new();
        cx.with_client(|cx| cx.set_reduce_motion(true));
        let statements = "flowchart TD\n    A --> B\n    B --> C\n";
        let partial = "    C --> D[Archive";

        let (markdown, cx) = open("", true, cx);
        push(&markdown, &format!("```mermaid\n{statements}"), cx);
        frames(&markdown, 10, cx);
        push(&markdown, "```", cx);
        wait_for_diagrams(&markdown, cx);
        draw_settled(cx);
        assert_eq!(
            shown_source(&markdown, cx).as_deref(),
            Some(statements),
            "the closed fence's whole source"
        );
        assert!(diagram_shown(cx) && !code_shown(cx));
        assert!(
            cx.bounds("markdown-mermaid-drawing-root-0").is_none(),
            "no longer building"
        );

        markdown.update(cx, |state, cx| {
            state.set_text("", cx);
            state.push_str(&format!("```mermaid\n{statements}{partial}"), cx);
        });
        frames(&markdown, 30, cx);
        assert_eq!(
            shown_source(&markdown, cx).as_deref(),
            Some(statements),
            "while streaming, the statement still being written is not drawn"
        );
        markdown.update(cx, |state, cx| state.set_streaming(false, cx));
        wait_for_diagrams(&markdown, cx);
        draw_settled(cx);
        assert!(
            shown_source(&markdown, cx).is_some_and(|source| source.contains("Archive")),
            "the last statement joined the diagram"
        );
    }

    #[test]
    fn a_source_that_never_parses_shows_its_message_only_once_complete() {
        let cx = &mut crate::test_frames::Driver::new();
        let (markdown, cx) = open("", true, cx);
        push(&markdown, "```mermaid\nnot a diagram\n", cx);
        frames(&markdown, 30, cx);
        assert!(code_shown(cx) && !diagram_shown(cx));
        assert!(
            cx.bounds("markdown-mermaid-drawing-root-0").is_some(),
            "the code says the diagram is being drawn"
        );
        assert!(
            cx.bounds("markdown-mermaid-error-root-0").is_none(),
            "no error while the source is still arriving"
        );
        push(&markdown, "still not\n```\n", cx);
        wait_for_diagrams(&markdown, cx);
        draw_settled(cx);
        assert!(code_shown(cx) && !diagram_shown(cx));
        assert!(cx.bounds("markdown-mermaid-error-root-0").is_some());
    }

    #[test]
    fn a_final_source_that_fails_after_a_diagram_shows_its_code() {
        let cx = &mut crate::test_frames::Driver::new();
        let (markdown, cx) = open("", true, cx);
        push(&markdown, "```mermaid\nflowchart TD\n    A --> B\n", cx);
        frames(&markdown, 30, cx);
        assert!(diagram_shown(cx));
        push(&markdown, "    subgraph Late\n    B --> C\n```\n", cx);
        frames(&markdown, 30, cx);
        assert!(code_shown(cx) && !diagram_shown(cx));
        assert!(cx.bounds("markdown-mermaid-error-root-0").is_some());
        assert!(
            cx.bounds("markdown-mermaid-toggle-root-0").is_none(),
            "nothing offers a picture of a source the model did not write"
        );
    }

    #[test]
    fn the_reader_switches_a_diagram_to_its_source_and_back() {
        let cx = &mut crate::test_frames::Driver::new();
        let (markdown, cx) = open(&format!("```mermaid\n{FLOWCHART}```\n"), false, cx);
        let toggle = cx
            .bounds("markdown-mermaid-toggle-root-0")
            .expect("a diagram offers its source");
        cx.click_at(toggle.center(), Default::default());
        wait_for_diagrams(&markdown, cx);
        draw_settled(cx);
        assert!(code_shown(cx) && !diagram_shown(cx), "the source");
        let toggle = cx.bounds("markdown-mermaid-toggle-root-0").unwrap();
        cx.click_at(toggle.center(), Default::default());
        wait_for_diagrams(&markdown, cx);
        draw_settled(cx);
        assert!(diagram_shown(cx) && !code_shown(cx), "the diagram again");
    }
}
