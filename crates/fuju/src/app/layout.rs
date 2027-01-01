use super::*;
use taffy::prelude::length;

impl Node {
    // Taffy lays overflowing RTL children out to the left of the viewport.
    // Fuju's geometry, access actions and scroll offsets count from the
    // physical left edge of the whole content on both writing directions.
    pub(super) fn content_shift_x(&self) -> f32 {
        if self.scrollable && self.editor.is_none() && self.layout.style.direction.is_rtl() {
            self.scroll_max.x
        } else {
            0.
        }
    }

    pub(super) fn typeset(&mut self, fonts: &dyn TextSystem, width: f32) {
        let width = width.max(0.);
        if self.text_width == width {
            return;
        }
        let editor = self.editor.as_ref().map(|e| e.borrow());
        let content = if let Some(e) = &editor {
            e.presented()
        } else if let Some(text) = &self.text {
            text.as_ref().into()
        } else {
            return;
        };
        let mut options = self.text_options;
        if let Some(e) = &editor {
            options.wrap = e.multiline;
            options.ellipsis = false;
            options.fade = 0.;
            options.max_lines = usize::MAX;
        }
        let password = editor
            .as_ref()
            .is_some_and(|e| e.options.purpose == InputPurpose::Password);
        if password {
            self.text_revision = None;
            self.text_layout = Rc::new(TextLayout::masked(
                fonts,
                &content,
                &self.inherited_font,
                width,
                options,
            ));
        } else {
            let text = self
                .text
                .as_ref()
                .filter(|s| s.as_ref() == content.as_ref())
                .cloned()
                .unwrap_or_else(|| content.as_ref().into());
            let extended;
            let spans = if let Some(inline) = self.inline.as_ref().filter(|i| !i.boxes.is_empty()) {
                extended = self
                    .spans
                    .iter()
                    .chain(inline.boxes.iter().map(|(_, span)| span))
                    .cloned()
                    .collect::<Vec<_>>();
                &extended
            } else {
                &self.spans
            };
            TextRevision::new(text, width, options).typeset(
                &mut self.text_revision,
                &mut self.text_layout,
                fonts,
                &self.inherited_font,
                spans,
            );
        }
        self.text_width = width;
        self.redraw = true;
    }
    pub(super) fn measure(&mut self, fonts: &dyn TextSystem, limits: Limits) -> Size {
        if let Some(el) = self.custom.as_mut() {
            return el.measure(limits, fonts);
        }
        if let Some(image) = self.image.as_ref() {
            let bounds = Rect::new(0., 0., image.width as f32, image.height as f32);
            return self
                .image_options
                .source
                .map_or(bounds, |s| s.intersection(bounds))
                .size();
        }
        self.typeset(fonts, limits.max.width);
        self.text_layout.size
    }
    pub(super) fn prepare_text_paint(&mut self) {
        let Some(revision) = self.text_revision.as_mut() else {
            return;
        };
        let count = self.text_layout.lines.len();
        if count <= 32 {
            return;
        }
        let Some(inverse) = self.world.inverse() else {
            return;
        };
        let clip = inverse.bounds(self.draw_clip);
        let y = clip.y - self.padding.y + self.editor.as_ref().map_or(0., |e| e.borrow().offset.y);
        let lines = self
            .text_layout
            .line_range(y - revision.margin..y + clip.height + revision.margin);
        // Record small groups of lines. Fractional movement within the group
        // replays its drawing with the current transform and clip.
        let band = lines.start / 16 * 16..lines.end.next_multiple_of(16).min(count);
        if revision.painted != band {
            self.redraw = true;
            revision.painted = band;
        }
    }
    pub(super) fn rebuild(
        &mut self,
        fonts: &dyn TextSystem,
        widths: &mut crate::text::CanvasWidths,
        focused: bool,
        caret_visible: bool,
        native: bool,
    ) {
        self.redraw = false;
        self.cache.clear();
        let rect = Rect::from(self.local_size);
        let mut c = Canvas {
            fonts,
            widths,
            font: &self.inherited_font,
            color: self.inherited_color,
            size: self.local_size,
            commands: &mut self.cache,
            transform: Affine::IDENTITY,
            opacity: 1.,
            clips: Default::default(),
        };
        let corners = self.corners.fit(rect);
        for &shadow in self.shadows.iter().filter(|s| !s.inset) {
            c.draw(Paint::BoxShadow {
                rect,
                corners,
                shadow,
            });
        }
        let over = if self.input.pressed {
            self.active
        } else {
            None
        }
        .or(if self.input.hovered { self.hot } else { None });
        let mut color = over.unwrap_or(self.bg);
        if let Some(gradient) = &self.gradient
            && over.is_none()
        {
            if color.a > 0 {
                c.panel(rect, color, corners, Edges::ZERO, Color::TRANSPARENT);
                color = Color::TRANSPARENT;
            }
            c.fill_brush(rect, corners, gradient.brush(rect));
        }
        if self.dashed && self.border != Edges::ZERO {
            if color.a > 0 {
                c.panel(rect, color, corners, Edges::ZERO, Color::TRANSPARENT);
            }
            c.dashed_border(rect, corners, self.border, self.border_color);
        } else if color.a > 0 || self.border != Edges::ZERO {
            c.panel(rect, color, corners, self.border, self.border_color);
        }
        if let Some(image) = &self.image {
            c.draw_image(
                image.clone(),
                Rect::from(self.content_size).offset(self.padding),
                corners,
                self.image_options,
            );
        }
        for &shadow in self.shadows.iter().filter(|s| s.inset) {
            c.draw(Paint::BoxShadow {
                rect,
                corners,
                shadow,
            });
        }
        if self.text.is_some() && !native {
            let font = &self.inherited_font;
            let color = self.inherited_color;
            let p = self.padding
                - self
                    .editor
                    .as_ref()
                    .map_or(Point::ZERO, |e| e.borrow().offset);
            let lines = self
                .text_revision
                .as_ref()
                .map_or(0..self.text_layout.lines.len(), |r| r.painted.clone());
            self.text_layout.paint_background(&mut c, p, lines.clone());
            if let Some(annotations) = &self.annotations {
                for (range, fill) in &annotations.marks {
                    for r in self.text_layout.selection_in(range.clone(), lines.clone()) {
                        c.fill(r.offset(p), *fill, 0.);
                    }
                }
            }
            if let Some(e) = &self.editor {
                let e = e.borrow();
                if e.text().is_empty() && !e.is_composing() && !self.placeholder.is_empty() {
                    let y = self
                        .text_layout
                        .lines
                        .first()
                        .map_or(font.size, |l| l.baseline);
                    c.text(
                        self.padding + Point::new(0., y),
                        self.placeholder.as_str(),
                        font.clone(),
                        Color {
                            a: color.a / 2,
                            ..color
                        },
                    );
                }
                if let Some(marked) = e.marked_range() {
                    for r in self.text_layout.selection_in(marked, lines.clone()) {
                        c.fill(
                            Rect::new(r.x, r.bottom() - 1., r.width, 1.).offset(p),
                            color,
                            0.,
                        );
                    }
                } else {
                    for r in self.text_layout.selection_in(e.selection(), lines.clone()) {
                        c.fill(
                            r.offset(p),
                            if focused {
                                e.options.selection_color
                            } else {
                                Color {
                                    a: e.options.selection_color.a / 2,
                                    ..e.options.selection_color
                                }
                            },
                            0.,
                        );
                    }
                }
                if focused && caret_visible && !e.options.read_only {
                    c.fill(
                        self.text_layout.caret_rect(e.caret_hit()).offset(p),
                        e.options.caret_color.unwrap_or(color),
                        0.,
                    );
                }
            }
            self.text_layout.paint_text(&mut c, p, color, lines);
        }
        if let Some(el) = &self.custom {
            el.paint(&mut c)
        }
        self.foreground = c.commands.len();
        if let Some(el) = &self.custom {
            el.paint_after(&mut c)
        }
    }
}

