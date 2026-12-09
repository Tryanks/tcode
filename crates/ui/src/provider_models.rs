pub use tcode_core::provider_models::{ModelCapability, ResolvedModel, SlugError, validate_slug};

crate::tr_scope!("providers.");

pub fn model_capability_label(capability: ModelCapability) -> String {
    match capability {
        ModelCapability::FastMode => ts!("models.cap_fast"),
        ModelCapability::Thinking => ts!("models.cap_thinking"),
        ModelCapability::Reasoning => ts!("models.cap_reasoning"),
    }
}

pub fn slug_error_message(error: &SlugError) -> String {
    match error {
        SlugError::Empty => ts!("models.err_empty"),
        SlugError::AlreadyBuiltIn => ts!("models.err_builtin"),
        SlugError::AlreadySaved => ts!("models.err_saved"),
    }
}
