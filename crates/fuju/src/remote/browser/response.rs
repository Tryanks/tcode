use super::{Answer::*, *};

pub(super) enum Service {
    Uri,
    Entries,
    Snapshot,
    Writer,
    Read(usize),
    Write,
    Close,
}

pub(super) enum Answer {
    Opened(bool),
    Entries(Vec<BrowserFile>),
    Snapshot(FileReader),
    Writer(FileWriter),
    Data(Vec<u8>),
    Done,
}

#[derive(Default)]
pub(in crate::remote) struct Part {
    status: i32,
    handle: i32,
    number: u64,
    text: Vec<u16>,
}

#[derive(Default)]
pub(super) struct Partial(Option<Part>);

pub(in crate::remote) enum Response {
    File(i32, bool, Part),
    Data(i32, Vec<u8>),
    Uri(i32, bool),
}

impl Response {
    pub(in crate::remote) fn parse(buf: &[u8]) -> io::Result<Self> {
        let Some((header, tail)) = buf.split_first_chunk::<8>() else {
            return Err(invalid());
        };
        let id = i32::from_le_bytes(header[4..].try_into().unwrap());
        match header[0] {
            41 if header[1] <= 1 && tail.len().is_multiple_of(2) => {
                let (meta, data) = tail.split_first_chunk::<16>().ok_or_else(invalid)?;
                let n = f64::from_le_bytes(meta[8..].try_into().unwrap());
                if !(0.0..=(1_u64 << 53) as f64).contains(&n) || n.fract() != 0.0 {
                    return Err(invalid());
                }
                Ok(Self::File(
                    id,
                    header[1] == 1,
                    Part {
                        status: i32::from_le_bytes(meta[..4].try_into().unwrap()),
                        handle: i32::from_le_bytes(meta[4..8].try_into().unwrap()),
                        number: n as u64,
                        text: data
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .copied()
                            .map(u16::from_le_bytes)
                            .collect(),
                    },
                ))
            }
            42 if tail.len() <= CHUNK => Ok(Self::Data(id, tail.to_vec())),
            43 if header[1] <= 1 && tail.is_empty() => Ok(Self::Uri(id, header[1] != 0)),
            _ => Err(invalid()),
        }
    }

    pub(super) fn id(&self) -> i32 {
        match self {
            Self::File(id, ..) | Self::Data(id, _) | Self::Uri(id, _) => *id,
        }
    }

    pub(super) fn decode(self, page: Browser, expected: Service) -> io::Result<io::Result<Answer>> {
        let part = match (self, &expected) {
            (Self::File(_, true, p), _) if !matches!(expected, Service::Uri) => p,
            (Self::Uri(_, opened), Service::Uri) => return Ok(Ok(Opened(opened))),
            (Self::Data(_, bytes), Service::Read(count)) if bytes.len() == *count => {
                return Ok(Ok(Data(bytes)));
            }
            _ => return Err(invalid()),
        };
        let text = String::from_utf16(&part.text).map_err(|_| invalid())?;
        if part.status != 0 {
            let kind = match part.status {
                1 if matches!(expected, Service::Entries) => return Ok(Ok(Entries(Vec::new()))),
                -1 => io::ErrorKind::Other,
                -2 => io::ErrorKind::PermissionDenied,
                -3 => io::ErrorKind::NotFound,
                -4 => io::ErrorKind::InvalidInput,
                _ => return Err(invalid()),
            };
            return Ok(Err(io::Error::new(kind, text)));
        }
        let handle = part.handle;
        let lease = |writer| Lease {
            page: page.clone(),
            id: handle,
            writer,
        };
        Ok(Ok(match expected {
            Service::Entries if handle == 0 => Entries(files::parse(&page, &text)?),
            Service::Snapshot if handle > 0 => Snapshot(FileReader::new(lease(false), part.number)),
            Service::Writer if handle > 0 => Writer(FileWriter::new(lease(true))),
            Service::Write if handle == 0 => Done,
            Service::Close if handle >= 0 => {
                // Completing an ordinary download creates a readable Blob.
                // No readback was requested, so release that extra reference.
                drop(lease(false));
                Done
            }
            _ => return Err(invalid()),
        }))
    }
}

impl Partial {
    pub(super) fn join(
        &mut self,
        response: Response,
        units: &mut usize,
    ) -> io::Result<Option<Response>> {
        let Response::File(id, last, mut p) = response else {
            if self.0.is_some() {
                return Err(invalid());
            }
            return Ok(Some(response));
        };
        *units += p.text.len();
        if *units > MAX_UNITS || (!last && p.text.is_empty()) {
            return Err(invalid());
        }
        if let Some(prev) = &mut self.0 {
            if (prev.status, prev.handle, prev.number) != (p.status, p.handle, p.number) {
                return Err(invalid());
            }
            prev.text.append(&mut p.text);
        } else {
            self.0 = Some(p);
        }
        if !last {
            return Ok(None);
        }
        let part = self.0.take().unwrap();
        *units -= part.text.len();
        Ok(Some(Response::File(id, true, part)))
    }
}
