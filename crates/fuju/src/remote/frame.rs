//! The protocol keeps DOM elements by a 32-bit id. A single node can paint
//! several times, even around a child. Give each occurrence its own slot in
//! paint order. Only this target owns the previous frame and bitmap handles.
use super::{
    fields::Fields,
    wire::{Bytes, WINDOW, family},
};
use crate::{
    Affine, Brush, ClipShape, Color, Draw, Field, FillRule, Font, Image, NodeId, Paint,
    PaintTarget, Path, Point, Rect, Size, Stroke, Verb,
};
use std::{collections::HashMap, fmt::Write, ops::Range};

const ROOT: i32 = 1;
// Fields have a slot of their own. A changing number of background
// draws must never replace a live input's DOM parent.
type Key = (NodeId, Option<u32>);

#[derive(PartialEq)]
enum Content {
    Item(Draw),
    Field {
        wire_id: i32,
        bounds: Rect,
        clip: Rect,
        clips: std::sync::Arc<[ClipShape]>,
        transform: Affine,
        opacity: f32,
        placeholder: Option<(String, Font, Color, f32)>,
    },
}

struct Slot {
    id: i32,
    used: bool,
    content: Content,
}

#[derive(Default, Copy, Clone, PartialEq)]
struct Placement {
    origin: Point,
    clip: Option<Rect>,
}
struct Record {
    id: i32,
    place: Placement,
    ops: Range<usize>,
}

#[derive(Default)]
pub(super) struct Dom {
    pub fields: Fields,
    pub messages: Vec<Bytes>,
    pub size: Size,
    pub reset: bool,
    pub focused: Option<NodeId>,
    previous: Option<Size>,
    next_id: i32,
    clear: Color,
    slots: HashMap<Key, Slot>,
    order: Vec<(i32, Placement)>,
    counts: HashMap<NodeId, u32>,
    records: Vec<Record>,
    // A retained Arc in the slot protects the address until this frame ends.
    bitmaps: HashMap<(usize, u32, u32), Bitmap>,
    encoder: Encoder,
}

struct Bitmap {
    id: i32,
    used: bool,
    _pixels: std::sync::Arc<[u8]>,
}

