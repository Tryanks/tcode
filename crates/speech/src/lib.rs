mod engine;
#[cfg(feature = "microphone")]
mod microphone;
mod model;
#[cfg(target_os = "android")]
mod thread;
#[cfg(all(feature = "vulkan", any(target_os = "linux", target_os = "windows")))]
mod vulkan;
#[cfg(not(target_os = "android"))]
mod worker;

#[cfg(feature = "microphone")]
pub use microphone::{DeviceMicrophone, model_speech};
pub use model::ModelStore;
#[cfg(target_os = "android")]
pub use thread::ThreadTranscriber;
#[cfg(not(target_os = "android"))]
pub use worker::{COMMAND, WorkerTranscriber, run};
