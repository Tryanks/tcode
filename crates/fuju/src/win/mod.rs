//! Native Windows backend using Direct3D 11, DirectWrite, and WIC.
mod image;
pub use image::decode_image;
mod text;
pub use text::Fonts;
mod device;
pub use device::Renderer;
#[cfg(feature = "composition")]
pub(crate) use device::composition;
