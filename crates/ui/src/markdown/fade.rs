use crate::ui_prelude::*;
use std::{cell::RefCell, rc::Rc};

use gpui::{AvailableSpace, Bounds, ContentMask, ScrollHandle, canvas, point};

const BAND: Pixels = px(2.);

#[derive(Clone)]
pub(crate) struct FadeOut {
    pub(crate) clip: ScrollHandle,
    pub(crate) reach: Pixels,
    pub(crate) inset: Pixels,
    pub(crate) strength: f32,
}

thread_local! {
    static FADE: RefCell<Option<FadeOut>> = const { RefCell::new(None) };
}

pub(crate) fn within<R>(fade: Option<FadeOut>, prepaint: impl FnOnce() -> R) -> R {
    let outer = FADE.with(|cell| cell.replace(fade));
    let prepainted = prepaint();
    FADE.with(|cell| *cell.borrow_mut() = outer);
    prepainted
}

pub(super) type Painter = Rc<dyn Fn(&mut Window, &mut App)>;

pub(super) struct Faded {
    top: Pixels,
    bands: Vec<AnyElement>,
}

pub(super) fn prepaint(
    bounds: Bounds<Pixels>,
    painter: impl FnOnce() -> Painter,
    window: &mut Window,
    cx: &mut App,
) -> Option<Faded> {
    let fade = FADE.with(|cell| cell.borrow().clone())?;
    if fade.strength <= 0. || fade.clip.max_offset().y <= px(0.) {
        return None;
    }
    let clip = fade.clip.bounds();
    let bottom = clip.bottom() - fade.inset;
    let top = bottom - fade.reach;
    if bounds.bottom() <= top {
        return None;
    }
    let end = bottom.min(bounds.bottom());
    let painter = painter();
    let mut band = |from: Pixels, to: Pixels, opacity: f32| {
        let clipped = Bounds::from_corners(point(clip.left(), from), point(clip.right(), to));
        let paint = painter.clone();
        let mut element = div()
            .size_full()
            .opacity(opacity)
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, cx| {
                        window.with_content_mask(Some(ContentMask { bounds: clipped }), |window| {
                            paint(window, cx)
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element();
        element.layout_as_root(bounds.size.map(AvailableSpace::Definite), window, cx);
        element.prepaint_at(bounds.origin, window, cx);
        element
    };
    let skipped = ((bounds.top() - top).max(px(0.)) / BAND).floor();
    let mut y = top + BAND * skipped;
    let mut bands = Vec::new();
    while y < end {
        let next = (y + BAND).min(end);
        let through = (((y + next) / 2. - top) / fade.reach).clamp(0., 1.);
        bands.push(band(y, next, 1. - fade.strength * through));
        y = next;
    }
    if fade.strength < 1. && bounds.bottom() > bottom {
        bands.push(band(
            bottom.max(bounds.top()),
            bounds.bottom(),
            1. - fade.strength,
        ));
    }
    Some(Faded { top, bands })
}

pub(super) fn paint(
    faded: Option<&mut Faded>,
    window: &mut Window,
    cx: &mut App,
    solid: impl FnOnce(&mut Window, &mut App),
) {
    let Some(faded) = faded else {
        return solid(window, cx);
    };
    let mut above = window.content_mask().bounds;
    above.size.height = (faded.top - above.top()).max(px(0.));
    window.with_content_mask(Some(ContentMask { bounds: above }), |window| {
        solid(window, cx)
    });
    for band in &mut faded.bands {
        band.paint(window, cx);
    }
}
