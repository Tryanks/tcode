use std::borrow::Cow;
use std::rc::Rc;

use fuju::native::{Application, WindowSpec, winit::dpi::LogicalSize};
use tcode_client::host::ClientHost;
use tcode_ui::{
    ShellOptions, ShellSetup,
    attachment::LocalTransport,
    session::{ClientUi, Page, SystemRequest},
};

fn main() {
    let local = std::env::args().any(|arg| arg == "--local");
    let wide = std::env::args().any(|arg| arg == "--wide");
    let android = std::env::args().any(|arg| arg == "--android");
    let dimensions = if wide {
        LogicalSize::new(768., 852.)
    } else if android {
        LogicalSize::new(412., 915.)
    } else {
        LogicalSize::new(393., 852.)
    };
    let mut spec = WindowSpec::new("Tcode phone", move |ui| {
        let page = Page::native(ui, |request| {
            let result = match request {
                SystemRequest::Url(url) => open::that_detached(url),
                SystemRequest::Open(path) => open::that_detached(path),
                SystemRequest::Reveal(path) => open::that_detached(path.parent().unwrap_or(&path)),
                _ => return,
            };
            if let Err(error) = result {
                eprintln!("{error}");
            }
        });
        page.update(|_, cx| tcode_ui::force_mobile_layout(cx));
        let data_dir = tcode_services::store::data_dir().expect("no data directory");
        let host: Rc<dyn ClientHost> = Rc::new(tcode_traverse::NativeClientHost::new(
            data_dir,
            tcode_traverse::native_host::default_device_name(),
        ));
        let local_transport: Option<LocalTransport> = local.then(|| {
            let store = tcode_services::store::SessionStore::open_at(
                tcode_services::store::data_dir().expect("data directory"),
            )
            .expect("open local host");
            let mut services = tcode_runtime::pipe::HostServices::default();
            services.start_mcp_servers(true);
            let host = tcode_runtime::pipe::spawn_host(store, services).expect("start local host");
            let mux = tcode_traverse::HostMux::new(host.attachments, host.from_host);
            Rc::new(move |_: &mut ClientUi| {
                let connection = mux.attach(
                    tcode_protocol::Principal::Full,
                    tcode_client::attachment::AttachmentPolicy::LOCAL,
                );
                let (_, state) = async_channel::unbounded();
                Ok(tcode_client::host::Transport {
                    originals: None,
                    to_host: connection.to_host.into(),
                    from_host: connection.from_host,
                    state,
                    current_host: None,
                })
            }) as LocalTransport
        });
        tcode_ui::run_shell(
            ui,
            &page,
            host,
            ShellOptions {
                title: "Tcode phone".into(),
                theme_json: Cow::Owned(tcode_ui::flattened_theme_json()),
                setup: ShellSetup {
                    initial: local.then_some(tcode_ui::remote::AttachmentTarget::Local),
                    local: local_transport,
                    navigation: Some(tcode_ui::NavigationStore::Device),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
    });
    spec.attributes = spec
        .attributes
        .with_inner_size(dimensions)
        .with_decorations(false);
    Application::new().run(vec![spec]).expect("phone window");
}
