use super::*;
use crate::chat::tools;
use tcode_core::pull_request_watch::WatchNotice;

impl TimelineView {
    pub(super) fn compose_pull_request_record(
        &self,
        entry: &TimelineEntry,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let Some(linked) = tools::pull_request::card(entry) else {
            unreachable!();
        };
        let store = self.workspace_store.read(cx);
        let links = self
            .session_id
            .as_deref()
            .map_or(&[][..], |session_id| store.pull_requests(session_id));
        let link = links.iter().find(|link| linked.target.names(link));
        let snapshot = link.and_then(|link| link.snapshot.as_ref());
        let (name, numbered, host) = match (link.map(|link| &link.key), &linked.target) {
            (Some(key), _) | (None, tools::pull_request::Target::Key(key)) => (
                format!("{}#{}", key.repository, key.number),
                format!("{} #{}", key.repository, key.number),
                key.host.clone(),
            ),
            (None, tools::pull_request::Target::Url(url)) => {
                let address = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
                let host = address.split('/').next().unwrap_or_default();
                (address.to_owned(), address.to_owned(), host.to_owned())
            }
        };
        let title = snapshot.map_or(name, |snapshot| snapshot.title.clone());
        let (place, branches) = match snapshot {
            Some(snapshot) => (
                numbered,
                Some((
                    snapshot.head_branch.clone().into(),
                    snapshot.base_branch.clone().into(),
                )),
            ),
            None => (host, None),
        };
        let said = if linked.already {
            tr!("pull_requests.record_already_linked")
        } else {
            tr!("pull_requests.record_linked")
        };
        let at = entry
            .ts
            .map(|at| crate::chat::model::format_local_time(at).into());
        let open = link
            .map(|link| link.key.clone())
            .filter(|key| tcode_core::pull_request::shown(links, key));
        let on_open = self.session_id.clone().zip(open).map(|(session_id, key)| {
            let store = self.workspace_store.clone();
            let window_state = self.window_state.clone();
            Box::new(
                move |_: &Activation, window: &mut Surface, cx: &mut ClientUi| {
                    if !window_state.read(cx).compact {
                        store.update(cx, |store, cx| {
                            store.open_tab_for(
                                &session_id,
                                tcode_core::ui::RightTab::PullRequests,
                                cx,
                            )
                        });
                    }
                    crate::pull_requests::open_pull_request(
                        &store,
                        &window_state,
                        session_id.clone(),
                        key.clone(),
                        window,
                        cx,
                    );
                },
            ) as components::changed_files::ClickHandler
        });
        components::pull_request::record_card(
            &entry.id,
            components::pull_request::PullRequestRecord {
                said: said.into_owned().into(),
                at,
                title: title.into(),
                place: place.into(),
                branches,
                on_open,
            },
            cx,
        )
    }

    pub(super) fn compose_pull_request_update(
        &self,
        (turn, entry, key, delivery): (usize, &TimelineEntry, String, Option<SmolStr>),
        (number, notice): (u64, &WatchNotice),
        message: &str,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let store = self.workspace_store.read(cx);
        let links = self
            .session_id
            .as_deref()
            .map_or(&[][..], |session_id| store.pull_requests(session_id));
        let mut numbered = links.iter().filter(|link| link.key.number == number);
        let pull_request_title = match (numbered.next(), numbered.next()) {
            (Some(link), None) => link
                .snapshot
                .as_ref()
                .map(|snapshot| snapshot.title.clone()),
            _ => None,
        };
        let title = std::iter::once(tr_s!("pull_requests.update_title", number = number))
            .chain(pull_request_title.map(|title| crate::chat::model::one_line(&title)))
            .collect::<Vec<_>>()
            .join(" · ");
        let line = update_line(message)
            .into_iter()
            .chain(delivery.map(String::from))
            .collect::<Vec<_>>()
            .join(" · ");
        let received_key = crate::chat::model::received_key(&key);
        let toggle_key = received_key.clone();
        components::pull_request::update_card(
            components::pull_request::Update {
                title: title.into(),
                line: Some(SmolStr::from(line)).filter(|line| !line.is_empty()),
                at: entry
                    .ts
                    .map(|at| crate::chat::model::format_local_time(at).into()),
                received: crate::material::event_card::Received {
                    expanded: self.expanded.contains(&received_key),
                    key: received_key,
                    label: tr!("chat.received_text").into_owned().into(),
                    text: message.to_owned().into(),
                    on_toggle: std::rc::Rc::new(cx.handler(move |this, _, _, cx| {
                        this.toggle_expanded(turn, &toggle_key, cx);
                    })),
                    on_copy: None,
                },
                key,
            },
            notice,
            &self.motion,
        )
    }
}

fn check_name(line: &str) -> String {
    let line = line.trim();
    let line = match line.rsplit_once(' ') {
        Some((name, url)) if url.starts_with("http://") || url.starts_with("https://") => name,
        _ => line,
    };
    if let Some(name) = line.strip_suffix(" (cancelled)") {
        tr_s!("pull_requests.check_cancelled", name = name)
    } else if let Some(name) = line.strip_suffix(" (action-required)") {
        tr_s!("pull_requests.check_action_required", name = name)
    } else {
        line.to_owned()
    }
}

pub(in crate::chat) fn update_line(message: &str) -> Option<String> {
    let mut failing = Vec::new();
    let mut summary = None;
    let mut in_failed = false;
    for line in message.lines() {
        if let Some(change) = line.strip_prefix("- ") {
            in_failed = change.starts_with("Checks failed");
            if summary.is_some() || in_failed {
                continue;
            }
            summary = if let Some(rest) = change.strip_prefix("All ") {
                let (count, rest) = rest.split_once(' ')?;
                let count: usize = count.parse().ok()?;
                Some(if rest.starts_with("required ") {
                    tr_s!("pull_requests.update_required_checks_passed", count = count)
                } else {
                    tr_s!("pull_requests.update_checks_passed", count = count)
                })
            } else if change.starts_with("The branch now conflicts") {
                Some(tr_s!("pull_requests.kind_merge_conflict"))
            } else {
                change
                    .split_once(" new comment")
                    .and_then(|(count, _)| count.parse::<usize>().ok())
                    .map(|count| tr_s!("pull_requests.update_new_comments", count = count))
            };
        } else if in_failed && let Some(check) = line.strip_prefix("  - ") {
            failing.push(check_name(check));
        }
    }
    if failing.is_empty() {
        return summary;
    }
    let shown = crate::i18n::join_list(failing.iter().take(2));
    Some(match failing.len() {
        0..=2 => shown,
        count => tr_s!(
            "pull_requests.update_checks_more",
            checks = shown,
            count = count
        ),
    })
}
