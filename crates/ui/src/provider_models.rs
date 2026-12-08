use crate::ui_prelude::*;
pub use tcode_core::provider_models::{ModelCapability, ResolvedModel, SlugError, validate_slug};

pub fn model_capability_label(capability: ModelCapability) -> String {
    match capability {
        ModelCapability::FastMode => tr_s!("providers.models.cap_fast"),
        ModelCapability::Thinking => tr_s!("providers.models.cap_thinking"),
        ModelCapability::Reasoning => tr_s!("providers.models.cap_reasoning"),
    }
}

pub fn slug_error_message(error: &SlugError) -> String {
    match error {
        SlugError::Empty => tr_s!("providers.models.err_empty"),
        SlugError::AlreadyBuiltIn => tr_s!("providers.models.err_builtin"),
        SlugError::AlreadySaved => tr_s!("providers.models.err_saved"),
    }
}
