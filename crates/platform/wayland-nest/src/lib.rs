#![cfg(target_os = "linux")]

mod child;
mod compose;
mod host;
mod keys;
mod server;
mod toolkit;

pub use keys::{evdev_key, modifier};
pub use server::{Nest, Paste};
pub use toolkit::run_gtk;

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
    pub scale: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crop {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub enum Event {
    PointerPressed(ViewId),
    Copied {
        view: Option<ViewId>,
        text: String,
    },
    Paste {
        view: Option<ViewId>,
        request: Paste,
    },
    TextInput {
        view: ViewId,
        caret: Option<Caret>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caret {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}