struct ChildPlacement {
    bounds: Rect,
    shape: Option<ClipShape>,
    offset: Point,
    list_y: Option<f32>,
}

impl From<Rect> for ChildPlacement {
    fn from(bounds: Rect) -> Self {
        Self {
            bounds,
            shape: None,
            offset: Point::ZERO,
            list_y: None,
        }
    }
}

impl Tree {
    fn flatten(&self, id: NodeId, out: &mut Vec<taffy::NodeId>) {
        let node = &self.nodes[id];
        if node.overlay.is_some() {
            return;
        }
        if node.fragment {
            for &child in &node.children {
                self.flatten(child, out)
            }
        } else {
            out.push(id.to_u64().into())
        }
    }
    fn collect_overlays(&mut self, id: NodeId) {
        if self.nodes[id].hidden || self.nodes[id].layout.style.display == taffy::Display::None {
            return;
        }
        if self.nodes[id].overlay.is_some() {
            self.overlays.push(id)
        }
        for i in 0..self.nodes[id].children.len() {
            self.collect_overlays(self.nodes[id].children[i])
        }
    }
    fn prepare(&mut self, id: NodeId, font: Font, in_stack: bool) -> bool {
        let n = &mut self.nodes[id];
        let mut font = n.font.clone().unwrap_or(font);
        if let Some(size) = n.font_size {
            font.size = size;
        }
        if n.inherited_font != font {
            n.inherited_font = font.clone();
            n.text_revision = None;
            n.text_width = f32::NAN;
            n.dirty = true;
            n.redraw = true
        }
        // Most boxes hand their style directly to the layout engine. Only
        // allocate a second copy when the parent or visibility overrides it.
        let stack_item = in_stack && n.overlay.is_none() && !n.fragment;
        let overridden = stack_item || n.hidden;
        let mut dirty = n.dirty || overridden != n.layout.override_style.is_some();
        if dirty {
            n.arrange = true;
            if overridden {
                let style = n.layout.override_style.get_or_insert_default();
                style.as_mut().clone_from(&n.layout.style);
                if stack_item {
                    style.grid_row = taffy::prelude::line(1);
                    style.grid_column = taffy::prelude::line(1);
                }
                if n.hidden {
                    style.display = taffy::Display::None;
                }
            } else {
                n.layout.override_style = None;
            }
            n.dirty = false;
        }
        let stacked = n.stack || (n.fragment && in_stack);
        let custom = n.layout.placed.is_some();
        let fragment = n.fragment;
        for i in 0..n.children.len() {
            dirty |= self.prepare(self.nodes[id].children[i], font.clone(), stacked);
        }
        if !fragment && (self.structure || (dirty && custom)) {
            let mut children = Vec::new();
            for &child in &self.nodes[id].children {
                self.flatten(child, &mut children)
            }
            if custom {
                children.retain(|&key| {
                    self.nodes[engine::node(key)].layout_style().display != taffy::Display::None
                });
            }
            if id == self.root {
                children.extend(
                    self.overlays
                        .iter()
                        .map(|id| taffy::NodeId::from(id.to_u64())),
                )
            }
            if children != self.nodes[id].layout.children {
                self.nodes[id].layout.children = children;
                dirty = true;
            }
        }
        if dirty {
            self.nodes[id].layout.cache.clear();
        }
        dirty
    }
    pub(super) fn compute(&mut self, fonts: &dyn TextSystem, size: Size) {
        let old = std::mem::take(&mut self.overlays);
        self.collect_overlays(self.root);
        self.structure |= old != self.overlays;
        let root = &mut self.nodes[self.root];
        let dims = taffy::Size {
            width: length(size.width),
            height: length(size.height),
        };
        if root.layout.style.size != dims {
            root.layout.style.size = dims;
            root.dirty = true
        }
        self.prepare(self.root, Font::default(), false);
        engine::compute(self, fonts, size);
        self.structure = false;
        self.layout_dirty = false;
    }
    fn layout_parent(&self, id: NodeId) -> Option<&Node> {
        self.nodes[id]
            .parent
            .map(|parent| &self.nodes[self.containing_box(parent)])
    }

