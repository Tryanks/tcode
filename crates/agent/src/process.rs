mod systemd;

pub use systemd::{ChildScope, ScopedProgram, isolate_children, scope_command, scoped_program};

use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use smol::channel::Receiver;

use crate::{AgentError, MutexExt as _};

const STDERR_TAIL_LINES: usize = 20;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn keep_own_stdio_from_children() {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle as _;
        use windows::Win32::Foundation::{
            HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation,
        };
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            for handle in [
                std::io::stdin().as_raw_handle(),
                std::io::stdout().as_raw_handle(),
                std::io::stderr().as_raw_handle(),
            ] {
                // SAFETY: these are this process's standard handles, open for
                // its lifetime; a missing one only makes the call fail, which
                // leaves nothing to keep from a child.
                let _ = unsafe {
                    SetHandleInformation(HANDLE(handle), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0))
                };
            }
        });
    }
}

pub fn command<S: AsRef<std::ffi::OsStr>>(program: S) -> std::process::Command {
    keep_own_stdio_from_children();
    let program = program.as_ref();
    let shim = if cfg!(windows) {
        crate::cmd_shim::launch(std::path::Path::new(program))
    } else {
        None
    };
    #[allow(clippy::disallowed_methods)]
    let mut cmd = std::process::Command::new(
        shim.as_ref()
            .map_or(program, |shim| shim.program.as_os_str()),
    );
    if let Some(shim) = shim {
        cmd.args(shim.args);
        if let Some(node_path) = shim.node_path {
            cmd.env("NODE_PATH", node_path);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

pub(crate) struct HarnessCommand {
    command: std::process::Command,
    stdin: Option<Stdio>,
    stdout: Option<Stdio>,
    stderr: Option<Stdio>,
}

impl HarnessCommand {
    pub(crate) fn from_std(command: std::process::Command) -> Self {
        Self {
            command,
            stdin: None,
            stdout: None,
            stderr: None,
        }
    }

    pub(crate) fn arg(&mut self, arg: impl AsRef<std::ffi::OsStr>) -> &mut Self {
        self.command.arg(arg);
        self
    }

    pub(crate) fn args<S: AsRef<std::ffi::OsStr>>(
        &mut self,
        args: impl IntoIterator<Item = S>,
    ) -> &mut Self {
        self.command.args(args);
        self
    }

    pub(crate) fn env(
        &mut self,
        key: impl AsRef<std::ffi::OsStr>,
        value: impl AsRef<std::ffi::OsStr>,
    ) -> &mut Self {
        self.command.env(key, value);
        self
    }

    pub(crate) fn envs<K: AsRef<std::ffi::OsStr>, V: AsRef<std::ffi::OsStr>>(
        &mut self,
        vars: impl IntoIterator<Item = (K, V)>,
    ) -> &mut Self {
        self.command.envs(vars);
        self
    }

    pub(crate) fn env_remove(&mut self, key: impl AsRef<std::ffi::OsStr>) -> &mut Self {
        self.command.env_remove(key);
        self
    }

    pub(crate) fn current_dir(&mut self, dir: impl AsRef<Path>) -> &mut Self {
        self.command.current_dir(dir);
        self
    }

    pub(crate) fn stdin(&mut self, cfg: impl Into<Stdio>) -> &mut Self {
        self.stdin = Some(cfg.into());
        self
    }

    pub(crate) fn stdout(&mut self, cfg: impl Into<Stdio>) -> &mut Self {
        self.stdout = Some(cfg.into());
        self
    }

    pub(crate) fn stderr(&mut self, cfg: impl Into<Stdio>) -> &mut Self {
        self.stderr = Some(cfg.into());
        self
    }

    fn apply_process_group(cmd: &mut std::process::Command) {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            cmd.process_group(0);
        }
        #[cfg(not(unix))]
        let _ = cmd;
    }

    fn apply_stdio_std(
        cmd: &mut std::process::Command,
        stdin: Option<Stdio>,
        stdout: Option<Stdio>,
        stderr: Option<Stdio>,
    ) {
        if let Some(stdin) = stdin {
            cmd.stdin(stdin);
        }
        if let Some(stdout) = stdout {
            cmd.stdout(stdout);
        }
        if let Some(stderr) = stderr {
            cmd.stderr(stderr);
        }
    }

    pub(crate) fn spawn_sync(&mut self) -> std::io::Result<ProcessTree<std::process::Child>> {
        let stdin = self.stdin.take();
        let stdout = self.stdout.take();
        let stderr = self.stderr.take();
        match systemd::try_wrap_command(&self.command) {
            Some((mut wrapped, scope)) => {
                Self::apply_process_group(&mut wrapped);
                Self::apply_stdio_std(&mut wrapped, stdin, stdout, stderr);
                ProcessTree::spawn_with_scope(Some(scope), || wrapped.spawn())
            }
            None => {
                Self::apply_process_group(&mut self.command);
                Self::apply_stdio_std(&mut self.command, stdin, stdout, stderr);
                ProcessTree::spawn_with_scope(None, || self.command.spawn())
            }
        }
    }

    pub(crate) fn spawn_async(&mut self) -> std::io::Result<ProcessTree<smol::process::Child>> {
        let stdin = self.stdin.take();
        let stdout = self.stdout.take();
        let stderr = self.stderr.take();
        let (mut std_cmd, scope) = match systemd::try_wrap_command(&self.command) {
            Some((wrapped, scope)) => (wrapped, Some(scope)),
            None => {
                let replacement = command("");
                (std::mem::replace(&mut self.command, replacement), None)
            }
        };
        Self::apply_process_group(&mut std_cmd);
        let mut async_cmd = smol::process::Command::from(std_cmd);
        if let Some(stdin) = stdin {
            async_cmd.stdin(stdin);
        }
        if let Some(stdout) = stdout {
            async_cmd.stdout(stdout);
        }
        if let Some(stderr) = stderr {
            async_cmd.stderr(stderr);
        }
        ProcessTree::spawn_with_scope(scope, || async_cmd.spawn())
    }
}

pub(crate) fn harness_command<S: AsRef<std::ffi::OsStr>>(program: S) -> HarnessCommand {
    HarnessCommand::from_std(command(program))
}

pub(crate) fn async_harness_command<S: AsRef<std::ffi::OsStr>>(program: S) -> HarnessCommand {
    harness_command(program)
}

pub(crate) trait Leader {
    fn id(&self) -> u32;
    fn kill(&mut self) -> std::io::Result<()>;
    fn try_exit(&mut self) -> std::io::Result<Option<std::process::ExitStatus>>;
}

impl Leader for std::process::Child {
    fn id(&self) -> u32 {
        std::process::Child::id(self)
    }
    fn kill(&mut self) -> std::io::Result<()> {
        std::process::Child::kill(self)
    }
    fn try_exit(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.try_wait()
    }
}

impl Leader for smol::process::Child {
    fn id(&self) -> u32 {
        smol::process::Child::id(self)
    }
    fn kill(&mut self) -> std::io::Result<()> {
        smol::process::Child::kill(self)
    }
    fn try_exit(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.try_status()
    }
}

pub(crate) struct ProcessTree<C: Leader> {
    leader: C,
    entry: u64,
}

static LIVE_TREES: Mutex<std::collections::BTreeMap<u64, TreeHandle>> =
    Mutex::new(std::collections::BTreeMap::new());
static NEXT_TREE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(unix)]
struct TreeHandle {
    leader: u32,
    scope: Option<ChildScope>,
}
#[cfg(windows)]
struct TreeHandle(windows::Win32::Foundation::HANDLE);
#[cfg(not(any(unix, windows)))]
type TreeHandle = ();

// SAFETY: a job handle is a kernel handle usable from any thread; only the
// registry closes it, once it is taken out under the lock.
#[cfg(windows)]
unsafe impl Send for TreeHandle {}

static SPAWNING: std::sync::RwLock<()> = std::sync::RwLock::new(());

fn live_trees() -> std::sync::MutexGuard<'static, std::collections::BTreeMap<u64, TreeHandle>> {
    LIVE_TREES.lock_recover()
}

