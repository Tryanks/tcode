use fuju::reactive::*;
use std::{
    cell::{Cell, RefCell},
    future::poll_fn,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::Poll,
};

#[test]
fn a_changed_memo_switches_inputs_even_when_the_result_is_equal() {
    let mut rt = Runtime::new();
    let root = rt.root();
    let first = rt.state(root, true);
    let a = rt.state(root, 1);
    let b = rt.state(root, 1);
    let visits = Rc::new(Cell::new(0));
    let selected = rt.memo(root, {
        let visits = visits.clone();
        move |rx| {
            visits.set(visits.get() + 1);
            if first.get(rx) { a.get(rx) } else { b.get(rx) }
        }
    });
    let doubled = rt.memo(root, move |rx| selected.get(rx) * 2);
    let tripled = rt.memo(root, move |rx| selected.get(rx) * 3);
    let outputs = Rc::new(RefCell::new(Vec::new()));
    rt.bind(root, bind(move |rx| doubled.get(rx) + tripled.get(rx)), {
        let outputs = outputs.clone();
        move |value: i32| outputs.borrow_mut().push(value)
    });
    rt.run(root, |cx| {
        first.set(cx, false);
    });
    rt.flush();
    rt.run(root, |cx| {
        a.set(cx, 2);
    });
    assert!(!rt.has_pending());
    rt.run(root, |cx| {
        cx.batch(|tx| {
            b.set(tx, 3);
            assert_eq!(doubled.get(tx), 6);
            b.set(tx, 4);
            assert_eq!(tripled.get(tx), 12);
            assert_eq!(doubled.get(tx), 8);
        })
    });
    assert_eq!(*outputs.borrow(), [5]);
    rt.flush();
    assert_eq!(*outputs.borrow(), [5, 20]);
    assert_eq!(visits.get(), 4);
}

#[test]
fn error_returns_keep_writes_and_a_later_effect_joins_the_same_flush() {
    let mut rt = Runtime::new();
    let root = rt.root();
    let src = rt.state(root, Vec::new());
    let count = rt.state(root, 0);
    let last = Rc::new(Cell::new(0));
    rt.effect(
        root,
        move |rx| src.with(rx, Vec::len),
        move |cx, len| {
            count.set(cx, len);
        },
    );
    rt.bind::<usize>(root, count, {
        let last = last.clone();
        move |value| last.set(value)
    });
    rt.run(root, |cx| {
        let result = src.update(cx, |values| {
            values.push(7);
            Err::<(), _>("application error")
        });
        assert!(result.is_err());
    });
    rt.flush();
    assert_eq!(last.get(), 1);
    assert!(!rt.has_pending());
}

#[test]
fn structural_removal_revokes_the_row_before_any_old_child_binding_can_run() {
    let mut rt = Runtime::new();
    let root = rt.root();
    let show = rt.state(root, false);
    let mut mounted = None;
    let child = Rc::new(Cell::new(None));
    let seen = Rc::new(RefCell::new(Vec::new()));
    rt.structure_input::<bool>(root, show, {
        let child = child.clone();
        let seen = seen.clone();
        move |rt, visible| {
            if let Some(id) = mounted.take() {
                rt.dispose(id);
            }
            if visible {
                let id = rt.child(root);
                mounted = Some(id);
                let state = rt.state(id, String::from("current"));
                child.set(Some(state));
                let seen = seen.clone();
                rt.bind_text(id, state, move |s| seen.borrow_mut().push(s));
            }
        }
    });
    rt.run(root, |cx| {
        show.set(cx, true);
    });
    rt.flush();
    let old = child.get().unwrap();
    let weak_read = rt.memo(root, move |rx| old.try_with(rx, String::len));
    assert_eq!(rt.peek(|rx| weak_read.get(rx)), Ok(7));
    rt.run(root, |cx| {
        old.update(cx, |title| title.push('!'));
        show.set(cx, false);
    });
    rt.flush();
    rt.run(root, |cx| {
        show.set(cx, true);
    });
    rt.flush();
    assert_eq!(rt.peek(|rx| weak_read.get(rx)), Err(Gone));
    assert_eq!(
        rt.run(root, |cx| old.try_update(cx, String::clear)),
        Err(Gone)
    );
    assert_ne!(child.get(), Some(old));
    assert_eq!(*seen.borrow(), ["current", "current"]);
}

