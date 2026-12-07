use super::tests::PipeHost;
use super::*;
use agent::ProviderKind;
use std::path::PathBuf;
use tcode_core::project::{IndexFile, Project, SessionMeta, WorktreeInfo};
use tcode_protocol::test_support::cmd;
use tcode_services::store::Mutation;

struct Fixture {
    pipe: PipeHost,
    project: Project,
}

fn fixture() -> Fixture {
    let mut project = None;
    let pipe = PipeHost::new(
        "project-root",
        |store, root| {
            let p = Project::from_root(root.join("old"));
            let mut mutations = vec![Mutation::upsert_project(p.clone())];
            std::fs::create_dir_all(root.join("old/src")).unwrap();
            std::fs::write(root.join("old/src/main.rs"), "fn main() {}\n").unwrap();
            std::fs::create_dir_all(root.join("worktrees/wt")).unwrap();
            for (id, cwd, worktree) in [
                ("root", root.join("old"), None),
                ("sub", root.join("old/src"), None),
                (
                    "wt",
                    root.join("worktrees/wt"),
                    Some(WorktreeInfo {
                        root_project_path: root.join("old"),
                        base: "main".into(),
                        branch: "tcode/wt".into(),
                    }),
                ),
            ] {
                let mut meta = SessionMeta::new(ProviderKind::Codex, cwd, None);
                meta.id = id.into();
                meta.title = id.into();
                meta.project_id = Some(p.id.clone());
                meta.worktree = worktree;
                meta.resume_cursor =
                    Some(agent::ResumeCursor(serde_json::json!({"thread_id": id})));
                mutations.push(Mutation::upsert_meta(meta));
            }
            store.apply(&mutations).unwrap();
            project = Some(p);
        },
        HostServices::default(),
    );
    let project = project.unwrap();
    pipe.sub(Topic::Index);
    Fixture { pipe, project }
}

fn set_root(fixture: &Fixture, root: PathBuf, move_files: bool) -> Result<(), ProtocolError> {
    fixture
        .pipe
        .link
        .command_blocking(Command::SetProjectRoot {
            project_id: fixture.project.id.clone(),
            root,
            move_files,
        })
        .map(|response| assert_eq!(response, CommandResponse::Unit))
}

fn stored(fixture: Fixture) -> IndexFile {
    let dir = fixture.pipe.shutdown();
    SessionStore::open_at(dir.path().to_path_buf())
        .unwrap()
        .read_file()
        .unwrap()
}

fn cwds(stored: &IndexFile) -> Vec<(String, PathBuf, Option<String>)> {
    let mut metas: Vec<_> = stored
        .sessions
        .iter()
        .cloned()
        .map(|m| (m.id, m.cwd, m.project_id))
        .collect();
    metas.sort();
    metas
}

#[test]
fn moving_a_project_carries_its_directory_and_threads_to_the_new_root() {
    let fixture = fixture();
    let temp = fixture.pipe.dir.path().to_path_buf();
    let new_root = temp.join("moved");
    set_root(&fixture, new_root.clone(), true).unwrap();

    assert!(!fixture.project.root.exists());
    assert_eq!(
        std::fs::read_to_string(new_root.join("src/main.rs")).unwrap(),
        "fn main() {}\n"
    );
    let ServerEvent::IndexUpsertProject(project) = fixture
        .pipe
        .next(|e| matches!(e, ServerEvent::IndexUpsertProject(p) if p.root == new_root))
    else {
        unreachable!()
    };
    assert_eq!(
        (&project.id, project.name.as_str()),
        (&fixture.project.id, "moved")
    );
    let pid = fixture.project.id.clone();
    let stored = stored(fixture);
    assert_eq!(stored.projects[0].root, new_root);
    assert_eq!(
        cwds(&stored),
        [
            ("root".to_string(), new_root.clone(), Some(pid.clone())),
            ("sub".to_string(), new_root.join("src"), Some(pid.clone())),
            ("wt".to_string(), temp.join("worktrees/wt"), Some(pid)),
        ]
    );
    let wt = stored
        .sessions
        .iter()
        .find(|m| m.id == "wt")
        .and_then(|m| m.worktree.clone())
        .unwrap();
    assert_eq!(wt.root_project_path, new_root);
}

#[test]
fn repointing_after_a_manual_move_keeps_threads_and_refuses_absent_or_relative_roots() {
    let fixture = fixture();
    let new_root = fixture.pipe.dir.path().join("elsewhere");
    std::fs::rename(&fixture.project.root, &new_root).unwrap();

    assert_eq!(
        set_root(&fixture, fixture.pipe.dir.path().join("nowhere"), false)
            .unwrap_err()
            .code,
        "invalid_project_root"
    );
    assert_eq!(
        set_root(&fixture, PathBuf::from("relative/path"), false)
            .unwrap_err()
            .code,
        "invalid_project_root"
    );
    let unknown = fixture
        .pipe
        .link
        .command_blocking(Command::SetProjectRoot {
            project_id: "missing".into(),
            root: new_root.clone(),
            move_files: false,
        })
        .unwrap_err();
    assert_eq!(unknown.code, "unknown_project");

    set_root(&fixture, new_root.clone(), false).unwrap();
    let pid = Some(fixture.project.id.clone());
    let stored = stored(fixture);
    assert_eq!(
        cwds(&stored)[..2],
        [
            ("root".to_string(), new_root.clone(), pid.clone()),
            ("sub".to_string(), new_root.join("src"), pid),
        ]
    );
}

#[test]
fn a_project_already_at_the_new_root_absorbs_the_moved_one() {
    let fixture = fixture();
    let temp = fixture.pipe.dir.path().to_path_buf();
    let other = Project::from_root(temp.join("other"));
    std::fs::create_dir_all(&other.root).unwrap();
    let CommandResponse::ProjectId(Some(other_id)) =
        fixture.pipe.cmd(cmd::create_project(&other.root))
    else {
        panic!("expected project id");
    };

    assert_eq!(
        set_root(&fixture, other.root.clone(), true)
            .unwrap_err()
            .code,
        "invalid_project_root"
    );
    assert!(
        fixture.project.root.is_dir(),
        "a refused move touches nothing"
    );

    set_root(&fixture, other.root.clone(), false).unwrap();
    fixture.pipe.next(|e| matches!(e, ServerEvent::IndexRemoveProject { project_id } if *project_id == fixture.project.id));
    let stored = stored(fixture);
    assert_eq!(
        stored
            .projects
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        [other_id.as_str()]
    );
    let other_id = Some(other_id);
    assert_eq!(
        cwds(&stored),
        [
            ("root".to_string(), other.root.clone(), other_id.clone()),
            ("sub".to_string(), other.root.join("src"), other_id.clone()),
            ("wt".to_string(), temp.join("worktrees/wt"), other_id),
        ]
    );
}
