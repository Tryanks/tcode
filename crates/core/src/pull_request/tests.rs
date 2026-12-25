use super::*;
use crate::test_support::pr_link;

#[test]
fn merge_or_close_detection_matches_words_in_the_raw_command() {
    for cmd in [
        "gh pr merge 12 --squash",
        "cd repo && gh pr close 3",
        "(gh  pr\tmerge)",
        "glab mr merge 4",
    ] {
        assert!(merges_or_closes(cmd), "{cmd}");
    }
    for cmd in [
        "gh pr view 12",
        "ugh pr merge",
        "gh pr merged",
        "gh prmerge",
        "echo gh pr",
    ] {
        assert!(!merges_or_closes(cmd), "{cmd}");
    }
}

#[test]
fn the_model_reads_the_hosts_settings_configure() {
    for (kinds, names, cli) in [
        (
            &[HostKind::Github][..],
            "GitHub",
            "gh, gh stack, other CLIs",
        ),
        (
            &[HostKind::Gitea, HostKind::Forgejo],
            "GitHub or Forgejo or Gitea",
            "gh, gh stack, tea, other CLIs",
        ),
        (
            &[HostKind::Gitlab],
            "GitHub or GitLab",
            "gh, gh stack, glab, other CLIs",
        ),
        (
            &[HostKind::Bitbucket],
            "GitHub or Bitbucket",
            "gh, gh stack, other CLIs",
        ),
        (
            &[HostKind::Azure],
            "GitHub or Azure DevOps",
            "gh, gh stack, az repos, other CLIs",
        ),
    ] {
        let hosts = hosts_in(kinds.iter().copied());
        assert_eq!(host_names(&hosts), names);
        assert!(linking_instructions(&hosts).contains(&format!("{cli} and host APIs do not link")));
    }
    assert!(merges_or_closes("tea pr merge 3"));
    assert!(merges_or_closes("glab mr close 3"));
    assert!(!merges_or_closes(
        "az repos pr update --id 3 --status completed"
    ));
}

#[test]
fn each_kind_names_its_hosts_by_its_own_rule() {
    assert_eq!(
        HostKind::Forgejo.authority(" HTTPS://Git.Acme.test:3000/forge/ "),
        Ok("git.acme.test:3000/forge".into())
    );
    assert_eq!(
        HostKind::Github.authority("github.example.com:8443"),
        Err(HostRefusal::PortOrPath)
    );
    assert_eq!(HostKind::Gitea.authority("  "), Err(HostRefusal::Blank));
    assert_eq!(
        HostKind::Gitlab.authority("https://Code.Acme.test:8443/"),
        Ok("code.acme.test:8443".into())
    );
    assert_eq!(
        HostKind::Gitlab.authority("code.acme.test/gitlab"),
        Err(HostRefusal::Path)
    );
    assert_eq!(
        HostKind::Bitbucket.authority("https://Bitbucket.org/"),
        Ok("bitbucket.org".into())
    );
    assert_eq!(
        HostKind::Azure.authority("https://dev.azure.com/"),
        Err(HostRefusal::Blank)
    );

    for invalid in ["a b", "git.acme.test:0", "git.acme.test/../x", "-x.test"] {
        assert_eq!(
            HostKind::Gitea.authority(invalid),
            Err(HostRefusal::Invalid),
            "{invalid}"
        );
    }
    for fixed in [
        "bitbucket.acme.test",
        "bitbucket.org:8443",
        "bitbucket.org/x",
    ] {
        assert_eq!(
            HostKind::Bitbucket.authority(fixed),
            Err(HostRefusal::Fixed),
            "{fixed}"
        );
    }
    for org in [
        "Fabrikam",
        "https://dev.azure.com/Fabrikam/",
        "dev.azure.com/fabrikam/Project",
        "fabrikam.visualstudio.com",
    ] {
        assert_eq!(
            HostKind::Azure.authority(org),
            Ok("dev.azure.com/fabrikam".into()),
            "{org}"
        );
    }
    for invalid in [
        "git.acme.test",
        "fab rikam",
        "-fabrikam",
        "dev.azure.com/a.b",
    ] {
        assert_eq!(
            HostKind::Azure.authority(invalid),
            Err(HostRefusal::Invalid),
            "{invalid}"
        );
    }
    for (host, expected) in [
        ("gitlab.com", Some(HostKind::Gitlab)),
        ("gitlab.acme.test:8443", Some(HostKind::Gitlab)),
        ("codeberg.org", Some(HostKind::Forgejo)),
        ("gitea.acme.test:3000/x", Some(HostKind::Gitea)),
        ("ghost.acme.test", None),
        ("bitbucket.org", Some(HostKind::Bitbucket)),
        ("bitbucket.acme.test", None),
        ("dev.azure.com/fabrikam", Some(HostKind::Azure)),
    ] {
        assert_eq!(HostKind::detect(host), expected, "{host}");
    }
    assert_eq!(AZURE.display_name("dev.azure.com/fabrikam"), "Azure DevOps");
    assert_eq!(
        FORGEJO.display_name("git.acme.test:3000/forge"),
        "git.acme.test"
    );
    assert_eq!(GITHUB.display_name("github.example.com"), "GitHub");
}

