use crate::ui_prelude::*;
use std::net::IpAddr;

use tcode_client::pairing::{PairError, PairInvite, PairedHost, parse_pair_url};

use crate::widgets::input::InputState;

crate::tr_scope!("hosts.pair.");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    Pair,
    Window,
    Join,
    Link,
}

impl Offer {
    pub fn of(invite: &PairInvite, on_a_machine: bool) -> Self {
        if !on_a_machine || invite.space.is_some() {
            Self::Pair
        } else if invite.group.is_some() {
            Self::Join
        } else if invite.peer {
            Self::Link
        } else {
            Self::Window
        }
    }
}

pub struct PairForm {
    pub invitation: Entity<InputState>,
    pub address: Entity<InputState>,
    pub busy: bool,
    pub error: Option<String>,
    pub generation: u64,
    pub let_in: bool,
    attempted: Option<String>,
    unreachable: Option<String>,
    attempted_address: Option<IpAddr>,
    address_error: Option<String>,
}

impl PairForm {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            invitation: cx.new(|cx| InputState::new(window, cx)),
            address: cx.new(|cx| InputState::new(window, cx)),
            busy: false,
            error: None,
            generation: 0,
            let_in: true,
            attempted: None,
            unreachable: None,
            attempted_address: None,
            address_error: None,
        }
    }

    pub fn request(&self, cx: &App) -> Option<PairInvite> {
        parse_pair_url(&self.invitation.read(cx).value())
    }

    pub fn invalid(&self, cx: &App) -> bool {
        let value = self.invitation.read(cx).value();
        !value.trim().is_empty() && parse_pair_url(&value).is_none()
    }

    pub fn should_submit(&self, on_a_machine: bool, cx: &App) -> bool {
        if self.busy {
            return false;
        }
        let value = self.invitation.read(cx).value();
        parse_pair_url(&value).is_some_and(|invite| Offer::of(&invite, on_a_machine) == Offer::Pair)
            && self.attempted.as_deref() != Some(value.trim())
    }

    pub fn needs_address(&self, cx: &App) -> bool {
        self.unreachable
            .as_deref()
            .is_some_and(|link| link == self.invitation.read(cx).value().trim())
    }

    pub fn address_error(&self, cx: &App) -> Option<&str> {
        self.address_error
            .as_deref()
            .filter(|_| self.needs_address(cx))
    }

    pub fn typed_address(&self, cx: &App) -> Result<Option<IpAddr>, std::net::AddrParseError> {
        if !self.needs_address(cx) {
            return Ok(None);
        }
        let value = self.address.read(cx).value();
        let value = value.trim();
        if value.is_empty() {
            return Ok(None);
        }
        value.parse().map(Some)
    }

    pub fn restart(&mut self) -> u64 {
        self.error = None;
        self.busy = false;
        self.attempted = None;
        self.unreachable = None;
        self.address_error = None;
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    pub fn begin_pair(&mut self, cx: &App) -> Option<(PairInvite, Option<IpAddr>, u64)> {
        if self.busy {
            return None;
        }
        let value = self.invitation.read(cx).value();
        let request = parse_pair_url(&value)?;
        let address = self.typed_address(cx).ok()?;
        self.attempted = Some(value.trim().to_owned());
        self.attempted_address = address;
        self.busy = true;
        self.error = None;
        self.address_error = None;
        Some((request, address, self.generation))
    }

    pub fn finish_machine<T>(&mut self, generation: u64, result: Result<T, String>) -> Option<T> {
        let failed = result.is_err() && generation == self.generation;
        let done = self.finish_pair(generation, result.map_err(PairError::Device));
        if failed {
            self.unreachable = self.attempted.clone();
        }
        done
    }

    pub fn finish_pair<T>(&mut self, generation: u64, result: Result<T, PairError>) -> Option<T> {
        if generation != self.generation {
            return None;
        }
        self.busy = false;
        match result {
            Ok(done) => {
                self.unreachable = None;
                Some(done)
            }
            Err(PairError::Unreachable(_)) => {
                self.unreachable = self.attempted.clone();
                self.address_error = self
                    .attempted_address
                    .map(|address| ts!("address_unreachable", address = address));
                None
            }
            Err(error) => {
                self.error = Some(pair_error(&error));
                None
            }
        }
    }

    pub fn fill_invite(&mut self, value: &str, window: &mut Window, cx: &mut App) -> bool {
        if parse_pair_url(value).is_none() {
            return false;
        }
        self.invitation
            .update(cx, |state, cx| state.set_value(value.trim(), window, cx));
        self.error = None;
        true
    }

    pub fn leave(&mut self, window: &mut Window, cx: &mut App) {
        if !self.busy {
            self.clear(window, cx);
        }
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut App) {
        self.error = None;
        self.let_in = true;
        self.attempted = None;
        self.unreachable = None;
        self.address_error = None;
        self.address
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.invitation
            .update(cx, |state, cx| state.set_value("", window, cx));
    }
}

