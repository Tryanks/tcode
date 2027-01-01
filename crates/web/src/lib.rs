mod bridge;
mod host;

use fuju::{
    Typeface,
    remote::{self, Session},
};
use std::{borrow::Cow, io, rc::Rc, sync::LazyLock};
use tcode_traverse::browser::{BrowserApp, BrowserPage};
use tcode_ui::{ShellOptions, ShellSetup, assets, session::Page};

static FACES: LazyLock<Vec<(Typeface, String)>> = LazyLock::new(|| {
    APP.assets
        .iter()
        .filter(|(url, _)| url.ends_with(".ttf") || url.ends_with(".otf"))
        .map(|&(url, bytes)| {
            (
                Typeface::parse(bytes).expect("embedded browser font"),
                url.to_owned(),
            )
        })
        .collect()
});

pub const APP: BrowserApp = BrowserApp {
    assets: &[
        ("/index.html", include_bytes!("../static/index.html")),
        (
            "/auth.mjs",
            include_bytes!(concat!(env!("OUT_DIR"), "/auth.mjs")),
        ),
        ("/bridge.mjs", include_bytes!("../static/bridge.mjs")),
        ("/page.mjs", include_bytes!("../static/page.mjs")),
        ("/microphone.js", include_bytes!("../static/microphone.js")),
        ("/fuju_domweb.core.js", remote::client::CORE.as_bytes()),
        ("/fuju_remote.js", remote::client::REMOTE.as_bytes()),
        ("/DMSans.ttf", assets::DM_SANS),
        ("/Lilex-Regular.ttf", assets::LILEX_REGULAR),
        ("/Lilex-Bold.ttf", assets::LILEX_BOLD),
        ("/Lilex-Italic.ttf", assets::LILEX_ITALIC),
        ("/Lilex-BoldItalic.ttf", assets::LILEX_BOLD_ITALIC),
        ("/TcodeTerminalSymbols.ttf", assets::TERMINAL_SYMBOLS),
        (
            "/NotoSans-Regular.ttf",
            include_bytes!("../assets/NotoSans-Regular.ttf"),
        ),
        (
            "/NotoSansSC-Regular.otf",
            include_bytes!("../assets/NotoSansSC-Regular.otf"),
        ),
        (
            "/NotoSansJP-Regular.otf",
            include_bytes!("../assets/NotoSansJP-Regular.otf"),
        ),
    ],
    max_input: remote::MAX_MESSAGE_BYTES,
    run,
};

fn run(page: BrowserPage) -> io::Result<()> {
    let BrowserPage {
        incoming,
        outgoing,
        settings,
        host,
        storage,
    } = page;
    let mut settings: host::Settings = serde_json::from_str(&settings)?;
    let Ok(hello) = incoming.recv_blocking() else {
        return Ok(());
    };
    let (wake, awoken) = async_channel::bounded(1);
    let mut session = Session::accept_with_fonts(
        &hello,
        "Tcode",
        &FACES,
        |ui, browser| {
            let bridge = bridge::Bridge::new(browser.clone(), settings.secure);
            let actions = bridge.clone();
            let images = bridge.clone();
            let page = Page::browser(
                ui,
                browser.clone(),
                move |request| actions.system(request),
                move |url| {
                    let images = images.clone();
                    async move { images.download(url).await }
                },
            );
            if settings.coarse {
                page.update(|_, cx| tcode_ui::force_mobile_layout(cx));
            }
            bridge.listen(ui, page.clone());
            let locale = settings.language.clone();
            let own = host.clone();
            let navigation = bridge.navigation(settings.navigation.take());
            let client = Rc::new(host::WebHost::new(
                ui, browser, bridge, host, storage, settings,
            ));
            tcode_ui::run_shell(
                ui,
                &page,
                client,
                ShellOptions {
                    system_locale: Some(locale),
                    theme_json: Cow::Owned(tcode_ui::flattened_theme_json()),
                    setup: ShellSetup {
                        navigation: Some(navigation),
                        local: Some(Rc::new(move |_| Ok(own.local()))),
                        ..Default::default()
                    },
                    ..Default::default()
                }
                .with_bundled_monospace(),
            );
        },
        move || {
            let _ = wake.try_send(());
        },
    )?;
    loop {
        for bytes in session.take_messages() {
            if outgoing.send_blocking(bytes).is_err() {
                return Ok(());
            }
        }
        if session.is_closed() {
            return Ok(());
        }
        let event = futures_lite::future::block_on(futures_lite::future::race(
            async { incoming.recv().await.map(Some) },
            async { awoken.recv().await.map(|()| None) },
        ));
        match event {
            Ok(Some(packet)) => session.receive(&packet)?,
            Ok(None) => session.wake(),
            Err(_) => return Ok(()),
        }
    }
}
