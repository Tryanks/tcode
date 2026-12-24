use std::sync::RwLock;

static PROXY: RwLock<Option<String>> = RwLock::new(None);

pub fn configure(value: Option<&str>) {
    *PROXY.write().unwrap() = value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
}

pub fn configured() -> Option<String> {
    PROXY.read().unwrap().clone()
}

pub fn configured_environment() -> Vec<(String, String)> {
    let value = configured();
    environment(value.as_deref())
}

pub fn environment(value: Option<&str>) -> Vec<(String, String)> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Vec::new();
    };
    let mut pairs = vec![
        ("HTTP_PROXY".to_owned(), value.to_owned()),
        ("HTTPS_PROXY".to_owned(), value.to_owned()),
        ("ALL_PROXY".to_owned(), value.to_owned()),
    ];
    if !cfg!(windows) {
        pairs.extend([
            ("http_proxy".to_owned(), value.to_owned()),
            ("https_proxy".to_owned(), value.to_owned()),
            ("all_proxy".to_owned(), value.to_owned()),
        ]);
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_configured_proxy_sets_the_standard_proxy_environment_variables() {
        assert!(environment(None).is_empty());
        assert!(environment(Some("  ")).is_empty());
        let variables = environment(Some(" http://127.0.0.1:7890 "));
        for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
            assert!(
                variables.contains(&(name.to_owned(), "http://127.0.0.1:7890".to_owned())),
                "{name}"
            );
        }
        assert_eq!(variables.len(), if cfg!(windows) { 3 } else { 6 });
    }
}
