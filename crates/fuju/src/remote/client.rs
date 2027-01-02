use std::io;

const INDEX: &str = include_str!("client/remote.html");
pub const CORE: &str = include_str!("client/fuju_domweb.core.js");
pub const REMOTE: &str = include_str!("client/fuju_remote.js");

pub fn html(title: &str, token: &str) -> io::Result<String> {
    page(title, token, false)
}

pub fn html_with_script(title: &str, token: &str) -> io::Result<String> {
    page(title, token, true)
}

fn page(title: &str, token: &str, script: bool) -> io::Result<String> {
    if !token
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "use a URL-safe page token",
        ));
    }
    let escaped = title
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let application = if script {
        r#"<script src="application.js?t=__FUJU_TOKEN__"></script>"#
    } else {
        ""
    };
    Ok(INDEX
        .replace("__FUJU_SCRIPT__", application)
        .replace("__FUJU_TOKEN__", token)
        .replace("__FUJU_APP_TITLE__", &escaped))
}
