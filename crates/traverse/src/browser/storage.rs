use std::{sync::mpsc, time::Duration};

use async_channel::{Receiver, Sender};
use serde::{Deserialize, Serialize};

type Result = std::result::Result<Option<String>, String>;

#[derive(Clone)]
pub struct PageStorage(Sender<Request>);

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Operation {
    Read { key: String },
    Write { key: String, value: Option<String> },
}

pub(super) struct Request {
    op: Operation,
    reply: mpsc::Sender<Result>,
}

#[derive(Deserialize)]
struct Reply {
    id: u64,
    result: Result,
}

impl PageStorage {
    fn request(&self, op: Operation) -> Result {
        let (reply, received) = mpsc::channel();
        self.0
            .try_send(Request { op, reply })
            .map_err(|error| error.to_string())?;
        received
            .recv_timeout(Duration::from_secs(10))
            .map_err(|error| error.to_string())?
    }

    pub fn read(&self, key: &str) -> Result {
        self.request(Operation::Read {
            key: key.to_owned(),
        })
    }

    pub fn write(&self, key: &str, value: Option<String>) -> std::result::Result<(), String> {
        self.request(Operation::Write {
            key: key.to_owned(),
            value,
        })
        .map(drop)
    }
}

pub(super) struct Channel {
    pub requests: Receiver<Request>,
    next: u64,
    waiting: std::collections::HashMap<u64, mpsc::Sender<Result>>,
}

impl Channel {
    pub fn new() -> (PageStorage, Self) {
        let (tx, requests) = async_channel::bounded(16);
        (
            PageStorage(tx),
            Self {
                requests,
                next: 0,
                waiting: Default::default(),
            },
        )
    }

    pub fn start(&mut self, request: Request) -> String {
        self.next += 1;
        self.waiting.insert(self.next, request.reply);
        serde_json::to_string(&serde_json::json!({"id":self.next,"storage":request.op})).unwrap()
    }

    pub fn complete(&mut self, text: &str) -> bool {
        let Ok(reply) = serde_json::from_str::<Reply>(text) else {
            return false;
        };
        let Some(waiting) = self.waiting.remove(&reply.id) else {
            return false;
        };
        let _ = waiting.send(reply.result);
        true
    }

    pub fn available(&self) -> bool {
        self.waiting.len() < 16
    }
}
