use fuju::Rect;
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
