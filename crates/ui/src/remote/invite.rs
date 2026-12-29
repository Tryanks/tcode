use tcode_protocol::{GroupAction, HostingAction, HostingState};

use super::spaces::Spaces;
use super::*;
use crate::ContextSpawnExt as _;
use crate::widgets::radio::{RadioList, RadioOption};

crate::tr_scope!("hosts.invite.");

#[derive(Clone, PartialEq)]
pub(super) enum InviteTo {
    #[cfg(feature = "remote-hosting")]
    Machine,
    Group {
        id: String,
    },
}

struct Target {
    to: InviteTo,
    label: SharedString,
    detail: Option<SharedString>,
    machines: Vec<Entity<Spaces>>,
}

struct Live {
    link: String,
    remaining: u64,
    by: Option<String>,
}

pub(super) struct InvitationView {
    targets: Vec<Target>,
    chosen: usize,
    attempt: u64,
    wanted: bool,
    busy: bool,
    error: Option<String>,
    ticker: Option<gpui::Task<()>>,
    motion: crate::motion::owned::Owned,
    _subscriptions: Vec<Subscription>,
}

impl InvitationView {
    fn new(targets: Vec<Target>, cx: &mut Context<Self>) -> Self {
        let subscriptions = targets
            .iter()
            .flat_map(|target| &target.machines)
            .map(|spaces| {
                cx.observe(spaces, |view: &mut Self, _, cx| {
                    view.mint_wanted(cx);
                    cx.notify();
                })
            })
            .collect();
        let mut view = Self {
            targets,
            chosen: 0,
            attempt: 0,
            wanted: true,
            busy: false,
            error: None,
            ticker: None,
            motion: Default::default(),
            _subscriptions: subscriptions,
        };
        view.mint_wanted(cx);
        view
    }

    fn target(&self) -> &Target {
        &self.targets[self.chosen]
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        if index == self.chosen {
            return;
        }
        self.chosen = index;
        self.attempt += 1;
        self.wanted = true;
        self.busy = false;
        self.error = None;
        self.mint_wanted(cx);
        cx.notify();
    }

    #[cfg(feature = "remote-hosting")]
    fn closed(&self, cx: &App) -> Option<(Entity<Spaces>, tcode_protocol::MachineRoles)> {
        let target = self.target();
        if target.to != InviteTo::Machine {
            return None;
        }
        let spaces = target.machines.first()?;
        let roles = spaces.read(cx).roles()?;
        roles.invisible.then(|| (spaces.clone(), roles))
    }