fn link(number: u64, state: Option<PullRequestState>, draft: bool) -> ThreadPullRequestLink {
    let mut l = pr_link(
        "sample/project",
        number,
        state.unwrap_or(PullRequestState::Open),
    );
    l.linked_at = Some(number);
    if let Some(s) = &mut l.snapshot {
        s.title = "Change".into();
        s.head_branch = format!("layer-{number}");
        s.is_draft = draft;
        s.updated_at = Some("2026-10-08T00:00:00Z".into());
        s.mergeability = Mergeability::Unknown;
    }
    if state.is_none() {
        l.snapshot = None;
    }
    l
}

#[test]
fn a_stack_stored_with_its_api_url_still_reads() {
    let stored = serde_json::json!({
        "key": {"host": "github.com", "repository": "sample/project", "number": 2},
        "source": "manual",
        "stack": {"status": "native", "stack": {
            "id": "4021", "number": 3,
            "url": "https://api.github.com/repos/sample/project/stacks/3",
            "base": "main",
            "layers": [{"url": "https://github.com/sample/project/pull/2", "number": 2, "head_branch": "layer-2", "state": "open"}]
        }}
    });
    let link: ThreadPullRequestLink = serde_json::from_value(stored).unwrap();
    let PullRequestStackState::Native(stack) = link.stack else {
        panic!("a native stack")
    };
    assert_eq!((stack.number, stack.layers.len()), (3, 1));
}

#[test]
fn unlinking_removes_a_link_and_tombstones_only_a_stack_layer() {
    let layers = [2, 3]
        .map(|n| PullRequestStackLayer {
            url: format!("https://github.com/sample/project/pull/{n}"),
            number: n,
            head_branch: format!("layer-{n}"),
            state: PullRequestState::Open,
        })
        .to_vec();
    let stack = PullRequestStack {
        id: "stack".into(),
        number: 1,
        base: "main".into(),
        layers,
    };
    let mut carrier = link(2, None, false);
    carrier.stack = PullRequestStackState::Native(stack);
    let mut layer = link(3, None, false);
    layer.source = PullRequestSource::Stack;
    let mut links = vec![link(1, None, false), carrier, layer];
    let key = |n| PullRequestKey::new("github.com", "sample/project", n);
    for n in [1, 2, 3] {
        assert!(unlink_pull_request(&mut links, &key(n)));
    }
    assert!(!unlink_pull_request(&mut links, &key(1)));
    let kept: Vec<_> = links.iter().map(|l| (l.key.number, l.source)).collect();
    assert_eq!(
        kept,
        [
            (2, PullRequestSource::Dismissed),
            (3, PullRequestSource::Dismissed)
        ]
    );
    assert!(link_pull_request(
        &mut links,
        key(1),
        "https://github.com/sample/project/pull/1".into(),
        PullRequestSource::Manual,
        2,
        false
    ));
    assert!(!link_pull_request(
        &mut links,
        key(3),
        "https://github.com/sample/project/pull/3".into(),
        PullRequestSource::Stack,
        2,
        false
    ));
}

