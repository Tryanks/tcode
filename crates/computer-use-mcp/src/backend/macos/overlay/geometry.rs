use crate::outline::Frame;

#[derive(Clone, Copy)]
pub(super) struct DisplayGeometry {
    pub(super) ax: Frame,
    pub(super) appkit: Frame,
}

pub(super) fn ax_screen_to_appkit(point: (f64, f64), display: DisplayGeometry) -> (f64, f64) {
    (
        display.appkit.x + (point.0 - display.ax.x),
        display.appkit.y + display.ax.y + display.ax.h - point.1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flips_ax_geometry_on_the_containing_display() {
        let frame = |x, y, w, h| Frame { x, y, w, h };
        for (ax, appkit, point, expected) in [
            (
                frame(0.0, 0.0, 1_440.0, 900.0),
                frame(0.0, 0.0, 1_440.0, 900.0),
                (100.0, 250.0),
                (100.0, 650.0),
            ),
            (
                frame(1_440.0, 100.0, 1_920.0, 1_080.0),
                frame(1_440.0, -280.0, 1_920.0, 1_080.0),
                (1_500.0, 200.0),
                (1_500.0, 700.0),
            ),
        ] {
            assert_eq!(
                ax_screen_to_appkit(point, DisplayGeometry { ax, appkit }),
                expected
            );
        }
    }
}
