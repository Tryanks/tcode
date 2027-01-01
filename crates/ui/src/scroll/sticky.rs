use crate::scene::{
    Container as _, Decorate as _, Interactive as _, IntoWidget, RowList, ViewKey, Widget, block,
};
use crate::session::{ClientUi, Surface};
use std::ops::Range;

pub(crate) struct StickyHeader {
    pub(crate) section: Range<usize>,
    pub(crate) element: Widget,
}

pub(crate) fn sticky_header(
    id: impl Into<ViewKey>,
    list: &RowList,
    viewport: impl IntoWidget,
    header_over: impl Fn(usize, &mut Surface, &mut ClientUi) -> Option<StickyHeader> + 'static,
) -> Widget {
    let list = list.clone();
    let id = id.into();
    let viewport = viewport.widget();
    Widget::build(move |window, cx| {
        let top = list.top().index;
        let header = header_over(top, window, cx).filter(|header| {
            list.bounds_for_item(header.section.start)
                .is_none_or(|row| row.y < list.viewport().y)
        });
        let handle = list.clone();
        let header = header.map(move |StickyHeader { section, element }| {
            block()
                .absolute()
                .left(0.)
                .right(0.)
                .top(0.)
                .child(element)
                .widget()
                .positioned(move |at, _, _| {
                    if let Some(row) = list.bounds_for_item(section.end) {
                        let shift = (row.y - at.bounds().bottom()).min(0.);
                        at.translate(fuju::Point::new(0., shift));
                    }
                })
                .decorate(move |row, _, _| {
                    row.on_wheel(move |wheel, _, cx| {
                        handle.scroll_by(wheel.delta.y);
                        cx.stop_propagation();
                    })
                })
        });
        block()
            .id(id)
            .fill()
            .clip()
            .child(viewport)
            .child(header)
            .widget()
    })
}
