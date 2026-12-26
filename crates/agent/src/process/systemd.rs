use std::path::Path;

#[derive(Debug)]
pub struct ScopedProgram {
    pub program: String,
    pub args: Vec<String>,
    pub environment: Vec<(String, String)>,
    pub scope: Option<ChildScope>,
}

#[must_use = "dropping ChildScope stops the transient systemd scope; hold it until the child exits"]
#[derive(Debug)]
pub struct ChildScope {
    #[cfg(target_os = "linux")]
    inner: Option<LinuxChildScope>,
}

impl ChildScope {
    pub fn kill(&self) {
        #[cfg(target_os = "linux")]
        if let Some(scope) = &self.inner {
            scope.kill();
        }
    }

    pub fn leave_running(self) {
        #[cfg(target_os = "linux")]
        {
            let mut scope = self;
            scope.inner = None;
        }
    }
}

impl Drop for ChildScope {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::{Path, PathBuf};
    use std::process::Stdio;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::{ChildScope, ScopedProgram};

    pub const AGENT_SLICE: &str = "app-tcode-agents.slice";

    const LAUNCH_SCRIPT: &str = "\
if read -r s </proc/self/oom_score_adj 2>/dev/null && [ \"${s:-0}\" -lt 500 ] 2>/dev/null; then \
    printf 500 >/proc/self/oom_score_adj 2>/dev/null || :; \
fi; \
: \"${XDG_RUNTIME_DIR:=$1}\"; \
export XDG_RUNTIME_DIR; \
shift; \
exec \"$@\"";

    static ENABLED: AtomicBool = AtomicBool::new(false);
    static MANAGER: OnceLock<Option<SystemdManager>> = OnceLock::new();

    #[derive(Debug)]
    struct SystemdManager {
        systemd_run: PathBuf,
        systemctl: Option<PathBuf>,
        runtime_dir: OsString,
        dbus_addr: Option<OsString>,
        slice_cgroup_dir: PathBuf,
        scope_args: Vec<String>,
    }

    #[derive(Debug)]
    pub(super) struct LinuxChildScope {
        unit: String,
        cgroup_dir: PathBuf,
        systemctl: Option<PathBuf>,
        runtime_dir: OsString,
        dbus_addr: Option<OsString>,
    }

    impl LinuxChildScope {
        pub(super) fn kill(&self) {
            match std::fs::write(self.cgroup_dir.join("cgroup.kill"), b"1") {
                Ok(()) => return,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
                Err(err) => {
                    log::debug!(
                        "cgroup.kill on {} failed ({err}); falling back to systemctl",
                        self.unit
                    );
                }
            }
            let Some(systemctl) = &self.systemctl else {
                return;
            };
            for args in [
                &["--user", "kill", "--signal=SIGKILL"][..],
                &["--user", "stop", "--no-block"][..],
            ] {
                let mut cmd = crate::process::command(systemctl);
                cmd.args(args)
                    .arg(&self.unit)
                    .env("XDG_RUNTIME_DIR", &self.runtime_dir)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                if let Some(dbus) = &self.dbus_addr {
                    cmd.env("DBUS_SESSION_BUS_ADDRESS", dbus);
                }
                let _ = cmd.status();
            }
        }
    }