#[test]
fn only_order_and_membership_follow_key_changes_and_replacements_keep_the_slot() {
    let mut rt = Runtime::new();
    let root = rt.root();
    let items = rt.keyed::<String, i32>(root);
    let log = Rc::new(RefCell::new(Vec::new()));
    rt.watch_keys(root, items, {
        let log = log.clone();
        move |_, change| log.borrow_mut().push(change)
    });
    let key = "active".to_owned();
    let values = Rc::new(RefCell::new(Vec::new()));
    rt.effect(
        root,
        {
            let key = key.clone();
            move |rx| items.with(rx, &key, |item| item.copied())
        },
        {
            let values = values.clone();
            move |_, value| values.borrow_mut().push(value)
        },
    );
    rt.run(root, |cx| {
        items.insert(cx, "other".to_owned(), 0);
    });
    rt.flush();
    let original = rt.run(root, |cx| items.insert(cx, key.clone(), 1));
    rt.flush();
    rt.run(root, |cx| {
        items.move_to(cx, &key, 0);
        items.update(cx, &"other".to_owned(), |v| *v += 1);
    });
    rt.flush();
    rt.run(root, |cx| {
        assert_eq!(items.insert(cx, key.clone(), 2), original);
    });
    rt.flush();
    rt.run(root, |cx| {
        items.remove(cx, &key);
        assert_ne!(items.insert(cx, key.clone(), 3), original);
        assert_eq!(original.try_with(cx, |_| ()), Err(Gone));
    });
    rt.flush();
    rt.run(root, |cx| {
        items.remove(cx, &key);
    });
    rt.flush();
    assert_eq!(*values.borrow(), [None, Some(1), Some(2), Some(3), None]);
    assert_eq!(
        *log.borrow(),
        [
            KeyDelta::Reset(Vec::new()),
            KeyDelta::Insert {
                index: 0,
                key: "other".to_owned()
            },
            KeyDelta::Insert {
                index: 1,
                key: key.clone()
            },
            KeyDelta::Move { from: 1, to: 0 },
            KeyDelta::Remove {
                index: 0,
                key: key.clone()
            },
            KeyDelta::Insert {
                index: 1,
                key: key.clone()
            },
            KeyDelta::Remove { index: 1, key },
        ]
    );
}

#[test]
fn a_long_gap_or_short_lived_insert_resynchronizes_from_current_keys() {
    let mut rt = Runtime::new();
    let root = rt.root();
    let items = rt.keyed(root);
    let log = Rc::new(RefCell::new(Vec::new()));
    rt.watch_keys(root, items, {
        let log = log.clone();
        move |_, change| log.borrow_mut().push(change)
    });
    rt.run(root, |cx| {
        for i in 0..1000 {
            items.insert(cx, i, i);
        }
    });
    rt.flush();
    rt.run(root, |cx| {
        items.insert(cx, 1200, 1);
        items.remove(cx, &1200);
        items.insert(cx, 1200, 2);
    });
    rt.flush();
    assert_eq!(
        *log.borrow(),
        [
            KeyDelta::Reset(vec![]),
            KeyDelta::Reset((0..1000).collect()),
            KeyDelta::Reset((0..1000).chain([1200]).collect()),
        ]
    );
}