impl PaintTarget for Dom {
    fn places_fields(&self) -> bool {
        true
    }
    fn begin(&mut self, clear: Color) {
        self.clear = clear;
        self.counts.clear();
        self.records.clear();
        self.encoder.ops.0.clear();
        self.encoder.strings.clear();
        self.reset |= self.previous.is_none();
    }
    fn draw(&mut self, d: &Draw) {
        let bitmap = match &d.paint {
            Paint::Image { image, .. } | Paint::ImageRegion { image, .. } if image.is_valid() => {
                self.bitmap(image)
            }
            Paint::Image { .. } | Paint::ImageRegion { .. } => return,
            _ => 0,
        };
        // A scroller changes placement without changing its children's
        // local paint. Keep the rectangular viewport outside those nodes.
        // A layer or a transformed clip still needs window coordinates.
        let mut item = d.clone();
        let mut place = Placement::default();
        let t = d.transform;
        if d.clips.is_empty() && d.opacity == 1. && t == Affine::translate(t.tx, t.ty) {
            place.origin = Point::new(t.tx, t.ty);
            place.clip = (d.clip != Rect::from(self.size)).then_some(d.clip);
            item.origin = Point::ZERO;
            item.transform = Affine::IDENTITY;
            item.clip = self.size.into();
        }
        self.record(d.node, Content::Item(item), place, bitmap);
    }
    fn field(&mut self, id: NodeId, f: &Field) {
        let wire_id = self
            .fields
            .place(id, f, self.focused == Some(id), &mut self.messages);
        let placeholder = (self.fields.empty(id) && !f.placeholder.is_empty()).then(|| {
            let height = if f.multiline {
                f.line_height
            } else {
                f.local_bounds.height
            };
            let baseline = 0.5 * height + 0.35 * f.font.size;
            (f.placeholder.clone(), f.font.clone(), f.color, baseline)
        });
        self.record(
            id,
            Content::Field {
                wire_id,
                bounds: f.local_bounds,
                clip: f.clip,
                clips: f.clips.clone(),
                transform: f.transform,
                opacity: f.opacity,
                placeholder,
            },
            Placement::default(),
            0,
        );
    }
    fn end(&mut self) {
        self.fields.finish(&mut self.messages);
        let mut ops = Bytes::default();
        if self.reset {
            ops.byte(1)
        }
        ops.byte(2);
        ops.color(self.clear);
        self.slots.retain(|_, slot| {
            if !slot.used && !self.reset {
                ops.byte(6);
                ops.int(slot.id);
            }
            std::mem::take(&mut slot.used)
        });
        self.bitmaps.retain(|_, bitmap| {
            if !bitmap.used {
                ops.byte(21);
                ops.int(bitmap.id);
            }
            std::mem::take(&mut bitmap.used)
        });
        let stable = !self.reset
            && self.previous == Some(self.size)
            && self
                .order
                .iter()
                .copied()
                .eq(self.records.iter().map(|r| (r.id, r.place)));
        if stable && self.encoder.ops.0.is_empty() {
            retained(&mut ops, 5, ROOT, Point::ZERO);
        } else {
            // KEEP_NODE only accepts updates to previously painted children,
            // not retain instructions. Reordering requires a new parent.
            if stable {
                retained(&mut ops, 24, ROOT, Point::ZERO)
            } else {
                begin_node(&mut ops, ROOT, Point::ZERO, self.size)
            }
            let mut clip = None;
            for r in &self.records {
                // In a kept root the client looks up a changed child by id.
                // Its existing parent and position already match.
                if !stable && r.place.clip != clip {
                    if clip.is_some() {
                        ops.byte(11);
                    }
                    clip = r.place.clip;
                    if let Some(rect) = clip {
                        push_clip(&mut ops, rect);
                    }
                }
                if !r.ops.is_empty() {
                    ops.0.extend_from_slice(&self.encoder.ops.0[r.ops.clone()]);
                } else if !stable {
                    retained(&mut ops, 5, r.id, r.place.origin);
                }
            }
            if clip.is_some() {
                ops.byte(11);
            }
            ops.byte(4);
        }
        self.order.clear();
        self.order
            .extend(self.records.iter().map(|r| (r.id, r.place)));
        self.previous = Some(self.size);
        self.reset = false;
        let mut msg = Bytes(vec![5, 0, 0, 0]);
        msg.int(WINDOW);
        msg.int(ops.0.len() as i32);
        msg.int(self.encoder.strings.len() as i32);
        msg.0.extend(ops.0);
        if !msg.0.len().is_multiple_of(2) {
            msg.byte(0)
        }
        msg.0.extend(
            self.encoder
                .strings
                .iter()
                .copied()
                .flat_map(u16::to_le_bytes),
        );
        self.messages.push(msg);
    }
}

fn begin_node(ops: &mut Bytes, id: i32, origin: Point, size: Size) {
    ops.byte(3);
    ops.int(id);
    ops.rect(Rect::from(size).offset(origin));
    ops.int(0);
    ops.int(0); // no test id
}
fn retained(ops: &mut Bytes, tag: u8, id: i32, origin: Point) {
    ops.byte(tag);
    ops.int(id);
    ops.floats([origin.x, origin.y]);
}

fn push_clip(ops: &mut Bytes, r: Rect) {
    ops.byte(10);
    ops.rect(r);
    ops.floats([0.; 4]);
}