impl<C: Leader> ProcessTree<C> {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn spawn(start: impl FnOnce() -> std::io::Result<C>) -> std::io::Result<Self> {
        Self::spawn_with_scope(None, start)
    }

    pub(crate) fn spawn_with_scope(
        scope: Option<ChildScope>,
        start: impl FnOnce() -> std::io::Result<C>,
    ) -> std::io::Result<Self> {
        let _unlisted = SPAWNING
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let leader = start()?;
        let entry = NEXT_TREE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Some(handle) = tree_handle(leader.id(), scope) {
            live_trees().insert(entry, handle);
        }
        Ok(Self { leader, entry })
    }

    pub(crate) fn kill(&mut self) -> std::io::Result<()> {
        if let Some(handle) = live_trees().get(&self.entry) {
            stop_tree(handle);
        }
        self.leader.kill()
    }

    pub(crate) fn terminate(&mut self) {
        #[cfg(unix)]
        if let Ok(leader) = libc::pid_t::try_from(self.leader.id())
            && unreaped_child(leader)
        {
            // SAFETY: signalling a process id this process still holds unreaped.
            unsafe { libc::kill(leader, libc::SIGTERM) };
        }
        #[cfg(not(unix))]
        let _ = self.kill();
    }

    pub(crate) fn exited(&self) -> smol::Task<()> {
        let leader = self.leader.id();
        unblock(move || wait_for_exit(leader))
    }

