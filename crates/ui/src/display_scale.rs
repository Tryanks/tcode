use crate::ui_prelude::*;

struct LayoutByScale {
    seen: Vec<f32>,
}

pub(crate) fn init(cx: &mut App) {
    gpui_base::Root::register_plugin(cx, |_, _| LayoutByScale { seen: Vec::new() });
}

// upstream: #1423
impl gpui_base::RootPlugin for LayoutByScale {
    fn prepare(&mut self, window: &mut Window, _: &mut Context<Self>) {
        let scale = window.scale_factor();
        if !self.seen.contains(&scale) {
            self.seen.push(scale);
        }
    }

    fn decorate(
        &self,
        surface: AnyElement,
        _: &gpui_base::Root,
        window: &mut Window,
        _: &mut App,
    ) -> impl IntoElement {
        let scale = window.scale_factor();
        let siblings_before = self.seen.iter().take_while(|seen| **seen != scale).count();
        div()
            .size_full()
            .children((0..siblings_before).map(|_| div().absolute()))
            .child(div().size_full().child(surface))
    }
}

impl Render for LayoutByScale {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        crate::empty()
    }
}