impl Dom {
    pub fn new(features: i32) -> Self {
        let mut dom = Self::default();
        dom.encoder.fade_clips = features & (1 << 25) != 0;
        dom
    }
    fn record(&mut self, node: NodeId, content: Content, place: Placement, bitmap: i32) {
        let occurrence = matches!(content, Content::Item(_)).then(|| {
            let count = self.counts.entry(node).or_default();
            *count += 1;
            *count
        });
        let key = (node, occurrence);
        let start = self.encoder.ops.0.len();
        let slot = match self.slots.get_mut(&key) {
            Some(slot)
                if !self.reset && self.previous == Some(self.size) && slot.content == content =>
            {
                slot.used = true;
                self.records.push(Record {
                    id: slot.id,
                    place,
                    ops: start..start,
                });
                return;
            }
            Some(slot) => {
                slot.content = content;
                slot.used = true;
                slot
            }
            None => {
                self.next_id += 1;
                self.slots.entry(key).or_insert(Slot {
                    id: ROOT + self.next_id,
                    used: true,
                    content,
                })
            }
        };
        begin_node(&mut self.encoder.ops, slot.id, place.origin, self.size);
        match &slot.content {
            Content::Item(d) => self.encoder.draw_in(
                Some(self.size),
                d.clip,
                &d.clips,
                d.opacity,
                d.transform,
                |encoder| encoder.item(&d.paint, bitmap),
            ),
            Content::Field {
                wire_id: field,
                bounds: r,
                clip,
                clips,
                transform: t,
                opacity,
                placeholder,
            } => self
                .encoder
                .draw_in(None, *clip, clips, *opacity, *t, |encoder| {
                    // Reserve the placeholder slot even as the input becomes
                    // empty or starts composing. Moving the field blurs it.
                    push_clip(&mut encoder.ops, *r);
                    if let Some((s, font, c, baseline)) = placeholder {
                        encoder.text(
                            Point::new(r.x, r.y + baseline),
                            s,
                            font,
                            Color { a: c.a / 2, ..*c },
                            0.,
                        );
                    }
                    encoder.ops.byte(11);
                    encoder.ops.byte(22);
                    encoder.ops.int(*field);
                    encoder.ops.rect(*r);
                }),
        }
        self.encoder.ops.byte(4);
        self.records.push(Record {
            id: slot.id,
            place,
            ops: start..self.encoder.ops.0.len(),
        });
    }
    fn bitmap(&mut self, image: &Image) -> i32 {
        let key = (image.pixels.as_ptr() as usize, image.width, image.height);
        let mut fresh = false;
        let b = self.bitmaps.entry(key).or_insert_with(|| {
            self.next_id += 1;
            fresh = true;
            Bitmap {
                id: self.next_id,
                used: false,
                _pixels: image.pixels.clone(),
            }
        });
        if !b.used && (self.reset || fresh) {
            // A page can request a full repaint after refusing a frame.
            self.messages.push(upload(b.id, image));
        }
        b.used = true;
        b.id
    }
}

fn upload(id: i32, image: &Image) -> Bytes {
    let mut m = Bytes(vec![6, 0, 0, 0]);
    m.int(WINDOW);
    m.int(id);
    m.int(image.width as i32);
    m.int(image.height as i32);
    m.0.reserve(image.pixels.len());
    for pixel in image.pixels.as_chunks::<4>().0 {
        let a = u16::from(pixel[3]);
        for c in &pixel[..3] {
            m.byte(((u16::from(*c) * a + 127) / 255) as u8)
        }
        m.byte(pixel[3]);
    }
    m
}

