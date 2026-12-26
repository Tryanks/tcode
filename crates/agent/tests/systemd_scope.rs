#![cfg(feature = "process")]

#[cfg(unix)]
use std::io::{BufRead as _, BufReader, Read as _, Write as _};

#[test]
fn child_isolation_preserves_io_exit_errors_and_reaps_double_forked_orphans() {
    const ROLE: &str = "TCODE_TEST_SYSTEMD_SCOPE_ROLE";
    #[cfg(unix)]
    const FIFO: &str = "TCODE_TEST_SYSTEMD_SCOPE_FIFO";

    match std::env::var(ROLE).as_deref() {
        #[cfg(unix)]
        Ok("daemon") => {
            // SAFETY: starts a new session so this daemon leaves its parent's process group.
            unsafe { libc::setsid() };
            let fifo = std::env::var_os(FIFO).unwrap();
            let mut held = std::fs::OpenOptions::new().write(true).open(fifo).unwrap();
            let cgroup = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
            let line = cgroup
                .lines()
                .find_map(|line| line.strip_prefix("0::"))
                .unwrap_or("")
                .trim();
            writeln!(held, "{line}").unwrap();
            held.flush().unwrap();
            loop {
                std::thread::park();
            }
        }
        Ok("leader") => {
            #[cfg(unix)]
            if let Some(fifo) = std::env::var_os(FIFO) {
                let exe = std::env::current_exe().unwrap();
                let mut daemon = agent::command(exe);
                daemon
                    .args([
                        "--exact",
                        "child_isolation_preserves_io_exit_errors_and_reaps_double_forked_orphans",
                        "--quiet",
                        "--nocapture",
                    ])
                    .env(ROLE, "daemon")
                    .env(FIFO, fifo)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                #[expect(
                    clippy::zombie_processes,
                    reason = "leader exits right below so daemon becomes a reparented orphan inside the scope"
                )]
                let _ = daemon.spawn().unwrap();
            }
            let cgroup = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
            let line = cgroup
                .lines()
                .find_map(|line| line.strip_prefix("0::"))
                .unwrap_or("")
                .trim();
            let cwd = std::fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
            println!("cwd={}", cwd.to_string_lossy());
            println!(
                "marker={}",
                std::env::var("TCODE_SCOPE_MARKER").unwrap_or_default()
            );
            println!("cgroup={line}");
            eprintln!("leader-stderr");
            std::process::exit(37);
        }
        _ => {}
    }

    let isolated_slice = agent::isolate_children();

    let missing_path = std::env::temp_dir()
        .join("tcode-missing-dir-for-scope")
        .join("tcode-missing-binary-for-scope");
    let (mut missing, missing_scope) = agent::scope_command(agent::command(missing_path));
    assert!(missing_scope.is_none());
    assert_eq!(
        missing.spawn().unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );

    let work_dir = std::env::temp_dir().join(format!("tcode-scope-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&work_dir).unwrap();
    let canonical_dir = std::fs::canonicalize(&work_dir).unwrap();

    let mut leader = agent::command(std::env::current_exe().unwrap());
    leader
        .args([
            "--exact",
            "child_isolation_preserves_io_exit_errors_and_reaps_double_forked_orphans",
            "--quiet",
            "--nocapture",
        ])
        .current_dir(&work_dir)
        .env(ROLE, "leader")
        .env("TCODE_SCOPE_MARKER", "kept");

    #[cfg(unix)]
    let daemon_reader = isolated_slice.map(|_| {
        let fifo = work_dir.join("daemon.fifo");
        let c_fifo = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `c_fifo` is a valid NUL-terminated path inside `work_dir`.
        assert_eq!(unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) }, 0);
        leader.env(FIFO, &fifo);

        let (daemon_tx, daemon_rx) = std::sync::mpsc::channel();
        let reader_thread = std::thread::spawn(move || {
            let mut reader = BufReader::new(std::fs::File::open(&fifo).unwrap());
            let mut daemon_cgroup = String::new();
            reader.read_line(&mut daemon_cgroup).unwrap();
            daemon_tx.send(daemon_cgroup.trim().to_owned()).unwrap();
            let mut rest = Vec::new();
            reader.read_to_end(&mut rest).unwrap();
        });
        (daemon_rx, reader_thread)
    });

    let (mut scoped_leader, scope) = agent::scope_command(leader);
    assert_eq!(scope.is_some(), isolated_slice.is_some());

    let output = scoped_leader.output().unwrap();
    assert_eq!(output.status.code(), Some(37));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stdout.contains(&format!("cwd={}", canonical_dir.to_string_lossy())),
        "unexpected stdout: {stdout}"
    );
    assert!(
        stdout.contains("marker=kept"),
        "unexpected stdout: {stdout}"
    );
    assert!(
        stderr.contains("leader-stderr"),
        "unexpected stderr: {stderr}"
    );

    #[cfg(unix)]
    if let (Some(slice), Some((daemon_rx, reader_thread))) = (isolated_slice, daemon_reader) {
        assert_eq!(slice, "app-tcode-agents.slice");
        let expected_segment = "/app-tcode.slice/app-tcode-agents.slice/tcode-";
        let leader_cgroup = stdout
            .lines()
            .find_map(|line| line.strip_prefix("cgroup="))
            .unwrap_or("");
        assert!(
            leader_cgroup.contains(expected_segment) && leader_cgroup.ends_with(".scope"),
            "leader ran outside transient scope: {leader_cgroup}"
        );
        let daemon_cgroup = daemon_rx.recv().unwrap();
        assert_eq!(
            daemon_cgroup, leader_cgroup,
            "double-forked daemon escaped leader scope"
        );

        drop(scope);
        reader_thread.join().unwrap();

        let pty_scoped = agent::scoped_program(
            "/bin/sh".into(),
            vec![
                "-c".into(),
                "value=kept; echo \"literal=${value}\"; cat /proc/self/cgroup".into(),
            ],
            Some(&canonical_dir),
            Vec::new(),
        );
        assert!(pty_scoped.scope.is_some());
        let pty_out = agent::command(pty_scoped.program)
            .args(pty_scoped.args)
            .envs(pty_scoped.environment)
            .output()
            .unwrap();
        assert!(pty_out.status.success());
        let pty_cg = String::from_utf8_lossy(&pty_out.stdout);
        assert!(
            pty_cg.contains("literal=kept"),
            "the scope rewrote the command's arguments: {pty_cg}"
        );
        assert!(
            pty_cg.contains(expected_segment),
            "scoped_program ran outside transient scope: {pty_cg}"
        );
        drop(pty_scoped.scope);

        let mut session = agent::command("/bin/sh");
        session
            .args([
                "-c",
                "mkfifo ask answer; (read line <ask; echo \"$line\" >answer) </dev/null >/dev/null 2>&1 &",
            ])
            .current_dir(&work_dir);
        let (mut session, scope) = agent::scope_command(session);
        assert!(session.status().unwrap().success());
        scope.unwrap().leave_running();
        std::fs::write(work_dir.join("ask"), "still here\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(work_dir.join("answer")).unwrap(),
            "still here\n"
        );
    } else {
        drop(scope);
    }

    #[cfg(not(unix))]
    drop(scope);

    let _ = std::fs::remove_dir_all(&work_dir);
}