pub fn joined_message(host: &PairedHost) -> Option<String> {
    host.space_name
        .as_ref()
        .map(|space| tr_s!("member.joined", space = space, machine = host.title()))
}

pub fn pair_error(error: &PairError) -> String {
    match error {
        PairError::Invalid => ts!("rejected"),
        PairError::AlreadyMember => tr_s!("member.already_member"),
        PairError::SpaceUnavailable => tr_s!("member.space_unavailable"),
        PairError::Disabled => ts!("disabled"),
        PairError::Protocol(_) => ts!("unconfirmed"),
        PairError::Busy => ts!("busy"),
        PairError::Lost(reason) => ts!("lost", reason = reason),
        PairError::Unreachable(reason) | PairError::Device(reason) => {
            ts!("failed", reason = reason)
        }
        PairError::Unsupported => {
            ts!("failed", reason = error)
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;

    fn invite() -> PairInvite {
        PairInvite {
            host_id: "ab".repeat(32),
            secret: "AAECAwQFBgcICQoLDA0ODw".into(),
            traverse: vec!["https://traverse.example/".into()],
            relay: Some("https://relay.example/".into()),
            port: 47420,
            space: None,
            group: None,
            peer: false,
        }
    }

    #[gpui::test]
    fn a_pasted_link_is_the_whole_request_and_anything_else_is_flagged(cx: &mut TestAppContext) {
        let (form, cx) = cx.add_window_view(|window, cx| Holder(PairForm::new(window, cx)));
        let url = tcode_client::pairing::pair_url(&invite());
        cx.update(|window, cx| {
            form.update(cx, |holder, cx| {
                holder.0.invitation.update(cx, |state, cx| {
                    state.set_value(format!("  {url}\n"), window, cx);
                });
            });
        });
        form.read_with(cx, |holder, cx| {
            assert_eq!(holder.0.request(cx), Some(invite()));
            assert!(!holder.0.invalid(cx));
            assert!(
                holder.0.should_submit(false, cx),
                "a link that parses is submitted without a button"
            );
        });
        form.update(cx, |holder, cx| {
            let (_, _, generation) = holder.0.begin_pair(cx).expect("a request");
            assert!(!holder.0.should_submit(false, cx));
            assert!(
                holder
                    .0
                    .finish_pair::<PairedHost>(generation, Err(PairError::Disabled))
                    .is_none()
            );
            assert!(!holder.0.busy);
            assert!(holder.0.error.is_some());
            assert!(!holder.0.should_submit(false, cx));
        });
        for rejected in [
            "tcode://pair?v=1&id=abc&code=123456",
            &format!(
                "tcode://pair?v=2&id={}&secret=AAECAwQFBgcICQoLDA0ODw&name=Studio&addr=10.0.0.4%3A47420",
                "ab".repeat(32)
            ),
            &"ab".repeat(32),
            "https://example.com/pair",
        ] {
            cx.update(|window, cx| {
                form.update(cx, |holder, cx| {
                    assert!(!holder.0.fill_invite(rejected, window, cx), "{rejected:?}");
                    holder.0.invitation.update(cx, |state, cx| {
                        state.set_value(rejected, window, cx);
                    });
                });
            });
            form.read_with(cx, |holder, cx| {
                assert_eq!(holder.0.request(cx), None, "{rejected:?}");
                assert!(holder.0.invalid(cx), "{rejected:?}");
            });
        }
        cx.update(|window, cx| {
            form.update(cx, |holder, cx| holder.0.clear(window, cx));
        });
        form.read_with(cx, |holder, cx| {
            assert!(!holder.0.invalid(cx), "an empty field is not an error");
            assert_eq!(holder.0.request(cx), None);
            assert!(!holder.0.should_submit(false, cx));
        });
    }

    #[test]
    fn a_link_decides_what_a_computer_becomes_and_a_phone_is_always_a_device() {
        let peer = PairInvite {
            peer: true,
            ..invite()
        };
        let group = PairInvite {
            group: Some("AAECAwQFBgcICQoLDA0ODw".into()),
            ..invite()
        };
        let space = PairInvite {
            space: Some("design".into()),
            ..invite()
        };
        for (invite, on_a_machine) in [
            (invite(), Offer::Window),
            (peer, Offer::Link),
            (group, Offer::Join),
            (space, Offer::Pair),
        ] {
            assert_eq!(Offer::of(&invite, true), on_a_machine);
            assert_eq!(Offer::of(&invite, false), Offer::Pair);
        }
    }

    struct Holder(PairForm);

    impl gpui::Render for Holder {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }
}
