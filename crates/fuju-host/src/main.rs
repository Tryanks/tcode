mod editor;
mod hosting;
mod outbox;
mod relay;
mod speech;

use std::io::{self, BufRead, Read, Write};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::json;
use tcode_client::HostLink;
use tcode_client::attachment::AttachmentPolicy;
use tcode_client::host::ClientHost;
use tcode_client::machines::MachineLink;
use tcode_client::pairing::parse_pair_url;
use tcode_protocol::Principal;
use tcode_runtime::pipe::{HostServices, spawn_host};
use tcode_services::store::{SessionStore, data_dir};
use tcode_traverse::HostMux;
use tcode_traverse::native_host::{NativeClientHost, default_device_name};

fn main() -> std::process::ExitCode {
    if std::env::args().nth(1).as_deref() == Some("ssh-proxy") {
        let args = std::env::args().skip(2).collect::<Vec<_>>();
        std::process::exit(tcode_editor::proxy::run(&args, true));
    }
    env_logger::init();
    tcode_services::process::raise_open_file_limit();
    match run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("tcode-fuju-host: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> io::Result<()> {
    if args.is_empty() {
        return local();
    }
    let client = NativeClientHost::new(data_dir()?, default_device_name());
    match args {
        [flag, locale] if flag == "--dictate" => speech::dictate(locale),
        [flag, host] if flag == "--outbox" => {
            let mut stdin = io::stdin().lock();
            loop {
                let mut line = String::new();
                let size = stdin
                    .by_ref()
                    .take(tcode_protocol::MAX_LINE_BYTES as u64 + 1)
                    .read_line(&mut line)?;
                if size == 0 {
                    return Ok(());
                }
                if size > tcode_protocol::MAX_LINE_BYTES {
                    return Err(io::Error::other("Outbox request exceeds protocol limit"));
                }
                let response = serde_json::from_str(&line)
                    .map_err(|error| error.to_string())
                    .and_then(|request| {
                        outbox::update_outbox(&client, host, request).map_err(|error| error.message)
                    })
                    .unwrap_or_else(|error| json!({"error":error}));
                print_json(&response)?;
            }
        }
        [flag, invite] if flag == "--pair" => {
            if SessionStore::open_host(None)?
                .pending_relocation()?
                .is_some()
            {
                return Err(io::Error::other(
                    "Open Tcode once to migrate the existing profile before pairing.",
                ));
            }
            let invite = parse_pair_url(invite)
                .ok_or_else(|| io::Error::other("Invalid Tcode invitation"))?;
            let host = smol::block_on(client.pair(invite, None)).map_err(io::Error::other)?;
            let result = json!({"host_id":host.host_id, "name":host.name});
            client
                .remember_host(host)
                .map_err(|e| io::Error::other(e.to_string()))?;
            print_json(&result)
        }
        [flag] if flag == "--list-hosts" => {
            let hosts = client
                .load_hosts()
                .map_err(|e| io::Error::other(e.to_string()))?;
            let summaries: Vec<_> = hosts.into_iter().map(|host|
                json!({"host_id":host.host_id, "name":host.name, "space_id":host.space_id})
            ).collect();
            print_json(&summaries)
        }
        [flag, id] if flag == "--connect" => {
            let host = client
                .load_hosts()
                .map_err(|e| io::Error::other(e.to_string()))?
                .into_iter()
                .find(|host| host.host_id == *id)
                .ok_or_else(|| io::Error::other("No paired machine with this id"))?;
            relay::remote(client.connect(&host), data_dir()?)
        }
        [flag, id] if flag == "--forget" => client
            .remove_host(id)
            .map_err(|e| io::Error::other(e.to_string())),
        [flag] if flag == "--help" || flag == "-h" => {
            eprintln!(
                "tcode-fuju-host [--connect HOST_ID | --pair INVITATION | --list-hosts | --forget HOST_ID | --outbox HOST_ID | --dictate LANGUAGE]"
            );
            Ok(())
        }
        _ => Err(io::Error::other("Unrecognized arguments. See --help.")),
    }
}

fn print_json(value: &impl serde::Serialize) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, value)?;
    writeln!(stdout)?;
    stdout.flush()
}

fn local() -> io::Result<()> {
    let login_shell_unread = tcode_services::shell_env::import_login_shell_environment().err();
    let store = SessionStore::open_host(None)?;
    if store.needs_migration()? {
        eprintln!(
            "Migrating the Tcode session store in {}",
            store.root().display()
        );
        store.migrate(|_| {}, &AtomicBool::new(false))?;
    }
    let data_dir = store.root().clone();
    let machines = MachineLink::new();
    let mut services = HostServices {
        background_startup_probes: true,
        ai_title_generation: true,
        login_shell_unread,
        machines: Some(machines.clone()),
        ..HostServices::default()
    };
    services.start_mcp_servers(true);
    let host = spawn_host(store, services)?;
    let mux = HostMux::new(host.attachments.clone(), host.from_host.clone())
        .with_original_backend(Arc::new(host.clone()))
        .with_machine_link(machines);
    let control = mux.attach(Principal::Full, AttachmentPolicy::LOCAL);
    let control = HostLink::new(control.to_host, control.from_host);
    let _pump = smol::spawn({
        let control = control.clone();
        async move { control.pump().await }
    });
    let connection = mux.attach(Principal::Full, AttachmentPolicy::LOCAL);
    let originals = Arc::new(tcode_client::original::BackendOriginal {
        backend: Arc::new(host.clone()),
        principal: Principal::Full,
    });
    let editor = editor::Editor::new(data_dir.clone(), None);
    let result = hosting::Hosting::new(mux, data_dir, &control)
        .and_then(|hosting| relay::local(connection, hosting, originals, editor));
    let stop = host.stop();
    let flushed = control
        .shutdown_blocking()
        .map_err(|e| io::Error::other(e.message));
    smol::block_on(stop);
    result.and(flushed)
}
