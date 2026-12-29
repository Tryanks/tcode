use std::{io, time::Duration};

use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress};
use iroh::endpoint::{QuicTransportConfig, RecvStream, SendStream};
use serde::{Deserialize, Serialize};
use tcode_protocol::{BuildVersion, UpdateReply, UpdateRequest};
use tokio::io::{AsyncBufRead, AsyncBufReadExt as _, BufReader};

pub const ALPN_PAIR: &[u8] = b"tcode/pair/1";
pub const ALPN_MAIN: &[u8] = b"tcode/1";
pub const MAX_CONTROL_LINE: usize = 4096;
pub const CONTROL_TIMEOUT: Duration = Duration::from_secs(5);
pub const MAX_LINE: usize = tcode_protocol::MAX_LINE_BYTES;
pub const MAX_STREAMS: u32 = 64;
pub const MAX_TUNNELS: usize = MAX_STREAMS as usize - 8;
pub const TUNNEL_CONNECT: Duration = Duration::from_secs(10);
pub const KEEP_ALIVE: Duration = Duration::from_secs(10);
pub const MAX_IDLE: Duration = Duration::from_secs(30);

pub fn transport_config() -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .keep_alive_interval(KEEP_ALIVE)
        .max_idle_timeout(Some(
            MAX_IDLE
                .try_into()
                .expect("30 s fits the QUIC idle timeout"),
        ))
        .max_concurrent_bidi_streams(MAX_STREAMS.into())
        .max_concurrent_uni_streams(0_u32.into())
        .build()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceClaim {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
}

impl DeviceClaim {
    pub fn is_valid(&self) -> bool {
        let ok = |value: &str| value.len() <= 256 && !value.chars().any(char::is_control);
        !self.name.trim().is_empty()
            && ok(&self.name)
            && self.platform.as_deref().is_none_or(ok)
            && self.app_version.as_deref().is_none_or(ok)
    }

    pub fn normalized(&self) -> (String, Option<String>) {
        (
            self.name.trim().to_owned(),
            self.platform
                .as_deref()
                .map(str::trim)
                .filter(|platform| !platform.is_empty())
                .map(str::to_owned),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientLine {
    Pair {
        secret: String,
        device: DeviceClaim,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        space: Option<String>,
    },
    Hello {
        protocol_version: u32,
        device: DeviceClaim,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<BuildVersion>,
    },
    Connect {
        host: String,
        port: u16,
    },
    Ssh,
    Original {
        target: tcode_protocol::OriginalTarget,
    },
    Machine {
        protocol_version: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<BuildVersion>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
    },
    Update {
        #[serde(flatten)]
        request: UpdateRequest,
    },
    #[serde(other)]
    Unknown,
}

pub fn peer_version(protocol_version: u32, version: Option<BuildVersion>) -> BuildVersion {
    version.unwrap_or_else(|| BuildVersion::only_protocol(protocol_version))
}

pub const TOO_OLD: &str = "too_old";

pub fn update_answer(line: io::Result<Option<String>>) -> UpdateReply {
    match line
        .ok()
        .flatten()
        .and_then(|line| serde_json::from_str::<HostLine>(&line).ok())
    {
        Some(HostLine::UpdateReply { reply }) => reply,
        Some(HostLine::HelloRejected { .. }) => UpdateReply::refused(UpdateReply::NOT_ALLOWED),
        _ => UpdateReply::refused(TOO_OLD),
    }
}

pub fn valid_tunnel_target(host: &str, port: u16) -> bool {
    port != 0
        && !host.is_empty()
        && host.len() <= 253
        && !host
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '[' | ']' | '/'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairRejection {
    Invalid,
    Disabled,
    Busy,
    AlreadyMember,
    SpaceUnavailable,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelloRejection {
    Protocol,
    Unpaired,
    Closed,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostLine {
    Paired {
        host_name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        space_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<crate::group::Roster>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        groups: Vec<crate::group::Roster>,
    },
    PairRejected {
        reason: PairRejection,
    },
    HelloOk {
        host_name: String,
        protocol_version: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<crate::group::Roster>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        groups: Vec<crate::group::Roster>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<BuildVersion>,
    },
    HelloRejected {
        reason: HelloRejection,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<BuildVersion>,
    },
    Connected,
    ConnectFailed {
        reason: String,
    },
    Refused {
        reason: String,
    },
    MachineReply {
        result: Result<tcode_protocol::MachineResponse, tcode_protocol::ProtocolError>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<BuildVersion>,
    },
    UpdateReply {
        #[serde(flatten)]
        reply: UpdateReply,
    },
    #[serde(other)]
    Unknown,
}

pub type LineReader = BufReader<RecvStream>;

pub fn reader(recv: RecvStream) -> LineReader {
    BufReader::new(recv)
}

pub async fn read_line(reader: &mut LineReader, max: usize) -> io::Result<Option<String>> {
    let mut line = Vec::new();
    loop {
        let buffered = reader.fill_buf().await?;
        if buffered.is_empty() {
            return if line.is_empty() {
                Ok(None)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "stream ended inside a line",
                ))
            };
        }
        let (chunk, done) = match buffered.iter().position(|byte| *byte == b'\n') {
            Some(newline) => (newline + 1, true),
            None => (buffered.len(), false),
        };
        if line.len() + chunk > max + 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("line exceeds {max} bytes"),
            ));
        }
        line.extend_from_slice(&buffered[..chunk]);
        reader.consume(chunk);
        if done {
            break;
        }
    }
    let mut line = String::from_utf8(line)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "line is not UTF-8"))?;
    line.truncate(line.trim_end_matches(['\n', '\r']).len());
    Ok(Some(line))
}

