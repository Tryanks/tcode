use super::*;

/// The retained part of a draw is in element coordinates. Window placement
/// and clipping are resolved on each replay, including after scrolling.
pub(crate) struct LocalPaint {
    pub paint: Paint,
    pub transform: Affine,
    pub opacity: f32,
    pub clips: Arc<[ClipShape]>,
}
impl LocalPaint {
    pub(crate) fn emit(&self, id: NodeId, node: &Node, target: &mut dyn PaintTarget) {
        let transform = node.world * self.transform;
        let opacity = node.effective_opacity * self.opacity;
        if opacity <= 0. || transform.inverse().is_none() {
            return;
        }
        let mut clip = node.draw_clip;
        let mut extra = None;
        for local in self.clips.iter() {
            let shape = ClipShape {
                transform: node.world * local.transform,
                ..*local
            };
            clip = clip.intersection(shape.enclosure());
            if clip.is_empty() || shape.transform.inverse().is_none() {
                return;
            }
            if !shape.simple() {
                extra.get_or_insert_with(|| node.clips.to_vec()).push(shape);
            }
        }
        let clips = extra.map_or_else(|| node.clips.clone(), Arc::from);
        target.draw(&Draw {
            node: id,
            origin: transform.point(Point::ZERO),
            transform,
            clip,
            clips,
            opacity,
            paint: self.paint.clone(),
        });
    }
}

impl Canvas<'_> {
    /// Changes to the drawing state end with the callback, even on early return.
    pub fn with_transform<R>(&mut self, map: Affine, draw: impl FnOnce(&mut Canvas) -> R) -> R {
        let mut child = Canvas {
            transform: self.transform * map,
            commands: self.commands,
            widths: self.widths,
            clips: self.clips.clone(),
            ..*self
        };
        draw(&mut child)
    }
    /// Multiplies the opacity of each enclosed command.
    pub fn with_opacity<R>(&mut self, value: f32, draw: impl FnOnce(&mut Canvas) -> R) -> R {
        let mut child = Canvas {
            opacity: self.opacity * value.clamp(0., 1.),
            commands: self.commands,
            widths: self.widths,
            clips: self.clips.clone(),
            ..*self
        };
        draw(&mut child)
    }
    pub fn with_clip<R>(&mut self, rect: Rect, draw: impl FnOnce(&mut Canvas) -> R) -> R {
        self.with_rounded_clip(rect, Corners::ZERO, draw)
    }
    pub fn with_rounded_clip<R>(
        &mut self,
        rect: Rect,
        corners: Corners,
        draw: impl FnOnce(&mut Canvas) -> R,
    ) -> R {
        self.with_clip_shape(rect, corners, 0., draw)
    }
    /// Clip and attenuate the right edge of the enclosed content. Use a
    /// negative width for the left edge. Units are local logical pixels.
    pub fn with_fade<R>(
        &mut self,
        rect: Rect,
        width: f32,
        draw: impl FnOnce(&mut Canvas) -> R,
    ) -> R {
        let length = rect.width.max(0.);
        let fade = if width.is_finite() {
            width.clamp(-length, length)
        } else {
            0.
        };
        self.with_clip_shape(rect, Corners::ZERO, fade, draw)
    }
    fn with_clip_shape<R>(
        &mut self,
        rect: Rect,
        corners: Corners,
        fade: f32,
        draw: impl FnOnce(&mut Canvas) -> R,
    ) -> R {
        let mut clips = self.clips.to_vec();
        clips.push(ClipShape {
            fade,
            bounds: rect,
            corners: corners.fit(rect),
            transform: self.transform,
        });
        let mut child = Canvas {
            commands: self.commands,
            widths: self.widths,
            clips: clips.into(),
            ..*self
        };
        draw(&mut child)
    }
    pub fn panel(
        &mut self,
        rect: Rect,
        color: Color,
        corners: Corners,
        borders: Edges,
        border_color: Color,
    ) {
        if rect.is_empty() {
            return;
        }
        let corners = corners.fit(rect);
        if corners.uniform() && borders.uniform() {
            self.draw(Paint::Quad {
                rect,
                color,
                radius: corners.top_left,
                border: borders.left,
                border_color,
            });
        } else {
            self.draw(Paint::Panel {
                rect,
                color,
                corners,
                borders,
                border_color,
            });
        }
    }
    pub fn draw_image(
        &mut self,
        image: Image,
        rect: Rect,
        corners: Corners,
        options: ImageOptions,
    ) {
        let Some((source, rect)) = options.placement(&image, rect) else {
            return;
        };
        let corners = corners.fit(rect);
        if options == ImageOptions::default() && corners.uniform() {
            self.image(image, rect, corners.top_left)
        } else {
            self.draw(Paint::ImageRegion {
                rect,
                source,
                image,
                corners,
                tint: options.tint,
                nearest: options.nearest,
            })
        }
    }
}

