use crate::ui_prelude::*;
mod color;
mod css;
mod dom;
pub(crate) mod raster;
mod render;
mod style;
mod svg;
mod text;

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use crate::scene::Control;
use crate::session::Focus;
use crate::widgets::input::SelectAll;
use css::{Budget, MediaEnv, PseudoElement, Stylesheet};
use dom::{Document, NodeId};
use fuju::Size;
use render::{Frame, Wanted};
use style::{Cascade, ComputedStyle, DisplayKind, Palette};
use svg::MediaSlots;
pub(crate) use text::PageText;
use text::Selecting;

use crate::markdown::selection::{Membership, PaintedRuns, SelectionDocument};

pub(crate) const CONTEXT: &str = "HtmlView";

pub struct HtmlState {
    source: Arc<str>,
    doc: Rc<Document>,
    sheet: Stylesheet,
    media: MediaSlots,
    computed: Option<Rc<Computed>>,
    selection: Option<(Membership, Focus)>,
    runs: PaintedRuns,
    text: Option<Rc<PageText>>,
}

impl HtmlState {
    pub fn new(html: impl Into<Arc<str>>) -> Self {
        let source: Arc<str> = html.into();
        let doc = Rc::new(Document::parse(&source));
        let sheet = Stylesheet::parse_all(&doc.stylesheets);
        Self {
            source,
            doc,
            sheet,
            media: MediaSlots::default(),
            computed: None,
            selection: None,
            runs: PaintedRuns::default(),
            text: None,
        }
    }

    pub(crate) fn is_selection_entry(
        &self,
        document: &Model<SelectionDocument>,
        entry: u64,
    ) -> bool {
        self.selection
            .as_ref()
            .is_some_and(|(m, _)| m.document == *document && m.entry == entry)
    }

    pub(crate) fn set_selection_entry(
        &mut self,
        document: &Model<SelectionDocument>,
        entry: u64,
        cx: &mut ModelCx<Self>,
    ) {
        if self.is_selection_entry(document, entry) {
            return;
        }
        let membership = Membership {
            document: document.clone(),
            entry,
        };
        let focus = match self.selection.take() {
            Some((_, focus)) => focus,
            None => cx.focus_handle(),
        };
        self.selection = Some((membership, focus));
        cx.changed();
    }

    fn selecting(&self) -> Option<Selecting> {
        self.selection.as_ref().map(|(membership, _)| Selecting {
            membership: membership.clone(),
            runs: self.runs.clone(),
        })
    }

    pub(crate) fn page_text(&self, viewport_width: f32, cx: &ClientUi) -> Rc<PageText> {
        let theme = Palette::of(cx.theme());
        let env = media_env(&theme, viewport_width);
        if let Some(text) = &self.text
            && self
                .computed
                .as_ref()
                .is_some_and(|c| c.theme == theme && c.viewport_width == env.viewport_width)
        {
            return text.clone();
        }
        let computed = Computed::new(&self.doc, &self.sheet, theme, env);
        let (_, frame) = render::render_document(self, &computed, env.viewport_width, cx);
        Rc::new(frame.text)
    }

    pub fn set_html(&mut self, html: &str, cx: &mut ModelCx<Self>) {
        if self.source.as_ref() == html {
            return;
        }
        self.source = Arc::from(html);
        self.doc = Rc::new(Document::parse(&self.source));
        self.sheet = Stylesheet::parse_all(&self.doc.stylesheets);
        self.media.clear();
        self.computed = None;
        self.text = None;
        cx.changed();
    }

    fn computed(&mut self, theme: Palette, env: MediaEnv) -> Rc<Computed> {
        if let Some(computed) = &self.computed
            && computed.theme == theme
            && computed.viewport_width == env.viewport_width
        {
            return computed.clone();
        }
        let computed = Rc::new(Computed::new(&self.doc, &self.sheet, theme, env));
        self.computed = Some(computed.clone());
        computed
    }