#[test]
fn badge_distinguishes_unknown_drafts_terminal_and_related_links() {
    use PullRequestBadgeState as Badge;
    use PullRequestState as State;
    for (links, expected) in [
        (vec![], None),
        (vec![link(1, None, false)], Some((Badge::Unknown, 1, false))),
        (
            vec![
                link(1, Some(State::Merged), false),
                link(2, Some(State::Open), true),
            ],
            Some((Badge::Open, 2, false)),
        ),
        (
            vec![
                link(1, Some(State::Open), true),
                link(2, Some(State::Open), true),
            ],
            Some((Badge::Draft, 2, false)),
        ),
        (
            vec![link(1, Some(State::Merged), false), link(2, None, false)],
            Some((Badge::Open, 2, false)),
        ),
        (
            vec![
                link(1, Some(State::Merged), false),
                link(2, Some(State::Merged), false),
            ],
            Some((Badge::Merged, 2, false)),
        ),
        (
            vec![
                link(1, Some(State::Merged), false),
                link(2, Some(State::Closed), false),
            ],
            Some((Badge::Closed, 2, false)),
        ),
    ] {
        assert_eq!(badge(&links), expected);
    }
    let mut links = [1, 2, 3]
        .map(|n| link(n, Some(State::Open), false))
        .to_vec();
    links[1].snapshot.as_mut().unwrap().base_branch = "layer-1".into();
    links[2].snapshot.as_mut().unwrap().base_branch = "layer-2".into();
    assert_eq!(badge(&links), Some((Badge::Open, 3, true)));
    let nums: Vec<_> = groups(&links)[0]
        .links
        .iter()
        .map(|l| l.key.number)
        .collect();
    assert_eq!(nums, vec![1, 2, 3]);
    links[1].source = PullRequestSource::Dismissed;
    assert_eq!(badge(&links), Some((Badge::Open, 2, false)));

    for url in [
        "https://github.com/sample/project/pull/123/files",
        "https://github.com/sample/project/pull/123?view=1#issuecomment-7",
        "https://git.acme.test:3000/forge/sample/project/pulls/4/files",
        "https://code.acme.test:8443/group/sub/project/-/merge_requests/4/diffs",
        "https://bitbucket.org/sample/project/pull-requests/9/diff",
    ] {
        assert!(is_pull_request_url(url), "{url}");
    }
    for ordinary in [
        "https://github.com/sample/project/issues/123",
        "https://github.com/sample/project/pull/0",
        "https://gitlab.com/project/-/merge_requests/4",
        "https://bitbucket.acme.test/sample/project/pull-requests/9",
        "https://example.test",
        "#123",
    ] {
        assert!(!is_pull_request_url(ordinary), "{ordinary}");
    }
}

#[test]
fn a_layer_waits_only_for_the_write_moving_it_now() {
    let op = |kind| PullRequestStackOperation {
        host: "github.com".into(),
        repository: "sample/project".into(),
        stack: 50,
        started_at: 1,
        kind,
    };
    let rebase = |step| {
        vec![StackRebaseLayer {
            number: 2,
            branch: "layer-2".into(),
            step,
        }]
    };
    let unconfirmed = |checked| StackOperationKind::MergeUnconfirmed {
        id: "op".into(),
        target: 3,
        layers: vec![2, 3],
        checked,
    };
    let merging = op(StackOperationKind::Merging {
        id: "op".into(),
        target: 3,
        layers: vec![2, 3],
        adopted: false,
    });
    assert!(merging.covers(3) && !merging.covers(4));
    assert!(op(unconfirmed(false)).covers(2) && !op(unconfirmed(true)).covers(2));
    assert!(
        op(StackOperationKind::Rebasing {
            layers: rebase(StackRebaseStep::Rebasing)
        })
        .covers(2)
    );
    assert!(
        !op(StackOperationKind::RebaseEnded {
            layers: rebase(StackRebaseStep::Failed {
                reason: StackRebaseFailure::Conflict
            })
        })
        .covers(2)
    );
}