pub async fn read_control<T: serde::de::DeserializeOwned>(
    reader: &mut LineReader,
) -> io::Result<T> {
    read_control_within(reader, MAX_CONTROL_LINE).await
}

pub async fn read_control_within<T: serde::de::DeserializeOwned>(
    reader: &mut LineReader,
    max: usize,
) -> io::Result<T> {
    tokio::time::timeout(CONTROL_TIMEOUT, read_first(reader, max))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "control line timed out"))?
}

pub async fn read_first<T: serde::de::DeserializeOwned>(
    reader: &mut LineReader,
    max: usize,
) -> io::Result<T> {
    let line = read_line(reader, max)
        .await?
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "no control line"))?;
    serde_json::from_str(&line).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

pub async fn write_line<T: Serialize>(send: &mut SendStream, value: &T) -> io::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    send.write_all(&line).await?;
    Ok(())
}

pub(crate) async fn finish_line<T: Serialize>(send: &mut SendStream, value: &T) -> io::Result<()> {
    write_line(send, value).await?;
    send.finish().map_err(io::Error::other)
}

pub struct LineWriter {
    send: SendStream,
    deflate: Compress,
    buffer: Vec<u8>,
}

impl LineWriter {
    pub fn new(send: SendStream) -> Self {
        Self {
            send,
            deflate: Compress::new(Compression::default(), false),
            buffer: Vec::new(),
        }
    }

    pub async fn write_line(&mut self, line: &str) -> io::Result<()> {
        self.buffer.clear();
        compress_line(&mut self.deflate, line, &mut self.buffer)?;
        self.send.write_all(&self.buffer).await?;
        Ok(())
    }

    pub fn finish(&mut self) {
        let _ = self.send.finish();
    }

    pub async fn stopped(&mut self) {
        let _ = self.send.stopped().await;
    }
}

fn compress_line(deflate: &mut Compress, line: &str, output: &mut Vec<u8>) -> io::Result<()> {
    let line = line.trim_end_matches(['\n', '\r']);
    self::deflate(deflate, line.as_bytes(), output, FlushCompress::None)?;
    self::deflate(deflate, b"\n", output, FlushCompress::Sync)
}

fn deflate(
    deflate: &mut Compress,
    mut input: &[u8],
    output: &mut Vec<u8>,
    flush: FlushCompress,
) -> io::Result<()> {
    loop {
        output.reserve(input.len() + 64);
        let consumed = deflate.total_in();
        deflate
            .compress_vec(input, output, flush)
            .map_err(io::Error::other)?;
        input = &input[(deflate.total_in() - consumed) as usize..];
        if input.is_empty() && output.len() < output.capacity() {
            return Ok(());
        }
    }
}

pub struct LineStream<R = LineReader> {
    reader: R,
    inflate: Decompress,
    pending: Vec<u8>,
    scanned: usize,
}

