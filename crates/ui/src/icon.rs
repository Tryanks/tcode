use crate::scene::{Block, Control, Decorate, IntoWidget, Skin, Widget, block};
use crate::session::{ClientUi, Surface};
use crate::sizing::{Sizable, Size};
use fuju::{Affine, Color, Image};
use smol_str::SmolStr;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

pub trait IconNamed {
    fn path(self) -> SmolStr;
}

impl<T: IconNamed> From<T> for Icon {
    fn from(value: T) -> Self {
        Icon::build(value)
    }
}

include!(concat!(env!("OUT_DIR"), "/icon_names.rs"));

impl From<IconName> for Widget {
    fn from(value: IconName) -> Self {
        Icon::build(value).widget()
    }
}

impl Control for IconName {
    fn compose(self, _: &mut Surface, _: &mut ClientUi) -> impl IntoWidget {
        Icon::build(self)
    }
}

#[derive(Clone, Default)]
pub struct Icon {
    style: Skin,
    path: SmolStr,
    size: Option<Size>,
}

impl Icon {
    pub(crate) fn explicit_text_color(&self) -> Option<Color> {
        self.style.props.color
    }

    pub fn new(icon: impl Into<Icon>) -> Self {
        icon.into()
    }

    fn build(name: impl IconNamed) -> Self {
        Self::default().path(name.path())
    }

    pub(crate) fn glyph(&self) -> &SmolStr {
        &self.path
    }

    pub fn path(mut self, path: impl Into<SmolStr>) -> Self {
        self.path = path.into();
        self
    }

    pub fn empty() -> Self {
        Self::default()
    }

    pub fn rotate(self, radians: f32) -> Self {
        self.transform(Affine::rotate(radians))
    }
}

impl Decorate for Icon {
    fn style(&mut self) -> &mut Skin {
        &mut self.style
    }
}

impl Sizable for Icon {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.size = Some(size.into());
        self
    }
}

fn mask(path: &SmolStr) -> Option<Image> {
    static MASKS: LazyLock<Mutex<HashMap<SmolStr, Image>>> = LazyLock::new(Default::default);
    if let Some(mask) = MASKS.lock().unwrap().get(path) {
        return Some(mask.clone());
    }
    let bytes = crate::assets::icon(path)?;
    let mut image = Image::svg(bytes, 2.5).ok()?;
    for pixel in std::sync::Arc::make_mut(&mut image.pixels)
        .as_chunks_mut::<4>()
        .0
    {
        pixel[..3].fill(255);
    }
    MASKS.lock().unwrap().insert(path.clone(), image.clone());
    Some(image)
}

impl Control for Icon {
    fn compose(self, _: &mut Surface, _: &mut ClientUi) -> impl IntoWidget {
        self.into_block()
    }
}

impl Icon {
    pub(crate) fn into_block(self) -> Block {
        let mut icon = Block {
            skin: self.style,
            ..block()
        };
        icon.skin.glyph = true;
        icon.skin.props.image = mask(&self.path);
        icon.skin.props.image_options.fit = fuju::ImageFit::Contain;
        if let Some(size) = self.size {
            icon = icon.size(match size {
                Size::Size(value) => value,
                Size::XSmall => 12.,
                Size::Small => 14.,
                Size::Medium => 16.,
                Size::Large => 24.,
            });
        }
        icon.fixed()
    }
}

impl From<Icon> for Widget {
    fn from(value: Icon) -> Self {
        value.widget()
    }
}
