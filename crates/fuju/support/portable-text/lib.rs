//! Cargo enables optional dependencies by name across target tables.
//! Using a distinct package here lets native builds on Linux and Android
//! share the browser server's text stack without adding it to other hosts.
pub use cosmic_text::*;