    fn settle(&mut self, frame: Frame, cx: &mut ModelCx<Self>) {
        self.media.retain(&frame.used);
        let Some(computed) = self.computed.clone() else {
            return;
        };
        for wanted in frame.wanted {
            match wanted {
                Wanted::Svg { node, key, scale } => {
                    let Some(prepared) = computed.prepare_svg(&self.doc, node) else {
                        continue;
                    };
                    if prepared.content() == key.content {
                        self.media
                            .ensure(key, move || svg::draw_svg(&prepared.xml, scale), cx);
                    }
                }
                Wanted::DataImage { node, key } => {
                    let src = self.doc.element(node).and_then(|el| el.attr("src"));
                    if let Some(uri) = src.map(str::to_owned) {
                        self.media
                            .ensure(key, move || svg::draw_data_image(&uri), cx);
                    }
                }
            }
        }
    }
}

fn media_env(theme: &Palette, viewport_width: f32) -> MediaEnv {
    MediaEnv {
        dark: theme.dark,
        viewport_width: viewport_width.max(240.0),
    }
}

struct Computed {
    theme: Palette,
    viewport_width: f32,
    root: ComputedStyle,
    styles: Vec<Option<ComputedStyle>>,
    before: HashMap<NodeId, ComputedStyle>,
    after: HashMap<NodeId, ComputedStyle>,
    pictures: HashMap<NodeId, PictureOf>,
    svg_elements: HashMap<String, (NodeId, Range<usize>)>,
    measures: RefCell<HashMap<NodeId, Rc<[f32]>>>,
    measured_at_scale: Cell<Option<f32>>,
    left_out: bool,
}

enum PictureOf {
    Svg {
        content: u64,
        natural: Size,
        css: Rc<str>,
    },
    SvgTooLong,
    DataImage {
        content: u64,
    },
}

impl Computed {
    fn new(doc: &Document, sheet: &Stylesheet, theme: Palette, env: MediaEnv) -> Self {
        let mut cascade = Cascade {
            doc,
            rules: sheet.active(env),
            viewport_width: env.viewport_width,
            theme: &theme,
            budget: Budget::new(Budget::CASCADE),
            clamped: false,
        };
        let root = cascade.root();
        let mut computed = Self {
            viewport_width: env.viewport_width,
            styles: Vec::new(),
            before: HashMap::new(),
            after: HashMap::new(),
            pictures: HashMap::new(),
            svg_elements: HashMap::new(),
            left_out: false,
            measures: RefCell::default(),
            measured_at_scale: Cell::new(None),
            root,
            theme: theme.clone(),
        };
        for (id, node) in doc.nodes.iter().enumerate() {
            if let dom::NodeKind::Element(el) = &node.kind
                && let Some(raw) = &el.raw_svg
            {
                for (name, element) in svg::named_elements(raw) {
                    computed
                        .svg_elements
                        .entry(name.to_owned())
                        .or_insert((id, element));
                }
            }
        }
        computed.styles.resize_with(doc.nodes.len(), || None);
        let root = computed.root.clone();
        computed.descend(&doc.roots, &root, &mut cascade, &mut Vec::new());
        computed.left_out = cascade.budget.ran_out() || cascade.clamped;
        computed
    }

