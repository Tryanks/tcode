use crate::ui_prelude::*;
use fuju::Rect;
use gpui::canvas;
use gpui_webview::WebView;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_ui_kit::UIViewAutoresizing;
use wry::WebViewExtIOS as _;

pub(super) fn adopt(raw: &wry::WebView) {
    raw.webview().setAutoresizingMask(UIViewAutoresizing::None);
}

pub(super) fn set_frame(raw: &wry::WebView, bounds: Rect) {
    raw.webview().setFrame(CGRect::new(
        CGPoint::new(f64::from(bounds.x), f64::from(bounds.y)),
        CGSize::new(f64::from(bounds.width), f64::from(bounds.height)),
    ));
}

pub(super) fn element(view: Model<WebView>) -> impl IntoWidget {
    let placed = view.clone();
    kids!(
        block().fill(),
        view,
        canvas(
            move |bounds, _, cx| {
                let view = placed.read(cx);
                if view.visible() {
                    set_frame(view.raw(), bounds);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top(0.0)
        .left(0.0)
        .fill()
    )
}
