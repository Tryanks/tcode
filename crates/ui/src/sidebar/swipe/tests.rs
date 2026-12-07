use std::time::Duration;

use agent::test_support::ev;
use gpui::{Bounds, Point, TestAppContext, TouchPhase, VisualTestContext, point};
use tcode_core::project::Project;
use tcode_runtime::pipe::{HostServices, SpawnedHost, spawn_host};
use tcode_services::store::SessionStore;

use super::*;
use crate::store::tests::LocalHostDriver;
use crate::test_client::ScratchDir;
use crate::test_frames::{draw, draw_settled, resize, touch};

const FRAME: Duration = Duration::from_millis(16);

struct Phone {
    store: gpui::Entity<WorkspaceStore>,
    driver: LocalHostDriver,
    host: SpawnedHost,
    scripts: tcode_runtime::app::Scripts,
    provider: Option<crate::chat::tests::ScriptedHandles>,
    _dir: ScratchDir,
}

fn phone<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    threads: usize,
) -> (Phone, &'a mut VisualTestContext) {
    cx.update(crate::test_client::init);
    let dir = ScratchDir::new(name);
    let root = dir.as_path().to_path_buf();
    let disk = SessionStore::open_at(root.clone()).unwrap();
    let project = Project::from_root(root);
    disk.upsert_project(&project).unwrap();
    for index in 0..threads {
        let mut meta = tcode_core::test_support::meta(
            &format!("swipe-{index}"),
            agent::ProviderKind::ClaudeCode,
            Some(&project.id),
        );
        meta.updated_at = 1000 - index as u64;
        meta.created_at = meta.updated_at;
        disk.upsert_meta(&meta).unwrap();
    }
    let scripts = tcode_runtime::app::Scripts::default();
    let host = spawn_host(
        disk,
        HostServices {
            provider_launcher: scripts.launcher(),
            ..HostServices::default()
        },
    )
    .unwrap();
    let mut driver = LocalHostDriver::new(&host);
    let store = driver.workspace(cx);
    let navigation = cx.new(|_| WindowState::default().with_compact(true));
    let sidebar = cx.new(|cx| SessionsSidebar::new(vec![store.clone()], navigation.clone(), cx));
    let (_, cx) = cx.add_window_view(|window, cx| gpui_base::Root::new(sidebar, window, cx));
    cx.update(|_, cx| cx.set_reduce_motion(false));
    resize(cx, 393., 852.);
    draw_settled(cx);
    (
        Phone {
            store,
            driver,
            host,
            scripts,
            provider: None,
            _dir: dir,
        },
        cx,
    )
}

impl Phone {
    fn row(&self, cx: &mut VisualTestContext, index: usize) -> Bounds<Pixels> {
        self.try_row(cx, index)
            .unwrap_or_else(|| panic!("row {index} is drawn"))
    }

    fn try_row(&self, cx: &mut VisualTestContext, index: usize) -> Option<Bounds<Pixels>> {
        cx.debug_bounds(format!("compact-row-swipe-{index}").leak())
    }

    fn settled(&self, cx: &VisualTestContext, index: usize) -> bool {
        self.store.read_with(cx, |store, _| {
            store
                .thread_meta(&format!("swipe-{index}"))
                .is_some_and(|m| m.is_settled())
        })
    }

    fn until(
        &mut self,
        cx: &mut VisualTestContext,
        what: &str,
        mut ready: impl FnMut(&Phone, &mut VisualTestContext) -> bool,
    ) {
        loop {
            self.driver.step(cx);
            let asked = frame(cx);
            if ready(self, cx) {
                draw(cx);
                return;
            }
            if !asked && !frame(cx) {
                if ready(self, cx) {
                    draw(cx);
                    return;
                }
                self.driver.wait_for_host(what);
            }
        }
    }

