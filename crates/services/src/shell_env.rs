#[cfg(unix)]
const MARKER: &str = "__TCODE_LOGIN_SHELL_ENV__";

#[cfg(unix)]
const SHELL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

#[cfg(unix)]
const SKIP_VARS: &[&str] = &["PWD", "OLDPWD", "SHLVL", "_", "PS1", "PROMPT"];

pub fn import_login_shell_environment() -> Result<(), String> {
    #[cfg(unix)]
    {
        if std::env::var_os("TERM").is_some() {
            return Ok(());
        }
        let stdout = capture_login_shell_env().inspect_err(|err| {
            log::warn!("could not import the login-shell environment: {err}");
        })?;
        apply(parse_env_output(&stdout));
        log::info!(
            "imported login-shell environment; PATH={}",
            std::env::var("PATH").unwrap_or_default()
        );
    }
    Ok(())
}

#[cfg(unix)]
fn capture_login_shell_env() -> Result<String, String> {
    let command = format!("echo {MARKER}; command env -0");
    let (shell, args) =
        crate::shell::terminal(None, Some(&command)).map_err(|err| err.to_string())?;
    let child = crate::process::command(&shell)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|err| format!("failed to spawn `{shell}`: {err}"))?;

    let (tx, rx) = std::sync::mpsc::channel();
    let waiter = std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let output = match rx.recv_timeout(SHELL_TIMEOUT) {
        Ok(result) => result.map_err(|err| format!("`{shell}` failed: {err}"))?,
        Err(_) => return Err(format!("`{shell}` did not exit within {SHELL_TIMEOUT:?}")),
    };
    let _ = waiter.join();
    if !output.status.success() {
        return Err(format!("`{shell}` exited with {}", output.status));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(unix)]
fn parse_env_output(stdout: &str) -> Vec<(String, String)> {
    let Some((_, tail)) = stdout.split_once(MARKER) else {
        return Vec::new();
    };
    tail.trim_start_matches(['\r', '\n'])
        .split('\0')
        .filter_map(|entry| {
            let (key, value) = entry.split_once('=')?;
            (!key.is_empty() && !SKIP_VARS.contains(&key))
                .then(|| (key.to_string(), value.to_string()))
        })
        .collect()
}

#[cfg(unix)]
fn apply(vars: Vec<(String, String)>) {
    for (key, value) in vars {
        if key == "PATH" || std::env::var_os(&key).is_none() {
            // SAFETY: called from `main` before any other thread is spawned
            // (the helper thread in `capture_login_shell_env` is joined).
            unsafe { std::env::set_var(&key, &value) };
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn parses_env_after_marker_and_drops_rc_noise() {
        let stdout = format!(
            "welcome from .zshrc\n{MARKER}\nPATH=/opt/homebrew/bin:/usr/bin\0\
             CODEX_HOME=/Users/dev/.codex\0MULTI=line one\nline two\0PWD=/Users/dev\0\
             SHLVL=1\0=weird\0NOEQUALS"
        );
        let vars = parse_env_output(&stdout);
        assert_eq!(
            vars,
            vec![
                ("PATH".into(), "/opt/homebrew/bin:/usr/bin".into()),
                ("CODEX_HOME".into(), "/Users/dev/.codex".into()),
                ("MULTI".into(), "line one\nline two".into()),
            ]
        );
        assert!(parse_env_output("PATH=/usr/bin\0HOME=/root").is_empty());
    }
}
