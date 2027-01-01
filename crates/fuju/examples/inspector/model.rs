use fuju::{Addr, prelude::*};
use std::time::Duration;

const INITIAL: usize = 4096;
const LIMIT: usize = 16_384;

#[derive(Clone, Copy, PartialEq)]
pub struct Request {
    pub path: &'static str,
    pub status: u16,
    pub phases: [u32; 3],
}

impl Request {
    // All requests are synthetic. Sampling never opens a connection.
    pub fn sample(i: usize) -> Self {
        const PATHS: [&str; 7] = [
            "/api/projects",
            "/status",
            "/api/events",
            "/images/cover.jpg",
            "/api/upload",
            "/api/search",
            "/assets/site.css",
        ];
        Self {
            path: PATHS[i % PATHS.len()],
            status: match i % 13 {
                2 => 404,
                8 => 503,
                _ => 200,
            },
            phases: [
                9 + i as u32 % 49,
                16 + (i * 71 % 330) as u32,
                7 + (i * 13 % 80) as u32,
            ],
        }
    }

    pub fn elapsed(self) -> u32 {
        self.phases.iter().sum()
    }

    fn matches(self, query: &str, errors: bool) -> bool {
        (!errors || self.status >= 400) && self.path.contains(query)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Note {
    pub draft: EditBuffer,
    pub saved: State<String>,
}

impl Note {
    pub fn save(self, cx: &mut Cx) {
        let text = self.draft.with(cx, |e| e.text().to_owned());
        self.saved.set(cx, text);
    }

    pub fn dirty(self, rx: &Rx) -> bool {
        self.saved
            .with(rx, |saved| self.draft.with(rx, |e| saved != e.text()))
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Selection {
    pub index: usize,
    pub request: Request,
    pub note: Note,
}

#[derive(Clone, Copy)]
pub struct Inspector {
    records: State<Vec<Request>>,
    pub rows: Keyed<usize, Request>,
    pub notes: Keyed<usize, Note>,
    pub selection: State<Option<Selection>>,
    pub query: State<String>,
    pub errors: State<bool>,
    pub live: State<bool>,
}

impl Inspector {
    pub fn new(ui: &mut Ui) -> Self {
        let model = Inspector {
            records: ui.state((0..INITIAL).map(Request::sample).collect()),
            rows: ui.keyed(),
            notes: ui.keyed(),
            selection: ui.state(None),
            query: ui.state(String::new()),
            errors: ui.state(false),
            live: ui.state(false),
        };
        // Only a filter change needs a scan. The projection reads committed
        // input, so IME composition does not replace the result set.
        ui.effect(
            move |rx| model.filter(rx),
            move |cx, (query, errors)| {
                let matches = model.records.with(cx, |items| {
                    items
                        .iter()
                        .copied()
                        .enumerate()
                        .filter(|(_, row)| row.matches(&query, errors))
                        .collect::<Vec<_>>()
                });
                model.rows.reconcile(cx, matches);
            },
        );
        model
    }

    fn filter(self, rx: &Rx) -> (String, bool) {
        (
            self.query.with(rx, |q| q.trim().to_ascii_lowercase()),
            self.errors.get(rx),
        )
    }

    pub fn full(self, rx: &Rx) -> bool {
        self.records.with(rx, |rows| rows.len() == LIMIT)
    }

    pub fn stream(self, ui: &mut Ui) -> Addr<Vec<Request>> {
        // A worker can deliver batches through this same weak address.
        let source = ui.inbox(move |cx, mut batch: Vec<Request>| {
            let (query, errors) = self.filter(cx);
            let start = self.records.with(cx, Vec::len);
            let room = LIMIT - start;
            if batch.len() >= room {
                batch.truncate(room);
                self.live.set(cx, false);
            }
            for (index, row) in (start..).zip(batch.iter().copied()) {
                if row.matches(&query, errors) {
                    self.rows.insert(cx, index, row);
                }
            }
            self.records.update(cx, |rows| rows.extend(batch));
        });
        let sender = source.clone();
        ui.show(self.live, move |ui| {
            let clock = ui.clock();
            let sender = sender.clone();
            let mut next = ui.peek(|rx| self.records.with(rx, Vec::len));
            ui.task(async move {
                while clock.sleep(Duration::from_millis(800)).await.is_ok() {
                    let batch = (next..next + 4).map(Request::sample).collect();
                    if sender.send(batch).is_err() {
                        break;
                    }
                    next += 4;
                }
            });
        });
        source
    }

    pub fn inspect(self, cx: &mut Cx, index: usize, request: Request) {
        // Ownership follows the record, independent of the visible rows.
        let note = self
            .notes
            .or_insert_with(cx, index, |owner| Note {
                draft: owner.edit_buffer(Editor::default()),
                saved: owner.state(String::new()),
            })
            .get(cx);
        self.selection.set(
            cx,
            Some(Selection {
                index,
                request,
                note,
            }),
        );
    }
}
