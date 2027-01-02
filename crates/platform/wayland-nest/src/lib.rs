#![cfg(target_os = "linux")]

mod compose;
mod host;
mod keys;
mod server;
mod toolkit;

pub use keys::{evdev_key, modifier};
pub use server::{Nest, Paste};
pub use toolkit::{redraw_webkit_on_scale_change, run_gtk};

const TITLE_PREFIX: &str = "tcode-nest:";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ViewId(pub u64);

impl ViewId {
    pub fn title(self) -> String {
        format!("{TITLE_PREFIX}{}", self.0)
    }

    fn from_title(title: &str) -> Option<Self> {
        title.strip_prefix(TITLE_PREFIX)?.parse().ok().map(Self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub width: u32,
    pub height: u32,
    pub crop: Crop,
    pub scale: i32,
    pub opacity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crop {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub enum Pointer {
    Move { x: f64, y: f64 },
    Button { button: u32, pressed: bool },
    Scroll { x: f64, y: f64, wheel: bool },
    Leave,
}

pub enum Event {
    Copied(String),
    Paste(Paste),
    TextInput { view: ViewId, caret: Option<Caret> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caret {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}