#[test]
fn one_inbox_batch_updates_only_the_affected_part_and_never_a_reopened_row() {
    #[derive(Clone, Copy)]
    struct Row {
        label: State<String>,
        buffer: State<Vec<u8>>,
    }
    let mut rt = Runtime::new();
    let wakeups = Arc::new(AtomicUsize::new(0));
    rt.set_waker({
        let wakeups = wakeups.clone();
        move || {
            wakeups.fetch_add(1, Ordering::SeqCst);
        }
    });
    let root = rt.root();
    let items = rt.keyed(root);
    let add = |cx: &mut Cx| {
        items
            .or_insert_with(cx, 42, |owner| Row {
                label: owner.state(String::from("terminal")),
                buffer: owner.state(Vec::new()),
            })
            .get(cx)
    };
    let item = rt.run(root, add);
    let handle = rt.child(root);
    let labels = Rc::new(Cell::new(0));
    rt.bind_text(handle, item.label, {
        let labels = labels.clone();
        move |_| labels.set(labels.get() + 1)
    });
    let frames = Rc::new(RefCell::new(Vec::new()));
    rt.effect(handle, move |rx| item.buffer.cloned(rx), {
        let frames = frames.clone();
        move |_, frame| frames.borrow_mut().push(frame)
    });
    let input = rt.inbox(handle, move |cx, byte| {
        item.buffer.update(cx, |buf| buf.push(byte))
    });
    std::thread::spawn({
        let input = input.clone();
        move || {
            for byte in b"abc" {
                input.send(*byte).unwrap();
            }
        }
    })
    .join()
    .unwrap();
    assert_eq!(wakeups.load(Ordering::SeqCst), 1);
    rt.flush();
    assert_eq!(labels.get(), 1);
    assert_eq!(*frames.borrow(), [b"".to_vec(), b"abc".to_vec()]);
    input.send(b'x').unwrap();
    rt.dispose(handle);
    rt.run(root, |cx| {
        items.remove(cx, &42);
        assert_eq!(item.buffer.try_with(cx, Vec::len), Err(Gone));
        add(cx);
    });
    rt.flush();
    assert_eq!(input.send(b'z'), Err(b'z'));
    assert_eq!(frames.borrow().len(), 2);
}

#[test]
fn task_wakes_are_coalesced_and_an_owner_cancels_its_pending_future() {
    let mut rt = Runtime::new();
    let owner = rt.child(rt.root());
    let polls = Rc::new(Cell::new(0));
    let wake = Rc::new(RefCell::new(None));
    rt.task(
        owner,
        poll_fn({
            let wake = wake.clone();
            let polls = polls.clone();
            move |cx| {
                polls.set(polls.get() + 1);
                *wake.borrow_mut() = Some(cx.waker().clone());
                Poll::Pending
            }
        }),
    );
    rt.flush();
    let waker = wake.borrow().clone().unwrap();
    waker.wake_by_ref();
    waker.wake_by_ref();
    rt.flush();
    assert_eq!(polls.get(), 2);
    rt.dispose(owner);
    waker.wake();
    assert!(!rt.has_pending());
    assert_eq!(Rc::strong_count(&polls), 1);
}

#[test]
#[should_panic(expected = "different runtime")]
fn a_handle_cannot_alias_another_runtime() {
    let mut a = Runtime::new();
    let state = a.state(a.root(), 1u8);
    let b = Runtime::new();
    b.peek(|rx| state.get(rx));
}

#[test]
#[should_panic(expected = "reactive cycle")]
fn a_feedback_cycle_is_stopped_within_one_flush() {
    let mut rt = Runtime::new();
    let root = rt.root();
    let toggle = rt.state(root, false);
    rt.effect(
        root,
        move |rx| toggle.get(rx),
        move |cx, value| {
            toggle.set(cx, !value);
        },
    );
    rt.flush();
}