    fn open_first(&mut self, cx: &mut VisualTestContext) {
        self.store
            .update(cx, |store, cx| store.show_thread("swipe-0".into(), cx));
        self.until(cx, "the thread to open", |phone, cx| {
            phone
                .store
                .read_with(cx, |store, cx| !store.chat_loading_for(Some("swipe-0"), cx))
        });
    }

    fn turn(&mut self, cx: &mut VisualTestContext, running: bool) {
        if running {
            let provider = crate::chat::tests::scripted_turn(
                &self.scripts,
                &mut self.driver,
                "swipe-0",
                agent::ProviderKind::ClaudeCode,
                cx,
            );
            provider.1.try_send(ev::turn_started("busy")).unwrap();
            self.provider = Some(provider);
        } else {
            self.provider
                .as_ref()
                .expect("a running turn")
                .1
                .try_send(ev::turn_done("busy"))
                .unwrap();
        }
        self.until(cx, "the turn to reach the list", |phone, cx| {
            phone
                .store
                .read_with(cx, |store, _| store.turn_running_for("swipe-0"))
                == running
        });
    }

    fn uncovers(&mut self, cx: &mut VisualTestContext, shown: &str, not: &str) {
        let what = format!("the row to show {shown}");
        let at = |label: &str| &*format!("row-swipe-shows-{label}-swipe-0").leak();
        let (shown, not) = (at(shown), at(not));
        self.until(cx, &what, |_, cx| {
            cx.debug_bounds(shown).is_some() && cx.debug_bounds(not).is_none()
        });
    }

    fn close(mut self, cx: &mut VisualTestContext) {
        self.driver.shutdown(cx, &self.host);
    }
}

fn frame(cx: &mut VisualTestContext) -> bool {
    cx.executor().advance_clock(FRAME);
    let asked = cx.update(|window, cx| window.simulate_next_frame(cx)) > 0;
    draw(cx);
    asked
}

#[derive(Clone, Copy)]
struct Finger {
    id: u64,
    at: Point<Pixels>,
}

impl Finger {
    fn down(cx: &mut VisualTestContext, id: u64, at: Point<Pixels>) -> Self {
        touch(cx, id, TouchPhase::Started, at);
        Self { id, at }
    }

    fn stroke(&mut self, cx: &mut VisualTestContext, dx: f32, steps: usize, every: Duration) {
        for _ in 0..steps {
            cx.executor().advance_clock(every);
            self.at += point(px(dx), px(0.));
            touch(cx, self.id, TouchPhase::Moved, self.at);
            draw(cx);
        }
    }

    fn lift(self, cx: &mut VisualTestContext) {
        touch(cx, self.id, TouchPhase::Ended, self.at);
        draw(cx);
    }
}

fn swipe_away(cx: &mut VisualTestContext, phone: &Phone, index: usize) {
    let at = phone.row(cx, index).center();
    let mut finger = Finger::down(cx, 1, at);
    finger.stroke(cx, -30., 10, FRAME);
    cx.executor().advance_clock(Duration::from_millis(120));
    finger.lift(cx);
}

#[gpui::test]
fn a_row_does_what_its_thread_lets_it_when_the_finger_lifts(cx: &mut TestAppContext) {
    let (mut phone, cx) = phone(cx, "swipe-turns", 3);
    let rest = phone.row(cx, 0);
    phone.open_first(cx);

    let mut finger = Finger::down(cx, 1, rest.center());
    finger.stroke(cx, -25., 8, FRAME);
    phone.uncovers(cx, "Settle", "Working");
    phone.turn(cx, true);
    phone.uncovers(cx, "Working", "Settle");
    finger.lift(cx);
    phone.driver.round_trip(cx);
    assert!(phone.try_row(cx, 0).is_some(), "the row stays in the list");
    assert!(
        !phone.settled(cx, 0),
        "a turn begun under it leaves it active"
    );

    let mut finger = Finger::down(cx, 2, rest.center());
    finger.stroke(cx, -25., 8, FRAME);
    phone.uncovers(cx, "Working", "Settle");
    phone.turn(cx, false);
    phone.uncovers(cx, "Settle", "Working");
    finger.lift(cx);
    phone.until(cx, "the thread to settle", |phone, cx| phone.settled(cx, 0));
    phone.close(cx);
}