    fn descend(
        &mut self,
        nodes: &[NodeId],
        parent: &ComputedStyle,
        cascade: &mut Cascade<'_>,
        page_css: &mut Vec<PageCss>,
    ) {
        let doc = cascade.doc;
        let mut bottom = 0.;
        for &id in nodes {
            let Some(el) = doc.element(id) else {
                if let dom::NodeKind::Text(text) = &doc.nodes[id].kind
                    && !text.trim().is_empty()
                {
                    bottom = 0.;
                }
                continue;
            };
            let mut style = cascade.element(id, el, parent);
            if parent.display == DisplayKind::Block {
                style.collapse_with_previous(&mut bottom);
            }
            if style.display != DisplayKind::None {
                match el.tag.as_str() {
                    "svg" => {
                        let raw = el.raw_svg.as_deref().unwrap_or_default();
                        if svg::draws_nothing(raw) {
                            self.styles[id] = Some(style);
                            continue;
                        }
                        let css = PageCss::of(page_css, cascade, id, &style);
                        let raw = self.whole_svg(doc, raw, &style, &css);
                        let cost = (raw.len() + css.len()) / 64;
                        if cascade.budget.spend(cost) {
                            let page = self.theme.svg_page(&style);
                            let paint = style.svg_paint.as_deref();
                            let picture = match svg::prepare_svg(&raw, &page, &css, paint) {
                                Some(prepared) => PictureOf::Svg {
                                    content: prepared.content(),
                                    natural: prepared.natural,
                                    css,
                                },
                                None => PictureOf::SvgTooLong,
                            };
                            self.pictures.insert(id, picture);
                        }
                    }
                    "img" => {
                        if let Some(src) = el.attr("src").filter(|src| src.starts_with("data:"))
                            && cascade.budget.spend(src.len() / 64)
                        {
                            let content = svg::data_image_content(src);
                            self.pictures.insert(id, PictureOf::DataImage { content });
                        }
                    }
                    _ => {
                        if let Some(before) = cascade.pseudo(id, &style, PseudoElement::Before) {
                            self.before.insert(id, before);
                        }
                        if let Some(after) = cascade.pseudo(id, &style, PseudoElement::After) {
                            self.after.insert(id, after);
                        }
                        self.descend(&doc.nodes[id].children, &style, cascade, page_css);
                    }
                }
            }
            self.styles[id] = Some(style);
        }
    }

    fn style(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.styles.get(id)?.as_ref()
    }

    fn shown(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.style(id)
            .filter(|style| style.display != DisplayKind::None)
    }

    fn before(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.before.get(&id)
    }

    fn after(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.after.get(&id)
    }

    fn measured(&self, id: NodeId) -> Option<Rc<[f32]>> {
        self.measures.borrow().get(&id).cloned()
    }

    fn set_measured(&self, id: NodeId, widths: Vec<f32>) {
        self.measures.borrow_mut().insert(id, widths.into());
    }

    fn picture(&self, id: NodeId) -> Option<&PictureOf> {
        self.pictures.get(&id)
    }

    fn whole_svg<'a>(
        &self,
        doc: &Document,
        raw: &'a str,
        style: &ComputedStyle,
        css: &str,
    ) -> Cow<'a, str> {
        let raw = svg::with_css_size(raw, style.width_px(), style.height_px());
        let paint = style.svg_paint.as_deref().unwrap_or_default();
        svg::with_referenced(raw, [css, paint], |id| {
            let (node, element) = self.svg_elements.get(id)?;
            doc.element(*node)?.raw_svg.as_deref()?.get(element.clone())
        })
    }

    fn prepare_svg(&self, doc: &Document, node: NodeId) -> Option<svg::PreparedSvg> {
        let style = self.style(node)?;
        let raw = doc.element(node)?.raw_svg.as_deref()?;
        let PictureOf::Svg { css, .. } = self.picture(node)? else {
            return None;
        };
        let raw = self.whole_svg(doc, raw, style, css);
        let page = self.theme.svg_page(style);
        svg::prepare_svg(&raw, &page, css, style.svg_paint.as_deref())
    }
}

struct PageCss {
    parent: Option<NodeId>,
    vars: Rc<css::Vars>,
    color: fuju::Color,
    css: Rc<str>,
}

impl PageCss {
    fn of(
        known: &mut Vec<Self>,
        cascade: &mut Cascade<'_>,
        node: NodeId,
        style: &ComputedStyle,
    ) -> Rc<str> {
        let parent = cascade.doc.nodes[node].parent;
        if let Some(page) = known.iter().find(|page| {
            page.parent == parent
                && Rc::ptr_eq(&page.vars, &style.vars)
                && page.color == style.color
        }) {
            return page.css.clone();
        }
        let sheet = cascade.rules.svg_styles(
            cascade.doc,
            node,
            style.container_width,
            &mut cascade.budget,
        );
        let css: Rc<str> = svg::page_css(&sheet, &cascade.theme.svg_page(style)).into();
        known.push(Self {
            parent,
            vars: style.vars.clone(),
            color: style.color,
            css: css.clone(),
        });
        css
    }
}

