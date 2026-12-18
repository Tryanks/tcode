use crate::ui_prelude::*;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{AsyncApp, Global, Task};
use tcode_client::host::HostFuture;
use tcode_protocol::{BuildVersion, UpdateProgress, UpdateReply, UpdateRequest};

crate::tr_scope!("group.machines.update.");

const UPDATE_POLL: Duration = Duration::from_secs(3);
const UNANSWERED_POLLS_WHILE_RESTARTING: u32 = 40;

pub(super) type Ask =
    Rc<dyn Fn(UpdateRequest, &mut AsyncApp) -> HostFuture<'static, Result<UpdateReply, String>>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Offer {
    Update(String),
    LeftOut(&'static str),
}

pub(super) fn offer(version: &BuildVersion, accepts: bool, latest: &str) -> Option<Offer> {
    if !tcode_protocol::is_newer(latest, &version.app_version) {
        return None;
    }
    let mode = version.update.mode();
    Some(
        if version.protocol_version < tcode_protocol::MIN_PROTOCOL_VERSION {
            Offer::LeftOut("too_old")
        } else if !accepts {
            Offer::LeftOut(UpdateReply::OFF)
        } else if !mode.updates_on_request() {
            Offer::LeftOut(mode.name())
        } else {
            Offer::Update(latest.to_owned())
        },
    )
}

enum Shown {
    Asking,
    Reply(Box<UpdateReply>),
    Restarting,
    Unreachable(String),
}

struct MachineUpdate {
    version: String,
    shown: Shown,
    _poll: Task<()>,
}

#[derive(Default)]
pub(super) struct MachineUpdates {
    machines: HashMap<String, MachineUpdate>,
    awaiting: Vec<(Vec<String>, async_channel::Sender<()>)>,
}

struct Shared(Entity<MachineUpdates>);
impl Global for Shared {}

impl MachineUpdates {
    pub(super) fn shared(cx: &mut App) -> Entity<Self> {
        if let Some(shared) = cx.try_global::<Shared>() {
            return shared.0.clone();
        }
        let updates = cx.new(|_| Self::default());
        cx.set_global(Shared(updates.clone()));
        updates
    }

    pub(super) fn underway(&self, machine: &str) -> bool {
        self.machines
            .get(machine)
            .is_some_and(|update| match &update.shown {
                Shown::Asking | Shown::Restarting => true,
                Shown::Reply(reply) => pending(reply),
                Shown::Unreachable(_) => false,
            })
    }

    pub(super) fn waiting(&self, machine: &str) -> bool {
        self.machines.get(machine).is_some_and(|update| {
            matches!(&update.shown, Shown::Reply(reply) if pending(reply)
                && reply.status.as_ref().is_some_and(|status| status.is(UpdateProgress::WAITING)))
        })
    }

    pub(super) fn line(&self, machine: &str) -> Option<SharedString> {
        self.machines
            .get(machine)
            .map(|update| line(&update.version, &update.shown))
    }

    pub(super) fn start(
        &mut self,
        machine: String,
        version: String,
        now: bool,
        ask: Ask,
        cx: &mut Context<Self>,
    ) {
        let request = UpdateRequest {
            version: version.clone(),
            when: if now {
                UpdateRequest::NOW
            } else {
                UpdateRequest::IDLE
            }
            .into(),
        };
        let id = machine.clone();
        let poll = cx.spawn(async move |this, cx| {
            let mut unanswered = 0;
            let mut underway = false;
            loop {
                let answer = ask(request.clone(), cx).await;
                let silent = match &answer {
                    Ok(reply) => unreached(reply),
                    Err(_) => true,
                };
                let (shown, again) = match answer {
                    Ok(reply) if pending(&reply) => {
                        unanswered = 0;
                        underway = true;
                        (Shown::Reply(Box::new(reply)), true)
                    }
                    _ if silent
                        && underway
                        && unanswered + 1 < UNANSWERED_POLLS_WHILE_RESTARTING =>
                    {
                        unanswered += 1;
                        (Shown::Restarting, true)
                    }
                    Ok(reply) => (Shown::Reply(Box::new(reply)), false),
                    Err(error) => (Shown::Unreachable(error), false),
                };
                let kept = this.update(cx, |updates, cx| {
                    if let Some(update) = updates.machines.get_mut(&id) {
                        update.shown = shown;
                    }
                    updates.release_awaiting();
                    cx.notify();
                });
                if kept.is_err() || !again {
                    return;
                }
                cx.background_executor().timer(UPDATE_POLL).await;
            }
        });
        self.machines.insert(
            machine,
            MachineUpdate {
                version,
                shown: Shown::Asking,
                _poll: poll,
            },
        );
        cx.notify();
    }

