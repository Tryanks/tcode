use super::*;

/// Input and focus policy for a floating subtree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PopupMode {
    /// Confine keyboard focus and pointer input to the popup.
    #[default]
    Modal,
    /// Stay in the enclosing focus scope. An outside press can still
    /// activate its target when it dismisses this popup.
    NonModal,
    /// Paint only. This subtree cannot take input or dismiss other popups.
    Passive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Placement {
    #[default]
    Center,
    /// Top left in window coordinates, for example a context menu.
    At(Point),
    Relative {
        side: Side,
        bounds: Option<Rect>,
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
    /// and the opposite side offers more room.
    pub(crate) fn position(
        self,
        window: Size,
        size: Size,
        parent: Option<Rect>,
        anchor: impl FnOnce(NodeId) -> Option<Rect>,
    ) -> Option<Point> {
        let align = |extent| match self.align {
            PopupAlign::Start => 0.,
            PopupAlign::Center => extent / 2.,
            PopupAlign::End => extent,
        };
        let margin = self.margin.max(0.);
        let side = |start: f32, end: f32, w: f32, total: f32, prefer_after: bool| {
            let before = start - self.gap - margin;
            let after = total - margin - end - self.gap;
            if (prefer_after && (after >= w || after >= before))
                || (!prefer_after && before < w && after > before)
            {
                end + self.gap
            } else {
                start - self.gap - w
            }
        };
        let p = match self.placement {
            Placement::Center => Point::new(
                (window.width - size.width) / 2.,
                (window.height - size.height) / 2.,
            ),
            Placement::At(p) => p,
            Placement::Relative { side: edge, bounds } => {
                let a = bounds.or(parent)?;
                match edge {
                    Side::Bottom | Side::Top => Point::new(
                        a.x + align(a.width - size.width),
                        side(
                            a.y,
                            a.bottom(),
                            size.height,
                            window.height,
                            edge == Side::Bottom,
                        ),
                    ),
                    Side::Left | Side::Right => Point::new(
                        side(
                            a.x,
                            a.right(),
                            size.width,
                            window.width,
                            edge == Side::Right,
                        ),
                        a.y + align(a.height - size.height),
                    ),
                }
            }
            Placement::Below(id) | Placement::Above(id) => {
                let a = anchor(id)?;
                Point::new(
                    a.x + align(a.width - size.width),
                    side(
                        a.y,
                        a.bottom(),
                        size.height,
                        window.height,
                        matches!(self.placement, Placement::Below(_)),
                    ),
                )
            }
            Placement::Left(id) | Placement::Right(id) => {
                let a = anchor(id)?;
                Point::new(
                    side(
                        a.x,
                        a.right(),
                        size.width,
                        window.width,
                        matches!(self.placement, Placement::Right(_)),
                    ),
                    a.y + align(a.height - size.height),
                )
            }
        } + self.offset;
        let fit = |v: f32, room: f32| {
            let m = margin.min(room.max(0.) / 2.);
            v.clamp(m, (room - m).max(m))
        };
        Some(Point::new(
            fit(p.x, window.width - size.width),
            fit(p.y, window.height - size.height),
        ))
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
            ui.column(|ui| build(ui))
                .layout(|style| {
                    style.position = taffy::Position::Absolute;
                    style.max_size = taffy::Size {
                        width: percent(1.),
                        height: percent(1.),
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
