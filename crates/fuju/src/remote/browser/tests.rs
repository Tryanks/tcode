use super::*;
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

fn poll<F: Future>(f: &mut Pin<Box<F>>) -> Poll<F::Output> {
    f.as_mut().poll(&mut Context::from_waker(Waker::noop()))
}

fn drain(s: &Services) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    s.drain(&mut out);
    out.into_iter().map(|m| m.0).collect()
}

fn request(s: &Services, tag: u8) -> i32 {
    let out = drain(s);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0][0], tag);
    i32::from_le_bytes(out[0][1..5].try_into().unwrap())
}

fn answer(id: i32, handle: i32, units: &[u16], last: bool) -> Response {
    let mut m = Bytes(vec![41, last.into(), 0, 0]);
    m.int(id);
    m.int(0);
    m.int(handle);
    m.0.extend(0_f64.to_le_bytes());
    for &u in units {
        m.short(u);
    }
    Response::parse(&m.0).unwrap()
}

#[test]
fn late_and_interleaved_file_replies_release_every_reference() {
    let s = Services::new(Arc::new(|| {}));
    let page = s.address();
    let mut a = Box::pin(page.pasted_files());
    let mut b = Box::pin(page.clipboard_image());
    assert!(poll(&mut a).is_pending());
    let a_id = request(&s, 57);
    assert!(poll(&mut b).is_pending());
    let b_id = request(&s, 57);
    let mut parts: Vec<_> = "b85/report📄.txt".encode_utf16().collect();
    let more = parts.split_off("b85/report".len() + 1);
    s.answer(answer(a_id, 0, &parts, false)).unwrap();
    drop(b);
    s.answer(answer(
        b_id,
        0,
        &"b99/icon.png".encode_utf16().collect::<Vec<_>>(),
        true,
    ))
    .unwrap();
    assert_eq!(request(&s, 47), 99);
    assert!(poll(&mut a).is_pending());
    s.answer(answer(a_id, 0, &more, true)).unwrap();
    let Poll::Ready(Ok(files)) = poll(&mut a) else {
        panic!()
    };
    let copy = files[0].clone();
    drop(files);
    assert!(drain(&s).is_empty());
    assert_eq!(copy.name(), "report📄.txt");
    drop(copy);
    assert_eq!(request(&s, 47), 85);
    assert_eq!(s.queue.lock().unwrap().units, 0);
}

#[test]
fn cancelling_an_unacknowledged_write_cannot_commit_a_prefix() {
    let s = Services::new(Arc::new(|| {}));
    let page = s.address();
    let mut start = Box::pin(page.download("report"));
    assert!(poll(&mut start).is_pending());
    s.answer(answer(request(&s, 53), 97, &[], true)).unwrap();
    let Poll::Ready(Ok(mut file)) = poll(&mut start) else {
        panic!()
    };
    let payload = vec![4; CHUNK + 1];
    let mut write = Box::pin(file.write_all(&payload));
    assert!(poll(&mut write).is_pending());
    let chunk = drain(&s);
    assert_eq!(chunk.len(), 1);
    assert_eq!(chunk[0].len(), CHUNK + 9);
    let id = i32::from_le_bytes(chunk[0][1..5].try_into().unwrap());
    drop(write);
    s.answer(answer(id, 0, &[], true)).unwrap();
    assert!(matches!(
        poll(&mut Box::pin(file.finish())),
        Poll::Ready(Err(_))
    ));
    let mut abort = Bytes::message(50, 0);
    abort.int(97);
    abort.byte(1);
    assert_eq!(drain(&s), [abort.0]);
}

#[test]
fn a_future_held_by_another_executor_does_not_keep_the_page_alive() {
    let s = Services::new(Arc::new(|| {}));
    let page = s.address();
    let mut read = Box::pin(page.clipboard_image());
    assert!(poll(&mut read).is_pending());
    drop(s);
    let Poll::Ready(Err(e)) = poll(&mut read) else {
        panic!()
    };
    assert_eq!(e.kind(), io::ErrorKind::NotConnected);
    assert!(page.enable_file_drop().is_err());
}