impl<R: AsyncBufRead + Unpin> LineStream<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            inflate: Decompress::new(false),
            pending: Vec::new(),
            scanned: 0,
        }
    }

    pub async fn read_line(&mut self, max: usize) -> io::Result<Option<String>> {
        loop {
            if let Some(newline) = self.pending[self.scanned..]
                .iter()
                .position(|byte| *byte == b'\n')
            {
                let end = self.scanned + newline;
                let line = self.pending.drain(..=end).take(end).collect::<Vec<_>>();
                self.scanned = 0;
                if line.len() > max {
                    return Err(line_too_long(max));
                }
                let mut line = String::from_utf8(line)
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "line is not UTF-8"))?;
                line.truncate(line.trim_end_matches('\r').len());
                return Ok(Some(line));
            }
            self.scanned = self.pending.len();
            if self.pending.len() > max {
                return Err(line_too_long(max));
            }
            let compressed = self.reader.fill_buf().await?;
            if compressed.is_empty() {
                return if self.pending.is_empty() {
                    Ok(None)
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "stream ended inside a line",
                    ))
                };
            }
            let start = self.inflate.total_in();
            loop {
                let input = &compressed[(self.inflate.total_in() - start) as usize..];
                self.pending.reserve(input.len() * 4 + 1024);
                self.inflate
                    .decompress_vec(input, &mut self.pending, FlushDecompress::None)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                if self.pending.len() < self.pending.capacity() {
                    break;
                }
            }
            let consumed = (self.inflate.total_in() - start) as usize;
            self.reader.consume(consumed);
        }
    }
}

