use crate::host::JavaBridge;
use jni::{jni_sig, jni_str, objects::JValue};
use std::{cell::Cell, rc::Rc};
use tcode_ui::{
    scroll_capture as chat,
    session::{AsyncUi, ClientUi, Surface},
};

const SETTLE_FRAMES: u32 = 12;

pub(crate) enum ScrollCapture {
    Search { request: u64 },
    Start,
    Image { request: u64, top: i32 },
    End,
}

struct Tile {
    page: AsyncUi,
    request: u64,
    target: f32,
    scale: f32,
    frames: u32,
}

#[derive(Clone)]
pub(crate) struct Capture {
    bridge: JavaBridge,
    next: Rc<Cell<Option<Tile>>>,
}

impl Capture {
    pub(crate) fn new(bridge: JavaBridge) -> Self {
        Self {
            bridge,
            next: Rc::default(),
        }
    }

    pub(crate) fn handle(&self, event: ScrollCapture, window: &mut Surface, cx: &mut ClientUi) {
        match event {
            ScrollCapture::Search { request } => {
                let scale = chat::scale_factor(window);
                let [left, top, right, bottom] = chat::viewport(cx)
                    .map(|rect| {
                        [rect.x, rect.y, rect.right(), rect.bottom()]
                            .map(|edge| (edge * scale).round() as i32)
                    })
                    .unwrap_or_default();
                self.bridge.on_main_thread(
                    move |env, activity| {
                        env.call_method(
                            activity,
                            jni_str!("tcodeScrollCaptureBounds"),
                            jni_sig!("(JIIII)V"),
                            &[
                                JValue::Long(request as i64),
                                JValue::Int(left),
                                JValue::Int(top),
                                JValue::Int(right),
                                JValue::Int(bottom),
                            ],
                        )?;
                        Ok(())
                    },
                    |error| log::warn!("Android scroll capture bounds: {error}"),
                );
            }
            ScrollCapture::Start => {
                self.next.take();
                chat::begin(cx);
            }
            ScrollCapture::Image { request, top } => {
                let scale = chat::scale_factor(window);
                self.render(
                    Tile {
                        page: cx.page(),
                        request,
                        target: top as f32 / scale,
                        scale,
                        frames: SETTLE_FRAMES,
                    },
                    cx,
                );
            }
            ScrollCapture::End => {
                self.next.take();
                chat::end(cx);
            }
        }
    }

    pub(crate) fn presented(&self) {
        if let Some(tile) = self.next.take() {
            let page = tile.page.clone();
            let _ = page.with_surface(|_, cx| self.render(tile, cx));
        }
    }

    fn render(&self, mut tile: Tile, cx: &mut ClientUi) {
        let scroll = chat::scroll(cx, tile.target);
        if tile.frames > 0
            && scroll.as_ref().is_some_and(|scroll| {
                tile.frames == SETTLE_FRAMES || scroll.moved || !chat::settled(cx)
            })
        {
            tile.frames -= 1;
            self.next.set(Some(tile));
            cx.native(|host| host.window.request_redraw());
            return;
        }
        let reached = scroll.map(|s| (s.reached * tile.scale).round() as i32);
        self.bridge.on_main_thread(
            move |env, activity| {
                env.call_method(
                    activity,
                    jni_str!("tcodeScrollCaptureRendered"),
                    jni_sig!("(JZI)V"),
                    &[
                        JValue::Long(tile.request as i64),
                        JValue::Bool(reached.is_some()),
                        JValue::Int(reached.unwrap_or_default()),
                    ],
                )?;
                Ok(())
            },
            |error| log::warn!("Android scroll capture response: {error}"),
        );
    }
}
