use std::io;
use std::path::Path;
use std::process::Stdio;

const ZED_CLI_CANDIDATES: &[&str] = &["zed", "zeditor", "zed-cli", "zedit"];

pub fn open_in_zed(cwd: &Path) -> io::Result<()> {
    open_with_candidates(ZED_CLI_CANDIDATES, cwd)
}

pub fn zed_cli() -> Option<std::path::PathBuf> {
    ZED_CLI_CANDIDATES
        .iter()
        .find_map(|name| agent::find_on_path(name))
}

pub fn open_in_zed_with(cli: &Path, target: &str) -> io::Result<()> {
    crate::process::command(cli)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

fn open_with_candidates(candidates: &[&str], cwd: &Path) -> io::Result<()> {
    let mut not_found = None;
    for cmd in candidates {
        match crate::process::command(cmd)
            .arg(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => {
                drop(child);
                return Ok(());
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => not_found = Some(err),
            Err(err) => return Err(err),
        }
    }
    Err(not_found.unwrap_or_else(|| io::Error::from(io::ErrorKind::NotFound)))
}
