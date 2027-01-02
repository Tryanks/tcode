use std::{io, sync::Arc, time::Duration};

use tcode_client::original::{
    OpenedOriginal, OriginalFuture, OriginalOpener, OriginalReader, error,
};
use tcode_protocol::{OriginalMetadata, OriginalTarget, Principal, ProtocolError};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

use super::{Request, Shared, bearer, same_origin};
use crate::http::response;

const IDLE: Duration = Duration::from_secs(60);

pub(super) async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    request: Request,
    shared: &Arc<Shared>,
) -> io::Result<()> {
    let token = bearer(&request).to_owned();
    let mut devices_changed = shared.devices_changed.subscribe();
    let device = shared.auth.lock().unwrap().device_id_for_token(&token);
    let Some(device) = device else {
        return response(stream, "401 Unauthorized", "text/plain", b"invalid token").await;
    };
    if !same_origin(&request) {
        return response(stream, "403 Forbidden", "text/plain", b"foreign origin").await;
    }
    let asked = |name: &str| {
        let (_, query) = request.target.split_once('?')?;
        url::form_urlencoded::parse(query.as_bytes())
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let target =
        asked("target").and_then(|value| serde_json::from_str::<OriginalTarget>(&value).ok());
    let Some(target) = target else {
        return response(stream, "400 Bad Request", "text/plain", b"invalid target").await;
    };
    let opening = async {
        match asked("machine") {
            None => shared
                .mux
                .open_original(Principal::Full, target, shared.policy)
                .await
                .map(Original::Own),
            Some(machine) => {
                let Some(originals) = shared.machines.originals(device, &machine) else {
                    return Err(error("the machine is not connected"));
                };
                originals.open(target).await.map(Original::Machine)
            }
        }
    };
    let original = tokio::select! {
        original = opening => original,
        () = closed(stream) => return Ok(()),
    };
    let mut original = match original {
        Ok(original) => original,
        Err(error) => return failure(stream, error).await,
    };
    let metadata = original.metadata().clone();
    let len = metadata.len;
    let (start, end, partial) = match request.headers.get("range") {
        None => (0, len, false),
        Some(range) => match parse_range(range, len) {
            Some((start, end)) => (start, end, true),
            None => {
                stream.write_all(format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await?;
                return stream.flush().await;
            }
        },
    };
    let mime = metadata
        .mime
        .as_deref()
        .filter(|mime| !mime.contains(['\r', '\n']))
        .unwrap_or("application/octet-stream");
    let mut head = format!(
        "HTTP/1.1 {}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nCache-Control: no-store\r\nConnection: close\r\n",
        if partial {
            "206 Partial Content"
        } else {
            "200 OK"
        },
        end - start
    );
    if partial {
        head.push_str(&format!(
            "Content-Range: bytes {start}-{}/{len}\r\n",
            end - 1
        ));
    }
    if let Some((width, height)) = metadata.dimensions {
        head.push_str(&format!("X-Image-Dimensions: {width}x{height}\r\n"));
    }
    head.push_str("\r\n");
    if len == 0 {
        match tokio::time::timeout(IDLE, original.next()).await {
            Ok(Ok(None)) => {}
            Ok(Err(error)) => return failure(stream, error).await,
            _ => return failure(stream, error("invalid empty original")).await,
        }
    }
    let body = async {
        write_progress(stream, head.as_bytes()).await?;
        let mut position = 0_u64;
        let mut held = Vec::new();
        while position < len {
            let block = next_block(&mut original)
                .await?
                .ok_or_else(|| io::Error::other("original ended short"))?;
            let next = position + block.len() as u64;
            if next > len {
                return Err(io::Error::other("original exceeded length"));
            }
            let from = start.max(position);
            let to = end.min(next);
            if from < to {
                if !held.is_empty() {
                    write_progress(stream, &held).await?;
                }
                held = block[(from - position) as usize..(to - position) as usize].to_vec();
            }
            position = next;
        }
        if len > 0 && next_block(&mut original).await?.is_some() {
            return Err(io::Error::other("missing original completion"));
        }
        if shared.auth.lock().unwrap().device_id_for_token(&token) != Some(device) {
            return Err(io::Error::other("token revoked"));
        }
        write_progress(stream, &held).await?;
        stream.flush().await
    };
    let revoked = async {
        loop {
            let _ = devices_changed.changed().await;
            if shared.auth.lock().unwrap().device_id_for_token(&token) != Some(device) {
                break;
            }
        }
    };
    tokio::select! {
        result = body => result,
        _ = revoked => Err(io::Error::other("token revoked")),
    }
}

async fn closed<S: AsyncRead + Unpin>(stream: &mut S) {
    let mut byte = [0];
    while let Ok(1..) = stream.read(&mut byte).await {}
}

fn parse_range(value: &str, len: u64) -> Option<(u64, u64)> {
    let value = value.strip_prefix("bytes=")?;
    let (start, end) = value.split_once('-')?;
    let start: u64 = start.parse().ok()?;
    if start >= len {
        return None;
    }
    let end = if end.is_empty() {
        len
    } else {
        end.parse::<u64>().ok()?.saturating_add(1).min(len)
    };
    (end > start).then_some((start, end))
}

enum Original {
    Own(crate::mux::AdmittedOriginal),
    Machine(OpenedOriginal),
}

impl Original {
    fn metadata(&self) -> &OriginalMetadata {
        match self {
            Self::Own(admitted) => &admitted.source.metadata,
            Self::Machine(opened) => &opened.metadata,
        }
    }

    async fn next(&mut self) -> Result<Option<Vec<u8>>, ProtocolError> {
        match self {
            Self::Own(admitted) => {
                let block = admitted.source.blocks.recv().await.map_err(error)??;
                Ok((!block.is_empty()).then_some(block))
            }
            Self::Machine(opened) => opened.reader.read().await,
        }
    }
}

async fn next_block(original: &mut Original) -> io::Result<Option<Vec<u8>>> {
    tokio::time::timeout(IDLE, original.next())
        .await
        .map_err(io::Error::other)?
        .map_err(|error| io::Error::other(error.message))
}

async fn write_progress<S: AsyncWrite + Unpin>(stream: &mut S, mut bytes: &[u8]) -> io::Result<()> {
    while !bytes.is_empty() {
        let count = tokio::time::timeout(IDLE, stream.write(bytes))
            .await
            .map_err(io::Error::other)??;
        if count == 0 {
            return Err(io::Error::other("original write stopped"));
        }
        bytes = &bytes[count..];
    }
    Ok(())
}

async fn failure<S: AsyncWrite + Unpin>(stream: &mut S, error: ProtocolError) -> io::Result<()> {
    let status = match error.code.as_str() {
        "out_of_scope" => "403 Forbidden",
        "not_found" => "404 Not Found",
        "not_a_file" => "400 Bad Request",
        "changed" => "409 Conflict",
        _ => "500 Internal Server Error",
    };
    response(stream, status, "text/plain", error.message.as_bytes()).await
}

impl OriginalOpener for super::PageHost {
    fn open(&self, target: OriginalTarget) -> OriginalFuture<'static, OpenedOriginal> {
        let page = self.clone();
        Box::pin(async move {
            if !page.online() {
                return Err(error("Browser disconnected"));
            }
            let shared = &page.shared;
            let admitted = shared
                .mux
                .open_original(Principal::Full, target, shared.policy)
                .await?;
            Ok(OpenedOriginal {
                metadata: admitted.source.metadata.clone(),
                reader: Box::new(Original::Own(admitted)),
            })
        })
    }
}

impl OriginalReader for Original {
    fn read(&mut self) -> OriginalFuture<'_, Option<Vec<u8>>> {
        Box::pin(self.next())
    }
    fn cancel(&mut self) {
        match self {
            Self::Own(admitted) => {
                admitted.source.blocks.close();
            }
            Self::Machine(opened) => opened.reader.cancel(),
        }
    }
}
