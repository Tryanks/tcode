use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use tcode_protocol::TerminalShells;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::{automatic, candidates, quote};

fn executable(name: &str) -> Option<String> {
    let path = Path::new(name);
    let path = if path.is_absolute() {
        path.to_owned()
    } else if path.starts_with("~") {
        crate::user_files::UserDirectories::default()
            .resolve_host_path(path)
            .ok()?
    } else if path.file_name()? == name {
        agent::find_on_path(name)?
    } else {
        return None;
    };
    if !path.is_file() {
        return None;
    }
    #[cfg(unix)]
    nix::unistd::access(&path, nix::unistd::AccessFlags::X_OK).ok()?;
    #[cfg(windows)]
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("com"))
    {
        return None;
    }
    path.into_os_string().into_string().ok()
}

#[cfg(unix)]
pub fn login_shell() -> (String, Vec<String>) {
    use nix::unistd::{Uid, User};
    let program = std::env::var("SHELL")
        .ok()
        .and_then(|shell| executable(shell.trim()))
        .or_else(|| {
            let account = User::from_uid(Uid::current()).ok()??;
            executable(account.shell.to_str()?)
        })
        .or_else(|| {
            executable(if cfg!(target_os = "macos") {
                "/bin/zsh"
            } else {
                "/bin/bash"
            })
        })
        .unwrap_or_else(|| "/bin/sh".to_owned());
    (program, vec!["-l".into()])
}

#[cfg(unix)]
use login_shell as automatic;

#[cfg(unix)]
fn candidates() -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_to_string("/etc/shells")
        .unwrap_or_default()
        .lines()
        .map(|line| line.split('#').next().unwrap_or_default().trim())
        .filter(|line| line.starts_with('/'))
        .map(PathBuf::from)
        .collect();
    paths.extend(["bash", "zsh", "fish", "nu", "pwsh", "sh"].map(PathBuf::from));
    paths
}

#[cfg(unix)]
fn quote(path: &str) -> String {
    shell_words::quote(path).into_owned()
}

pub fn terminal_shells() -> TerminalShells {
    let (program, args) = automatic();
    let mut seen = HashSet::new();
    let mut choices = Vec::new();
    for path in std::iter::once(PathBuf::from(&program)).chain(candidates()) {
        let Some(shell) = path.to_str().and_then(executable) else {
            continue;
        };
        #[cfg(unix)]
        let key = (
            std::fs::canonicalize(&shell).unwrap_or_else(|_| PathBuf::from(&shell)),
            Path::new(&shell).file_name().map(ToOwned::to_owned),
        );
        #[cfg(windows)]
        let key = shell.to_lowercase();
        if seen.insert(key) {
            choices.push(quote(&shell));
        }
    }
    let automatic = std::iter::once(quote(&program))
        .chain(args)
        .collect::<Vec<_>>()
        .join(" ");
    TerminalShells { automatic, choices }
}

fn parse(line: &str) -> io::Result<(String, Vec<String>)> {
    if line.contains(['\0', '\r', '\n']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected one shell command line",
        ));
    }
    #[cfg(unix)]
    let words =
        shell_words::split(line).map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err))?;
    #[cfg(windows)]
    let words = windows::split(line)?;
    let mut words = words.into_iter();
    let name = words.next().unwrap_or_default();
    let path = executable(&name).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("Shell not found or not executable: {name}"),
        )
    })?;
    Ok((path, words.collect()))
}

pub fn terminal(
    configured: Option<&str>,
    command: Option<&str>,
) -> io::Result<(String, Vec<String>)> {
    let (program, mut args) = match configured.map(str::trim).filter(|line| !line.is_empty()) {
        Some(line) => parse(line)?,
        None => automatic(),
    };
    if let Some(command) = command {
        let name = Path::new(&program)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let flags: &[&str] = match name.to_ascii_lowercase().as_str() {
            "cmd" => &["/c"],
            "pwsh" | "powershell" => &["-Command"],
            "wsl" => &["--exec", "/bin/sh", "-lc"],
            "nu" => &["-c"],
            "csh" | "tcsh" if args == ["-l"] => {
                args.clear();
                &["-i", "-c"]
            }
            _ if args.iter().any(|arg| arg == "-i" || arg == "--interactive") => &["-c"],
            _ => &["-i", "-c"],
        };
        args.extend(flags.iter().map(|s| s.to_string()));
        args.push(command.to_owned());
    }
    Ok((program, args))
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn a_tcsh_login_shell_can_run_a_command_with_its_startup_file() {
    let home = agent::test_support::TempDir::new("tcsh");
    std::fs::write(
        home.join(".tcshrc"),
        "set tcode_marker = 'tcsh rc loaded'\n",
    )
    .unwrap();
    let (program, args) = terminal(Some("/bin/tcsh -l"), Some("echo $tcode_marker")).unwrap();
    let output = crate::process::command(program)
        .env("HOME", home.path())
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "tcsh rc loaded"
    );
}
