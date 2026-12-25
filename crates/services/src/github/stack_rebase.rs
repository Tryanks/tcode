use std::path::{Path, PathBuf};
use tcode_core::pull_request::{StackRebaseFailure, StackRebaseGitStep, StackRebaseStep};

pub type Stop = smol::channel::Receiver<()>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebaseLayer {
    pub number: u64,
    pub branch: String,
    pub head: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    name: String,
    email: String,
}

impl Identity {
    pub fn new(name: impl Into<String>, email: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            email: email.into(),
        }
    }
}

pub fn identity() -> Option<Identity> {
    let dir = std::env::temp_dir();
    let (_running, stop) = smol::channel::bounded(1);
    let read = |key: &str| match git(&dir, &[], &["config", "--get", key], &stop) {
        Run::Exited {
            ok: true, stdout, ..
        } => Some(stdout.trim().to_owned()).filter(|value| !value.is_empty()),
        _ => None,
    };
    Some(Identity::new(read("user.name")?, read("user.email")?))
}

enum Run {
    Exited {
        ok: bool,
        stdout: String,
        stderr: String,
    },
    Stopped,
    Failed(String),
}

fn git(dir: &Path, env: &[(String, String)], args: &[&str], stop: &Stop) -> Run {
    if stop.is_closed() {
        return Run::Stopped;
    }
    let mut command = crate::process::command("git");
    command
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .env("LANGUAGE", "")
        .envs(env.iter().map(|(key, value)| (key, value)));
    crate::proxy::apply_to_command(&mut command);
    smol::block_on(smol::future::or(
        async {
            match agent::tree_output(command).await {
                Ok(output) => Run::Exited {
                    ok: output.status.success(),
                    stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                    stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
                },
                Err(error) => Run::Failed(error.to_string()),
            }
        },
        async {
            let _ = stop.recv().await;
            Run::Stopped
        },
    ))
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn cascade(
    remote: &str,
    token: &str,
    identity: &Identity,
    base: &str,
    layers: &[RebaseLayer],
    stop: &Stop,
    mut progress: impl FnMut(usize, StackRebaseStep),
) -> Vec<StackRebaseStep> {
    let mut steps = vec![StackRebaseStep::Waiting; layers.len()];
    if layers.is_empty() {
        return steps;
    }
    let mut set = |steps: &mut Vec<StackRebaseStep>, index: usize, step: StackRebaseStep| {
        steps[index] = step.clone();
        progress(index, step);
    };
    let fail = |steps: &mut Vec<StackRebaseStep>,
                set: &mut dyn FnMut(&mut Vec<StackRebaseStep>, usize, StackRebaseStep),
                index: usize,
                reason: StackRebaseFailure| {
        set(steps, index, StackRebaseStep::Failed { reason });
        for above in index + 1..layers.len() {
            set(steps, above, StackRebaseStep::NotStarted);
        }
    };
    let git_failure = |step: StackRebaseGitStep, run: Run| match run {
        Run::Stopped => StackRebaseFailure::Stopped,
        Run::Exited { stderr, .. } => StackRebaseFailure::Git {
            step,
            message: stderr.trim().lines().last().unwrap_or_default().to_owned(),
        },
        Run::Failed(message) => StackRebaseFailure::Git { step, message },
    };
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "tcode-stack-rebase-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )));
    if let Err(error) = std::fs::create_dir_all(&scratch.0) {
        fail(
            &mut steps,
            &mut set,
            0,
            StackRebaseFailure::Git {
                step: StackRebaseGitStep::Preparing,
                message: error.to_string(),
            },
        );
        return steps;
    }
    use base64::Engine as _;
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"));
    let config = [
        ("user.name".to_owned(), identity.name.clone()),
        ("user.email".to_owned(), identity.email.clone()),
        (
            format!("http.{remote}.extraheader"),
            format!("AUTHORIZATION: basic {basic}"),
        ),
    ];
    let mut env = vec![("GIT_CONFIG_COUNT".to_owned(), config.len().to_string())];
    for (index, (key, value)) in config.into_iter().enumerate() {
        env.push((format!("GIT_CONFIG_KEY_{index}"), key));
        env.push((format!("GIT_CONFIG_VALUE_{index}"), value));
    }
    let run = |args: &[&str]| git(&scratch.0, &env, args, stop);
    let ok = |run: &Run| matches!(run, Run::Exited { ok: true, .. });
    let output = |run: Run| match run {
        Run::Exited { stdout, .. } => stdout.trim().to_owned(),
        _ => String::new(),
    };

    let mut refspecs = vec![format!("+refs/heads/{base}:refs/remotes/origin/{base}")];
    refspecs.extend(
        layers
            .iter()
            .map(|layer| format!("+refs/heads/{0}:refs/remotes/origin/{0}", layer.branch)),
    );
    let result = (|| -> Result<(), (usize, StackRebaseFailure)> {
        let step = |index: usize, kind: StackRebaseGitStep, args: &[&str]| {
            let result = run(args);
            if ok(&result) {
                Ok(output(result))
            } else {
                Err((index, git_failure(kind, result)))
            }
        };
        step(0, StackRebaseGitStep::Preparing, &["init", "--quiet"])?;
        step(
            0,
            StackRebaseGitStep::Preparing,
            &["remote", "add", "origin", remote],
        )?;
        let mut fetch = vec!["fetch", "--quiet", "--no-tags", "origin"];
        fetch.extend(refspecs.iter().map(String::as_str));
        step(0, StackRebaseGitStep::Fetching, &fetch)?;

        let base_ref = format!("origin/{base}");
        let mut parent_old = base_ref.clone();
        let mut parent_new = base_ref;
        for (index, layer) in layers.iter().enumerate() {
            set(&mut steps, index, StackRebaseStep::Rebasing);
            let upstream = if index == 0 {
                step(
                    index,
                    StackRebaseGitStep::ForkPoint,
                    &["merge-base", &parent_old, &layer.head],
                )?
            } else {
                parent_old.clone()
            };
            step(
                index,
                StackRebaseGitStep::CheckingOut,
                &["checkout", "--quiet", "--detach", &layer.head],
            )?;
            match run(&["rebase", "--quiet", "--onto", &parent_new, &upstream]) {
                Run::Exited { ok: true, .. } => {}
                Run::Exited { ok: false, .. } => {
                    let _ = run(&["rebase", "--abort"]);
                    return Err((index, StackRebaseFailure::Conflict));
                }
                failed => {
                    let _ = run(&["rebase", "--abort"]);
                    return Err((index, git_failure(StackRebaseGitStep::Rebasing, failed)));
                }
            }
            let rebased = step(index, StackRebaseGitStep::Rebasing, &["rev-parse", "HEAD"])?;
            if rebased == layer.head {
                set(&mut steps, index, StackRebaseStep::AlreadyCurrent);
            } else {
                set(&mut steps, index, StackRebaseStep::Pushing);
                let lease = format!(
                    "--force-with-lease=refs/heads/{}:{}",
                    layer.branch, layer.head
                );
                let target = format!("{rebased}:refs/heads/{}", layer.branch);
                match run(&["push", "--quiet", &lease, "origin", &target]) {
                    Run::Exited { ok: true, .. } => set(
                        &mut steps,
                        index,
                        StackRebaseStep::Pushed {
                            from: layer.head.clone(),
                            to: rebased.clone(),
                        },
                    ),
                    Run::Exited { stderr, .. } if stderr.contains("stale info") => {
                        return Err((index, StackRebaseFailure::LeaseRefused));
                    }
                    Run::Stopped => return Err((index, StackRebaseFailure::PushUnconfirmed)),
                    failed => {
                        return Err((index, git_failure(StackRebaseGitStep::Pushing, failed)));
                    }
                }
            }
            parent_old = layer.head.clone();
            parent_new = rebased;
        }
        Ok(())
    })();
    if let Err((index, failure)) = result {
        fail(&mut steps, &mut set, index, failure);
    }
    steps
}
