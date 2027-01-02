use super::*;

#[derive(Clone)]
pub struct FileReader {
    file: Arc<Lease>,
    len: u64,
}
impl FileReader {
    pub(super) fn new(file: Lease, len: u64) -> Self {
        Self {
            file: Arc::new(file),
            len,
        }
    }
    pub fn len(&self) -> u64 {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub async fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let count = self
            .len
            .saturating_sub(offset)
            .min(CHUNK.min(buf.len()) as u64) as usize;
        if count == 0 {
            return Ok(0);
        }
        let mut msg = self.file.request(46);
        msg.0.extend_from_slice(&(offset as f64).to_le_bytes());
        msg.int(count as i32);
        let Answer::Data(bytes) = self.file.page.ask(msg, Service::Read(count)).await? else {
            return Err(invalid());
        };
        buf[..count].copy_from_slice(&bytes);
        Ok(count)
    }

    pub async fn read(&self, max_bytes: usize) -> io::Result<Vec<u8>> {
        if self.len > max_bytes as u64 {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let mut result = Vec::new();
        let mut block = vec![0; CHUNK.min(self.len as usize)];
        while result.len() < self.len as usize {
            let n = self.read_at(result.len() as u64, &mut block).await?;
            result.try_reserve(n).map_err(io::Error::other)?;
            result.extend_from_slice(&block[..n]);
        }
        Ok(result)
    }
}

pub struct FileWriter {
    stream: Lease,
    interrupted: bool,
}
impl FileWriter {
    pub(super) fn new(stream: Lease) -> Self {
        Self {
            stream,
            interrupted: false,
        }
    }

    fn ready(&self) -> io::Result<()> {
        if self.interrupted {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "incomplete browser write",
            ));
        }
        Ok(())
    }

    pub async fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.ready()?;
        self.interrupted = true;
        for chunk in bytes.chunks(CHUNK) {
            let mut message = self.stream.request(49);
            message.0.extend_from_slice(chunk);
            self.stream.page.ask(message, Service::Write).await?;
        }
        self.interrupted = false;
        Ok(())
    }

    pub async fn finish(mut self) -> io::Result<()> {
        self.ready()?;
        let mut msg = self.stream.request(50);
        msg.byte(0);
        let done = self.stream.page.services()?.start(msg, Service::Close)?;
        self.stream.id = 0;
        done.await.map_err(|_| disconnected())??;
        Ok(())
    }
}

impl Browser {
    pub async fn download(&self, name: &str) -> io::Result<FileWriter> {
        files::check_name(name)?;
        let mut msg = Bytes::message(53, 0);
        msg.text(name);
        let Answer::Writer(w) = self.ask(msg, Service::Writer).await? else {
            return Err(invalid());
        };
        Ok(w)
    }
}

impl BrowserFile {
    pub async fn open(&self) -> io::Result<FileReader> {
        if self.kind() == FileKind::Directory {
            return Err(bad_input());
        }
        let file = self.lease();
        let Answer::Snapshot(r) = file.page.ask(file.request(45), Service::Snapshot).await? else {
            return Err(invalid());
        };
        Ok(r)
    }

    pub async fn create_writer(&self) -> io::Result<FileWriter> {
        if self.kind() != FileKind::File {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let file = self.lease();
        let Answer::Writer(w) = file.page.ask(file.request(48), Service::Writer).await? else {
            return Err(invalid());
        };
        Ok(w)
    }
}