    pub fn isolate_children() -> Option<&'static str> {
        MANAGER.get_or_init(SystemdManager::detect).as_ref()?;
        ENABLED.store(true, Ordering::Release);
        Some(AGENT_SLICE)
    }

    fn active_manager() -> Option<&'static SystemdManager> {
        if !ENABLED.load(Ordering::Acquire) {
            return None;
        }
        MANAGER.get()?.as_ref()
    }

    impl SystemdManager {
        fn detect() -> Option<Self> {
            if !Path::new("/sys/fs/cgroup/cgroup.controllers").is_file() {
                log::info!("systemd user scopes off: cgroup v2 hierarchy unavailable");
                return None;
            }
            let own_cgroup = std::fs::read_to_string("/proc/self/cgroup").ok()?;
            let Some(owner) = parse_owner(&own_cgroup) else {
                log::info!("systemd user scopes off: this host is a service of the system manager");
                return None;
            };
            let runtime_dir = detect_runtime_dir()?;
            let dbus_addr = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").filter(|v| !v.is_empty());
            let runtime_path = Path::new(&runtime_dir);
            if dbus_addr.is_none()
                && !runtime_path.join("systemd/private").exists()
                && !runtime_path.join("bus").exists()
            {
                log::info!("systemd user scopes off: no user manager socket in XDG_RUNTIME_DIR");
                return None;
            }
            let systemd_run = crate::find_on_path("systemd-run")?;
            let systemctl = crate::find_on_path("systemctl");

            let probe_unit = format!("tcode-probe-{}.scope", short_uuid());
            let run_probe = |scope_args: &[String]| {
                let mut probe = crate::process::command(&systemd_run);
                probe
                    .env("XDG_RUNTIME_DIR", &runtime_dir)
                    .args(scope_args)
                    .arg(format!("--unit={probe_unit}"))
                    .args([
                        "--",
                        "/bin/sh",
                        "-c",
                        "while IFS= read -r line; do printf '%s\\n' \"$line\"; done </proc/self/cgroup",
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                if let Some(dbus) = &dbus_addr {
                    probe.env("DBUS_SESSION_BUS_ADDRESS", dbus);
                }
                probe.output()
            };
            let mut scope_args = scope_args(&owner);
            let before_254 = scope_args.clone();
            scope_args.push("--expand-environment=no".to_owned());
            let mut probed = run_probe(&scope_args);
            if !probed.as_ref().is_ok_and(|output| output.status.success()) {
                scope_args = before_254;
                probed = run_probe(&scope_args);
            }
            let output = match probed {
                Ok(output) if output.status.success() => output,
                Ok(output) => {
                    log::info!(
                        "systemd user scopes off ({}): {}",
                        output.status,
                        String::from_utf8_lossy(&output.stderr).trim()
                    );
                    return None;
                }
                Err(err) => {
                    log::info!("systemd user scopes off: {err}");
                    return None;
                }
            };
            let stdout = String::from_utf8_lossy(&output.stdout);
            let slice_cgroup_dir = parse_slice_cgroup_dir(&stdout, &probe_unit)?;
            log::info!(
                "isolating child processes in {AGENT_SLICE} ({})",
                slice_cgroup_dir.display()
            );
            Some(Self {
                systemd_run,
                systemctl,
                runtime_dir,
                dbus_addr,
                slice_cgroup_dir,
                scope_args,
            })
        }

        fn new_scope(&self, program: &OsStr) -> (String, ChildScope) {
            let unit = unit_name(program);
            let cgroup_dir = self.slice_cgroup_dir.join(&unit);
            let scope = ChildScope {
                inner: Some(LinuxChildScope {
                    unit: unit.clone(),
                    cgroup_dir,
                    systemctl: self.systemctl.clone(),
                    runtime_dir: self.runtime_dir.clone(),
                    dbus_addr: self.dbus_addr.clone(),
                }),
            };
            (unit, scope)
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    enum Owner {
        UserService(String),
        Session,
    }

    fn parse_owner(cgroup_text: &str) -> Option<Owner> {
        let path = cgroup_text
            .lines()
            .find_map(|line| line.strip_prefix("0::"))?
            .trim();
        let mut units = path.split('/').filter(|unit| unit.ends_with(".service"));
        let Some(outermost) = units.next() else {
            return Some(Owner::Session);
        };
        if !outermost.starts_with("user@") {
            return None;
        }
        Some(match units.next_back() {
            Some(unit) => Owner::UserService(unit.to_owned()),
            None => Owner::Session,
        })
    }

    fn scope_args(owner: &Owner) -> Vec<String> {
        let mut args = [
            "--user",
            "--scope",
            "--quiet",
            "--collect",
            "--property=TimeoutStopSec=10s",
            "--property=Delegate=yes",
        ]
        .map(str::to_owned)
        .to_vec();
        args.push(format!("--slice={AGENT_SLICE}"));
        if let Owner::UserService(unit) = owner {
            args.push(format!("--property=StopPropagatedFrom={unit}"));
            args.push(format!("--property=Before={unit}"));
        }
        args
    }

    fn detect_runtime_dir() -> Option<OsString> {
        if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
            return Some(dir);
        }
        // SAFETY: `geteuid` has no preconditions and is always safe to call.
        let uid = unsafe { libc::geteuid() };
        let fallback = PathBuf::from(format!("/run/user/{uid}"));
        fallback.is_dir().then(|| fallback.into_os_string())
    }

    fn parse_slice_cgroup_dir(cgroup_text: &str, probe_unit: &str) -> Option<PathBuf> {
        let rel = cgroup_text
            .lines()
            .find_map(|line| line.strip_prefix("0::"))?
            .trim()
            .trim_start_matches('/');
        if rel.is_empty() {
            return None;
        }
        let scope_path = Path::new("/sys/fs/cgroup").join(rel);
        if scope_path.file_name()?.to_str()? != probe_unit {
            return None;
        }
        let slice_dir = scope_path.parent()?.to_path_buf();
        (slice_dir.file_name()?.to_str()? == AGENT_SLICE).then_some(slice_dir)
    }

    fn short_uuid() -> String {
        let simple = uuid::Uuid::new_v4().simple().to_string();
        simple[..8].to_owned()
    }

    fn unit_name(program: &OsStr) -> String {
        let raw = Path::new(program)
            .file_stem()
            .and_then(OsStr::to_str)
            .unwrap_or("child");
        let mut label = String::with_capacity(24);
        for ch in raw.chars() {
            if label.len() >= 24 {
                break;
            }
            if ch.is_ascii_alphanumeric() || ch == '_' {
                label.push(ch.to_ascii_lowercase());
            } else if ch == '-' && !label.is_empty() && !label.ends_with('-') {
                label.push('-');
            }
        }
        while label.ends_with('-') {
            label.pop();
        }
        if label.is_empty() {
            label.push_str("child");
        }
        format!("tcode-{label}-{}.scope", short_uuid())
    }

    fn resolve_executable(
        program: &OsStr,
        cwd: Option<&Path>,
        effective_path: Option<&OsStr>,
    ) -> Option<OsString> {
        let bytes = program.as_bytes();
        if bytes.is_empty() {
            return None;
        }
        if bytes.contains(&b'/') {
            let path = Path::new(program);
            if path.is_absolute() {
                return crate::is_executable(path).then(|| program.to_os_string());
            }
            if let Some(cwd) = cwd {
                let candidate = cwd.join(path);
                return crate::is_executable(&candidate).then(|| candidate.into_os_string());
            }
            return crate::is_executable(path).then(|| program.to_os_string());
        }
        let name = program.to_str()?;
        let path_var = effective_path?;
        let resolved = crate::find_on_path_with(name, path_var, None)?;
        crate::is_executable(&resolved).then(|| resolved.into_os_string())
    }

    pub fn try_wrap_command(
        command: &std::process::Command,
    ) -> Option<(std::process::Command, ChildScope)> {
        let manager = active_manager()?;
        let inherited_path = std::env::var_os("PATH");
        let mut effective_path = inherited_path.as_deref();
        let mut has_dbus = false;
        for (key, value) in command.get_envs() {
            if key == "PATH" {
                effective_path = value;
            } else if key == "DBUS_SESSION_BUS_ADDRESS" {
                has_dbus = true;
            }
        }
        let resolved = resolve_executable(
            command.get_program(),
            command.get_current_dir(),
            effective_path,
        )?;
        let (unit, scope) = manager.new_scope(command.get_program());

        let mut wrapped = crate::process::command("/bin/sh");
        wrapped
            .arg("-c")
            .arg(LAUNCH_SCRIPT)
            .arg("tcode-scope")
            .arg(&manager.runtime_dir)
            .arg(&manager.systemd_run)
            .args(&manager.scope_args)
            .arg(format!("--unit={unit}"))
            .arg("--")
            .arg(resolved)
            .args(command.get_args());
        if let Some(dir) = command.get_current_dir() {
            wrapped.current_dir(dir);
        }
        for (key, value) in command.get_envs() {
            match value {
                Some(value) => {
                    wrapped.env(key, value);
                }
                None => {
                    wrapped.env_remove(key);
                }
            }
        }
        if !has_dbus && let Some(dbus) = &manager.dbus_addr {
            wrapped.env("DBUS_SESSION_BUS_ADDRESS", dbus);
        }
        Some((wrapped, scope))
    }

    pub fn scoped_program(
        program: String,
        args: Vec<String>,
        cwd: Option<&Path>,
        mut environment: Vec<(String, String)>,
    ) -> ScopedProgram {
        let passthrough = |program, args, environment| ScopedProgram {
            program,
            args,
            environment,
            scope: None,
        };
        let Some(manager) = active_manager() else {
            return passthrough(program, args, environment);
        };
        let Some(runtime_dir) = manager.runtime_dir.to_str() else {
            return passthrough(program, args, environment);
        };
        let Some(systemd_run) = manager.systemd_run.to_str() else {
            return passthrough(program, args, environment);
        };
        let inherited_path = std::env::var_os("PATH");
        let env_path = environment
            .iter()
            .rev()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| OsStr::new(v.as_str()));
        let effective_path = env_path.or(inherited_path.as_deref());
        let Some(resolved) = resolve_executable(OsStr::new(&program), cwd, effective_path)
            .and_then(|p| p.into_string().ok())
        else {
            return passthrough(program, args, environment);
        };
        let (unit, scope) = manager.new_scope(OsStr::new(&program));
        if !environment
            .iter()
            .any(|(k, _)| k == "DBUS_SESSION_BUS_ADDRESS")
            && let Some(dbus) = manager.dbus_addr.as_ref().and_then(|v| v.to_str())
        {
            environment.push(("DBUS_SESSION_BUS_ADDRESS".to_owned(), dbus.to_owned()));
        }
        let mut wrapped_args = ["-c", LAUNCH_SCRIPT, "tcode-scope", runtime_dir, systemd_run]
            .map(str::to_owned)
            .to_vec();
        wrapped_args.extend(manager.scope_args.iter().cloned());
        wrapped_args.push(format!("--unit={unit}"));
        wrapped_args.push("--".to_owned());
        wrapped_args.push(resolved);
        wrapped_args.extend(args);
        ScopedProgram {
            program: "/bin/sh".to_owned(),
            args: wrapped_args,
            environment,
            scope: Some(scope),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn unit_names_sanitize_program_stems_and_parse_probe_slice_dir() {
            let name = unit_name(OsStr::new("/home/user/.local/bin/Claude.Code--v2"));
            assert!(name.starts_with("tcode-claude-"), "{name}");
            assert!(name.ends_with(".scope"), "{name}");

            let empty = unit_name(OsStr::new("---"));
            assert!(empty.starts_with("tcode-child-"), "{empty}");

            let dir = parse_slice_cgroup_dir(
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-tcode.slice/app-tcode-agents.slice/tcode-probe-1234abcd.scope\n",
                "tcode-probe-1234abcd.scope",
            );
            assert_eq!(
                dir,
                Some(PathBuf::from(
                    "/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/app.slice/app-tcode.slice/app-tcode-agents.slice"
                ))
            );
            assert_eq!(
                parse_slice_cgroup_dir("0::/\n", "tcode-probe-1234abcd.scope"),
                None
            );
        }

        #[test]
        fn scopes_follow_the_user_service_the_host_runs_as() {
            let owner = |path: &str| parse_owner(&format!("0::{path}\n"));
            assert_eq!(
                owner(
                    "/user.slice/user-1000.slice/user@1000.service/app.slice/tcode-headless.service"
                ),
                Some(Owner::UserService("tcode-headless.service".to_owned()))
            );
            assert_eq!(
                owner("/user.slice/user-1000.slice/session-3.scope"),
                Some(Owner::Session)
            );
            assert_eq!(
                owner("/user.slice/user-1000.slice/user@1000.service/tmux-spawn-1.scope"),
                Some(Owner::Session)
            );
            assert_eq!(owner("/system.slice/tcode-headless.service"), None);
        }
    }
}

#[cfg(target_os = "linux")]
use imp::LinuxChildScope;

pub fn isolate_children() -> Option<&'static str> {
    #[cfg(target_os = "linux")]
    {
        imp::isolate_children()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

pub(crate) fn try_wrap_command(
    command: &std::process::Command,
) -> Option<(std::process::Command, ChildScope)> {
    #[cfg(target_os = "linux")]
    {
        imp::try_wrap_command(command)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = command;
        None
    }
}

pub fn scope_command(
    command: std::process::Command,
) -> (std::process::Command, Option<ChildScope>) {
    match try_wrap_command(&command) {
        Some((wrapped, scope)) => (wrapped, Some(scope)),
        None => (command, None),
    }
}

pub fn scoped_program(
    program: String,
    args: Vec<String>,
    cwd: Option<&Path>,
    environment: Vec<(String, String)>,
) -> ScopedProgram {
    #[cfg(target_os = "linux")]
    {
        imp::scoped_program(program, args, cwd, environment)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = cwd;
        ScopedProgram {
            program,
            args,
            environment,
            scope: None,
        }
    }
}