    #[cfg(feature = "remote-hosting")]
    fn opening_row(&self, compact: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (spaces, closed) = self.closed(cx)?;
        let open = tcode_protocol::MachineRoles {
            invisible: false,
            ..closed
        };
        Some(
            kids!(
                flat_row(compact, cx).dbg("hosts-invite-closed"),
                flat_body(
                    t!("open_title"),
                    false,
                    Vec::new(),
                    vec![secondary_line(roles_line(open), compact, cx)],
                    compact,
                    cx,
                ),
                outlined_action(Button::new_dbg("hosts-invite-open"), compact, cx)
                    .loading(self.busy)
                    .label(t!("open"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let action = HostingAction::SetAccess(open);
                        view.act(spaces.clone(), action, cx);
                    }))
            )
            .into_any_element(),
        )
    }

    #[cfg(not(feature = "remote-hosting"))]
    fn opening_row(&self, _: bool, _: &mut Context<Self>) -> Option<AnyElement> {
        None
    }

    fn live(&self, cx: &App) -> Option<Live> {
        #[cfg(feature = "remote-hosting")]
        if self.closed(cx).is_some() {
            return None;
        }
        let Target { to, machines, .. } = self.target();
        match to {
            #[cfg(feature = "remote-hosting")]
            InviteTo::Machine => machines.iter().find_map(|spaces| {
                let (link, remaining) = spaces.read(cx).invitation(cx)?;
                Some(Live {
                    link,
                    remaining,
                    by: None,
                })
            }),
            InviteTo::Group { id } => machines.iter().find_map(|spaces| {
                let spaces = spaces.read(cx);
                let (invitation, remaining) = spaces.group_invitation(id, cx)?;
                let issuer = spaces
                    .in_group(id)?
                    .machines
                    .iter()
                    .find(|machine| machine.id == invitation.by);
                Some(Live {
                    link: invitation.url.clone(),
                    remaining,
                    by: issuer.map(|machine| machine.title().to_owned()),
                })
            }),
        }
    }

    fn issuer(&self, cx: &App) -> Option<(Entity<Spaces>, HostingAction)> {
        #[cfg(feature = "remote-hosting")]
        if self.closed(cx).is_some() {
            return None;
        }
        let Target { to, machines, .. } = self.target();
        match to {
            #[cfg(feature = "remote-hosting")]
            InviteTo::Machine => {
                let spaces = machines.first()?.clone();
                Some((spaces, HostingAction::NewInvitation))
            }
            InviteTo::Group { id } => {
                let open = machines
                    .iter()
                    .find(|spaces| spaces.read(cx).admits_group(id));
                let member = || {
                    machines
                        .iter()
                        .all(|spaces| spaces.read(cx).loaded())
                        .then(|| {
                            machines
                                .iter()
                                .find(|spaces| spaces.read(cx).in_group(id).is_some())
                        })
                        .flatten()
                };
                let spaces = open.or_else(member)?.clone();
                let action = HostingAction::InGroup {
                    group: id.clone(),
                    action: GroupAction::NewInvitation,
                };
                Some((spaces, action))
            }
        }
    }

    fn mint_wanted(&mut self, cx: &mut Context<Self>) {
        if self.wanted && self.live(cx).is_some() {
            self.wanted = false;
        }
        if self.wanted && self.issuer(cx).is_some() {
            self.wanted = false;
            self.mint(cx);
        }
    }

    fn mint(&mut self, cx: &mut Context<Self>) {
        let Some((spaces, action)) = self.issuer(cx) else {
            self.wanted = true;
            cx.notify();
            return;
        };
        self.act(spaces, action, cx);
    }

    fn act(&mut self, spaces: Entity<Spaces>, action: HostingAction, cx: &mut Context<Self>) {
        self.busy = true;
        self.error = None;
        let attempt = self.attempt;
        let done = cx.spawn(async move |_, cx| {
            spaces
                .update(cx, |spaces, cx| spaces.act_hosting(action, cx))
                .await
        });
        cx.spawn_then(
            done,
            move |view, result: Result<HostingState, String>, cx| {
                if view.attempt != attempt {
                    return;
                }
                view.busy = false;
                view.error = result.err();
                view.mint_wanted(cx);
                cx.notify();
            },
        );
        cx.notify();
    }
}