pub struct HtmlView {
    state: Model<HtmlState>,
    viewport_width: Option<f32>,
}

impl HtmlView {
    pub fn new(state: &Model<HtmlState>) -> Self {
        Self {
            state: state.clone(),
            viewport_width: None,
        }
    }

    pub fn viewport_width(mut self, width: f32) -> Self {
        self.viewport_width = Some(width);
        self
    }
}

impl Control for HtmlView {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let fallback_width = (window.viewport_size().width - 64.0).clamp(280.0, 760.0);
        let theme = Palette::of(cx.theme());
        let env = media_env(&theme, self.viewport_width.unwrap_or(fallback_width));
        let computed = self.state.update(cx, |state, _| state.computed(theme, env));
        let scale = Some(window.scale_factor());
        if computed.measured_at_scale.replace(scale) != scale {
            let doc = self.state.read(cx).doc.clone();
            computed.measures.borrow_mut().clear();
            render::measure(&doc, &computed, env.viewport_width, window, cx);
        }
        let state = self.state.read(cx);
        let (element, mut frame) =
            render::render_document(state, &computed, env.viewport_width, cx);
        let text = Rc::new(std::mem::take(&mut frame.text));
        let settles = !frame.wanted.is_empty() || state.media.len() != frame.used.len();
        let selection = state.selection.clone();
        let runs = state.runs.clone();
        self.state.update(cx, |state, _| state.text = Some(text));
        if settles {
            let state = self.state.clone();
            window.defer(cx, move |_, cx| {
                state.update(cx, |state, cx| state.settle(frame, cx));
            });
        }
        let page = block().id(("html", self.state.id())).full_min();
        let Some((membership, focus)) = selection else {
            return page.child(element);
        };
        let view = self.state.id();
        let listener =
            membership
                .document
                .read(cx)
                .participant(membership.entry, view, focus.clone(), runs);
        kids!(
            page.bind_layout(listener)
                .shortcuts(CONTEXT)
                .focus_target(&focus)
                .on_action(move |_: &SelectAll, _, cx| {
                    membership.document.update(cx, |document, cx| {
                        document.select_entry(membership.entry, cx)
                    });
                }),
            element
        )
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{HtmlState, HtmlView};
    use crate::scene::{
        Component, Container as _, Decorate as _, Interactive as _, IntoWidget, block,
    };
    use crate::session::{Model, ModelCx, Surface};
    use crate::test_frames::Driver;
    use fuju::{Modifiers, Rect};

    pub(super) struct Host {
        pub(super) state: Model<HtmlState>,
        width: f32,
    }

