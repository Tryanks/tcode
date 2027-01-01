use super::{inline::Inline, selection::RunOrigin, state::MarkdownState};
use crate::ui_prelude::*;
use fuju::Color;
use fuju::{Point, Verb};
use latex_rust::{BoxContent, Dim, MathBox};
use std::sync::{Arc, Mutex};

#[derive(Debug, Default, Clone)]
pub(super) struct FormulaSelection(Arc<Mutex<Option<String>>>);

impl FormulaSelection {
    pub(super) fn clear(&self) {
        *self.0.lock().unwrap() = None;
    }
    pub(super) fn text(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
}

pub(super) fn em(dim: &Dim) -> f32 {
    f32::from_bits(dim.to_ieee32_bits())
}

struct MathCtx<'a> {
    glyphs: String,
    glyph_index: usize,
    elements: &'a mut Vec<Widget>,
    origin: &'a Option<RunOrigin>,
    view: &'a Model<MarkdownState>,
}

pub(super) fn render(
    tree: &MathBox,
    selection: &FormulaSelection,
    origin: Option<RunOrigin>,
    view: &Model<MarkdownState>,
    cx: &ClientUi,
) -> Widget {
    let mut elements = Vec::new();
    let color = crate::theme::ActiveTheme::theme(cx).foreground;
    let mut mctx = MathCtx {
        glyphs: String::new(),
        glyph_index: 0,
        elements: &mut elements,
        origin: &origin,
        view,
    };
    mctx.emit(tree, 0., em(&tree.height), color);
    *selection.0.lock().unwrap() = Some(mctx.glyphs);
    block()
        .fixed()
        .width(em(&tree.width) * 16.)
        .height(em(&(&tree.height + &tree.depth)) * 16.)
        .children(elements)
        .widget()
}

impl MathCtx<'_> {
    fn emit(&mut self, bx: &MathBox, x: f32, parent_baseline: f32, color: Color) {
        let baseline = parent_baseline - em(&bx.shift);
        let width = em(&bx.width) * 16.;
        let height = em(&(&bx.height + &bx.depth)) * 16.;
        let top = (baseline - em(&bx.height)) * 16.;
        let rect = |color: Color| {
            block()
                .absolute()
                .left(x * 16.)
                .top(top)
                .width(width)
                .height(height)
                .background(color)
        };
        match &bx.content {
            BoxContent::Empty | BoxContent::Kern(_) => {}
            BoxContent::Glyph {
                ch,
                glyph_id,
                scale,
                ..
            } => {
                let ix = self.glyph_index;
                self.glyph_index += 1;
                let font_size = em(scale) * 16.;
                let glyph = Inline::new(ix, self.view.clone(), ch.to_string()).origin(
                    self.origin
                        .clone()
                        .map(|origin| origin.offset(self.glyphs.len())),
                );
                self.glyphs.push(*ch);
                let outline = outline(*glyph_id, font_size, em(&bx.height) * 16.);
                let element = block()
                    .absolute()
                    .left(x * 16.)
                    .top(top)
                    .width(width)
                    .height(height)
                    .font_family(latex_rust::STIX_TWO_MATH_NAME)
                    .text_size(font_size)
                    .line_height(height)
                    .ink(if outline.is_some() {
                        Color::TRANSPARENT
                    } else {
                        color
                    })
                    .child(glyph)
                    .when_some(outline, |this, path| {
                        this.child(
                            crate::scene::canvas(move |canvas| {
                                canvas.fill_path(path.clone(), color, fuju::FillRule::NonZero)
                            })
                            .fill_abs()
                            .pointer_events(fuju::PointerEvents::None),
                        )
                    })
                    .dbg(format!("math-glyph-{ix}"));
                self.elements.push(element.widget());
            }
            BoxContent::Rule => self.elements.push(rect(color).widget()),
            BoxContent::HList(children) => {
                let mut x = x;
                for child in children {
                    self.emit(child, x, baseline, color);
                    x += em(&child.width);
                }
            }
            BoxContent::VList(children) => {
                if let Some(first) = children.first() {
                    self.emit(first, x, baseline, color);
                    let mut below = em(&first.depth);
                    for child in &children[1..] {
                        self.emit(child, x, baseline + below + em(&child.height), color);
                        below += em(&(&child.height + &child.depth));
                    }
                }
            }
            BoxContent::Overlap(children) => {
                for child in children {
                    self.emit(child, x, baseline, color);
                }
            }
            BoxContent::Color(c, child) => self.emit(child, x, baseline, to_color(*c)),
            BoxContent::BackColor(c, child) => {
                self.elements.push(rect(to_color(*c)).widget());
                self.emit(child, x, baseline, color);
            }
            BoxContent::Frame {
                thickness,
                stroke,
                inner,
            } => {
                self.elements.push(
                    block()
                        .absolute()
                        .left(x * 16.)
                        .top(top)
                        .width(width)
                        .height(height)
                        .border(em(thickness) * 16.)
                        .border_color(stroke.map(to_color).unwrap_or(color))
                        .widget(),
                );
                self.emit(inner, x, baseline, color);
            }
            BoxContent::Line {
                x1,
                y1,
                x2,
                y2,
                thickness,
            } => {
                let (from, to, t) = (
                    fuju::Point::new((x + em(x1)) * 16., (baseline - em(y1)) * 16.),
                    fuju::Point::new((x + em(x2)) * 16., (baseline - em(y2)) * 16.),
                    (em(thickness) * 16.),
                );
                self.elements.push(
                    crate::scene::canvas(move |canvas| {
                        canvas.path(
                            fuju::Path {
                                verbs: vec![Verb::Move(from), Verb::Line(to)],
                            },
                            color,
                            t,
                        )
                    })
                    .absolute()
                    .fill()
                    .widget(),
                );
            }
        }
    }
}
struct Outline {
    path: fuju::Path,
    baseline: f32,
    scale: f32,
}

impl Outline {
    fn point(&self, x: f32, y: f32) -> Point {
        Point::new(x * self.scale, self.baseline - y * self.scale)
    }
}

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.verbs.push(Verb::Move(self.point(x, y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path.verbs.push(Verb::Line(self.point(x, y)));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.path
            .verbs
            .push(Verb::Quad(self.point(x1, y1), self.point(x, y)));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.path.verbs.push(Verb::Cubic(
            self.point(x1, y1),
            self.point(x2, y2),
            self.point(x, y),
        ));
    }
    fn close(&mut self) {
        self.path.verbs.push(Verb::Close);
    }
}

fn outline(id: u16, size: f32, baseline: f32) -> Option<fuju::Path> {
    static FACE: std::sync::OnceLock<ttf_parser::Face<'static>> = std::sync::OnceLock::new();
    let face = FACE.get_or_init(|| {
        ttf_parser::Face::parse(latex_rust::STIX_TWO_MATH_OTF, 0).expect("embedded math font")
    });
    let mut outline = Outline {
        baseline,
        scale: size / f32::from(face.units_per_em()),
        path: Default::default(),
    };
    face.outline_glyph(ttf_parser::GlyphId(id), &mut outline)?;
    Some(outline.path)
}

fn to_color(color: latex_rust::Color) -> Color {
    let [r, g, b, a] = color.to_rgba8();
    Color::rgba(r, g, b, a)
}
