pub use tcode_core::provider_models::{ModelCapability, ResolvedModel, SlugError, validate_slug};

pub fn model_capability_label(capability: ModelCapability) -> String {
    match capability {
        ModelCapability::FastMode => crate::tr_s!("providers.models.cap_fast"),
        ModelCapability::Thinking => crate::tr_s!("providers.models.cap_thinking"),
        ModelCapability::Reasoning => crate::tr_s!("providers.models.cap_reasoning"),
    }
}

pub fn slug_error_message(error: &SlugError) -> String {
    match error {
        SlugError::Empty => crate::tr_s!("providers.models.err_empty"),
        SlugError::AlreadyBuiltIn => crate::tr_s!("providers.models.err_builtin"),
        SlugError::AlreadySaved => crate::tr_s!("providers.models.err_saved"),
    }
}