#[test]
fn closing_an_app_disposes_children_and_their_parent_exactly_once() {
    let log = Rc::new(RefCell::new(Vec::new()));
    {
        let app = fuju::App::new(|ui| {
            let record = |step| {
                let log = log.clone();
                move || log.borrow_mut().push(step)
            };
            ui.on_dispose(record("root"));
            ui.scope(|ui| {
                ui.on_dispose(record("first"));
                ui.on_dispose(record("last"));
            });
        });
        drop(app);
    }
    assert_eq!(*log.borrow(), ["last", "first", "root"]);
}

#[test]
fn a_panicking_binding_stops_its_runtime_but_does_not_skip_rust_drop() {
    let mut rt = Runtime::new();
    let root = rt.root();
    let value = rt.state(root, false);
    let held = Rc::new(());
    rt.state(root, held.clone());
    let cleanup = Rc::new(Cell::new(false));
    rt.on_dispose(root, {
        let cleanup = cleanup.clone();
        move || cleanup.set(true)
    });
    let input = rt.inbox(root, |_, (): ()| panic!("unexpected delivery"));
    rt.bind::<bool>(root, value, |fail| assert!(!fail, "broken binding"));
    rt.run(root, |cx| {
        value.set(cx, true);
    });
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rt.flush()));
    assert!(panic.is_err());
    assert!(rt.is_failed());
    assert!(input.is_closed());
    assert!(input.send(()).is_err());
    assert!(!rt.has_pending());
    rt.flush();
    assert!(!rt.dispose(root));
    drop(rt);
    assert_eq!(Rc::strong_count(&held), 1);
    assert!(!cleanup.get());
}

#[test]
fn a_host_can_stop_one_runtime_and_leave_the_other_running() {
    let mut stopped = Runtime::new();
    let mut healthy = Runtime::new();
    let closed = stopped.inbox(stopped.root(), |_, _: u8| panic!("late message"));
    let observed = Rc::new(Cell::new(0));
    let active = healthy.inbox(healthy.root(), {
        let observed = observed.clone();
        move |_, n| observed.set(n)
    });
    stopped.on_dispose(stopped.root(), || panic!("unexpected cleanup"));
    closed.send(1).unwrap();
    active.send(7).unwrap();
    stopped.mark_failed();
    stopped.flush();
    healthy.flush();
    assert_eq!(observed.get(), 7);
    assert!(closed.is_closed());
    assert!(!active.is_closed());
}