impl Canvas<'_> {
    pub fn vector(&mut self, vector: impl Into<Arc<Vector>>) {
        let vector = vector.into();
        if !vector.is_empty() {
            self.draw(Paint::Vector(vector));
        }
    }
    pub fn fill_brush(&mut self, rect: Rect, corners: Corners, brush: impl Into<Brush>) {
        match brush.into() {
            Brush::Solid(c) => self.panel(rect, c, corners, Edges::ZERO, Color::TRANSPARENT),
            brush => {
                let mut path = Path::new();
                path.rounded_rect(rect, corners);
                self.fill_path(path, brush, FillRule::NonZero);
            }
        }
    }
    pub fn fill_path(&mut self, path: Path, brush: impl Into<Brush>, rule: FillRule) {
        self.vector(Vector::fill(path, brush, rule));
    }
    pub fn stroke_path(&mut self, path: Path, brush: impl Into<Brush>, stroke: Stroke) {
        self.vector(Vector::stroke(path, brush, stroke));
    }
}

impl Canvas<'_> {
    pub(crate) fn dashed_border(
        &mut self,
        rect: Rect,
        corners: Corners,
        widths: Edges,
        color: Color,
    ) {
        let stroke = |width| Stroke {
            dash: vec![3. * width, 2. * width],
            ..Stroke::new(width)
        };
        if rect.is_empty() || color.a == 0 {
            return;
        }
        if widths.uniform() {
            let w = widths.left.min(rect.width).min(rect.height);
            if w <= 0. {
                return;
            }
            let h = w * 0.5;
            let [tl, tr, br, bl] = corners.values().map(|r| (r - h).max(0.));
            let mut path = Path::new();
            let inner = Rect::new(rect.x + h, rect.y + h, rect.width - w, rect.height - w);
            if !inner.is_empty() {
                path.rounded_rect(inner, Corners::new(tl, tr, br, bl));
                self.stroke_path(path, color, stroke(w));
                return;
            }
        }
        // A rule can be a single edge. Start its dash pattern at that
        // edge, independent of the lengths of the other sides.
        self.with_rounded_clip(rect, corners, |canvas| {
            let p = Point::new;
            let [l, t, r, b] = widths.values();
            let right = rect.right();
            let bottom = rect.bottom();
            for (width, start, end) in [
                (l, p(rect.x + l * 0.5, rect.y), p(rect.x + l * 0.5, bottom)),
                (t, p(rect.x, rect.y + t * 0.5), p(right, rect.y + t * 0.5)),
                (r, p(right - r * 0.5, rect.y), p(right - r * 0.5, bottom)),
                (b, p(rect.x, bottom - b * 0.5), p(right, bottom - b * 0.5)),
            ] {
                if width > 0. {
                    let mut path = Path::new();
                    path.move_to(start).line_to(end);
                    canvas.stroke_path(path, color, stroke(width));
                }
            }
        });
    }
}