    #[cfg(any(feature = "remote-hosting", target_family = "wasm"))]
    pub(super) fn answered(&mut self, machines: Vec<String>, cx: &mut Context<Self>) -> Task<()> {
        let (done, answered) = async_channel::bounded(1);
        self.awaiting.push((machines, done));
        self.release_awaiting();
        cx.spawn(async move |_, _| {
            let _ = answered.recv().await;
        })
    }

    fn release_awaiting(&mut self) {
        let machines = &self.machines;
        self.awaiting.retain(|(awaited, done)| {
            let asking = awaited.iter().any(|machine| {
                machines
                    .get(machine)
                    .is_some_and(|update| matches!(update.shown, Shown::Asking))
            });
            if !asking {
                let _ = done.try_send(());
            }
            asking
        });
    }
}

fn unreached(reply: &UpdateReply) -> bool {
    reply.result == UpdateReply::REFUSED
        && reply.status.is_none()
        && matches!(
            reply.reason.as_deref(),
            Some(UpdateReply::FAILED | UpdateReply::UNAVAILABLE | "too_old")
        )
}

fn pending(reply: &UpdateReply) -> bool {
    (reply.result == UpdateReply::STARTED || reply.result == UpdateReply::WAITING)
        && !reply.status.as_ref().is_some_and(|status| {
            status.is(UpdateProgress::FAILED) || status.is(UpdateProgress::DOWNLOADED)
        })
}

pub(super) fn reason_line(reason: &str) -> SharedString {
    match reason {
        UpdateReply::OFF => t!("refused.off"),
        UpdateReply::NOT_ALLOWED => t!("refused.not_allowed"),
        "too_old" => t!("refused.too_old"),
        "busy" => t!("refused.busy"),
        "needs_elevation" => t!("refused.needs_elevation"),
        "managed" => t!("refused.managed"),
        "image" => t!("refused.image"),
        "notify_only" => t!("refused.notify_only"),
        reason => t!("refused.other", reason = reason),
    }
    .into_owned()
    .into()
}

fn line(version: &str, shown: &Shown) -> SharedString {
    let reply = match shown {
        Shown::Asking => return t!("asking").into_owned().into(),
        Shown::Restarting => return t!("installing", version = version).into_owned().into(),
        Shown::Unreachable(error) => return t!("failed", error = error).into_owned().into(),
        Shown::Reply(reply) => reply,
    };
    let status = reply.status.clone().unwrap_or_default();
    if reply.result == UpdateReply::CURRENT {
        t!("current")
    } else if status.is(UpdateProgress::FAILED) {
        t!("failed", error = status.error.unwrap_or_default())
    } else if reply.result == UpdateReply::REFUSED {
        return reason_line(reply.reason.as_deref().unwrap_or_default());
    } else if status.is(UpdateProgress::DOWNLOADED) {
        t!("downloaded", version = version)
    } else if status.is(UpdateProgress::DOWNLOADING) {
        let percent = status
            .total
            .filter(|total| *total > 0)
            .map_or(0, |total| status.done.unwrap_or(0).min(total) * 100 / total);
        t!("downloading", version = version, percent = percent)
    } else if status.is(UpdateProgress::WAITING) {
        t!("waiting", version = version)
    } else {
        t!("installing", version = version)
    }
    .into_owned()
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tcode_protocol::{UpdateMode, UpdateWay};

    #[test]
    fn a_machine_is_offered_an_update_only_when_it_can_act_on_the_request() {
        let build = |version: &str, protocol: u32, mode: UpdateMode| BuildVersion {
            app_version: version.into(),
            protocol_version: protocol,
            min_protocol_version: protocol,
            update: UpdateWay::new(mode),
        };
        let now = tcode_protocol::PROTOCOL_VERSION;
        let update = Some(Offer::Update("0.6.1".into()));
        for (version, accepts, expected) in [
            (
                build("0.6.0", now, UpdateMode::InPlace),
                true,
                update.clone(),
            ),
            (build("0.6.0", now, UpdateMode::DownloadOnly), true, update),
            (build("0.6.1", now, UpdateMode::InPlace), true, None),
            (build("0.6.2", now, UpdateMode::InPlace), true, None),
            (
                build("0.6.0", now, UpdateMode::Managed),
                true,
                Some(Offer::LeftOut(UpdateMode::Managed.name())),
            ),
            (
                build("0.5.9", 39, UpdateMode::NotifyOnly),
                true,
                Some(Offer::LeftOut("too_old")),
            ),
            (
                build("0.6.0", now, UpdateMode::InPlace),
                false,
                Some(Offer::LeftOut(UpdateReply::OFF)),
            ),
        ] {
            assert_eq!(offer(&version, accepts, "0.6.1"), expected, "{version:?}");
        }
    }
}
