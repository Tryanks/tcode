use super::*;

/// Kind of reference issued by a browser. No entry exposes a local path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// A read-only File from a drop, paste or input element.
    Blob,
    /// A File System Access file. Writing can require user approval.
    File,
    Directory,
}

/// A reference to a page-owned file or directory. Dropping the last clone
/// releases the browser handle. Treat names and content as untrusted.
#[derive(Clone)]
pub struct BrowserFile {
    name: Arc<str>,
    kind: FileKind,
    handle: Arc<Lease>,
}
impl BrowserFile {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn kind(&self) -> FileKind {
        self.kind
    }
    pub(super) fn lease(&self) -> &Lease {
        &self.handle
    }

    /// List a directory chosen by the user, one level at a time.
    pub async fn entries(&self) -> io::Result<Vec<Self>> {
        if self.kind != FileKind::Directory {
            return Err(bad_input());
        }
        self.handle.page.entries(self.handle.request(51)).await
    }

    /// Obtain a named file in this directory, creating it if absent.
    pub async fn create_file(&self, name: &str) -> io::Result<Self> {
        if self.kind != FileKind::Directory {
            return Err(bad_input());
        }
        check_name(name)?;
        let mut msg = self.handle.request(52);
        msg.text(name);
        let result = self.handle.page.entries(msg).await?;
        only(result)?
            .filter(|f| f.kind == FileKind::File)
            .ok_or_else(invalid)
    }
}

fn only(mut entries: Vec<BrowserFile>) -> io::Result<Option<BrowserFile>> {
    if entries.len() > 1 {
        return Err(invalid());
    }
    Ok(entries.pop())
}

pub(super) fn check_name(name: &str) -> io::Result<()> {
    if matches!(name, "" | "." | "..") || name.len() > 4096 || name.contains(['/', '\\', '\0']) {
        return Err(bad_input());
    }
    Ok(())
}

pub(super) fn parse(page: &Browser, text: &str) -> io::Result<Vec<BrowserFile>> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    text.split('\0')
        .map(|s| {
            let (token, name) = s.split_once('/').ok_or_else(invalid)?;
            let kind = match token.as_bytes().first() {
                Some(b'f') => FileKind::File,
                Some(b'd') => FileKind::Directory,
                Some(b'b') => FileKind::Blob,
                _ => return Err(invalid()),
            };
            let id = token[1..]
                .parse::<i32>()
                .ok()
                .filter(|i| *i > 0)
                .ok_or_else(invalid)?;
            Ok(BrowserFile {
                name: name.into(),
                kind,
                handle: Arc::new(Lease {
                    page: page.clone(),
                    id,
                    writer: false,
                }),
            })
        })
        .collect()
}

/// Options shared by the file pickers. Filters associate a MIME type
/// with extensions including their leading dots. Filters are hints only.
#[derive(Clone, Default)]
pub struct PickOptions {
    pub multiple: bool,
    pub filters: std::collections::BTreeMap<String, Vec<String>>,
    pub start_in: Option<BrowserFile>,
}
impl Browser {
    async fn entries(&self, msg: Bytes) -> io::Result<Vec<BrowserFile>> {
        let Answer::Entries(entries) = self.ask(msg, Service::Entries).await? else {
            return Err(invalid());
        };
        Ok(entries)
    }

    async fn pick(
        &self,
        kind: u8,
        opts: &PickOptions,
        name: Option<&str>,
    ) -> io::Result<Vec<BrowserFile>> {
        let mut msg = Bytes::message(43, 0);
        msg.byte(kind);
        let multiple = opts.multiple && kind == 0;
        msg.byte(multiple.into());
        let mut options = serde_json::json!({});
        if kind == 0 {
            options["multiple"] = multiple.into();
        }
        if let Some(name) = name {
            check_name(name)?;
            options["suggestedName"] = name.into();
        }
        let mut accept = String::new();
        if !opts.filters.is_empty() && kind != 2 {
            options["types"] = serde_json::json!([{"accept": opts.filters}]);
            for (mime, extensions) in &opts.filters {
                for entry in std::iter::once(mime).chain(extensions) {
                    if !accept.is_empty() {
                        accept.push(',');
                    }
                    accept.push_str(entry);
                }
            }
        }
        let start = if let Some(file) = &opts.start_in {
            if file.kind == FileKind::Blob || !self.0.ptr_eq(&file.handle.page.0) {
                return Err(bad_input());
            }
            file.handle.id
        } else {
            0
        };
        let options = options.to_string();
        if options.len() + accept.len() > CHUNK {
            return Err(bad_input());
        }
        msg.int(start);
        msg.text(&options);
        msg.text(&accept);
        let files = self.entries(msg).await?;
        if (!multiple && files.len() > 1)
            || files.iter().any(|f| match kind {
                0 => f.kind == FileKind::Directory,
                1 => f.kind != FileKind::File,
                _ => f.kind != FileKind::Directory,
            })
        {
            return Err(invalid());
        }
        Ok(files)
    }

