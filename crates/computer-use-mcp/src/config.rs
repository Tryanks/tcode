use std::sync::RwLock;
use tcode_core::settings::ComputerUseSettings;
pub use tcode_core::settings::ImageMode;

static CONFIG: RwLock<ComputerUseSettings> = RwLock::new(ComputerUseSettings {
    enabled: false,
    allow_input: true,
    image_mode: ImageMode::Auto,
    show_agent_cursor: true,
});

pub fn set(config: ComputerUseSettings) {
    let mut current = CONFIG.write().unwrap();
    crate::backend::set_feedback_enabled(config.enabled && config.show_agent_cursor);
    *current = config;
}

pub fn get() -> ComputerUseSettings {
    CONFIG.read().unwrap().clone()
}
