use std::{env, io, path::PathBuf};

use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        UI::Shell::CommandLineToArgvW,
    },
    core::HSTRING,
};

fn defaults() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(dir) = env::var_os("ProgramFiles") {
        paths.push(PathBuf::from(dir).join(r"PowerShell\7\pwsh.exe"));
    }
    paths.push("pwsh.exe".into());
    let system = env::var_os("SystemRoot").map(|root| PathBuf::from(root).join("System32"));
    if let Some(dir) = &system {
        paths.push(dir.join(r"WindowsPowerShell\v1.0\powershell.exe"));
    }
    paths.push("powershell.exe".into());
    if let Some(dir) = system {
        paths.push(dir.join("cmd.exe"));
    }
    paths.push("cmd.exe".into());
    paths
}

pub(super) fn automatic() -> (String, Vec<String>) {
    let program = defaults()
        .iter()
        .find_map(|path| super::executable(path.to_str()?))
        .unwrap_or_else(|| "cmd.exe".to_owned());
    (program, Vec::new())
}

pub(super) fn candidates() -> Vec<PathBuf> {
    let mut paths = defaults();
    if let Some(dir) = env::var_os("ProgramFiles") {
        paths.push(PathBuf::from(dir).join(r"Git\bin\bash.exe"));
    }
    paths.extend(["wsl.exe", "nu.exe", "bash.exe"].map(PathBuf::from));
    paths
}

pub(super) fn quote(path: &str) -> String {
    if path.contains(char::is_whitespace) {
        format!("\"{path}\"")
    } else {
        path.to_owned()
    }
}

pub(super) fn split(line: &str) -> io::Result<Vec<String>> {
    let mut count = 0;
    // SAFETY: The HSTRING is nul-terminated and count is writable for the call.
    let argv = unsafe { CommandLineToArgvW(&HSTRING::from(line), &mut count) };
    if argv.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CommandLineToArgvW returned count nul-terminated strings in a
    // single allocation. Copy them before freeing the allocation exactly once.
    unsafe {
        let words = std::slice::from_raw_parts(argv, count as usize)
            .iter()
            .map(|word| word.to_string().map_err(io::Error::other))
            .collect();
        let _ = LocalFree(Some(HLOCAL(argv.cast())));
        words
    }
}

#[cfg(test)]
mod tests {
    use crate::shell::{terminal, terminal_shells};

    #[test]
    fn new_terminals_prefer_powershell_and_an_explicit_cmd_runs_cmd_syntax() {
        let shells = terminal_shells();
        let available = |name: &str| {
            agent::find_on_path(name).is_some()
                || shells.choices.iter().any(|line| {
                    std::path::Path::new(line.trim_matches('"'))
                        .file_name()
                        .is_some_and(|base| base.eq_ignore_ascii_case(name))
                })
        };
        let powershell = "Write-Output ('tcode-' + $PSVersionTable.PSEdition)";
        let cmd = "if 1==1 echo tcode-cmd";
        let (script, expected) = if available("pwsh.exe") {
            (powershell, "tcode-Core")
        } else if available("powershell.exe") {
            (powershell, "tcode-Desktop")
        } else {
            (cmd, "tcode-cmd")
        };
        for (shell, script, expected) in [
            (None, script, expected),
            (Some(shells.automatic.as_str()), script, expected),
            (Some("cmd.exe /d"), cmd, "tcode-cmd"),
        ] {
            let (program, args) = terminal(shell, Some(script)).unwrap();
            let output = crate::process::command(&program)
                .args(args)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains(expected),
                "{program}: {output:?}"
            );
        }
    }
}