#[test]
fn cancelling_a_sleep_or_its_clock_cannot_leave_a_deadline_or_reach_a_reused_owner() {
    use std::{
        task::{Context, Waker},
        time::Duration,
    };
    let mut runtime = Runtime::new();
    let root = runtime.root();
    let owner = runtime.child(root);
    let clock = runtime.clock(owner);
    runtime.advance(Duration::ZERO);
    let mut wait = Box::pin(clock.sleep(Duration::from_secs(30)));
    assert!(
        wait.as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    assert_eq!(runtime.next_wake(), Some(Duration::from_secs(30)));
    drop(wait);
    assert_eq!(runtime.next_wake(), None);

    let observed = Rc::new(Cell::new(None));
    let output = observed.clone();
    let task_clock = clock.clone();
    runtime.task(root, async move {
        output.set(Some(task_clock.sleep(Duration::from_secs(3)).await));
        assert_eq!(task_clock.next_frame().await, Err(Gone));
    });
    runtime.flush();
    runtime.advance(Duration::from_secs(2));
    assert_eq!(runtime.next_wake(), Some(Duration::from_secs(1)));
    runtime.dispose(owner);
    let replacement = runtime.child(root);
    assert_ne!(replacement, owner);
    runtime.flush();
    assert_eq!(clock.elapsed(), Err(Gone));
    assert_eq!(observed.get(), Some(Err(Gone)));
    assert_eq!(runtime.next_wake(), None);
}

#[test]
fn a_queued_post_paint_callback_can_still_be_cancelled() {
    let mut runtime = Runtime::new();
    let root = runtime.root();
    let timer = runtime.run(root, |cx| {
        cx.after_frame(|_| panic!("callback was cancelled"))
    });
    runtime.frame_finished();
    runtime.run(root, |cx| assert!(timer.cancel(cx)));
    runtime.flush();
    assert_eq!(runtime.next_wake(), None);
}

#[test]
fn an_external_change_wakes_the_window_and_drops_unused_subscriptions() {
    let wakeups = Arc::new(AtomicUsize::new(0));
    let mut rt = Runtime::new();
    rt.set_waker({
        let wakeups = wakeups.clone();
        move || {
            wakeups.fetch_add(1, Ordering::SeqCst);
        }
    });
    let root = rt.root();
    let owner = rt.child(root);
    let value = Rc::new(Cell::new(0));
    let source = Rc::new(Dependency::default());
    let derived = rt.memo(owner, {
        let value = value.clone();
        let source = source.clone();
        move |rx| {
            source.track(rx);
            value.get() * 2
        }
    });
    let results = Rc::new(RefCell::new(Vec::new()));
    rt.bind::<i32>(owner, derived, {
        let results = results.clone();
        move |value| results.borrow_mut().push(value)
    });
    rt.flush();
    wakeups.store(0, Ordering::SeqCst);
    rt.run(owner, |cx| {
        for n in 1..=3 {
            value.set(n);
            source.invalidate(cx);
            assert_eq!(derived.get(cx), n * 2);
        }
    });
    assert_eq!(wakeups.load(Ordering::SeqCst), 1);
    rt.flush();
    assert_eq!(*results.borrow(), [0, 6]);
    rt.dispose(owner);
    rt.run(root, |cx| source.invalidate(cx));
    assert!(!rt.has_pending());
}

#[test]
fn a_window_frame_outlives_the_view_requesting_it() {
    let mut rt = Runtime::new();
    let root = rt.root();
    let owner = rt.child(root);
    let done = rt.state(root, false);
    rt.run(owner, |cx| {
        cx.next_frame(|_| panic!("disposed frame"));
        cx.next_window_frame(move |cx| {
            assert_eq!(cx.scope(), root);
            done.set(cx, true);
        });
    });
    rt.dispose(owner);
    rt.tick();
    assert!(rt.peek(|rx| done.get(rx)));
}

#[test]
fn retiring_a_collection_wakes_a_window_that_only_observes_an_entry() {
    let mut rt = Runtime::new();
    let root = rt.root();
    let child = rt.child(root);
    let rows = rt.keyed(child);
    let item = rt.run(root, |cx| rows.insert(cx, 12, "draft"));
    let rendered = Rc::new(Cell::new(None));
    let output = rendered.clone();
    rt.effect(
        root,
        move |rx| item.try_with(rx, |v| *v).ok(),
        move |_, v| output.set(v),
    );
    let wakes = Arc::new(AtomicUsize::new(0));
    let count = wakes.clone();
    rt.set_waker(move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    assert_eq!(rendered.get(), Some("draft"));
    rt.dispose(child);
    assert_eq!(wakes.load(Ordering::SeqCst), 1);
    rt.flush();
    assert_eq!(rendered.get(), None);
    assert!(!rt.has_pending());
}

#[test]
fn the_last_sender_releases_its_callback_after_the_last_delivery() {
    let mut rt = Runtime::new();
    let root = rt.root();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = calls.clone();
    let captured = Rc::new(());
    let weak = Rc::downgrade(&captured);
    let address = rt.inbox(root, move |_, n: u32| {
        let _keep = &captured;
        log.borrow_mut().push(n);
    });
    let other = address.clone();
    address.send(1).unwrap();
    drop(address);
    rt.flush();
    assert!(weak.upgrade().is_some());
    std::thread::spawn(move || other.send(2).unwrap())
        .join()
        .unwrap();
    rt.flush();
    assert_eq!(*calls.borrow(), [1, 2]);
    assert!(weak.upgrade().is_none());
    assert!(!rt.has_pending());
    assert!(rt.is_alive(root));
}
