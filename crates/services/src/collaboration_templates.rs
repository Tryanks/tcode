use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tcode_core::collaboration::{TEMPLATES_URL, Templates};

pub fn cache_path(data_dir: &Path) -> PathBuf {
    data_dir.join("collaboration-templates.json")
}

pub fn stored(data_dir: &Path) -> Templates {
    let bundled = Templates::bundled();
    match std::fs::read_to_string(cache_path(data_dir)) {
        Ok(text) => match Templates::parse(&text) {
            Ok(kept) if kept.updated_at > bundled.updated_at => kept,
            Ok(_) => bundled,
            Err(error) => {
                log::warn!("the kept collaboration templates are unreadable: {error}");
                bundled
            }
        },
        Err(_) => bundled,
    }
}

pub fn fetch() -> Result<(String, Templates), String> {
    let failed = |error: &dyn std::fmt::Display| format!("{TEMPLATES_URL}: {error}");
    let mut config = ureq::get(TEMPLATES_URL)
        .header("User-Agent", "tcode")
        .config()
        .timeout_global(Some(Duration::from_secs(30)));
    if let Some(proxy) = crate::proxy::proxy().map_err(|error| failed(&error))? {
        config = config.proxy(Some(proxy));
    }
    let response = config.build().call().map_err(|error| failed(&error))?;
    let mut text = String::new();
    response
        .into_body()
        .into_reader()
        .read_to_string(&mut text)
        .map_err(|error| failed(&error))?;
    let templates = Templates::parse(&text).map_err(|error| failed(&error))?;
    Ok((text, templates))
}
