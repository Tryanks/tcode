use tcode_client::host::LaunchAtLogin;
use windows_registry::{CURRENT_USER, Key};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const STARTUP_APPROVED: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const NAME: &str = "Tcode";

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

fn writable(path: &str) -> windows_registry::Result<Key> {
    CURRENT_USER.options().read().write().create().open(path)
}

fn forget(key: &Key) -> windows_registry::Result<()> {
    if key.get_value(NAME).is_ok() {
        key.remove_value(NAME)?;
    }
    Ok(())
}

fn switched_off_in_task_manager() -> bool {
    CURRENT_USER
        .open(STARTUP_APPROVED)
        .and_then(|approved| approved.get_value(NAME))
        .is_ok_and(|state| state.first().is_some_and(|state| state & 1 == 1))
}

impl LaunchAtLogin for Registration {
    fn enabled(&self) -> bool {
        CURRENT_USER
            .open(RUN)
            .and_then(|run| run.get_string(NAME))
            .is_ok()
            && !switched_off_in_task_manager()
    }

    fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        let command = match (enabled, &self.executable) {
            (true, Ok(executable)) => Some(format!("\"{executable}\" {}", super::FLAG)),
            (true, Err(error)) => return Err(error.clone()),
            (false, _) => None,
        };
        let change = || {
            let run = writable(RUN)?;
            match &command {
                Some(command) => run.set_string(NAME, command)?,
                None => forget(&run)?,
            }
            forget(&writable(STARTUP_APPROVED)?)
        };
        change().map_err(|error| error.to_string())
    }
}