    pub(crate) fn exit_status(&mut self) -> Option<std::process::ExitStatus> {
        #[cfg(unix)]
        if let Ok(leader) = libc::pid_t::try_from(self.leader.id())
            && let Some(status) = peek_exit(leader)
        {
            return status;
        }
        self.leader.try_exit().ok().flatten()
    }
}

#[cfg(unix)]
fn wait_for_exit(leader: u32) {
    loop {
        // SAFETY: `info` is a valid, writable siginfo; WNOWAIT leaves the
        // exit status in place for the child's owner.
        let waited = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(
                libc::P_PID,
                leader as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if waited == 0 || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
        {
            return;
        }
    }
}

#[cfg(windows)]
fn wait_for_exit(leader: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    // SAFETY: the caller's child handle keeps `leader` from being reused
    // while this opens its own handle, which is closed here.
    unsafe {
        if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, leader) {
            WaitForSingleObject(process, INFINITE);
            let _ = CloseHandle(process);
        }
    }
}

#[cfg(not(any(unix, windows)))]
fn wait_for_exit(_leader: u32) {}

#[cfg(unix)]
fn peek_exit(leader: libc::pid_t) -> Option<Option<std::process::ExitStatus>> {
    use std::os::unix::process::ExitStatusExt as _;
    // SAFETY: `info` is a valid, writable siginfo; WNOWAIT leaves the exit
    // status in place, and the si_* readers are valid for a WEXITED result.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        if libc::waitid(
            libc::P_PID,
            leader as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        ) != 0
        {
            return None;
        }
        if info.si_pid() != leader {
            return Some(None);
        }
        let status = info.si_status();
        Some(Some(std::process::ExitStatus::from_raw(
            match info.si_code {
                libc::CLD_EXITED => (status & 0xff) << 8,
                libc::CLD_DUMPED => status | 0x80,
                _ => status,
            },
        )))
    }
}

pub(crate) struct ChildInput<W: Write>(Option<W>);

impl<W: Write> ChildInput<W> {
    pub(crate) fn new(input: W) -> Self {
        Self(Some(input))
    }

    pub(crate) fn close(&mut self) {
        if let Some(mut input) = self.0.take() {
            let _ = input.flush();
        }
    }

    fn open(&mut self) -> std::io::Result<&mut W> {
        self.0
            .as_mut()
            .ok_or_else(|| std::io::ErrorKind::BrokenPipe.into())
    }
}

impl<W: Write> Write for ChildInput<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.open()?.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.open()?.flush()
    }
}

impl<C: Leader> std::ops::Deref for ProcessTree<C> {
    type Target = C;
    fn deref(&self) -> &C {
        &self.leader
    }
}

impl<C: Leader> std::ops::DerefMut for ProcessTree<C> {
    fn deref_mut(&mut self) -> &mut C {
        &mut self.leader
    }
}

impl<C: Leader> Drop for ProcessTree<C> {
    fn drop(&mut self) {
        let _ = self.kill();
        if let Some(handle) = live_trees().remove(&self.entry) {
            release_tree(handle);
        }
    }
}

#[derive(Clone, Default, Debug)]
pub struct SessionProcesses(Arc<Mutex<HeldTrees>>);

#[derive(Default, Debug)]
struct HeldTrees {
    stopped: bool,
    entries: Vec<u64>,
}

impl SessionProcesses {
    fn held(&self) -> std::sync::MutexGuard<'_, HeldTrees> {
        self.0.lock_recover()
    }

    pub(crate) fn hold<C: Leader>(&self, mut tree: ProcessTree<C>) -> ProcessTree<C> {
        let stopped = {
            let mut held = self.held();
            if !held.stopped {
                held.entries.push(tree.entry);
            }
            held.stopped
        };
        if stopped {
            let _ = tree.kill();
        }
        tree
    }

    pub fn stop(&self) {
        let entries = {
            let mut held = self.held();
            held.stopped = true;
            std::mem::take(&mut held.entries)
        };
        let trees = live_trees();
        for entry in entries {
            if let Some(handle) = trees.get(&entry) {
                stop_tree(handle);
            }
        }
    }
}

pub fn stop_every_tree() {
    let _every_spawn_listed = SPAWNING
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for handle in live_trees().values() {
        stop_tree(handle);
    }
}

