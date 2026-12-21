use std::path::PathBuf;

use tcode_client::host::LaunchAtLogin;

pub(crate) struct Registration {
    executable: Result<String, String>,
}

impl Registration {
    pub(crate) fn new() -> Self {
        Self {
            executable: super::executable(),
        }
    }
}

fn entry() -> Result<PathBuf, String> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|config| config.is_absolute())
        .or_else(|| Some(std::env::home_dir()?.join(".config")))
        .ok_or("this account has no home directory")?;
    Ok(config
        .join("autostart")
        .join(format!("{}.desktop", crate::APP_ID)))
}

fn quoted(argument: &str) -> String {
    let mut word = String::from('"');
    for character in argument.chars() {
        match character {
            '"' | '`' | '$' => word.push_str(r"\\"),
            '\\' => word.push_str(r"\\\"),
            '%' => word.push('%'),
            _ => {}
        }
        word.push(character);
    }
    word.push('"');
    word
}

impl LaunchAtLogin for Registration {
    fn enabled(&self) -> bool {
        entry()
            .ok()
            .and_then(|entry| std::fs::read_to_string(entry).ok())
            .is_some_and(|entry| !entry.lines().any(|line| line.trim() == "Hidden=true"))
    }

    fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        let entry = entry()?;
        let described = |error: std::io::Error| format!("{}: {error}", entry.display());
        if !enabled {
            return match std::fs::remove_file(&entry) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(described(error)),
                _ => Ok(()),
            };
        }
        let executable = self.executable.as_ref().map_err(String::clone)?;
        if let Some(autostart) = entry.parent() {
            std::fs::create_dir_all(autostart).map_err(described)?;
        }
        let contents = format!(
            "[Desktop Entry]\nType=Application\nName=Tcode\nExec={} {}\nIcon={}\nTerminal=false\n",
            quoted(executable),
            super::FLAG,
            crate::APP_ID,
        );
        std::fs::write(&entry, contents).map_err(described)
    }
}
