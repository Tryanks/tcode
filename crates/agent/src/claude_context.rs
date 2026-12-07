pub const CONTEXT_WINDOW_SUFFIXES: &[&str] = &["[1m]", "[2m]"];

pub fn strip_context_window_suffix(model: &str) -> &str {
    CONTEXT_WINDOW_SUFFIXES
        .iter()
        .find_map(|suffix| {
            let base = model.len().checked_sub(suffix.len())?;
            model
                .is_char_boundary(base)
                .then(|| model.split_at(base))
                .filter(|(_, tail)| tail.eq_ignore_ascii_case(suffix))
                .map(|(head, _)| head)
        })
        .unwrap_or(model)
}