impl Render for InvitationView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let live = self.live(cx);
        sync_countdown(&mut self.ticker, live.is_some(), cx);
        let view = cx.entity().downgrade();
        let on_new: access::NewInvitation = Rc::new(move |_, cx| {
            let _ = view.update(cx, |view, cx| view.mint(cx));
        });
        let line = |text: SharedString, danger: bool, cx: &App| {
            flat_row(compact, cx).child(
                div()
                    .grow_min()
                    .text_secondary(compact, cx)
                    .when(danger, |line| line.text_color(cx.theme().danger_foreground))
                    .child(text),
            )
        };
        let spinner = |cx: &App| {
            flat_row(compact, cx)
                .child(crate::widgets::spinner::Spinner::new())
                .into_any_element()
        };
        let opening = self.opening_row(compact, cx);
        let error = self
            .error
            .clone()
            .map(|error| line(error.into(), true, cx).dbg("hosts-invite-error"));
        let body = if let Some(opening) = opening {
            kids!(v_flex().w_full(), opening, ..error).into_any_element()
        } else if let Some(live) = live {
            let reflow = self
                .motion
                .reflow_in("hosts-invite-qr", u64::from(compact), window, cx);
            access::invitation_card(
                &live.link,
                live.remaining,
                live.by.map(SharedString::from),
                vec![access::new_invitation_button(on_new, compact, cx)],
                reflow,
                compact,
                window,
                cx,
            )
            .into_any_element()
        } else if self.busy {
            spinner(cx)
        } else if self.wanted {
            if self
                .target()
                .machines
                .iter()
                .all(|spaces| spaces.read(cx).loaded())
            {
                line(t!("no_issuer").into(), true, cx)
                    .dbg("hosts-invite-no-issuer")
                    .into_any_element()
            } else {
                spinner(cx)
            }
        } else {
            kids!(
                v_flex().w_full(),
                ..error,
                access::no_invitation_row(
                    access::new_invitation_button(on_new, compact, cx),
                    compact,
                    cx,
                )
            )
            .into_any_element()
        };
        let choices = (self.targets.len() > 1).then(|| {
            let view = cx.entity().downgrade();
            RadioList::new("hosts-invite-to")
                .compact(compact)
                .flat(true)
                .options(self.targets.iter().enumerate().map(|(index, target)| {
                    let view = view.clone();
                    RadioOption::new(ss!("hosts-invite-to-{index}"), target.label.clone())
                        .when_some(target.detail.clone(), |option, detail| {
                            option.description(detail)
                        })
                        .selected(index == self.chosen)
                        .on_select(move |_, cx| {
                            let _ = view.update(cx, |view, cx| view.choose(index, cx));
                        })
                }))
        });
        kids!(
            v_flex().w_full().gap_2().dbg("hosts-invitation"),
            ..choices,
            body
        )
    }
}

fn open_invitation(targets: Vec<Target>, window: &mut Window, cx: &mut App) {
    let title: SharedString = match targets.as_slice() {
        [only] => only.label.clone(),
        _ => tr!("hosts.group_invite").into(),
    };
    let view = cx.new(|cx| InvitationView::new(targets, cx));
    window.open_sheet_dialog(cx, view, move |dialog, view, _, _| {
        dialog
            .title(title.clone())
            .content(move |content, _, _| content.child(view.clone()))
    });
}

impl RemotePanel {
    fn group_target(&self, id: &str, name: &str, cx: &mut App) -> Target {
        let hosts = self.client(cx).load_hosts().unwrap_or_default();
        let machines = self.group_spaces(&hosts, id, cx);
        let detail = machines
            .iter()
            .find_map(|spaces| Some(spaces.read(cx).in_group(id)?.machines.len()))
            .map(|count| {
                crate::i18n::counted("hosts.group_machine_one", "hosts.group_machines", count)
                    .into()
            });
        Target {
            to: InviteTo::Group { id: id.to_owned() },
            label: ts!("group", name = name).into(),
            detail,
            machines,
        }
    }

    pub(super) fn invite_to_group(
        &self,
        id: &str,
        name: SharedString,
        window: &mut Window,
        cx: &mut App,
    ) {
        let target = self.group_target(id, &name, cx);
        open_invitation(vec![target], window, cx);
    }

    pub(super) fn invite_here(&self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(feature = "remote-hosting")]
        {
            let Some(own) = own_spaces(cx) else {
                window.notify_error(tr!("spaces.not_hosting"), cx);
                return;
            };
            let groups: Vec<(String, String)> = own
                .read(cx)
                .groups()
                .iter()
                .filter(|group| !group.direct)
                .map(|group| (group.id.clone(), group.name.clone()))
                .collect();
            let mut targets = vec![Target {
                to: InviteTo::Machine,
                label: t!("machine").into(),
                detail: None,
                machines: vec![own],
            }];
            for (id, name) in &groups {
                targets.push(self.group_target(id, name, cx));
            }
            open_invitation(targets, window, cx);
        }
        #[cfg(not(feature = "remote-hosting"))]
        let _ = (window, cx);
    }
}
