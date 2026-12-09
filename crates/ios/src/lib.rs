#[cfg(target_os = "ios")]
mod host;

#[cfg(target_os = "ios")]
mod speech;

#[cfg(target_os = "ios")]
mod entry;

#[cfg(target_os = "ios")]
pub use entry::*;