#[cfg(unix)]
fn tree_handle(pid: u32, scope: Option<ChildScope>) -> Option<TreeHandle> {
    Some(TreeHandle { leader: pid, scope })
}

#[cfg(windows)]
fn tree_handle(pid: u32, _scope: Option<ChildScope>) -> Option<TreeHandle> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};
    // SAFETY: plain Win32 calls on handles this function owns; every handle
    // is closed on each path that does not hand it to the registry.
    unsafe {
        let job = CreateJobObjectW(None, windows::core::PCWSTR::null()).ok()?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let assigned = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        )
        .and_then(|()| OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid))
        .and_then(|process| {
            let assigned = AssignProcessToJobObject(job, process);
            let _ = CloseHandle(process);
            assigned
        });
        if let Err(error) = assigned {
            log::warn!("harness process {pid} runs outside a job object: {error}");
            let _ = CloseHandle(job);
            return None;
        }
        Some(TreeHandle(job))
    }
}

#[cfg(not(any(unix, windows)))]
fn tree_handle(_pid: u32, _scope: Option<ChildScope>) -> Option<TreeHandle> {
    None
}

#[cfg(windows)]
fn stop_tree(job: &TreeHandle) {
    // SAFETY: the registry keeps the job handle open while it is listed.
    let _ = unsafe { windows::Win32::System::JobObjects::TerminateJobObject(job.0, 1) };
}

#[cfg(windows)]
fn release_tree(job: TreeHandle) {
    // SAFETY: the handle was just taken out of the registry, its only owner.
    let _ = unsafe { windows::Win32::Foundation::CloseHandle(job.0) };
}

#[cfg(not(windows))]
fn release_tree(_handle: TreeHandle) {}

#[cfg(not(any(unix, windows)))]
fn stop_tree(_handle: &TreeHandle) {}

#[cfg(unix)]
fn stop_tree(handle: &TreeHandle) {
    if let Some(scope) = &handle.scope {
        scope.kill();
    }
    let Ok(leader) = libc::pid_t::try_from(handle.leader) else {
        return;
    };
    if !unreaped_child(leader) {
        return;
    }
    let mut tree = vec![leader];
    // SAFETY: signalling a process id this process still holds unreaped.
    unsafe { libc::kill(leader, libc::SIGSTOP) };
    for _ in 0..16 {
        let found: Vec<_> = descendants(leader)
            .into_iter()
            .filter(|pid| !tree.contains(pid))
            .collect();
        if found.is_empty() {
            break;
        }
        for &pid in &found {
            // SAFETY: a descendant of a stopped, unreaped child of this
            // process, which nothing else can reap and reuse before the kill.
            unsafe { libc::kill(pid, libc::SIGSTOP) };
        }
        tree.extend(found);
    }
    // SAFETY: reading this process's own group.
    let own_group = unsafe { libc::getpgrp() };
    for &pid in &tree {
        // SAFETY: as above; a group is signalled only when one of the tree's
        // processes leads it. The leader's own group is signalled even after
        // the leader has exited: only the leader could have made a group with
        // its id, and that id stays reserved while the leader is unreaped.
        if pid != own_group && (pid == leader || unsafe { libc::getpgid(pid) } == pid) {
            unsafe { libc::killpg(pid, libc::SIGKILL) };
        }
    }
    for &pid in &tree {
        // SAFETY: as above.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
}

#[cfg(unix)]
fn unreaped_child(pid: libc::pid_t) -> bool {
    // SAFETY: `info` is a valid, writable siginfo; WNOWAIT leaves any exit
    // status in place for the child's owner.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        ) == 0
    }
}

#[cfg(target_vendor = "apple")]
fn descendants(root: libc::pid_t) -> Vec<libc::pid_t> {
    let mut found = Vec::new();
    let mut pending = vec![root];
    while let Some(parent) = pending.pop() {
        let mut children = vec![0 as libc::pid_t; 1024];
        // SAFETY: the buffer holds `children.len()` pids and its size in
        // bytes is passed with it.
        let count = unsafe {
            libc::proc_listchildpids(
                parent,
                children.as_mut_ptr().cast(),
                std::mem::size_of_val(children.as_slice()) as libc::c_int,
            )
        };
        let count = usize::try_from(count).unwrap_or(0).min(children.len());
        for &child in &children[..count] {
            if child > 0 && !found.contains(&child) {
                found.push(child);
                pending.push(child);
            }
        }
    }
    found
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn descendants(root: libc::pid_t) -> Vec<libc::pid_t> {
    let mut parents = Vec::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<libc::pid_t>().ok())
        else {
            continue;
        };
        let Some(parent) = std::fs::read_to_string(entry.path().join("stat"))
            .ok()
            .and_then(|stat| {
                let (_, fields) = stat.rsplit_once(')')?;
                fields
                    .split_whitespace()
                    .nth(1)?
                    .parse::<libc::pid_t>()
                    .ok()
            })
        else {
            continue;
        };
        parents.push((pid, parent));
    }
    let mut found = Vec::new();
    let mut pending = vec![root];
    while let Some(parent) = pending.pop() {
        for &(pid, _) in parents.iter().filter(|(_, of)| *of == parent) {
            if !found.contains(&pid) {
                found.push(pid);
                pending.push(pid);
            }
        }
    }
    found
}