#[derive(Default)]
struct Encoder {
    fade_clips: bool,
    ops: Bytes,
    strings: Vec<u16>,
}
impl Encoder {
    fn string(&mut self, s: &str) {
        let start = self.strings.len();
        self.strings.extend(s.encode_utf16());
        self.ops.int(start as i32);
        self.ops.int((self.strings.len() - start) as i32);
    }
    fn push_shapes(&mut self, clips: &[ClipShape]) {
        for constraint in clips {
            let t = constraint.transform;
            let inv = t.inverse().unwrap_or_default();
            self.ops.byte(14);
            self.ops.floats([t.a, t.b, t.c, t.d, t.tx, t.ty]);
            let fade = self.fade_clips && constraint.fade.is_finite() && constraint.fade != 0.;
            self.ops.byte(if fade { 27 } else { 10 });
            self.ops.rect(constraint.bounds);
            self.ops
                .floats(constraint.corners.fit(constraint.bounds).values());
            if fade {
                self.ops.float(constraint.fade);
            }
            self.ops.byte(14);
            self.ops
                .floats([inv.a, inv.b, inv.c, inv.d, inv.tx, inv.ty]);
        }
    }
    fn pop_shapes(&mut self, clips: &[ClipShape]) {
        for _ in clips {
            self.ops.byte(15);
            self.ops.byte(11);
            self.ops.byte(15);
        }
    }
    fn draw_in(
        &mut self,
        viewport: Option<Size>,
        clip: Rect,
        shapes: &[ClipShape],
        opacity: f32,
        t: Affine,
        draw: impl FnOnce(&mut Self),
    ) {
        if shapes.iter().any(|c| c.transform.inverse().is_none()) {
            return;
        }
        // Give the opacity layer the actual viewport before applying any
        // transforms. In a clipped scroller WebKit can cull a zero-sized
        // layer even when its transformed descendants are in view.
        // A field (no viewport shortcut) must keep its wrappers even at
        // opacity one and identity, so neither animation nor scroll reparents it.
        let pop = if viewport.is_none() || opacity < 1. {
            self.ops.byte(12);
            self.ops.byte(1); // hasBounds
            self.ops.float(opacity);
            self.ops.rect(clip);
            self.ops.floats([0.; 4]);
            Some(13)
        } else if Some(clip) != viewport.map(Rect::from) {
            push_clip(&mut self.ops, clip);
            Some(11)
        } else {
            None
        };
        self.push_shapes(shapes);
        let transformed = viewport.is_none() || t != Affine::IDENTITY;
        if transformed {
            self.ops.byte(14);
            self.ops.floats([t.a, t.b, t.c, t.d, t.tx, t.ty]);
        }
        draw(self);
        if transformed {
            self.ops.byte(15)
        }
        self.pop_shapes(shapes);
        if let Some(op) = pop {
            self.ops.byte(op)
        }
    }
    fn item(&mut self, paint: &Paint, bitmap: i32) {
        let o = &mut self.ops;
        match paint {
            Paint::Panel {
                rect,
                color,
                corners,
                borders,
                border_color,
            } => {
                o.byte(7);
                o.rect(*rect);
                o.color(*color);
                o.color(*border_color);
                o.floats(borders.values());
                o.floats(corners.fit(*rect).values());
            }
            Paint::BoxShadow {
                rect,
                corners,
                shadow,
            } => {
                o.byte(8);
                o.rect(*rect);
                o.floats(corners.fit(*rect).values());
                o.floats([shadow.offset.x, shadow.offset.y, shadow.blur, shadow.spread]);
                o.color(shadow.color);
                o.byte(shadow.inset as u8);
            }
            Paint::ImageRegion {
                rect,
                source,
                image,
                corners,
                tint,
                nearest,
            } => {
                o.byte(20);
                o.int(bitmap);
                o.rect(source.intersection(Rect::new(
                    0.,
                    0.,
                    image.width as f32,
                    image.height as f32,
                )));
                o.rect(*rect);
                o.floats(corners.fit(*rect).values());
                o.color(*tint);
                o.byte(*nearest as u8);
            }
            Paint::Quad {
                rect,
                color,
                border_color,
                border,
                radius,
            } => {
                o.byte(7);
                o.rect(*rect);
                o.color(*color);
                o.color(*border_color);
                o.floats([*border; 4]);
                o.floats([*radius; 4]);
            }
            Paint::Shadow {
                rect,
                color,
                radius,
                blur,
            } => {
                o.byte(8);
                o.rect(*rect);
                o.floats([*radius; 4]);
                o.floats([0., 0., *blur, 0.]);
                o.color(*color);
                o.byte(0)
            }
            Paint::Image {
                rect,
                image,
                radius,
            } => {
                o.byte(20);
                o.int(bitmap);
                o.floats([0., 0., image.width as f32, image.height as f32]);
                o.rect(*rect);
                o.floats([*radius; 4]);
                o.color(Color::WHITE);
                o.byte(0);
            }
            Paint::Text {
                origin,
                text,
                font,
                color,
                width,
            } => self.text(*origin, text, font, *color, *width),
            Paint::Vector(v) => self.path(v.path(), v.brush(), v.rule(), v.stroke_style()),
            Paint::Path {
                path,
                color,
                stroke,
            } => self.path(
                path,
                &Brush::Solid(*color),
                FillRule::NonZero,
                (*stroke > 0.).then(|| Stroke::new(*stroke)).as_ref(),
            ),
        }
    }
    fn text(&mut self, origin: Point, text: &str, font: &Font, color: Color, width: f32) {
        self.ops.byte(16);
        self.ops.floats([origin.x, origin.y, font.size, width]);
        self.ops.color(color);
        self.ops.byte(32 | if font.italic { 2 } else { 0 });
        self.ops.int(font.weight.into());
        self.string(&family(font));
        self.string("");
        self.string(text);
        self.string(&super::wire::features(font));
        self.string("");
        self.ops.byte(0);
    }
    fn path(&mut self, path: &Path, brush: &Brush, rule: FillRule, stroke: Option<&Stroke>) {
        let mut svg = String::new();
        for &v in &path.verbs {
            match v {
                Verb::Move(p) => write!(svg, "M{} {}", p.x, p.y),
                Verb::Line(p) => write!(svg, "L{} {}", p.x, p.y),
                Verb::Quad(p, q) => write!(svg, "Q{} {} {} {}", p.x, p.y, q.x, q.y),
                Verb::Cubic(p, q, r) => {
                    write!(svg, "C{} {} {} {} {} {}", p.x, p.y, q.x, q.y, r.x, r.y)
                }
                Verb::Close => svg.write_char('Z'),
            }
            .unwrap();
        }
        self.ops.byte(19);
        self.ops.int(0);
        self.string(&svg);
        self.ops.byte(rule as u8);
        self.ops.floats([0., 0., 1., f32::NAN]);
        self.ops.byte(match brush {
            Brush::Solid(_) => 0,
            Brush::Linear { .. } => 1,
            Brush::Radial { .. } => 2,
        });
        if let Some(stroke) = stroke {
            self.ops.byte(if stroke.dash.is_empty() { 1 } else { 3 });
            self.ops.float(stroke.width);
            self.ops.byte(stroke.join as u8);
            self.ops.byte(stroke.cap as u8);
            self.ops.float(stroke.miter_limit);
            if !stroke.dash.is_empty() {
                self.ops.float(stroke.dash_offset);
                self.ops.int(stroke.dash.len() as i32);
                for &interval in &stroke.dash {
                    self.ops.float(interval);
                }
            }
        } else {
            self.ops.byte(0);
        }
        let stops = match brush {
            Brush::Solid(c) => return self.ops.color(*c),
            Brush::Linear { start, end, stops } => {
                self.ops.floats([start.x, start.y, end.x, end.y]);
                stops
            }
            Brush::Radial {
                center,
                radius,
                stops,
            } => {
                self.ops
                    .floats([*radius, 0., 0., *radius, center.x, center.y]);
                stops
            }
        };
        self.ops.int(stops.len() as i32);
        for stop in stops {
            self.ops.float(stop.offset);
            self.ops.color(stop.color);
        }
    }
}
