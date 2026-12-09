pub(crate) mod motion;

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, sync_channel};
use std::time::{Duration, Instant};

use self::motion::{Effect, Point, Waypoint};

static SUBMISSIONS: Mutex<Submissions> = Mutex::new(Submissions {
    enabled: false,
    revision: 0,
    owner: None,
});

pub(crate) struct Submissions {
    enabled: bool,
    revision: u64,
    owner: Option<(u64, u64)>,
}

impl Submissions {
    pub(crate) fn reserve(
        &mut self,
        feedback: Option<crate::feedback::FeedbackTicket>,
        now: Instant,
    ) -> Publication {
        self.revision += 1;
        self.owner = feedback
            .as_ref()
            .map(|ticket| (ticket.owner, ticket.action));
        Publication {
            revision: self.revision,
            reserved_at: now,
            feedback,
        }
    }

    fn accepts(&self, queued: &QueuedCommand, now: Instant) -> bool {
        queued.publication.revision == self.revision
            && (matches!(queued.command, UiCommand::Clear)
                || (self.enabled && queued.publication.is_current(now)))
    }

    fn clear(
        &mut self,
        owner: Option<u64>,
        action: Option<u64>,
        now: Instant,
    ) -> Option<QueuedCommand> {
        if let Some(owner) = owner
            && !self.owner.is_some_and(|current| {
                current.0 == owner && action.is_none_or(|action| current.1 == action)
            })
        {
            return None;
        }
        Some(QueuedCommand {
            command: UiCommand::Clear,
            publication: self.reserve(None, now),
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Publication {
    revision: u64,
    reserved_at: Instant,
    feedback: Option<crate::feedback::FeedbackTicket>,
}

impl Publication {
    pub(crate) fn is_current(&self, now: Instant) -> bool {
        match &self.feedback {
            None => now < self.reserved_at + LINGER,
            Some(ticket) => {
                ticket.is_current() && ticket.finished().is_none_or(|done| now < done + LINGER)
            }
        }
    }
}

pub(crate) struct QueuedCommand {
    pub(crate) command: UiCommand,
    pub(crate) publication: Publication,
}

pub(crate) enum UiCommand {
    Show {
        window_id: u32,
        point: Option<Point>,
        waypoints: Vec<Waypoint>,
    },
    Clear,
}

pub(crate) const LINGER: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OverlayActionKind {
    Click,
    Point,
}

pub(crate) fn set_enabled(on: bool, enqueue: impl FnOnce(QueuedCommand)) {
    let mut submissions = SUBMISSIONS.lock().unwrap();
    let was_enabled = submissions.enabled;
    submissions.enabled = on;
    if was_enabled
        && !on
        && let Some(command) = submissions.clear(None, None, Instant::now())
    {
        enqueue(command);
    }
}

pub(crate) fn is_enabled() -> bool {
    SUBMISSIONS.lock().unwrap().enabled
}

pub(crate) fn begin_action(
    feedback: Option<crate::feedback::FeedbackTicket>,
) -> Option<Publication> {
    let mut submissions = SUBMISSIONS.lock().unwrap();
    (submissions.enabled && feedback.as_ref().is_none_or(|ticket| ticket.is_current()))
        .then(|| submissions.reserve(feedback, Instant::now()))
}

pub(crate) fn clear(owner: Option<u64>, action: Option<u64>, enqueue: impl FnOnce(QueuedCommand)) {
    let mut submissions = SUBMISSIONS.lock().unwrap();
    if let Some(command) = submissions.clear(owner, action, Instant::now()) {
        enqueue(command);
    }
}

pub(crate) fn run_accepted(
    command: QueuedCommand,
    now: Instant,
    run: impl FnOnce(UiCommand, Publication),
) {
    let submissions = SUBMISSIONS.lock().unwrap();
    if submissions.accepts(&command, now) {
        run(command.command, command.publication);
    }
}

pub(crate) struct CursorArrival(Option<Receiver<()>>);

const MAX_ARRIVAL_WAIT: Duration = Duration::from_secs(2);

impl CursorArrival {
    pub(crate) fn none() -> Self {
        Self(None)
    }

    pub(crate) fn wait(self) {
        if let Some(arrival) = self.0 {
            let _ = arrival.recv_timeout(MAX_ARRIVAL_WAIT);
        }
    }
}

fn awaited(waypoint: &mut Waypoint, paced: bool) -> CursorArrival {
    if !paced {
        return CursorArrival::none();
    }
    let (reached, arrival) = sync_channel(1);
    waypoint.reached = Some(reached);
    CursorArrival(Some(arrival))
}

pub(crate) fn is_finite_point(point: Point) -> bool {
    point.0.is_finite() && point.1.is_finite()
}

pub(crate) fn action(
    publication: Publication,
    window_id: u32,
    kind: OverlayActionKind,
    point: Option<Point>,
    paced: bool,
) -> Option<(QueuedCommand, CursorArrival)> {
    let Some(point) = point else {
        return Some((
            QueuedCommand {
                publication,
                command: UiCommand::Show {
                    window_id,
                    point: None,
                    waypoints: Vec::new(),
                },
            },
            CursorArrival::none(),
        ));
    };
    if !is_finite_point(point) {
        return None;
    }
    let effect = (kind == OverlayActionKind::Click).then_some(Effect::Click);
    let mut waypoint = Waypoint::new(point, effect);
    let arrival = awaited(&mut waypoint, paced);
    Some((
        QueuedCommand {
            publication,
            command: UiCommand::Show {
                window_id,
                point: Some(point),
                waypoints: vec![waypoint],
            },
        },
        arrival,
    ))
}

pub(crate) fn drag(
    publication: Publication,
    window_id: u32,
    from: Point,
    to: Point,
    paced: bool,
) -> Option<(QueuedCommand, CursorArrival)> {
    if !is_finite_point(from) || !is_finite_point(to) {
        return None;
    }
    let mut start = Waypoint::new(from, Some(Effect::Press));
    let arrival = awaited(&mut start, paced);
    Some((
        QueuedCommand {
            publication,
            command: UiCommand::Show {
                window_id,
                point: Some(to),
                waypoints: vec![start, Waypoint::new(to, Some(Effect::Release))],
            },
        },
        arrival,
    ))
}