#[cfg(all(
    unix,
    not(any(target_vendor = "apple", target_os = "linux", target_os = "android"))
))]
fn descendants(_root: libc::pid_t) -> Vec<libc::pid_t> {
    Vec::new()
}

pub(crate) struct LaunchFile(std::path::PathBuf);

impl LaunchFile {
    pub(crate) fn write(prefix: &str, extension: &str, text: &str) -> std::io::Result<Self> {
        let path =
            std::env::temp_dir().join(format!("{prefix}-{}.{extension}", uuid::Uuid::new_v4()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&path)?;
        let written = Self(path);
        file.write_all(text.as_bytes())?;
        Ok(written)
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for LaunchFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub(crate) fn refuse_batch_line_breaks<'a>(
    program: &std::ffi::OsStr,
    mut args: impl Iterator<Item = &'a std::ffi::OsStr>,
) -> Result<(), AgentError> {
    let program = std::path::Path::new(program);
    let batch = program
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("bat")
        });
    if cfg!(windows)
        && batch
        && args.any(|arg| {
            arg.as_encoded_bytes()
                .iter()
                .any(|byte| matches!(byte, b'\r' | b'\n'))
        })
    {
        return Err(AgentError::BatchLineBreak {
            program: program.to_path_buf(),
        });
    }
    Ok(())
}

pub async fn tree_output(command: std::process::Command) -> std::io::Result<std::process::Output> {
    held_output(command, &SessionProcesses::default()).await
}

pub(crate) async fn held_output(
    command: std::process::Command,
    processes: &SessionProcesses,
) -> std::io::Result<std::process::Output> {
    use smol::io::AsyncReadExt as _;
    let mut command = HarnessCommand::from_std(command);
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    async fn read_all(pipe: Option<impl smol::io::AsyncRead + Unpin>) -> std::io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            pipe.read_to_end(&mut bytes).await?;
        }
        Ok(bytes)
    }
    let mut child = processes.hold(command.spawn_async()?);
    let (stdout, stderr) =
        smol::future::try_zip(read_all(child.stdout.take()), read_all(child.stderr.take())).await?;
    let status = child.status().await?;
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

pub async fn tree_stderr(
    command: std::process::Command,
    stop: &Receiver<()>,
    mut heard: impl FnMut(&[u8]),
) -> std::io::Result<Option<std::process::ExitStatus>> {
    use smol::io::AsyncReadExt as _;
    let mut command = HarnessCommand::from_std(command);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = command.spawn_async()?;
    let mut stderr = child.stderr.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
    let mut stopped = false;
    let mut chunk = [0; 4096];
    loop {
        let read = smol::future::or(async { Some(stderr.read(&mut chunk).await) }, async {
            if stopped {
                smol::future::pending::<()>().await;
            }
            let _ = stop.recv().await;
            None
        })
        .await;
        match read {
            Some(Ok(0)) => break,
            Some(Ok(length)) => heard(&chunk[..length]),
            Some(Err(error)) => return Err(error),
            None => {
                stopped = true;
                child.kill()?;
            }
        }
    }
    let status = child.status().await?;
    Ok((!stopped).then_some(status))
}

#[allow(clippy::disallowed_methods)]
pub(crate) fn unblock<T, F>(f: F) -> smol::Task<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    smol::unblock(f)
}

pub(crate) async fn probe_version(
    binary: &std::path::Path,
    launch_env: &crate::LaunchEnv,
    provider: crate::ProviderKind,
    processes: &SessionProcesses,
) -> Option<(u32, u32, u32)> {
    let mut command = command(binary);
    command.arg("--version");
    if provider == crate::ProviderKind::ClaudeCode {
        command
            .env_remove("CLAUDECODE")
            .env_remove("CLAUDE_CODE_ENTRYPOINT");
    }
    for (key, value) in launch_env.pairs(provider) {
        command.env(key, value);
    }
    let output = held_output(command, processes).await.ok()?;
    crate::parse_semver(&String::from_utf8_lossy(&output.stdout))
}

pub(crate) enum ChildOutput {
    Line(String),
    Eof,
    Error(String),
}

