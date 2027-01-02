use super::*;
use crate::{ClipboardFormat, NodeId, Reply};
use std::collections::HashMap;

const LIMIT: usize = 8 * 1024 * 1024;
const MAX_REQUESTS: usize = 64;

enum Destination {
    Paste(Option<NodeId>),
    Read(Reply<Option<String>>),
    Write(Reply<bool>),
}

#[derive(Default)]
pub(super) struct Clipboard {
    next: i32,
    pending: HashMap<i32, (Destination, Vec<u16>)>,
    buffered: usize,
}

impl Clipboard {
    fn begin(&mut self, destination: Destination) -> i32 {
        loop {
            self.next = self.next.checked_add(1).unwrap_or(1);
            if let std::collections::hash_map::Entry::Vacant(slot) = self.pending.entry(self.next) {
                slot.insert((destination, Vec::new()));
                return self.next;
            }
        }
    }

    pub fn read(
        &mut self,
        app: &mut App,
        format: ClipboardFormat,
        reply: Option<Reply<Option<String>>>,
        out: &mut Vec<Bytes>,
    ) {
        if self.pending.len() == MAX_REQUESTS {
            if let Some(reply) = reply {
                reply.resolve(app, None);
            }
            return;
        }
        let id = self.begin(match reply {
            Some(reply) if !reply.is_live(app) => return,
            Some(reply) => Destination::Read(reply),
            None => Destination::Paste(app.focused()),
        });
        let mut msg = Bytes::message(41, id);
        msg.byte(u8::from(format == ClipboardFormat::Html));
        out.push(msg);
    }

    pub fn write(
        &mut self,
        app: &mut App,
        text: String,
        html: Option<String>,
        reply: Option<Reply<bool>>,
        out: &mut Vec<Bytes>,
    ) {
        if (reply.is_some() && self.pending.len() == MAX_REQUESTS)
            || text.encode_utf16().count()
                + html.as_deref().unwrap_or_default().encode_utf16().count()
                > LIMIT
        {
            if let Some(reply) = reply {
                reply.resolve(app, false);
            }
            return;
        }
        let id = reply.map_or(0, |reply| self.begin(Destination::Write(reply)));
        let mut msg = Bytes::message(40, id);
        msg.byte(u8::from(html.is_some()));
        msg.text(&text);
        if let Some(html) = html {
            msg.text(&html);
        }
        out.push(msg);
    }

    pub fn write_png(
        &mut self,
        app: &mut App,
        mut png: Vec<u8>,
        reply: Reply<bool>,
        out: &mut Vec<Bytes>,
    ) {
        if self.pending.len() == MAX_REQUESTS
            || png.len() > LIMIT * 2
            || !png.starts_with(b"\x89PNG\r\n\x1a\n")
        {
            reply.resolve(app, false);
            return;
        }
        let mut msg = Bytes::message(58, self.begin(Destination::Write(reply)));
        msg.0.append(&mut png);
        out.push(msg);
    }

    pub fn answer(
        &mut self,
        app: &mut App,
        id: i32,
        status: u8,
        last: bool,
        units: Vec<u16>,
    ) -> io::Result<()> {
        let Some((destination, data)) = self.pending.get_mut(&id) else {
            return Ok(());
        };
        if self.buffered + units.len() > LIMIT
            || !matches!(
                (&destination, status),
                (_, 0)
                    | (Destination::Write(_), 2)
                    | (Destination::Paste(_) | Destination::Read(_), 1)
            )
            || status != 1 && (!data.is_empty() || !last)
        {
            return Err(invalid());
        }
        self.buffered += units.len();
        data.extend(units);
        if !last {
            return Ok(());
        }
        let (dest, data) = self.pending.remove(&id).unwrap();
        self.buffered -= data.len();
        match dest {
            Destination::Paste(target) => {
                if target == app.focused() && !data.is_empty() {
                    app.event(Event::Paste(String::from_utf16_lossy(&data)));
                }
            }
            Destination::Read(done) => {
                done.resolve(app, (status == 1).then(|| String::from_utf16_lossy(&data)));
            }
            Destination::Write(done) => {
                done.resolve(app, status == 2);
            }
        }
        Ok(())
    }
}