#[gpui::test]
fn a_refused_settle_returns_the_row_and_leaves_the_thread_active(cx: &mut TestAppContext) {
    let (mut phone, cx) = phone(cx, "swipe-refused", 3);
    phone.open_first(cx);
    let _ = phone.scripts.script(agent::ProviderKind::ClaudeCode);
    let _sent = phone
        .driver
        .link
        .command(tcode_protocol::test_support::cmd::send("swipe-0", "Go on."));

    swipe_away(cx, &phone, 0);
    draw_settled(cx);
    phone.until(cx, "the row to return", |phone, cx| {
        phone.try_row(cx, 0).is_some()
    });
    assert!(!phone.settled(cx, 0));
    phone.close(cx);
}

#[gpui::test]
fn a_sideways_pan_no_row_takes_does_not_swallow_the_next_tap(cx: &mut TestAppContext) {
    let (phone, cx) = phone(cx, "swipe-idle", 3);
    let rest = phone.row(cx, 0);
    let mut inward = Finger::down(cx, 1, point(rest.left() + px(12.), rest.center().y));
    inward.stroke(cx, 16., 6, Duration::from_millis(8));
    inward.lift(cx);
    frame(cx);

    let at = phone.row(cx, 1).center();
    Finger::down(cx, 2, at).lift(cx);
    assert_eq!(
        phone.store.read_with(cx, |store, _| store.open_threads()),
        ["swipe-1"]
    );
    phone.close(cx);
}

#[gpui::test]
fn a_settled_row_swipes_back_to_active(cx: &mut TestAppContext) {
    let (mut phone, cx) = phone(cx, "swipe-unsettle", 4);
    let link = phone.driver.link.clone();
    phone
        .driver
        .await_with_events(
            cx,
            link.command(Command::SettleSession {
                session_id: "swipe-3".into(),
            }),
        )
        .unwrap();
    phone.driver.step(cx);
    phone.until(cx, "the thread to settle", |phone, cx| {
        phone.settled(cx, 3) && phone.try_row(cx, 3).is_none()
    });
    draw_settled(cx);
    let shelf = cx
        .debug_bounds("settled-recent")
        .expect("the settled shelf");
    touch(cx, 1, TouchPhase::Started, shelf.center());
    touch(cx, 1, TouchPhase::Ended, shelf.center());
    phone.until(cx, "the shelf's rows", |phone, cx| {
        phone.try_row(cx, 3).is_some()
    });
    draw_settled(cx);

    swipe_away(cx, &phone, 3);
    phone.until(cx, "the thread to return", |phone, cx| {
        !phone.settled(cx, 3)
    });
    draw_settled(cx);
    assert!(phone.try_row(cx, 2).is_some(), "the others stay");
    assert!(
        phone.try_row(cx, 3).is_some(),
        "it is among the active threads"
    );
    phone.close(cx);
}

#[gpui::test]
fn a_swiped_row_settles_and_the_next_tap_still_opens(cx: &mut TestAppContext) {
    let (mut phone, cx) = phone(cx, "swipe-tap", 3);
    let at = phone.row(cx, 0).center();
    let mut finger = Finger::down(cx, 1, at);
    finger.stroke(cx, -40., 6, FRAME);
    finger.lift(cx);
    phone.until(cx, "the thread to settle", |phone, cx| phone.settled(cx, 0));

    let next = phone.row(cx, 2);
    Finger::down(cx, 2, point(next.center().x, next.bottom() - px(8.))).lift(cx);
    assert_eq!(
        phone.store.read_with(cx, |store, _| store.open_threads()),
        ["swipe-2"],
        "the released swipe's fling does not swallow the next tap"
    );
    phone.close(cx);
}