pub(crate) fn spawn_line_reader(
    stdout: impl Read + Send + 'static,
    thread_name: &str,
    error_prefix: Option<&'static str>,
    skip_empty: bool,
) -> (Receiver<ChildOutput>, std::io::Result<()>) {
    let (sender, receiver) = smol::channel::unbounded();
    let spawned = std::thread::Builder::new()
        .name(thread_name.into())
        .spawn(move || {
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(line) => {
                        if (!skip_empty || !line.trim().is_empty())
                            && sender.send_blocking(ChildOutput::Line(line)).is_err()
                        {
                            return;
                        }
                    }
                    Err(err) => {
                        let error = match error_prefix {
                            Some(prefix) => format!("{prefix}: {err}"),
                            None => err.to_string(),
                        };
                        let _ = sender.send_blocking(ChildOutput::Error(error));
                        return;
                    }
                }
            }
            let _ = sender.send_blocking(ChildOutput::Eof);
        })
        .map(|_| ());
    (receiver, spawned)
}

pub(crate) fn send_json(
    writer: &mut impl Write,
    value: &Value,
    serialization_context: Option<&str>,
) -> Result<(), AgentError> {
    serde_json::to_writer(&mut *writer, value).map_err(|err| {
        AgentError::Protocol(match serialization_context {
            Some(context) => format!("{context}: {err}"),
            None => err.to_string(),
        })
    })?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

#[derive(Clone, Default)]
pub(crate) struct StderrTail {
    lines: Arc<Mutex<Vec<String>>>,
    readers: Arc<Mutex<Vec<std::thread::JoinHandle<()>>>>,
}

impl StderrTail {
    pub(crate) fn spawn(
        &self,
        reader: impl Read + Send + 'static,
        thread_name: &str,
        log_prefix: &'static str,
    ) -> std::io::Result<()> {
        let tail = self.clone();
        let reader = std::thread::Builder::new()
            .name(thread_name.into())
            .spawn(move || {
                for line in BufReader::new(reader).lines().map_while(Result::ok) {
                    log::debug!("{log_prefix}: {line}");
                    tail.push(line);
                }
            })?;
        self.readers.lock().unwrap().push(reader);
        Ok(())
    }

    pub(crate) async fn drain_async<R: smol::io::AsyncRead + Unpin>(
        tail: Option<Self>,
        reader: R,
        prefix: &str,
        warn: bool,
    ) {
        use smol::{
            io::{AsyncBufReadExt as _, BufReader as AsyncBufReader},
            stream::StreamExt as _,
        };
        let mut lines = AsyncBufReader::new(reader).lines();
        while let Some(Ok(line)) = lines.next().await {
            if let Some(tail) = &tail {
                if warn && line.trim().is_empty() {
                    continue;
                }
                if warn {
                    log::warn!("{prefix}: {line}");
                } else {
                    log::debug!("{prefix}: {line}");
                }
                tail.push(line);
            }
        }
    }

    pub(crate) fn push(&self, line: String) {
        let mut lines = self.lines.lock().unwrap();
        if lines.len() == STDERR_TAIL_LINES {
            lines.remove(0);
        }
        lines.push(line);
    }

    pub(crate) fn append_to(&self, mut message: String, separator: &str) -> String {
        let tail = self.text();
        if !tail.trim().is_empty() {
            message.push_str(separator);
            message.push_str(&tail);
        }
        message
    }

    fn text(&self) -> String {
        let readers = std::mem::take(&mut *self.readers.lock().unwrap());
        for reader in readers {
            let _ = reader.join();
        }
        self.lines.lock().unwrap().join("\n")
    }
}

pub(crate) struct PipedChild<C: Leader, I, O, E> {
    pub child: ProcessTree<C>,
    pub stdin: I,
    pub stdout: O,
    pub stderr: E,
}

pub(crate) type AsyncPipes = PipedChild<
    smol::process::Child,
    smol::process::ChildStdin,
    smol::process::ChildStdout,
    smol::process::ChildStderr,
>;

fn missing_pipe<T>(pipe: Option<T>, label: &str, stream: &str) -> Result<T, AgentError> {
    pipe.ok_or_else(|| AgentError::Spawn(format!("{label} child {stream} missing")))
}

macro_rules! define_spawn_piped {
    ($fn_name:ident, $spawn_method:ident, $child:ty, $stdin:ty, $stdout:ty, $stderr:ty) => {
        pub(crate) fn $fn_name(
            cmd: &mut HarnessCommand,
            provider: crate::ProviderKind,
            launch_env: &crate::LaunchEnv,
            binary: &Path,
            label: &str,
            processes: Option<&SessionProcesses>,
        ) -> Result<PipedChild<$child, $stdin, $stdout, $stderr>, AgentError> {
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            for (key, value) in launch_env.pairs(provider) {
                cmd.env(key, value);
            }
            refuse_batch_line_breaks(cmd.command.get_program(), cmd.command.get_args())?;
            let tree = cmd.$spawn_method().map_err(|err| {
                AgentError::Spawn(format!("spawning `{}`: {err}", binary.display()))
            })?;
            let mut child = match processes {
                Some(processes) => processes.hold(tree),
                None => tree,
            };
            Ok(PipedChild {
                stdin: missing_pipe(child.stdin.take(), label, "stdin")?,
                stdout: missing_pipe(child.stdout.take(), label, "stdout")?,
                stderr: missing_pipe(child.stderr.take(), label, "stderr")?,
                child,
            })
        }
    };
}

define_spawn_piped!(
    spawn_piped_sync,
    spawn_sync,
    std::process::Child,
    std::process::ChildStdin,
    std::process::ChildStdout,
    std::process::ChildStderr
);

define_spawn_piped!(
    spawn_piped_async,
    spawn_async,
    smol::process::Child,
    smol::process::ChildStdin,
    smol::process::ChildStdout,
    smol::process::ChildStderr
);

#[derive(Default)]
pub(crate) struct JsonlTailer {
    pub path: PathBuf,
    pub offset: u64,
}

impl JsonlTailer {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path, offset: 0 }
    }

    pub(crate) fn read_lines(&mut self, mut on_line: impl FnMut(&str)) -> std::io::Result<()> {
        let mut file = std::fs::File::open(&self.path)?;
        let len = file.metadata()?.len();
        if len < self.offset {
            self.offset = 0;
        }
        if len <= self.offset {
            return Ok(());
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut reader = BufReader::new(file);
        let mut line = String::new();
        loop {
            line.clear();
            let bytes = reader.read_line(&mut line)?;
            if bytes == 0 || !line.ends_with('\n') {
                return Ok(());
            }
            self.offset += bytes as u64;
            on_line(&line);
        }
    }

    pub(crate) fn read_json<T: serde::de::DeserializeOwned>(
        &mut self,
        mut on_item: impl FnMut(T),
    ) -> std::io::Result<()> {
        self.read_lines(|line| {
            let trimmed = line.trim();
            if !trimmed.is_empty()
                && let Ok(item) = serde_json::from_str::<T>(trimmed)
            {
                on_item(item);
            }
        })
    }
}

