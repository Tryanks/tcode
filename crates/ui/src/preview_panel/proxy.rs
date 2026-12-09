use tcode_traverse::preview::ProxyEntry;

#[cfg(not(target_os = "windows"))]
pub(super) fn builder<'a>(
    builder: wry::WebViewBuilder<'a>,
    host: Option<&ProxyEntry>,
) -> Result<wry::WebViewBuilder<'a>, String> {
    let Some(_host) = host else {
        return Ok(builder);
    };
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        Ok(builder.with_incognito(true))
    }
    #[cfg(target_os = "linux")]
    {
        let origin = url::Url::parse(&_host.origin).map_err(|e| e.to_string())?;
        Ok(builder
            .with_incognito(true)
            .with_proxy_config(wry::ProxyConfig::Http(wry::ProxyEndpoint {
                host: origin.host_str().ok_or("missing proxy host")?.into(),
                port: origin
                    .port_or_known_default()
                    .ok_or("missing proxy port")?
                    .to_string(),
            })))
    }
}

#[cfg(target_os = "windows")]
pub(super) fn browser_arguments(host: Option<&ProxyEntry>) -> String {
    match host {
        Some(host) => format!(
            "--proxy-server={} --proxy-bypass-list=<-loopback>",
            host.origin
        ),
        None => "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection".into(),
    }
}
