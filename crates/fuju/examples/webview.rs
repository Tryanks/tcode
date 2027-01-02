#[cfg(not(target_os = "android"))]
fn main() -> Result<(), String> {
    use fuju::native::{self, NativeEvent, WindowSpec};
    eprintln!("Starting WebView example");
    let mut first_frame = true;
    let window = WindowSpec::new("Web view", |ui| {
        let window = ui.window().info();
        ui.column(|ui| {
            let title = ui.state(String::new());
            ui.text(title).padding(14.);
            ui.webview_html("<title>Local page</title><h1>Inside the browser engine</h1>")
                .grow()
                .on_web_event(move |cx, event| {
                    eprintln!("WebView event = {event:?}");
                    if let fuju::webview::WebEvent::Title(text) = event {
                        eprintln!("Page title = {text}");
                        title.set(cx, text);
                    }
                });
        })
        .fill()
        .padding_edges(window.select(|info| info.safe_area));
    })
    .on_event(move |_, event| {
        match event {
            NativeEvent::Opened => eprintln!("Window opened"),
            NativeEvent::Presented if first_frame => {
                first_frame = false;
                eprintln!("First frame submitted");
            }
            _ => {}
        }
        false
    });
    native::run_windows(vec![window])
}
#[cfg(target_os = "android")]
fn main() {
    eprintln!("The WebView example requires a supported child window host.")
}
