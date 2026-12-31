//! Files for an application that serves its own [super::Session]s.
//! The scripts and the socket URL are relative to the HTML document.

use std::io;

const INDEX: &str = include_str!("client/remote.html");
/// Serve at `fuju_domweb.core.js` with the JavaScript MIME type.
pub const CORE: &str = include_str!("client/fuju_domweb.core.js");
/// Serve at `fuju_remote.js` after the core script.
pub const REMOTE: &str = include_str!("client/fuju_remote.js");

/// A page connecting to `socket?t=<token>` under the same directory.
/// Pass an empty token for a host using its own authentication. The host
/// must authorize requests itself and check the WebSocket origin.
pub fn html(title: &str, token: &str) -> io::Result<String> {
    page(title, token, false)
}

/// Additionally load the host's trusted application.js before connecting.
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
