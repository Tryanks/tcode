use super::{Contents, Typography, Widget};
use fuju::{
    Limits, Size, TextLayout, TextSystem,
    taffy::{self, NodeId, TaffyTree},
};

impl Widget {
    pub(crate) fn intrinsic_width(self, fonts: &dyn TextSystem) -> f32 {
        let mut layout = TaffyTree::new();
        layout.disable_rounding();
        let root = self.measure_node(fonts, &Typography::default(), &mut layout);
        layout
            .compute_layout_with_measure(
                root,
                taffy::Size {
                    width: taffy::AvailableSpace::MaxContent,
                    height: taffy::AvailableSpace::MaxContent,
                },
                |input, _, measured, style| {
                    taffy::compute_leaf_layout(
                        input,
                        style,
                        |_, _| 0.,
                        |_, _| {
                            let Size { width, height } = measured.copied().unwrap_or_default();
                            taffy::Size { width, height }
                        },
                    )
                },
            )
            .expect("valid measurement tree");
        layout.layout(root).expect("measured root").size.width
    }

    fn measure_node(
        self,
        fonts: &dyn TextSystem,
        parent: &Typography,
        layout: &mut TaffyTree<Size>,
    ) -> NodeId {
        let (props, ty, element) = match self.0 {
            Contents::Block(block) => {
                let (props, ty) = block.skin.apply(parent);
                if !block.children.is_empty() {
                    let children = block
                        .children
                        .into_iter()
                        .map(|w| w.measure_node(fonts, &ty, layout))
                        .collect::<Vec<_>>();
                    return layout
                        .new_with_children(props.layout, &children)
                        .expect("valid children");
                }
                (props, ty, block.element)
            }
            Contents::Text(text) => (parent.label(text), parent.clone(), None),
            Contents::Rich(rich) => {
                let mut props = parent.label(rich.text);
                props.spans.extend(
                    rich.marks
                        .into_iter()
                        .map(|(range, mark)| mark.span(range, parent)),
                );
                (props, parent.clone(), None)
            }
            Contents::Empty | Contents::Mount(..) => {
                return layout.new_leaf(Default::default()).expect("empty view");
            }
            Contents::Control(_) => unreachable!("resolve controls before measuring"),
        };
        let measured = if let Some((mut element, _)) = element {
            element.measure(Limits::UNBOUNDED, fonts)
        } else if let Some(text) = props.text {
            TextLayout::styled(
                fonts,
                &text,
                &ty.font,
                f32::INFINITY,
                props.text_options,
                &props.spans,
            )
            .size
        } else if let Some(img) = props.image {
            Size::new(img.width as f32, img.height as f32)
        } else {
            Size::default()
        };
        layout
            .new_leaf_with_context(props.layout, measured)
            .expect("measured view")
    }
}