fn line_too_long(max: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("line exceeds {max} bytes"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::json;
    use tcode_protocol::{UpdateMode, UpdateProgress, UpdateWay};

    fn build(app: &str, mode: UpdateMode) -> BuildVersion {
        BuildVersion {
            app_version: app.into(),
            protocol_version: 40,
            min_protocol_version: 40,
            update: UpdateWay::new(mode),
        }
    }

    fn phone() -> DeviceClaim {
        DeviceClaim {
            name: "Phone".into(),
            platform: Some("Android 15".into()),
            app_version: Some("0.6.0".into()),
        }
    }

    #[test]
    fn the_lines_every_later_version_must_read_keep_their_shapes() {
        let version = json!({"app_version":"0.6.0","protocol_version":40,"min_protocol_version":40,"update":{"mode":"in_place"}});
        let device = json!({"name":"Phone","platform":"Android 15","app_version":"0.6.0"});
        for (line, literal) in [
            (
                ClientLine::Pair {
                    space: None,
                    secret: "AAECAwQFBgcICQoLDA0ODw".into(),
                    device: phone(),
                },
                json!({"type":"pair","secret":"AAECAwQFBgcICQoLDA0ODw","device":device}),
            ),
            (
                ClientLine::Hello {
                    protocol_version: 40,
                    device: phone(),
                    version: Some(build("0.6.0", UpdateMode::InPlace)),
                },
                json!({"type":"hello","protocol_version":40,"device":device,"version":version}),
            ),
            (
                ClientLine::Machine {
                    protocol_version: 40,
                    version: Some(build("0.6.0", UpdateMode::InPlace)),
                    group: None,
                },
                json!({"type":"machine","protocol_version":40,"version":version}),
            ),
            (
                ClientLine::Machine {
                    protocol_version: 47,
                    version: None,
                    group: Some("home".into()),
                },
                json!({"type":"machine","protocol_version":47,"group":"home"}),
            ),
            (
                ClientLine::Update {
                    request: UpdateRequest {
                        version: "0.6.1".into(),
                        when: UpdateRequest::NOW.into(),
                    },
                },
                json!({"type":"update","version":"0.6.1","when":"now"}),
            ),
            (
                ClientLine::Update {
                    request: UpdateRequest {
                        version: "0.6.1".into(),
                        when: String::new(),
                    },
                },
                json!({"type":"update","version":"0.6.1"}),
            ),
            (
                ClientLine::Connect {
                    host: "localhost".into(),
                    port: 5173,
                },
                json!({"type":"connect","host":"localhost","port":5173}),
            ),
        ] {
            assert_eq!(serde_json::to_value(&line).unwrap(), literal);
            assert_eq!(serde_json::from_value::<ClientLine>(literal).unwrap(), line);
        }
        let roster = |id: &str| crate::group::Roster {
            id: id.into(),
            name: "Home".into(),
            direct: false,
            title: None,
            machines: Vec::new(),
        };
        let managed = BuildVersion {
            update: UpdateWay {
                command: Some("paru -Syu tcode-bin".into()),
                explanation: Some("Installed by pacman".into()),
                latest: Some("0.6.1".into()),
                ..UpdateWay::new(UpdateMode::Managed)
            },
            ..build("0.6.0", UpdateMode::Managed)
        };
        for (line, literal) in [
            (
                HostLine::PairRejected {
                    reason: PairRejection::Invalid,
                },
                json!({"type":"pair_rejected","reason":"invalid"}),
            ),
            (
                HostLine::PairRejected {
                    reason: PairRejection::Disabled,
                },
                json!({"type":"pair_rejected","reason":"disabled"}),
            ),
            (
                HostLine::HelloOk {
                    host_name: "Desk".into(),
                    protocol_version: 40,
                    group: None,
                    version: Some(build("0.6.0", UpdateMode::InPlace)),
                    groups: Vec::new(),
                },
                json!({"type":"hello_ok","host_name":"Desk","protocol_version":40,"version":version}),
            ),
            (
                HostLine::HelloOk {
                    host_name: "Desk".into(),
                    protocol_version: 47,
                    group: Some(roster("home")),
                    version: None,
                    groups: vec![roster("home"), roster("work")],
                },
                json!({"type":"hello_ok","host_name":"Desk","protocol_version":47,
                    "group":{"id":"home","name":"Home","machines":[]},
                    "groups":[{"id":"home","name":"Home","machines":[]},{"id":"work","name":"Home","machines":[]}]}),
            ),
            (
                HostLine::Paired {
                    host_name: "Desk".into(),
                    space_name: None,
                    group: Some(roster("home")),
                    groups: vec![roster("home")],
                },
                json!({"type":"paired","host_name":"Desk",
                    "group":{"id":"home","name":"Home","machines":[]},
                    "groups":[{"id":"home","name":"Home","machines":[]}]}),
            ),
            (
                HostLine::HelloRejected {
                    reason: HelloRejection::Protocol,
                    version: Some(managed),
                },
                json!({"type":"hello_rejected","reason":"protocol","version":{
                    "app_version":"0.6.0","protocol_version":40,"min_protocol_version":40,
                    "update":{"mode":"managed","command":"paru -Syu tcode-bin","explanation":"Installed by pacman","latest":"0.6.1"}}}),
            ),
            (
                HostLine::HelloRejected {
                    reason: HelloRejection::Unpaired,
                    version: None,
                },
                json!({"type":"hello_rejected","reason":"unpaired"}),
            ),
            (
                HostLine::HelloRejected {
                    reason: HelloRejection::Closed,
                    version: None,
                },
                json!({"type":"hello_rejected","reason":"closed"}),
            ),
            (
                HostLine::MachineReply {
                    result: Ok(tcode_protocol::MachineResponse::Pong),
                    version: Some(build("0.6.0", UpdateMode::InPlace)),
                },
                json!({"type":"machine_reply","result":{"Ok":{"type":"pong"}},"version":version}),
            ),
            (
                HostLine::UpdateReply {
                    reply: UpdateReply {
                        result: UpdateReply::STARTED.into(),
                        reason: None,
                        status: Some(UpdateProgress {
                            state: "downloading".into(),
                            done: Some(4),
                            total: Some(10),
                            error: None,
                        }),
                        version: Some(build("0.6.0", UpdateMode::InPlace)),
                    },
                },
                json!({"type":"update_reply","result":"started","status":{"state":"downloading","done":4,"total":10},"version":version}),
            ),
            (
                HostLine::UpdateReply {
                    reply: UpdateReply::refused(UpdateReply::OFF),
                },
                json!({"type":"update_reply","result":"refused","reason":"off"}),
            ),
            (HostLine::Connected, json!({"type":"connected"})),
            (
                HostLine::ConnectFailed {
                    reason: "refused".into(),
                },
                json!({"type":"connect_failed","reason":"refused"}),
            ),
        ] {
            assert_eq!(serde_json::to_value(&line).unwrap(), literal);
            assert_eq!(serde_json::from_value::<HostLine>(literal).unwrap(), line);
        }
    }

    #[test]
    fn a_0_5_9_peer_s_lines_read_as_a_version_outside_what_this_build_talks_to() {
        let this = BuildVersion::this_build(UpdateWay::default());
        let ClientLine::Hello {
            protocol_version,
            version,
            device,
        } = serde_json::from_str(
            r#"{"type":"hello","protocol_version":39,"device":{"name":"Phone"}}"#,
        )
        .unwrap()
        else {
            panic!("not a hello");
        };
        assert_eq!(device.app_version, None);
        let peer = peer_version(protocol_version, version);
        assert_eq!(peer, BuildVersion::only_protocol(39));
        assert!(!this.connects_with(&peer) && !peer.has_update_requests());

        let ClientLine::Machine {
            protocol_version,
            version,
            group: _,
        } = serde_json::from_str(r#"{"type":"machine","protocol_version":39}"#).unwrap()
        else {
            panic!("not a machine line");
        };
        assert!(!this.connects_with(&peer_version(protocol_version, version)));

        assert_eq!(
            serde_json::from_str::<HostLine>(r#"{"type":"hello_rejected","reason":"protocol"}"#)
                .unwrap(),
            HostLine::HelloRejected {
                reason: HelloRejection::Protocol,
                version: None
            }
        );
        assert_eq!(
            serde_json::from_str::<HostLine>(
                r#"{"type":"hello_ok","host_name":"Released","protocol_version":39}"#
            )
            .unwrap(),
            HostLine::HelloOk {
                host_name: "Released".into(),
                protocol_version: 39,
                group: None,
                version: None,
                groups: Vec::new(),
            }
        );
        assert_eq!(
            update_answer(Ok(None)),
            UpdateReply::refused(TOO_OLD),
            "0.5.9 ends an update stream without a line"
        );
    }

    #[test]
    fn lines_from_a_later_version_read_with_what_this_build_does_not_know_set_aside() {
        let HostLine::HelloRejected { reason, version } = serde_json::from_value(json!({
            "type":"hello_rejected","reason":"quarantined","until":"tomorrow",
            "version":{"app_version":"3.1.0","protocol_version":214,"min_protocol_version":180,"channel":"beta",
                "update":{"mode":"teleport","latest":"3.2.0","mirror":"https://example.invalid"}}
        }))
        .unwrap() else {
            panic!("not a rejection");
        };
        let version = version.unwrap();
        assert_eq!(reason, HelloRejection::Other);
        assert_eq!(
            (
                version.app_version.as_str(),
                version.protocol_version,
                version.min_protocol_version
            ),
            ("3.1.0", 214, 180)
        );
        assert_eq!(version.update.mode(), UpdateMode::NotifyOnly);
        assert_eq!(version.update.latest.as_deref(), Some("3.2.0"));
        assert!(!BuildVersion::this_build(UpdateWay::default()).connects_with(&version));

        assert_eq!(
            serde_json::from_value::<HostLine>(json!({"type":"hologram","depth":3})).unwrap(),
            HostLine::Unknown
        );
        assert_eq!(
            serde_json::from_value::<ClientLine>(json!({"type":"hologram","depth":3})).unwrap(),
            ClientLine::Unknown
        );
        assert_eq!(
            serde_json::from_value::<HostLine>(
                json!({"type":"pair_rejected","reason":"moon_phase"})
            )
            .unwrap(),
            HostLine::PairRejected {
                reason: PairRejection::Other
            }
        );
        let ClientLine::Update { request } = serde_json::from_value(
            json!({"type":"update","version":"3.2.0","when":"after_lunch","channel":"beta"}),
        )
        .unwrap() else {
            panic!("not an update");
        };
        assert!(!request.now());
        let HostLine::UpdateReply { reply } = serde_json::from_value(json!({
            "type":"update_reply","result":"queued_behind","position":2,
            "status":{"state":"verifying","stage":3}
        }))
        .unwrap() else {
            panic!("not an update reply");
        };
        assert_eq!(
            (reply.result.as_str(), reply.status.unwrap().state.as_str()),
            ("queued_behind", "verifying")
        );
    }

    #[test]
    fn tunnel_targets_and_device_claims_are_checked() {
        assert!(valid_tunnel_target("::1", 80));
        assert!(
            !valid_tunnel_target("[::1]", 80)
                && !valid_tunnel_target("localhost", 0)
                && !valid_tunnel_target("", 80)
        );
        let claim = |name: &str| DeviceClaim {
            name: name.into(),
            platform: None,
            app_version: None,
        };
        assert!(!claim(" ").is_valid() && !claim(&"x".repeat(257)).is_valid());
    }

    #[tokio::test]
    async fn a_highly_compressible_line_arrives_without_waiting_for_the_next() {
        let line = format!(
            r#"{{"checking":false,"d":"{}"}}"#,
            r#"{"k":1},"#.repeat(500)
        );
        let mut compressed = Vec::new();
        compress_line(
            &mut Compress::new(Compression::default(), false),
            &line,
            &mut compressed,
        )
        .unwrap();
        let (mut peer, local) = tokio::io::duplex(64 * 1024);
        tokio::io::AsyncWriteExt::write_all(&mut peer, &compressed)
            .await
            .unwrap();
        let mut stream = LineStream::new(BufReader::new(local));
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read_line(MAX_LINE)).await;
        assert_eq!(read.expect("line held back").unwrap(), Some(line));
    }
}