    impl Component for Host {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            block().vertical().items_start().child(
                block()
                    .width(self.width)
                    .child(HtmlView::new(&self.state).viewport_width(self.width))
                    .test_id(|| "visual".into()),
            )
        }
    }

    pub(super) fn show<'a>(html: &str, cx: &'a mut Driver) -> (Model<Host>, &'a mut Driver) {
        cx.with_client(crate::test_client::init);
        let (host, cx) = cx.mount(|_, cx| Host {
            state: cx.model(|_| HtmlState::new(html)),
            width: 640.0,
        });
        crate::test_frames::draw_ticks(cx, 2);
        cx.until(|cx| {
            host.read_with(cx, |host, cx| {
                host.state.read(cx).media.idle().then_some(())
            })
        });
        (host, cx)
    }

    fn drawn(html: &str, cx: &mut Driver) -> Rect {
        let (_, cx) = show(html, cx);
        cx.bounds("visual").expect("the visual is laid out")
    }

    fn nested(open: &str, depth: usize, inner: &str, close: &str) -> String {
        format!("{}{inner}{}", open.repeat(depth), close.repeat(depth))
    }

    #[test]
    fn form_controls_in_a_visual_announce_their_values_without_taking_input() {
        let cx = &mut Driver::new();
        let (_, cx) = show(
            r#"<input type="radio" checked aria-label="Standard">
               <input type="range" min="-5" max="5" value="1.25" step="0.25" aria-label="Gain">"#,
            cx,
        );
        let nodes = cx.semantics();
        let radio = nodes.iter().find(|n| n.name == "Standard").unwrap();
        assert_eq!(radio.role, fuju::Role::RadioButton);
        assert_eq!(radio.info.checked, Some(fuju::Toggle::On));
        let gain = nodes.iter().find(|n| n.name == "Gain").unwrap();
        assert_eq!(gain.role, fuju::Role::Slider);
        assert_eq!(
            gain.info.range,
            Some(fuju::ValueRange::new(-5., 5., 1.25, 0.25))
        );
        for node in [radio, gain] {
            assert!(node.disabled && !node.focusable);
        }
    }

    #[test]
    fn a_full_width_rule_and_a_second_column_caption_leave_the_next_row_intact() {
        let cx = &mut crate::test_frames::Driver::new();
        let html = r#"<div style="display:grid;grid-template-columns:max-content 1fr">
            <div style="grid-column:1/-1;height:1px"></div>
            <div style="grid-column:2;height:20px"></div>
            <div style="height:30px"></div><div style="height:30px"></div>
        </div>"#;
        assert_eq!(drawn(html, cx).height, 51.0);
    }

    #[test]
    fn type_and_spacing_follow_the_same_page_from_desktop_to_phone() {
        let cx = &mut crate::test_frames::Driver::new();
        let html = r#"<style>
            .proof {container-type:inline-size}
            .word {font:600 clamp(28px, 10cqw, 52px)/1 var(--font-sans);height:1em}
            @container (max-width:400px) {.word {margin-bottom:4px}}
        </style><div class="proof"><div class="word">Abc</div></div>"#;
        let (host, cx) = show(html, cx);
        for (width, height) in [(640., 52.), (360., 40.), (320., 36.)] {
            host.update(cx, |host, cx| {
                host.width = width;
                cx.changed();
            });
            cx.flush();
            assert_eq!(cx.bounds("visual").unwrap().height, height);
        }
    }

    #[test]
    fn a_fluid_svg_stops_growing_at_its_max_width() {
        let cx = &mut crate::test_frames::Driver::new();
        let html = r#"<svg style="display:block;width:100%;max-width:160px" viewBox="0 0 200 100">
            <rect width="200" height="100"/>
        </svg>"#;
        assert_eq!(drawn(html, cx).height, 80.0);
    }

    #[test]
    fn a_centered_axis_label_is_clickable_where_it_is_painted() {
        let cx = &mut crate::test_frames::Driver::new();
        let html = r#"<div style="position:relative;height:64px">
            <span style="position:absolute;left:50%;top:24px;width:80px;transform:translateX(-50%)">
                <a href="https://example.com" style="display:block;height:20px">Label</a>
            </span>
        </div>"#;
        let (_, cx) = show(html, cx);
        let page = cx.bounds("visual").unwrap();
        cx.click_at(
            page.center() - fuju::Point::new(30., 0.),
            Modifiers::default(),
        );
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com"));
    }

    #[test]
    fn each_time_slot_paints_a_guide_through_its_centre() {
        let cx = &mut crate::test_frames::Driver::new();
        let html = r#"<div style="height:40px;width:300px;--line:color-mix(in srgb,currentColor 14%,transparent);
            background:linear-gradient(to right,transparent calc(50% - 1px),var(--line) calc(50% - 1px),
                var(--line) calc(50% + 1px),transparent calc(50% + 1px)) 0 0/20% 100% repeat-x"></div>"#;
        let (_, cx) = show(html, cx);
        let origin = cx.bounds("visual").unwrap().origin();
        let mut guides = cx
            .scene()
            .items
            .into_iter()
            .filter_map(|item| match item.paint {
                fuju::Paint::Quad { rect, .. } | fuju::Paint::Panel { rect, .. } => {
                    Some(item.transform.bounds(rect))
                }
                _ => None,
            })
            .filter(|r| r.width == 2. && r.height == 40.)
            .map(|r| (r.center().x - origin.x).round() as i32)
            .collect::<Vec<_>>();
        guides.sort_unstable();
        assert_eq!(guides, [30, 90, 150, 210, 270]);
    }

    #[test]
    fn numbered_preformatted_lines_only_break_at_newlines() {
        let cx = &mut crate::test_frames::Driver::new();
        let html = r#"<pre style="width:100px;padding:0;margin:0;line-height:20px"><i style="display:inline-block;width:30px">1</i><span style="color:red">let</span> value = a_long_name;
<i style="display:inline-block;width:30px">2</i>next()</pre>"#;
        assert_eq!(drawn(html, cx).height, 40.);
    }

    #[test]
    fn hostile_input_is_drawn() {
        let _cx = &mut crate::test_frames::Driver::new();
        let fan_out: String = (0..16)
            .map(|n| format!("--v{n}:{};", format!("var(--v{})", n + 1).repeat(4)))
            .collect();
        let long_chain = format!("b {} {{ color: red }}", "a ".repeat(30));
        let cases = [
            (
                "a multi-byte value ten bytes from a character boundary",
                r#"<style>.done::after{content:"已完成 ✓"}</style><p class="done">x</p>"#
                    .to_owned(),
            ),
            (
                "custom properties that multiply",
                format!("<style>:root{{{fan_out}--v16:x}}p{{color:var(--v0)}}</style><p>x</p>"),
            ),
            (
                "a custom property that uses itself",
                "<style>:root{--a:var(--a) var(--b);--b:var(--a)}p{color:var(--a)}</style><p>x</p>"
                    .to_owned(),
            ),
            (
                "at-rules nested without end",
                format!(
                    "<style>{}</style><p>x</p>",
                    nested("@media screen{", 20_000, "p{color:red}", "}")
                ),
            ),
            (
                "selector functions nested without end",
                format!(
                    "<style>p{}{{color:red}}</style><p>x</p>",
                    nested(":not(", 20_000, "i", ")")
                ),
            ),
            (
                "colour functions nested without end",
                format!(
                    r#"<p style="color:{}">x</p>"#,
                    nested("light-dark(", 20_000, "red", ",blue)")
                ),
            ),
            (
                "lengths nested without end",
                format!(
                    r#"<p style="width:{};grid-template-columns:{}">x</p>"#,
                    nested("calc(", 20_000, "1px", ")"),
                    nested("minmax(1px,", 20_000, "1fr", ")")
                ),
            ),
            (
                "a descendant selector that fails every way through a deep tree",
                format!(
                    "<style>{long_chain}</style>{}",
                    nested("<a>", 60, "x", "</a>")
                ),
            ),
            (
                "more rules than the cascade tries",
                format!(
                    "<style>{}</style>{}",
                    "div div div span{color:red}".repeat(20_000),
                    "<div><div><div><p>x</p></div></div></div>".repeat(200)
                ),
            ),
            ("a run of ampersands", "&".repeat(300_000)),
            (
                "a head that is never closed",
                "<html><head><title>t</title><p>x</p>".to_owned(),
            ),
            (
                "a pseudo-element this renderer does not draw",
                "<style>::selection{display:none}::-webkit-scrollbar{display:none}</style><p>x</p>"
                    .to_owned(),
            ),
            (
                "media features this renderer does not evaluate",
                "<style>@media (width < 600px){p{display:none}}\
                 @media (orientation: landscape){p{display:none}}</style><p>x</p>"
                    .to_owned(),
            ),
            (
                "inline styles inside one another, around multi-byte text",
                r#"<p><span style="color:red">é <b>é <i style="color:blue">é</i></b> é</span></p>"#
                    .to_owned(),
            ),
            (
                "numbers that are not numbers",
                r#"<div style="width:NaNpx;height:infpx;min-height:1e39px;flex-grow:inf;
                    font-size:NaNpx;line-height:-5px;opacity:NaN;aspect-ratio:1/0;
                    padding:calc(1px / 0);margin:-infpx;font-weight:1e30;
                    box-shadow:NaNpx infpx 1e39px red;border-radius:NaN%">x</div>"#
                    .to_owned(),
            ),
            (
                "grids, spans and lists counted past any layout",
                r#"<style>li:nth-child(-n-2147483647){color:red}</style>
                   <div style="display:grid;grid-template-columns:repeat(65535,1fr);
                               grid-template-rows:repeat(65535,1fr)">
                     <div style="grid-column:1 / 32000;grid-row:span 65535">x</div></div>
                   <table><tr><td colspan="99999999999">x</td></tr></table>
                   <ol start="18446744073709551615"><li>x</li><li>x</li></ol>
                   <progress value="NaN" max="0"></progress><meter value="inf"></meter>
                   <input type="range" min="5" max="5" value="NaN">"#
                    .to_owned(),
            ),
            (
                "a drawing sized past any screen",
                r#"<svg width="40000" height="40000"><rect width="9" height="9"/></svg><p>x</p>"#
                    .to_owned(),
            ),
        ];
        for (case, html) in cases {
            let mut cx = crate::test_frames::Driver::new();
            let bounds = drawn(&html, &mut cx);
            assert!(bounds.height > 0.0, "{case}: nothing is drawn");
        }
    }

    #[test]
    fn what_a_page_would_run_or_embed_is_not_drawn() {
        let cx = &mut crate::test_frames::Driver::new();
        let inert = [
            "<script>document.write('<p>written</p>')</script>",
            "<script>never closed <p>text</p>",
            "<iframe src=\"https://example.com\">fallback</iframe>",
            "<template><p>template</p></template>",
            "<object data=\"https://example.com/a.swf\">fallback</object>",
            "<embed src=\"https://example.com/a.swf\">",
            "<link rel=\"stylesheet\" href=\"https://example.com/a.css\">",
            "<img src=\"https://example.com/a.png\">",
            "<img src=\"/etc/hosts\">",
            "<img src=\"file:///etc/hosts\">",
        ];
        for html in inert {
            let mut cx = crate::test_frames::Driver::new();
            let bounds = drawn(html, &mut cx);
            assert_eq!(bounds.height, 0.0, "{html} draws something");
        }
        assert!(drawn("<p>text</p>", cx).height > 0.0);
    }

    #[test]
    fn a_link_opens_only_a_web_or_mail_address() {
        let cx = &mut crate::test_frames::Driver::new();
        let refused = [
            "file:///etc/hosts",
            "/etc/hosts",
            "tcode-thread://thread#1",
            "javascript:alert(1)",
            "vscode://file/etc/hosts",
        ];
        for href in refused {
            let mut cx = crate::test_frames::Driver::new();
            let (_, cx) = show(&format!(r#"<a href="{href}">link</a>"#), &mut cx);
            let link = cx.bounds("visual").unwrap().origin() + fuju::Point::new(4.0, 4.0);
            cx.click_at(link, Modifiers::default());
            assert_eq!(cx.opened_url(), None, "{href} opened");
        }
        let (_, cx) = show(r#"<a href="https://example.com/a">link</a>"#, cx);
        let link = cx.bounds("visual").unwrap().origin() + fuju::Point::new(4.0, 4.0);
        cx.click_at(link, Modifiers::default());
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/a"));
    }

    #[test]
    fn a_visual_cut_at_a_limit_says_so() {
        let cx = &mut crate::test_frames::Driver::new();
        let cases = [
            ("<p>x</p>".repeat(5_000), "html-left-out-nodes"),
            (nested("<div>", 100, "x", "</div>"), "html-left-out-depth"),
            (
                format!(
                    "<style>{}</style>{}",
                    "div div div span{color:red}".repeat(20_000),
                    "<div><div><div><p>x</p></div></div></div>".repeat(200)
                ),
                "html-left-out-styles",
            ),
        ];
        for (html, note) in cases {
            let mut cx = crate::test_frames::Driver::new();
            let (_, cx) = show(&html, &mut cx);
            assert!(cx.bounds(note).is_some(), "{note} is not shown");
        }
        let (_, cx) = show("<style>p{color:red}</style><div><p>x</p></div>", cx);
        for note in [
            "html-left-out-nodes",
            "html-left-out-depth",
            "html-left-out-styles",
        ] {
            assert!(cx.bounds(note).is_none(), "{note} is shown");
        }
    }
}
