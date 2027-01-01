use crate::scene::{IntoWidget, Widget};
use fuju::Rect;

pub(crate) fn whole(content: impl IntoWidget) -> Widget {
    content.widget().positioned(|at, _, _| {
        if at.bounds().x < at.clip.x - 0.5 || at.bounds().right() > at.clip.right() + 0.5 {
            at.clip = Rect::default();
        }
    })
}
