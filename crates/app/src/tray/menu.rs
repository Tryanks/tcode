use tcode_core::project::SessionMeta;
use tcode_core::thread_sort::Attention;
use tcode_ui::tr;
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use crate::local_threads::LocalThreads;

const THREADS: usize = 8;
const THREADS_EACH_GROUP_KEEPS: usize = 2;
const RECENT_WHEN_IDLE: usize = 5;
const RECENT_IN_SUBMENU: usize = 10;
const THREADS_IN_SUBMENU: usize = 20;
const PROJECTS_IN_SUBMENU: usize = 10;
const TITLE_COLUMNS: usize = 36;
const PROJECT_COLUMNS: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Open,
    Thread(String),
    NewThread(String),
    NewQuickThread,
    Settings,
    RestartToUpdate,
    Quit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Entry {
    Separator,
    Heading(String),
    Item { label: String, action: Action },
    Thread(Thread),
    Submenu { label: String, entries: Vec<Entry> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Thread {
    pub(super) id: String,
    pub(super) title: String,
    project: Option<String>,
    status: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Menu {
    pub(super) waiting: usize,
    pub(super) tooltip: String,
    pub(super) entries: Vec<Entry>,
}

impl Thread {
    fn new(meta: &SessionMeta, threads: &LocalThreads) -> Self {
        let project = meta
            .project_id
            .as_deref()
            .and_then(|id| threads.project(id))
            .map(|project| match project.quick_chat {
                true => tr!("sidebar.quick_chat").into_owned(),
                false => shorten(&project.name, PROJECT_COLUMNS),
            });
        let status = threads.activity(&meta.id).and_then(|activity| {
            let status = if activity.waiting_for_approval {
                tr!("sidebar.waiting_approval")
            } else if activity.waiting_for_input {
                tr!("sidebar.waiting_input")
            } else if activity.working {
                return None;
            } else if activity.failed && activity.unread {
                tr!("tray.failed")
            } else if activity.background.tasks > 0 {
                tr!("tray.background_tasks", count = activity.background.tasks)
            } else if activity.background.agents + meta.agents_elsewhere() > 0 {
                tr!("sidebar.background")
            } else if !activity.wakes.is_empty() {
                tr!("sidebar.waiting")
            } else {
                return None;
            };
            Some(status.into_owned())
        });
        Self {
            id: meta.id.clone(),
            title: one_line(&meta.title),
            project,
            status,
        }
    }

    pub(super) fn short_title(&self) -> String {
        shorten(&self.title, TITLE_COLUMNS)
    }

    pub(super) fn detail(&self) -> String {
        let parts: Vec<_> = self.project.iter().chain(&self.status).cloned().collect();
        parts.join(" · ")
    }
}

impl Menu {
    pub(super) fn new(threads: &LocalThreads) -> Self {
        let groups = [
            (Attention::Waiting, tr!("tray.waiting")),
            (Attention::Unread, tr!("tray.unread")),
            (Attention::Working, tr!("tray.working")),
        ]
        .map(|(attention, heading)| (heading, threads.needing(attention)));
        let shown = share(groups.each_ref().map(|(_, found)| found.len()));
        let waiting = groups[0].1.len();
        let busy = groups.iter().any(|(_, found)| !found.is_empty());
        let listed = |found: &[SessionMeta]| -> Vec<Entry> {
            found
                .iter()
                .map(|meta| Entry::Thread(Thread::new(meta, threads)))
                .collect()
        };

        let mut entries = vec![item(tr!("tray.open"), Action::Open)];
        for ((heading, found), shown) in groups.into_iter().zip(shown) {
            if found.is_empty() {
                continue;
            }
            entries.push(Entry::Separator);
            entries.push(Entry::Heading(heading.into_owned()));
            let (shown, rest) = found.split_at(shown);
            entries.extend(listed(shown));
            if !rest.is_empty() {
                let mut more = listed(&rest[..rest.len().min(THREADS_IN_SUBMENU)]);
                if rest.len() > THREADS_IN_SUBMENU {
                    more.push(Entry::Separator);
                    more.push(item(tr!("tray.see_all"), Action::Open));
                }
                entries.push(Entry::Submenu {
                    label: tr!("tray.more", count = rest.len()).into_owned(),
                    entries: more,
                });
            }
        }

        let mut recent = threads.recent();
        recent.truncate(if busy {
            RECENT_IN_SUBMENU
        } else {
            RECENT_WHEN_IDLE
        });
        let recent = listed(&recent);
        if !busy {
            entries.push(Entry::Separator);
            entries.push(Entry::Heading(if recent.is_empty() {
                tr!("tray.idle").into_owned()
            } else {
                tr!("tray.recent").into_owned()
            }));
            entries.extend(recent);
        } else if !recent.is_empty() {
            entries.push(Entry::Separator);
            entries.push(Entry::Submenu {
                label: tr!("tray.recent_threads").into_owned(),
                entries: recent,
            });
        }

        entries.push(Entry::Separator);
        entries.extend(new_thread(threads));
        entries.push(Entry::Separator);
        entries.push(item(tr!("tray.settings"), Action::Settings));
        if let Some(version) = threads.update() {
            entries.push(item(
                tr!("tray.restart_to_update", version = version),
                Action::RestartToUpdate,
            ));
        }
        entries.push(Entry::Separator);
        entries.push(item(tr!("quit.menu_item"), Action::Quit));

        Self {
            waiting,
            tooltip: if waiting == 0 {
                tr!("app.name").into_owned()
            } else {
                tr!("tray.tooltip_waiting", count = waiting).into_owned()
            },
            entries,
        }
    }
}

fn item(label: impl Into<String>, action: Action) -> Entry {
    Entry::Item {
        label: label.into(),
        action,
    }
}

fn share(found: [usize; 3]) -> [usize; 3] {
    let mut shown = found.map(|count| count.min(THREADS_EACH_GROUP_KEEPS));
    let mut left = THREADS - shown.iter().sum::<usize>();
    for (shown, found) in shown.iter_mut().zip(found) {
        let more = (found - *shown).min(left);
        *shown += more;
        left -= more;
    }
    shown
}

fn new_thread(threads: &LocalThreads) -> Vec<Entry> {
    let quick = item(tr!("tray.new_quick_thread"), Action::NewQuickThread);
    let Some(current) = threads.project_for_new_thread() else {
        return vec![quick];
    };
    let name = |name: &str| shorten(name, PROJECT_COLUMNS);
    let mut entries = vec![item(
        tr!("palette.new_thread", project = name(&current.name)),
        Action::NewThread(current.id.clone()),
    )];
    let mut others: Vec<_> = threads
        .projects_by_use()
        .into_iter()
        .filter(|project| project.id != current.id)
        .take(PROJECTS_IN_SUBMENU)
        .map(|project| item(name(&project.name), Action::NewThread(project.id.clone())))
        .collect();
    if others.is_empty() {
        entries.push(quick);
    } else {
        others.push(Entry::Separator);
        others.push(item(tr!("sidebar.quick_chat"), Action::NewQuickThread));
        entries.push(Entry::Submenu {
            label: tr!("tray.new_thread_elsewhere").into_owned(),
            entries: others,
        });
    }
    entries
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn shorten(text: &str, columns: usize) -> String {
    let line = one_line(text);
    if line.width() <= columns {
        return line;
    }
    let mut used = 1;
    let kept: String = line
        .chars()
        .take_while(|char| {
            used += char.width().unwrap_or(0);
            used <= columns
        })
        .collect();
    format!("{}…", kept.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn threads(sessions: &[(&str, &str)], projects: &[&str]) -> LocalThreads {
        let mut summary = serde_json::to_value(tcode_protocol::IndexSummary::default()).unwrap();
        for (id, state) in sessions {
            summary["activity"][*id] = json!({
                "working": matches!(*state, "working" | "input"),
                "turn_running": matches!(*state, "working" | "input"),
                "waiting_for_approval": false,
                "waiting_for_input": *state == "input",
                "background": { "tasks": u32::from(*state == "background"), "agents": 0 },
                "settle_blocked": false,
                "failed": *state == "failed",
                "unread": matches!(*state, "failed" | "unread"),
                "fork": "available"
            });
        }
        summary["sessions"] = sessions
            .iter()
            .enumerate()
            .map(|(index, (id, _))| {
                json!({
                    "id": id, "title": id, "provider": "codex", "cwd": "/work",
                    "project_id": projects.last(),
                    "created_at": 1, "updated_at": 100 - index
                })
            })
            .collect();
        summary["projects"] = projects
            .iter()
            .map(|id| json!({ "id": id, "name": id, "root": "/work", "created_at": 1 }))
            .collect();
        let mut threads = LocalThreads::default();
        threads.apply(tcode_protocol::ServerEvent::IndexSnapshot(
            serde_json::from_value(summary).unwrap(),
        ));
        threads
    }

    fn groups(entries: &[Entry]) -> Vec<Vec<&str>> {
        entries
            .split(|entry| *entry == Entry::Separator)
            .filter(|group| matches!(group[0], Entry::Heading(_)))
            .map(|group| {
                group
                    .iter()
                    .filter_map(|entry| match entry {
                        Entry::Thread(thread) => Some(thread.id.as_str()),
                        _ => None,
                    })
                    .collect()
            })
            .collect()
    }

    fn submenus(entries: &[Entry]) -> Vec<&[Entry]> {
        entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Submenu { entries, .. } => Some(entries.as_slice()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn what_needs_the_user_comes_first_and_failures_lead_the_unread() {
        let menu = Menu::new(&threads(
            &[
                ("background", "background"),
                ("runs", "working"),
                ("done", "unread"),
                ("broke", "failed"),
                ("read", "idle"),
                ("asks", "input"),
            ],
            &[],
        ));
        assert_eq!(menu.waiting, 1);
        assert_eq!(
            groups(&menu.entries),
            [
                vec!["asks"],
                vec!["broke", "done"],
                vec!["background", "runs"]
            ]
        );
        let [recent] = submenus(&menu.entries)[..] else {
            panic!("only the recent threads are in a submenu");
        };
        assert!(matches!(recent, [Entry::Thread(thread)] if thread.id == "read"));
    }

    #[test]
    fn with_nothing_going_on_the_recent_threads_are_listed_themselves() {
        let menu = Menu::new(&threads(&[("older", "idle"), ("oldest", "idle")], &[]));
        assert_eq!(groups(&menu.entries), [["older", "oldest"]]);
        assert!(submenus(&menu.entries).is_empty());
    }

    #[test]
    fn any_number_of_threads_leaves_the_menu_at_one_length() {
        let ids: Vec<(String, &str)> = [("input", 10), ("unread", 34), ("working", 12)]
            .into_iter()
            .flat_map(|(state, count)| (0..count).map(move |at| (format!("{state}{at}"), state)))
            .collect();
        let states: Vec<_> = ids
            .iter()
            .map(|(id, state)| (id.as_str(), *state))
            .collect();
        let menu = Menu::new(&threads(&states, &[]));
        assert_eq!(menu.waiting, 10);
        assert_eq!(
            groups(&menu.entries)
                .iter()
                .map(Vec::len)
                .collect::<Vec<_>>(),
            [4, 2, 2]
        );
        let more = submenus(&menu.entries);
        let listed = |entries: &[Entry]| {
            entries
                .iter()
                .filter(|entry| matches!(entry, Entry::Thread(_)))
                .count()
        };
        assert_eq!(
            more.iter().map(|it| listed(it)).collect::<Vec<_>>(),
            [6, 20, 10]
        );
        assert!(matches!(
            more[1].last(),
            Some(Entry::Item {
                action: Action::Open,
                ..
            })
        ));
        assert_eq!(share([30, 0, 1]), [7, 0, 1]);
    }

    #[test]
    fn a_new_thread_can_go_to_any_project_the_last_used_first() {
        let menu = Menu::new(&threads(
            &[("thread", "idle")],
            &["first", "unused", "used"],
        ));
        let elsewhere: Vec<_> = submenus(&menu.entries)[0]
            .iter()
            .filter_map(|entry| match entry {
                Entry::Item { action, .. } => Some(action.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            elsewhere,
            [
                Action::NewThread("used".into()),
                Action::NewThread("unused".into()),
                Action::NewQuickThread,
            ]
        );
    }

    #[test]
    fn a_title_is_cut_by_the_width_it_takes() {
        assert_eq!(shorten(&"字".repeat(18), 36), "字".repeat(18));
        assert_eq!(
            shorten(&"字".repeat(19), 36),
            format!("{}…", "字".repeat(17))
        );
        assert_eq!(shorten(&"a".repeat(37), 36), format!("{}…", "a".repeat(35)));
    }
}
