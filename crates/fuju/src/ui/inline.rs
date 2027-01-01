use super::*;

#[derive(Default)]
pub(crate) struct InlineData {
    pub offsets: Vec<usize>,
    pub anchor: Option<(usize, InlineAlign)>,
    pub boxes: Vec<(usize, TextSpan)>,
}

impl View<'_> {
    pub fn inline_children(self, build: impl FnOnce(&mut Ui)) -> Self {
        assert!(
            !self.refreshed,
            "emit keyed children using Presentation::inline_offsets"
        );
        {
            let mut tree = self.tree.borrow_mut();
            let node = &mut tree.nodes[self.id];
            assert!(
                node.custom.is_none() && node.image.is_none(),
                "expected a text view"
            );
            node.styled_text = true;
            node.layout.placed.get_or_insert_default();
            node.inline.get_or_insert_default();
        }
        build(&mut Ui {
            rt: self.rt,
            tree: self.tree.clone(),
            parent: self.id,
            scope: self.scope,
        });
        self
    }

    pub fn inline_at(self, offset: impl Input<usize>, align: InlineAlign) -> Self {
        self.property(Property::InlineAt, offset, move |n, offset| {
            n.inline.get_or_insert_default().anchor = Some((offset, align));
        })
    }
}