#[cfg(test)]
pub(crate) const TEST_ECHO_READY: &str = "TCODE_TEST_ECHO_READY";

#[cfg(test)]
pub(crate) fn test_echo_command() -> std::process::Command {
    let mut child = command(std::env::current_exe().unwrap());
    child
        .args([
            "--exact",
            "process::tests::echo_child",
            "--quiet",
            "--nocapture",
        ])
        .env("TCODE_TEST_ECHO_CHILD", "1");
    child
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn stopping_a_harness_stops_the_work_it_started_out_of_its_group() {
        const ROLE: &str = "TCODE_TEST_TREE_ROLE";
        let this_test = |child: &mut std::process::Command, role: &str| {
            child
                .args([
                    "--exact",
                    "process::tests::stopping_a_harness_stops_the_work_it_started_out_of_its_group",
                    "--quiet",
                    "--nocapture",
                ])
                .env(ROLE, role);
        };
        let exe = std::env::current_exe().unwrap();
        let wait_for_stdin = || std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        match std::env::var(ROLE).as_deref() {
            Ok("work") => {
                let _ = wait_for_stdin();
                return;
            }
            Ok("harness") => {
                use std::os::unix::process::CommandExt as _;
                let mut cmd = command(exe);
                this_test(&mut cmd, "work");
                let mut work = cmd.process_group(0).spawn().unwrap();
                println!("work {}", work.id());
                let _ = wait_for_stdin();
                let _ = work.kill();
                let _ = work.wait();
                return;
            }
            _ => {}
        }

        let mut cmd = harness_command(&exe);
        this_test(&mut cmd.command, "harness");
        let mut harness = cmd
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn_sync()
            .unwrap();
        let _stdin = harness.stdin.take();
        let mut output = BufReader::new(harness.stdout.take().unwrap()).lines();
        let work = output
            .find_map(|line| line.unwrap().strip_prefix("work ")?.parse::<u32>().ok())
            .unwrap();

        harness.kill().unwrap();
        harness.wait().unwrap();

        let (closed, everyone_gone) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            output.for_each(drop);
            let _ = closed.send(());
        });
        everyone_gone
            .recv()
            .unwrap_or_else(|_| panic!("the harness's background work {work} outlived it"));
    }

    #[cfg(unix)]
    #[test]
    fn a_harness_asked_to_stop_is_left_to_exit_and_the_work_it_leaves_is_killed_after() {
        use std::os::unix::process::ExitStatusExt as _;
        const ROLE: &str = "TCODE_TEST_GRACEFUL_ROLE";
        let this_test = |child: &mut std::process::Command, role: &str| {
            child
                .args([
                    "--exact",
                    "process::tests::a_harness_asked_to_stop_is_left_to_exit_and_the_work_it_leaves_is_killed_after",
                    "--quiet",
                    "--nocapture",
                ])
                .env(ROLE, role);
        };
        let exe = std::env::current_exe().unwrap();
        let wait_for_stdin = || std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        match std::env::var(ROLE).as_deref() {
            Ok("work") => {
                let _ = wait_for_stdin();
                return;
            }
            Ok("harness") => {
                let mut cmd = command(exe);
                this_test(&mut cmd, "work");
                let mut work = cmd.spawn().unwrap();
                println!("work {}", work.id());
                let _ = work.wait();
                return;
            }
            _ => {}
        }

        let mut cmd = harness_command(&exe);
        this_test(&mut cmd.command, "harness");
        let mut harness = cmd
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn_sync()
            .unwrap();
        let _stdin = harness.stdin.take();
        let mut output = BufReader::new(harness.stdout.take().unwrap()).lines();
        let work = output
            .find_map(|line| line.unwrap().strip_prefix("work ")?.parse::<u32>().ok())
            .unwrap();

        harness.terminate();
        smol::block_on(harness.exited());
        assert_eq!(
            harness.exit_status().and_then(|status| status.signal()),
            Some(libc::SIGTERM)
        );

        let _ = harness.kill();
        harness.wait().unwrap();
        let (closed, everyone_gone) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            output.for_each(drop);
            let _ = closed.send(());
        });
        everyone_gone
            .recv()
            .unwrap_or_else(|_| panic!("the work {work} the harness left outlived it"));
    }

    #[test]
    fn stopping_a_session_kills_its_harness_whatever_it_waits_on() {
        const ROLE: &str = "TCODE_TEST_SESSION_HARNESS";
        if std::env::var_os(ROLE).is_some() {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            return;
        }
        let harness = || {
            let mut child = harness_command(std::env::current_exe().unwrap());
            child
                .args([
                    "--exact",
                    "process::tests::stopping_a_session_kills_its_harness_whatever_it_waits_on",
                    "--quiet",
                ])
                .env(ROLE, "1")
                .stdin(std::process::Stdio::piped());
            child.spawn_sync().unwrap()
        };
        let processes = SessionProcesses::default();
        let mut running = processes.hold(harness());
        let _stdin = running.stdin.take();

        processes.stop();
        assert!(!running.wait().unwrap().success());

        let mut late = processes.hold(harness());
        let _stdin = late.stdin.take();
        assert!(!late.wait().unwrap().success());
    }

    #[cfg(unix)]
    #[test]
    fn dropping_a_management_command_stops_it() {
        const ROLE: &str = "TCODE_TEST_PARKED_COMMAND";
        if let Some(fifo) = std::env::var_os(ROLE) {
            let mut held = std::fs::OpenOptions::new().write(true).open(fifo).unwrap();
            writeln!(held, "parked").unwrap();
            loop {
                std::thread::park();
            }
        }
        let fifo = std::env::temp_dir().join(format!("tcode-parked-{}", uuid::Uuid::new_v4()));
        let path = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: a NUL-terminated path this test owns.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        let mut command = command(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "process::tests::dropping_a_management_command_stops_it",
                "--quiet",
            ])
            .env(ROLE, &fifo);
        let running = smol::spawn(tree_output(command));
        let mut held = BufReader::new(std::fs::File::open(&fifo).unwrap());
        let mut line = String::new();
        held.read_line(&mut line).unwrap();
        assert_eq!(line, "parked\n");

        drop(running);
        held.read_to_string(&mut line).unwrap();
        std::fs::remove_file(&fifo).unwrap();
    }

    #[test]
    fn echo_child() {
        if std::env::var_os("TCODE_TEST_ECHO_CHILD").is_none() {
            return;
        }
        let mut output = std::io::stdout().lock();
        writeln!(output, "{TEST_ECHO_READY}").unwrap();
        output.flush().unwrap();
        for line in std::io::stdin().lock().lines() {
            writeln!(output, "{}", line.unwrap()).unwrap();
            output.flush().unwrap();
        }
    }
}
