//! Named setters replace earlier bindings. For compound values such as
//! FieldOptions, keep later individual setters when the base value changes.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Property {
    Width,
    Height,
    Gap,
    Padding,
    Position,
    Background,
    Gradient,
    Color,
    Font,
    FontSize,
    Spans,
    InlineAt,
    TextOptions,
    LineHeight,
    TextAlign,
    Corners,
    Border,
    BorderColor,
    Shadows,
    ImageOptions,
    Opacity,
    Transform,
    Visible,
    Selected,
    Enabled,
    Cursor,
    PointerEvents,
    UserScroll,
    MiddleScroll,
    Accessibility,
    Name,
    FieldOptions,
    ReadOnly,
}

#[derive(Default)]
pub(super) struct Properties {
    live: Vec<(Property, PropertyObserver)>,
    pub line_height: bool,
    pub align: bool,
    pub wrap: bool,
    pub clamp: bool,
    pub read_only: bool,
    pub appended_shadows: usize,
}

impl Properties {
    fn replace(&mut self, rt: &mut Runtime, which: Property) {
        use Property::*;
        self.live.retain(|&(old, observer)| {
            let replace = which == old
                || matches!(
                    (which, old),
                    (Font, FontSize)
                        | (FieldOptions, ReadOnly)
                        | (TextOptions, LineHeight | TextAlign)
                );
            if replace {
                rt.unbind(observer);
            }
            !replace
        });
        match which {
            TextOptions => {
                self.line_height = false;
                self.align = false;
                self.wrap = false;
                self.clamp = false;
            }
            TextAlign => self.align = true,
            LineHeight => self.line_height = true,
            FieldOptions => self.read_only = false,
            ReadOnly => self.read_only = true,
            Shadows => self.appended_shadows = 0,
            _ => {}
        }
    }
}

impl View<'_> {
    pub(super) fn replace(&mut self, name: Property) {
        let node = &mut self.tree.borrow_mut().nodes[self.id];
        node.properties.replace(self.rt, name);
        if name == Property::Font {
            node.font_size = None;
        }
    }

    pub(super) fn assign(
        mut self,
        name: Property,
        install: impl FnOnce(&mut Runtime, ScopeId, TreeRef, NodeId),
    ) -> Self {
        self.replace(name);
        let tree = self.tree.clone();
        let bindings = self
            .rt
            .install_property(self.scope, |rt| install(rt, self.scope, tree, self.id));
        self.tree.borrow_mut().nodes[self.id]
            .properties
            .live
            .extend(bindings.map(|o| (name, o)));
        self
    }

    pub(super) fn property<T: 'static>(
        self,
        name: Property,
        input: impl Input<T>,
        set: impl Fn(&mut Node, T) + 'static,
    ) -> Self {
        self.assign(name, move |rt, scope, tree, id| {
            rt.bind(scope, input, move |v| {
                let mut tree = tree.borrow_mut();
                if let Some(n) = tree.nodes.get_mut(id) {
                    set(n, v);
                    use Property::*;
                    match name {
                        // Placement and semantics are applied to retained draws.
                        Transform | Opacity | Selected | Enabled | Cursor | PointerEvents
                        | UserScroll | MiddleScroll | Accessibility | Name => tree.changed = true,
                        // Color is inherited. Corners affect descendant clips.
                        Color | Corners => tree.change(id, false),
                        Background | Gradient | Border | BorderColor | Shadows => tree.repaint(id),
                        Width | Height | Position | Gap | Padding | Font | FontSize | Spans
                        | InlineAt | TextOptions | LineHeight | TextAlign | ImageOptions
                        | Visible | FieldOptions | ReadOnly => tree.change(id, true),
                    }
                }
            });
        })
    }
}
