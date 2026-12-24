pub fn proxy() -> Result<Option<ureq::Proxy>, String> {
    let Some(url) = tcode_core::proxy::configured() else {
        return Ok(None);
    };
    ureq::Proxy::new(&url)
        .map(Some)
        .map_err(|error| format!("could not use network proxy {url}: {error}"))
}

pub fn apply_to_command(command: &mut std::process::Command) {
    for (key, value) in tcode_core::proxy::configured_environment() {
        command.env(key, value);
    }
}
