#[cfg(target_os = "ios")]
mod host;

#[cfg(target_os = "ios")]
mod microphone;

#[cfg(target_os = "ios")]
mod speech;

#[cfg(target_os = "ios")]
mod update;

#[cfg(target_os = "ios")]
mod entry;

#[cfg(target_os = "ios")]
pub use entry::*;
