use super::*;

/// Input and focus policy for a floating subtree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PopupMode {
    /// Confine keyboard focus and pointer input to the popup.
    #[default]
    Modal,
    /// Stay in the enclosing focus scope. An outside press can still
    /// activate its target when it dismisses this popup. Pressing inside
    /// preserves the current focus unless the popup offers a focus target
    /// on the path from the hit to its root.
    NonModal,
    /// Paint only. This subtree cannot take input or dismiss other popups.
    Passive,
}

/// Preferred side of a popup anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Placement {
    #[default]
    Center,
    /// Top left in window coordinates, for example a context menu.
    At(Point),
    /// Follow the nearest enclosing layout box, including its transform.
    /// A fully clipped parent hides this popup until it returns.
    Parent(Side),
    /// Anchor to a caret, selection or other rectangle in window coordinates.
    /// None hides the popup until the anchor is available.
    Relative {
        bounds: Option<Rect>,
        side: Side,
    },
    Below(NodeId),
    Above(NodeId),
    Left(NodeId),
    Right(NodeId),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PopupAlign {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupOptions {
    pub mode: PopupMode,
    pub placement: Placement,
    /// Alignment along the chosen edge of the anchor.
    pub align: PopupAlign,
    /// Constrain measurement, placement and clipping to this part of the
    /// window. Bind to [WindowInfo::visual_viewport] to avoid an on-screen keyboard.
    pub work_area: Option<Rect>,
    pub gap: f32,
    pub offset: Point,
    /// Minimum space to the window edges when there is room.
    pub margin: f32,
    pub dismiss_on_escape: bool,
    pub dismiss_on_outside: bool,
    pub dismiss_on_blur: bool,
    pub backdrop: Color,
}

impl Default for PopupOptions {
    fn default() -> Self {
        Self {
            mode: PopupMode::Modal,
            placement: Placement::Center,
            align: PopupAlign::Start,
            work_area: None,
            gap: 0.,
            offset: Point::ZERO,
            margin: 0.,
            dismiss_on_escape: true,
            dismiss_on_outside: true,
            dismiss_on_blur: false,
            backdrop: Color::TRANSPARENT,
        }
    }
}

impl PopupOptions {
    /// Use the opposite side when the requested side would overflow
    /// and the opposite side offers more room. A parent-relative popup
    /// needs a parent rectangle supplied through [Self::position_in].
    pub fn position(
        self,
        window: Size,
        size: Size,
        anchor: impl FnOnce(NodeId) -> Option<Rect>,
    ) -> Option<Point> {
        self.position_in(window, size, None, anchor)
    }

    /// Position a popup in a custom host. Provide the parent's full bounds
    /// in window coordinates when at least part of that box is visible.
    pub fn position_in(
        self,
        window: Size,
        size: Size,
        parent: Option<Rect>,
        anchor: impl FnOnce(NodeId) -> Option<Rect>,
    ) -> Option<Point> {
        let area = self.area(window);
        if area.is_empty() {
            return None;
        }
        let align = |extent| match self.align {
            PopupAlign::Start => 0.,
            PopupAlign::Center => extent / 2.,
            PopupAlign::End => extent,
        };
        let margin = self.margin.max(0.);
        let choose = |start: f32, end: f32, w: f32, low: f32, high: f32, prefer_after: bool| {
            let before = start - low - self.gap - margin;
            let after = high - margin - end - self.gap;
            if (prefer_after && (after >= w || after >= before))
                || (!prefer_after && before < w && after > before)
            {
                end + self.gap
            } else {
                start - self.gap - w
            }
        };
        let adjacent = |a: Rect, side: Side| match side {
            Side::Top | Side::Bottom => Point::new(
                a.x + align(a.width - size.width),
                choose(
                    a.y,
                    a.bottom(),
                    size.height,
                    area.y,
                    area.bottom(),
                    side == Side::Bottom,
                ),
            ),
            Side::Left | Side::Right => Point::new(
                choose(
                    a.x,
                    a.right(),
                    size.width,
                    area.x,
                    area.right(),
                    side == Side::Right,
                ),
                a.y + align(a.height - size.height),
            ),
        };
        let p = match self.placement {
            Placement::Center => {
                area.origin()
                    + Point::new(
                        (area.width - size.width) / 2.,
                        (area.height - size.height) / 2.,
                    )
            }
            Placement::At(p) => p,
            Placement::Parent(side) => adjacent(parent?, side),
            Placement::Relative { bounds, side } => adjacent(bounds?, side),
            Placement::Below(id) => adjacent(anchor(id)?, Side::Bottom),
            Placement::Above(id) => adjacent(anchor(id)?, Side::Top),
            Placement::Left(id) => adjacent(anchor(id)?, Side::Left),
            Placement::Right(id) => adjacent(anchor(id)?, Side::Right),
        } + self.offset;
        let fit = |v: f32, room: f32| {
            let m = margin.min(room.max(0.) / 2.);
            v.clamp(m, (room - m).max(m))
        };
        Some(Point::new(
            area.x + fit(p.x - area.x, area.width - size.width),
            area.y + fit(p.y - area.y, area.height - size.height),
        ))
    }

    pub(crate) fn area(self, window: Size) -> Rect {
        let bounds = Rect::from(window);
        self.work_area
            .map_or(bounds, |area| area.intersection(bounds))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Overlay {
    pub open: Option<State<bool>>,
    pub options: PopupOptions,
}

impl Ui<'_> {
    /// A focus scope drawn above ordinary content. Anchor to a live node,
    /// or pass None for a centered dialog. Escape and outside clicks close it.
    pub fn popup(
        &mut self,
        open: State<bool>,
        anchor: Option<NodeId>,
        build: impl FnMut(&mut Ui) + 'static,
    ) {
        self.popup_with(
            open,
            PopupOptions {
                placement: anchor.map_or(Placement::Center, Placement::Below),
                ..PopupOptions::default()
            },
            build,
        )
    }
    /// Position a floating subtree in the window, independent of the
    /// parent's transforms and clips. Bound options can move it without
    /// recreating its children.
    pub fn popup_with(
        &mut self,
        open: State<bool>,
        options: impl Input<PopupOptions>,
        mut build: impl FnMut(&mut Ui) + 'static,
    ) {
        let current = self.state(PopupOptions::default());
        let scope = self.scope;
        self.rt.structure_input(scope, options, move |rt, value| {
            rt.run(scope, |cx| current.set(cx, value));
        });
        self.show(open, move |ui| {
            let window = ui.window().info();
            let limits = ui.memo(move |rx| {
                let options = current.get(rx);
                options
                    .work_area
                    .map(|_| options.area(window.get(rx).size).size())
            });
            ui.column(|ui| build(ui))
                .layout_with(limits, |style, size: Option<Size>| {
                    style.position = taffy::Position::Absolute;
                    style.max_size = taffy::Size {
                        width: size.map_or_else(|| percent(1.), |s| length(s.width)),
                        height: size.map_or_else(|| percent(1.), |s| length(s.height)),
                    };
                })
                .prop(current, false, move |n, options: PopupOptions| {
                    n.overlay = Some(Overlay {
                        open: Some(open),
                        options,
                    });
                    n.role = if options.mode == PopupMode::Modal {
                        Role::Dialog
                    } else {
                        Role::Group
                    };
                    n.pointer_events = if options.mode == PopupMode::Passive {
                        PointerEvents::None
                    } else {
                        PointerEvents::Auto
                    };
                });
        });
    }
}
