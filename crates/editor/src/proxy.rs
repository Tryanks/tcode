use std::{
    io::{Read as _, Write as _},
    path::PathBuf,
};

use super::endpoint::LocalStream;

pub fn run(args: &[String], per_machine: bool) -> i32 {
    crate::set_language(None);
    let mut machine = None;
    let mut data_dir = None;
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--data-dir" => data_dir = words.next().map(PathBuf::from),
            other if machine.is_none() => machine = Some(other.to_owned()),
            _ => {}
        }
    }
    let Some(machine) = machine else {
        eprintln!("usage: tcode ssh-proxy <machine-id> [--data-dir <dir>]");
        return 2;
    };
    let data_dir = match data_dir.map_or_else(tcode_services::store::data_dir, Ok) {
        Ok(data_dir) => data_dir,
        Err(error) => {
            eprintln!("{error}");
            return 255;
        }
    };
    let endpoint = if per_machine {
        crate::Endpoint::machine(&machine)
    } else {
        crate::Endpoint::default()
    };
    let mut stream = match LocalStream::connect(&data_dir, endpoint) {
        Ok(stream) => stream,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            eprintln!("{}", rust_i18n::t!("editor.zed.proxy_not_ours"));
            return 255;
        }
        Err(_) => {
            eprintln!("{}", rust_i18n::t!("editor.zed.proxy_no_app"));
            return 255;
        }
    };
    if stream.write_all(format!("{machine}\n").as_bytes()).is_err() {
        eprintln!("{}", rust_i18n::t!("editor.zed.proxy_no_app"));
        return 255;
    }
    let mut reply = Vec::new();
    let mut byte = [0];
    loop {
        match stream.read(&mut byte) {
            Ok(1) if byte[0] == b'\n' => break,
            Ok(1) if reply.len() < 4096 => reply.push(byte[0]),
            _ => {
                eprintln!("{}", rust_i18n::t!("editor.zed.proxy_no_app"));
                return 255;
            }
        }
    }
    let reply = String::from_utf8_lossy(&reply);
    if reply != "ok" {
        eprintln!("{}", reply.strip_prefix("refused ").unwrap_or(&reply));
        return 255;
    }
    let Ok(mut upstream) = stream.try_clone() else {
        return 255;
    };
    let _ = std::thread::Builder::new()
        .name("tcode-ssh-proxy-stdin".into())
        .spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin().lock(), &mut upstream);
            upstream.shutdown();
            std::process::exit(0);
        });
    let mut stdout = std::io::stdout().lock();
    let mut buffer = vec![0; 32 * 1024];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                if stdout.write_all(&buffer[..count]).is_err() || stdout.flush().is_err() {
                    break;
                }
            }
        }
    }
    0
}
