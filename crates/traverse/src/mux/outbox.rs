use async_channel::{Receiver, Sender};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};
use tcode_client::attachment::QueuePolicy;
use tcode_protocol::{EventEnvelope, HostMessage, ServerEvent, TerminalFrame, encode_line};

struct Line {
    text: String,
    replace: Option<String>,
    event: bool,
}

#[derive(Default)]
struct Pending {
    lines: VecDeque<Line>,
    events: usize,
    event_bytes: usize,
    in_flight_event: Option<usize>,
    reply_bytes: usize,
    closed: bool,
    terminals: HashMap<u64, Box<TerminalFrame>>,
}

pub(super) enum Behind {
    Resubscribes,
    Closed,
}

pub(super) struct Outbox {
    pending: Arc<Mutex<Pending>>,
    wake: Sender<()>,
    input: Receiver<String>,
    queue: QueuePolicy,
}

impl Outbox {
    pub(super) fn new(
        input: Receiver<String>,
        queue: QueuePolicy,
    ) -> (Self, impl Future<Output = ()> + Send, Receiver<String>) {
        let pending = Arc::new(Mutex::new(Pending::default()));
        let (wake, awakened) = async_channel::bounded(1);
        let (output, received) = async_channel::bounded(1);
        let outbox = Self {
            pending: pending.clone(),
            wake,
            input,
            queue,
        };
        let forward = async move {
            loop {
                let line = {
                    let mut pending = pending.lock().unwrap();
                    if pending.closed {
                        return;
                    }
                    let line = pending.lines.pop_front();
                    if let Some(line) = line.as_ref().filter(|line| line.event) {
                        pending.events -= 1;
                        pending.in_flight_event = Some(line.text.len());
                    }
                    line
                };
                let Some(line) = line else {
                    if awakened.recv().await.is_err() {
                        return;
                    }
                    continue;
                };
                let (bytes, event) = (line.text.len(), line.event);
                if output.send(line.text).await.is_err() {
                    return;
                }
                let mut pending = pending.lock().unwrap();
                if !event {
                    pending.reply_bytes -= bytes;
                } else if let Some(sent) = pending.in_flight_event.take() {
                    pending.event_bytes -= sent;
                }
            }
        };
        (outbox, forward, received)
    }

    pub(super) fn forget_terminal(&self, terminal_id: u64) {
        self.pending.lock().unwrap().terminals.remove(&terminal_id);
    }

    pub(super) fn send_terminal(&self, mut envelope: EventEnvelope) -> Result<(), Behind> {
        let mut pending = self.pending.lock().unwrap();
        if pending.closed {
            return Err(Behind::Closed);
        }
        let (terminal_id, ordered) = match &envelope.event {
            ServerEvent::TerminalFrame { terminal_id, frame } => {
                pending.terminals.insert(*terminal_id, frame.clone());
                (*terminal_id, false)
            }
            ServerEvent::TerminalDelta { terminal_id, delta } => {
                if let Some(frame) = pending.terminals.get_mut(terminal_id) {
                    frame.apply(delta);
                }
                (*terminal_id, delta.bell || delta.clipboard.is_some())
            }
            _ => unreachable!(),
        };
        let replace = (envelope.request_id.is_none()
            && !ordered
            && pending.terminals.contains_key(&terminal_id))
        .then(|| format!("terminal:{terminal_id}"));
        if let Some(key) = &replace
            && pending
                .lines
                .iter()
                .rev()
                .take_while(|line| line.replace.is_some())
                .any(|line| line.replace.as_ref() == Some(key))
        {
            envelope.event = ServerEvent::TerminalFrame {
                terminal_id,
                frame: pending.terminals[&terminal_id].clone(),
            };
        }
        drop(pending);
        self.send_event(encode_line(&HostMessage::Event(envelope)).unwrap(), replace)
    }

    pub(super) fn send_ack(&self, text: String) {
        let mut pending = self.pending.lock().unwrap();
        if pending.closed || self.input.is_closed() {
            return;
        }
        pending.reply_bytes += text.len();
        pending.lines.push_back(Line {
            text,
            replace: None,
            event: false,
        });
        drop(pending);
        let _ = self.wake.try_send(());
    }

    pub(super) fn has_room_for_reply(&self, bytes: usize) -> bool {
        match self.queue {
            QueuePolicy::Bounded {
                max_queued_bytes, ..
            } => self.pending.lock().unwrap().reply_bytes + bytes <= max_queued_bytes,
            QueuePolicy::Unbounded => true,
        }
    }

    pub(super) fn send_event(&self, text: String, replace: Option<String>) -> Result<(), Behind> {
        let mut pending = self.pending.lock().unwrap();
        if pending.closed || self.input.is_closed() {
            return Err(Behind::Closed);
        }
        if let Some(key) = &replace {
            let previous = pending.lines.iter().rposition(|line| {
                line.event && (line.replace.is_none() || line.replace.as_ref() == Some(key))
            });
            if let Some(index) = previous
                && pending.lines[index].replace.as_ref() == Some(key)
            {
                let old = pending.lines.remove(index).unwrap();
                pending.events -= 1;
                pending.event_bytes -= old.text.len();
            }
        }
        if let QueuePolicy::Bounded {
            max_queued_bytes,
            max_queued_messages,
            resubscribes,
            ..
        } = self.queue
            && (pending.event_bytes + text.len() > max_queued_bytes
                || pending.events >= max_queued_messages)
        {
            log::warn!(
                "a client fell behind: {} events and {} bytes of them queued (limits \
                 {max_queued_messages} events, {max_queued_bytes} bytes); {}",
                pending.events,
                pending.event_bytes,
                if resubscribes {
                    "it subscribes again"
                } else {
                    "disconnecting it"
                },
            );
            if !resubscribes {
                drop(pending);
                self.close();
                return Err(Behind::Closed);
            }
            pending.lines.retain(|line| !line.event);
            pending.terminals.clear();
            pending.events = 0;
            pending.event_bytes = 0;
            pending.in_flight_event = None;
            let text = encode_line(&HostMessage::Resubscribe).unwrap();
            pending.reply_bytes += text.len();
            pending.lines.push_back(Line {
                text,
                replace: None,
                event: false,
            });
            drop(pending);
            let _ = self.wake.try_send(());
            return Err(Behind::Resubscribes);
        }
        pending.events += 1;
        pending.event_bytes += text.len();
        pending.lines.push_back(Line {
            text,
            replace,
            event: true,
        });
        drop(pending);
        let _ = self.wake.try_send(());
        Ok(())
    }

    fn close(&self) {
        let mut pending = self.pending.lock().unwrap();
        pending.closed = true;
        pending.lines.clear();
        pending.terminals.clear();
        self.input.close();
        self.wake.close();
    }
}

impl Drop for Outbox {
    fn drop(&mut self) {
        self.wake.close();
    }
}