    /// Prompt on a user gesture. An empty result means the picker was
    /// cancelled or the browser declined to open it.
    pub async fn pick_files(&self, options: &PickOptions) -> io::Result<Vec<BrowserFile>> {
        self.pick(0, options, None).await
    }
    /// Returns None on cancel or when the browser lacks a native save picker.
    /// [Self::download] works without a save picker.
    pub async fn pick_save(
        &self,
        name: &str,
        options: &PickOptions,
    ) -> io::Result<Option<BrowserFile>> {
        only(self.pick(1, options, Some(name)).await?)
    }
    pub async fn pick_directory(&self, options: &PickOptions) -> io::Result<Option<BrowserFile>> {
        only(self.pick(2, options, None).await?)
    }

    /// Ask for the files supplied by the current paste gesture.
    pub async fn pasted_files(&self) -> io::Result<Vec<BrowserFile>> {
        let mut msg = Bytes::message(57, 0);
        msg.byte(0);
        self.entries(msg).await
    }

    /// Read an image as a PNG. Outside a paste gesture this may ask for
    /// clipboard permission. Returns None if unavailable or declined.
    pub async fn clipboard_image(&self) -> io::Result<Option<BrowserFile>> {
        let mut msg = Bytes::message(57, 0);
        msg.byte(1);
        only(self.entries(msg).await?)
    }

    /// Enable file-drop events for this page. Register
    /// [crate::View::on_drop] with [FileDrop] to receive the files.
    pub fn enable_file_drop(&self) -> io::Result<()> {
        let s = self.services()?;
        if !s.drop_enabled.swap(true, Ordering::Relaxed) {
            s.notify(Bytes::message(54, WINDOW));
        }
        Ok(())
    }
}

/// Payload of a browser file drag. The page only has access to the files
/// at drop time. Clone this payload into a task to request its entries.
#[derive(Clone)]
pub struct FileDrop {
    pub modifiers: Modifiers,
    batch: Option<Arc<Lease>>,
}
impl FileDrop {
    pub async fn files(&self) -> io::Result<Vec<BrowserFile>> {
        let batch = self
            .batch
            .as_ref()
            .ok_or_else(|| io::Error::from(io::ErrorKind::WouldBlock))?;
        batch.page.entries(batch.request(55)).await
    }
}

impl Services {
    pub fn file_drag(
        self: &Arc<Self>,
        app: &mut App,
        args: &[f64],
        out: &mut Vec<Bytes>,
    ) -> io::Result<()> {
        let &[window, phase, x, y, copy, mods, batch, sequence] = args else {
            return Err(invalid());
        };
        if window != WINDOW as f64
            || !self.drop_enabled.load(Ordering::Relaxed)
            || !matches!(phase, 0. | 1. | 2. | 3.)
            || !matches!(copy, 0. | 1.)
            || batch != batch as i32 as f64
            || batch < 0.
            || (batch != 0. && phase != 3.)
            || sequence != sequence as i32 as f64
        {
            return Err(invalid());
        }
        let payload = crate::DragData::new(FileDrop {
            modifiers: modifiers(mods),
            batch: (batch > 0.).then(|| {
                Arc::new(Lease {
                    page: self.address(),
                    id: batch as i32,
                    writer: false,
                })
            }),
        });
        let position = Point::new(x as f32, y as f32);
        if phase == 2. || copy == 0. || (phase == 3. && batch == 0.) {
            app.cancel_drag();
        } else if phase == 3. {
            app.drop_external(payload, position);
        } else {
            let accepts = app.drag_external(payload, position);
            let mut effect = Bytes::message(56, WINDOW);
            effect.int(sequence as i32);
            effect.byte(accepts.into());
            out.push(effect);
        }
        Ok(())
    }
}