    pub(super) fn place_all(&mut self, fonts: &dyn TextSystem, size: Size) {
        for &id in &self.order {
            if let Some(n) = self.nodes.get_mut(id) {
                n.layout.visible = false;
                n.sample_layout();
            }
        }
        self.order.clear();
        self.paint_order.clear();
        self.place(
            self.root,
            fonts,
            Affine::IDENTITY,
            ChildPlacement::from(Rect::from(size)),
            1.,
            true,
        );
        for i in 0..self.overlays.len() {
            let id = self.overlays[i];
            let node = &self.nodes[id];
            let parent = self.layout_parent(id);
            if parent.is_some_and(|n| !n.layout.visible) {
                continue;
            }
            let anchor =
                |n: &Node| (n.layout.visible && !n.viewport.is_empty()).then_some(n.bounds);
            let l = node.layout.result;
            let popup = node.overlay.unwrap();
            let Some(p) = popup.options.position_in(
                size,
                Size::new(l.size.width, l.size.height),
                parent.and_then(anchor),
                |id| self.nodes.get(id).and_then(anchor),
            ) else {
                continue;
            };
            let x = p.x - l.location.x;
            let y = p.y - l.location.y;
            self.place(
                id,
                fonts,
                Affine::translate(x, y),
                ChildPlacement::from(popup.options.area(size)),
                1.,
                true,
            )
        }
    }
    fn place(
        &mut self,
        id: NodeId,
        fonts: &dyn TextSystem,
        mut world: Affine,
        ChildPlacement {
            bounds: mut clip,
            shape: placed_clip,
            mut offset,
            list_y,
        }: ChildPlacement,
        mut opacity: f32,
        mut enabled: bool,
    ) {
        let parent = self.layout_parent(id);
        let skipped = parent.is_some_and(|n| n.skip_input);
        let color = parent.map_or(Color::BLACK, |n| n.inherited_color);
        let inherited = if self.nodes[id].overlay.is_none() {
            parent.map(|n| n.clips.clone()).unwrap_or_default()
        } else {
            Default::default()
        };
        let n = &mut self.nodes[id];
        let inherited = if let Some(extra) = placed_clip {
            let mut shapes = inherited.to_vec();
            shapes.push(extra);
            shapes.into()
        } else {
            inherited
        };
        n.skip_input = skipped || n.pointer_events == PointerEvents::None;
        if n.hidden || n.layout.style.display == taffy::Display::None {
            return;
        }
        let mut precise_clip = None;
        if !n.fragment {
            let color = n.color.unwrap_or(color);
            if n.inherited_color != color {
                n.inherited_color = color;
                n.redraw = true;
            }
            let l = n.layout.result;
            n.layout.visible = true;
            let size = Size::new(l.size.width, l.size.height);
            let y = list_y.unwrap_or(l.location.y);
            let parent = world;
            world = world * Affine::translate(l.location.x, y) * n.transform;
            if let Some(adjust) = &n.adjust {
                let mut arranged = Arrangement {
                    inherited: parent.point(Point::ZERO),
                    placement_offset: offset,
                    size,
                    transform: world,
                    clip,
                };
                adjust(&mut arranged);
                offset += Point::new(
                    arranged.transform.tx - world.tx,
                    arranged.transform.ty - world.ty,
                );
                world = arranged.transform;
                clip = clip.intersection(arranged.clip);
            }
            n.world = world;
            n.bounds = world.bounds(size.into());
            n.viewport = n.bounds.intersection(clip);
            if n.clip {
                clip = n.viewport;
                let shape = ClipShape {
                    fade: 0.,
                    bounds: size.into(),
                    corners: n.corners.fit(size.into()),
                    transform: world,
                };
                if !shape.simple() {
                    precise_clip = Some(shape);
                }
            }
            n.draw_clip = clip;
            let resized = n.local_size != size;
            n.redraw |= resized;
            n.local_size = size;
            n.padding = Point::new(l.padding.left + l.border.left, l.padding.top + l.border.top);
            n.content_size = Size::new(
                (size.width - n.padding.x - l.padding.right - l.border.right).max(0.),
                (size.height - n.padding.y - l.padding.bottom - l.border.bottom).max(0.),
            );
            if (std::mem::take(&mut n.arrange) || resized)
                && let Some(el) = &mut n.custom
            {
                el.arrange(n.content_size, &n.inherited_font, fonts)
            }
            n.typeset(fonts, n.content_size.width);
            if let Some(e) = &mut n.editor {
                let mut e = e.borrow_mut();
                e.viewport = n.content_size;
                n.scroll_max = Point::new(
                    (n.text_layout.size.width + 1. - n.content_size.width).max(0.),
                    (n.text_layout.size.height - n.content_size.height).max(0.),
                );
                let old = e.offset;
                e.offset = Point::new(
                    n.scroll.x.clamp(0., n.scroll_max.x),
                    n.scroll.y.clamp(0., n.scroll_max.y),
                );
                if e.follow || resized {
                    e.reveal(&n.text_layout, n.content_size);
                    n.scroll_source = ScrollSource::Focus;
                }
                n.scroll = e.offset;
                world = world * Affine::translate(-e.offset.x, -e.offset.y);
                n.redraw |= old != e.offset;
            }
            opacity *= n.opacity;
            enabled &= n.enabled;
            n.effective_opacity = opacity;
            n.effective_enabled = enabled;
            if n.scrollable && n.editor.is_none() {
                let at_start = n.layout.style.direction.is_rtl()
                    && n.scroll_source == ScrollSource::Layout
                    && n.scroll.x == n.scroll_max.x;
                n.scroll_max = Point::new(
                    if n.layout.style.overflow.x == taffy::Overflow::Scroll {
                        l.scroll_width().max(0.)
                    } else {
                        0.
                    },
                    if n.list.is_some() {
                        n.scroll_max.y
                    } else if n.layout.style.overflow.y == taffy::Overflow::Scroll {
                        l.scroll_height().max(0.)
                    } else {
                        0.
                    },
                );
                n.scroll.x = if at_start {
                    n.scroll_max.x
                } else {
                    n.scroll.x.clamp(0., n.scroll_max.x)
                };
                n.scroll.y = n.scroll.y.clamp(0., n.scroll_max.y);
                let y = if n.list.is_some() { 0. } else { n.scroll.y };
                world = world * Affine::translate(n.content_shift_x() - n.scroll.x, -y)
            }
            self.order.push(id);
            self.paint_order.push((id, false));
        }
        if let Some(shape) = precise_clip {
            if n.clips.split_last() != Some((&shape, inherited.as_ref())) {
                let mut shapes = inherited.to_vec();
                shapes.push(shape);
                n.clips = shapes.into();
            }
        } else {
            n.clips = inherited;
        }
        n.sample_layout();
        let after = n.custom.is_some();
        if let Some(placed) = &n.layout.placed {
            for i in 0..placed.len() {
                let (child, child_clip) = self.nodes[id].layout.placed.as_ref().unwrap()[i];
                let constraint = child_clip.map(|bounds| ClipShape {
                    fade: 0.,
                    bounds,
                    corners: Corners::ZERO,
                    transform: world,
                });
                let enclosure = constraint.map_or(clip, |c| clip.intersection(c.enclosure()));
                let precise = constraint.filter(|shape| !shape.simple());
                self.place(
                    child,
                    fonts,
                    world,
                    ChildPlacement {
                        bounds: enclosure,
                        shape: precise,
                        offset,
                        list_y: None,
                    },
                    opacity,
                    enabled,
                )
            }
        } else if let Some(list) = &n.list {
            // Keep the large leading/trailing boxes out of the transform
            // chain. Only mounted rows need to be painted or hit tested.
            let (mut y, gap) = list.origin_and_gap();
            let padding = f64::from(n.padding.y);
            let retained = list.retained_origin();
            for i in 1..n.children.len() - 1 {
                let child = self.nodes[id].children[i];
                let top = if let Some((_, top)) = retained.filter(|(id, _)| *id == child) {
                    top
                } else {
                    let top = y;
                    y += f64::from(self.nodes[child].layout.result.size.height) + gap;
                    top
                };
                let placement = ChildPlacement {
                    offset,
                    list_y: Some((top + padding) as f32),
                    ..clip.into()
                };
                self.place(child, fonts, world, placement, opacity, enabled);
            }
        } else {
            for i in 0..n.children.len() {
                let child = self.nodes[id].children[i];
                if self.nodes[child].overlay.is_none() {
                    self.place(
                        child,
                        fonts,
                        world,
                        ChildPlacement {
                            offset,
                            ..clip.into()
                        },
                        opacity,
                        enabled,
                    )
                }
            }
        }
        if after {
            self.paint_order.push((id, true))
        }
    }
}
