#![recursion_limit = "256"]

pub mod acp;
pub mod attachments;
pub mod collaboration;
pub mod control;
pub mod dual;
pub mod fuzzy;
pub mod git;
pub mod mention;
pub mod notice;
pub mod permissions;
pub mod plugin;
pub mod project;
pub mod provider_colors;
pub mod provider_models;
pub mod provider_status;
pub mod pull_request;
pub mod pull_request_watch;
pub mod quote;
pub mod relay;
pub mod serde_helpers;
pub(crate) use serde_helpers::serde_types;
pub mod session;
pub mod settings;
pub mod settlement;
pub mod thread_sort;
pub mod turn_marks;
pub mod ui;
pub mod usage;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
