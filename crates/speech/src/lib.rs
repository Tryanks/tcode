mod engine;
mod library;
#[cfg(feature = "microphone")]
mod microphone;
mod model;
#[cfg(not(linked_engine))]
mod package;
#[cfg(target_os = "android")]
mod thread;
mod tinyasr;
#[cfg(not(target_os = "android"))]
mod worker;

#[cfg(feature = "microphone")]
pub use microphone::{DeviceMicrophone, model_speech};
pub use model::ModelStore;
#[cfg(target_os = "android")]
pub use thread::ThreadTranscriber;
#[cfg(not(target_os = "android"))]
pub use worker::{COMMAND, WorkerTranscriber, run};
