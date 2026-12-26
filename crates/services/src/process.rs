pub use agent::{ChildScope, ScopedProgram, isolate_children, scope_command, scoped_program};

pub fn resolve_program<S: AsRef<std::ffi::OsStr>>(program: S) -> std::ffi::OsString {
    let program = program.as_ref();
    if !cfg!(windows) {
        return program.to_os_string();
    }
    let Some(name) = program.to_str() else {
        return program.to_os_string();
    };
    if name.contains(['/', '\\']) {
        return program.to_os_string();
    }
    agent::find_on_path(name)
        .map(std::ffi::OsString::from)
        .unwrap_or_else(|| program.to_os_string())
}

pub fn command<S: AsRef<std::ffi::OsStr>>(program: S) -> std::process::Command {
    agent::command(resolve_program(program))
}

pub fn async_command<S: AsRef<std::ffi::OsStr>>(program: S) -> smol::process::Command {
    smol::process::Command::from(command(program))
}

#[cfg(unix)]
pub fn raise_open_file_limit() {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid, writable `rlimit`.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
        log::warn!(
            "could not read the open-file limit: {}",
            std::io::Error::last_os_error()
        );
        return;
    }
    #[cfg(target_vendor = "apple")]
    let target = limit.rlim_max.min(10240);
    #[cfg(not(target_vendor = "apple"))]
    let target = limit.rlim_max;
    if target <= limit.rlim_cur {
        return;
    }
    let raised = libc::rlimit {
        rlim_cur: target,
        rlim_max: limit.rlim_max,
    };
    // SAFETY: `raised` is a valid `rlimit` that does not exceed the hard limit.
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raised) } != 0 {
        log::warn!(
            "could not raise the open-file limit from {} to {target}: {}",
            limit.rlim_cur,
            std::io::Error::last_os_error()
        );
    }
}

#[cfg(not(unix))]
pub fn raise_open_file_limit() {}
