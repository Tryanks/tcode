#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "ios")]
mod ios;
use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char},
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use async_channel::{Receiver, Sender};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use tcode_client::{ConnectionState, HostLink, host::ClientHost, pairing::parse_pair_url};
use tcode_protocol::{ClientPayload, CommandResponse, HostMessage, decode_client_line};
use tcode_traverse::{NativeClientHost, runtime};

type Reply = Result<Value, String>;

struct Attachment {
    link: HostLink,
    preview: Mutex<Option<tcode_traverse::preview::AttachedPreview>>,
    send: Sender<Reply>,
    receive: Receiver<Reply>,
    transfers: Mutex<HashMap<u64, Sender<()>>>,
}

static ATTACHMENTS: OnceLock<Mutex<HashMap<u64, Arc<Attachment>>>> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);

fn attachments() -> &'static Mutex<HashMap<u64, Arc<Attachment>>> {
    ATTACHMENTS.get_or_init(Default::default)
}

fn attach(host: NativeClientHost, id: &str) -> Reply {
    let hosts = host.load_hosts().map_err(|e| e.to_string())?;
    let saved = if id.is_empty() {
        host.last_host_id()
            .and_then(|id| hosts.iter().find(|entry| entry.host_id == id))
            .or_else(|| hosts.first())
    } else {
        hosts.iter().find(|entry| entry.host_id == id)
    }
    .ok_or("No paired machine selected.")?;
    let transport = host.connect(saved);
    let preview = transport
        .current_host
        .and_then(tcode_traverse::preview::AttachedPreview::new);
    let link = HostLink::new_remote(transport.to_host, transport.from_host, transport.originals);
    link.set_connection_state(ConnectionState::Reconnecting {
        attempt: 1,
        reason: None,
    });
    if let Some(storage) = host.outbox_storage(&saved.host_id)
        && let Err(error) = link.restore_outbox(storage)
    {
        link.close();
        return Err(error.message);
    }
    host.set_last_host_id(Some(&saved.host_id));
    let (send, receive) = async_channel::bounded(256);
    let attachment = Arc::new(Attachment {
        link,
        preview: Mutex::new(preview),
        receive,
        send,
        transfers: Mutex::default(),
    });
    let pump = attachment.link.clone();
    runtime().spawn(async move { pump.pump().await });
    let state_link = attachment.link.clone();
    let states = transport.state;
    let writer = attachment.send.clone();
    runtime().spawn(async move {
        while let Ok(state) = states.recv().await {
            let terminal_error = match &state {
                ConnectionState::Offline { reason } if reason.is_terminal() => {
                    Some(format!("{reason:?}"))
                }
                _ => None,
            };
            let path = state.transfer_path();
            let online = state.is_connected();
            state_link.set_connection_state(state);
            if writer
                .send(Ok(
                    json!({"type":"connection_path","content":{"path":path, "online":online}}),
                ))
                .await
                .is_err()
            {
                break;
            }
            if let Some(error) = terminal_error {
                let _ = writer.send(Err(error)).await;
                state_link.close();
                break;
            }
        }
    });
    let events = attachment.link.events();
    let link = attachment.link.clone();
    let writer = attachment.send.clone();
    runtime().spawn(async move {
        while let Ok(mut event) = events.recv().await {
            if !link.subscription_reply_is_current(&event) {
                continue;
            }
            event.request_id = None;
            if writer
                .send(Ok(json!(HostMessage::Event(event))))
                .await
                .is_err()
            {
                break;
            }
        }
        writer.close();
    });
    let handle = NEXT.fetch_add(1, Ordering::Relaxed);
    attachments().lock().unwrap().insert(handle, attachment);
    Ok(json!(handle))
}

fn device_request(attachment: &Arc<Attachment>, line: &str) -> Reply {
    let message: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
    let id = message["id"].as_u64().ok_or("Missing device request ID.")?;
    if message.get("preview_url").is_some() || message.get("preview_proxy").is_some() {
        let request: tcode_traverse::preview::DevicePreviewRequest =
            serde_json::from_value(message).map_err(|error| error.to_string())?;
        let result = request.respond(attachment.preview.lock().unwrap().as_mut());
        attachment
            .send
            .send_blocking(Ok(
                json!({"type":"ack","content":{"id":id,"result":result}}),
            ))
            .map_err(|e| e.to_string())?;
        return Ok(Value::Null);
    }
    if message["cancel_original"] == true {
        attachment.transfers.lock().unwrap().remove(&id);
        return Ok(Value::Null);
    }
    let target = serde_json::from_value(message["original"].clone()).map_err(|e| e.to_string())?;
    let (cancel, cancelled) = async_channel::bounded::<()>(1);
    attachment.transfers.lock().unwrap().insert(id, cancel);
    let attachment = attachment.clone();
    runtime().spawn(async move {
        let mut transfer = attachment.link.read_original(target);
        let copy = async {
            let send = |content: Value| {
                attachment
                    .send
                    .send(Ok(json!({"type":"original","content":content})))
            };
            match transfer.metadata().await {
                Ok(metadata) => {
                    if send(json!({"id":id,"metadata":metadata})).await.is_err() {
                        return;
                    }
                }
                Err(error) => {
                    let _ = send(json!({"id":id,"error":error.message})).await;
                    return;
                }
            }
            loop {
                let content = match transfer.read().await {
                    Ok(Some(bytes)) => json!({"id":id,"block":STANDARD.encode(bytes)}),
                    Ok(None) => json!({"id":id,"complete":true}),
                    Err(error) => json!({"id":id,"error":error.message}),
                };
                let done = content["block"].is_null();
                if send(content).await.is_err() || done {
                    break;
                }
            }
        };
        futures_lite::future::race(copy, async {
            let _ = cancelled.recv().await;
        })
        .await;
        attachment.transfers.lock().unwrap().remove(&id);
    });
    Ok(Value::Null)
}

fn exchange(attachment: &Arc<Attachment>, line: &str) -> Reply {
    let request = match decode_client_line(line) {
        Ok(request) => request,
        Err(_) => return device_request(attachment, line),
    };
    let id = request.id;
    let writer = attachment.send.clone();
    let link = attachment.link.clone();
    match request.payload {
        ClientPayload::Command(command) => {
            let reply = link.command(command);
            runtime().spawn(async move {
                let _ = writer
                    .send(Ok(json!(HostMessage::Ack {
                        id,
                        result: reply.await,
                    })))
                    .await;
            });
        }
        ClientPayload::Query(query) => {
            runtime().spawn(async move {
                let result = link.query(query).await;
                let _ = writer
                    .send(Ok(json!(HostMessage::QueryResult { id, result })))
                    .await;
            });
        }
        request => {
            let result = match request {
                ClientPayload::Subscribe(topic) => link.subscribe(topic),
                ClientPayload::Unsubscribe(topic) => link.unsubscribe(topic),
                _ => unreachable!(),
            }
            .map(|()| CommandResponse::Unit);
            writer
                .send_blocking(Ok(json!(HostMessage::Ack { id, result })))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(Value::Null)
}

fn call(op: &str, dir: &str, device: &str, platform: &str, handle: u64, argument: &str) -> Reply {
    match op {
        "markup" => {
            let args: Value = serde_json::from_str(argument).map_err(|e| e.to_string())?;
            tcode_fuju_markup::render(args["type"].as_str().unwrap_or(""), &args)
        }
        "diagram" => {
            let args: Value = serde_json::from_str(argument).map_err(|e| e.to_string())?;
            let source = args["source"].as_str().ok_or("Missing diagram source.")?;
            tcode_client::diagram::render(source, args["dark"].as_bool().unwrap_or(false))
        }
        "list" | "pair" | "connect" | "forget" => {
            let host = NativeClientHost::new(PathBuf::from(dir), device).with_platform(platform);
            #[cfg(target_os = "ios")]
            let host = host.with_system_browser(ios::browser());
            #[cfg(target_os = "android")]
            let host = host.with_multicast_lock(android::multicast);
            match op {
                "forget" => {
                    host.remove_host(argument).map_err(|e| e.to_string())?;
                    Ok(Value::Null)
                }
                "list" => {
                    let mut hosts = host.load_hosts().map_err(|e| e.to_string())?;
                    if let Some(last) = host.last_host_id() {
                        hosts.sort_by_key(|entry| entry.host_id != last);
                    }
                    Ok(Value::Array(
                        hosts
                            .iter()
                            .map(|host| {
                                json!({
                                    "host_id":host.host_id, "name":host.name, "label":host.label,
                                    "space_id":host.space_id, "space_name":host.space_name,
                                    "group_id":host.group_id, "group_name":host.group_name
                                })
                            })
                            .collect(),
                    ))
                }
                "pair" => {
                    let args: Value = serde_json::from_str(argument).map_err(|e| e.to_string())?;
                    let invite = args["invite"]
                        .as_str()
                        .and_then(parse_pair_url)
                        .ok_or("Invalid invitation.")?;
                    let address = args["address"]
                        .as_str()
                        .map(str::parse::<std::net::IpAddr>)
                        .transpose()
                        .map_err(|e| e.to_string())?;
                    let paired = futures_lite::future::block_on(host.pair(invite, address))
                        .map_err(|e| e.to_string())?;
                    host.remember_host(paired.clone())
                        .map_err(|e| e.to_string())?;
                    Ok(json!(paired.host_id))
                }
                _ => attach(host, argument),
            }
        }
        "close" => {
            if let Some(attachment) = attachments().lock().unwrap().remove(&handle) {
                attachment.transfers.lock().unwrap().clear();
                attachment.preview.lock().unwrap().take();
                attachment.link.close();
                attachment.send.close();
            }
            Ok(Value::Null)
        }
        "read" | "write" | "cursor" => {
            let attachment = attachments()
                .lock()
                .unwrap()
                .get(&handle)
                .cloned()
                .ok_or("Connection closed.")?;
            if op == "cursor" {
                let cursor: Value = serde_json::from_str(argument).map_err(|e| e.to_string())?;
                let id = cursor["session"].as_str().ok_or("Missing session id.")?;
                let after = cursor["after"].as_u64().ok_or("Missing session cursor.")?;
                attachment.link.remember_after(
                    &tcode_protocol::Topic::SessionEvents {
                        session_id: id.into(),
                    },
                    after,
                );
                Ok(Value::Null)
            } else if op == "write" {
                exchange(&attachment, argument)
            } else {
                match attachment.receive.recv_blocking() {
                    Ok(reply) => reply,
                    Err(_) => Ok(Value::Null),
                }
            }
        }
        _ => Err("Unknown connection operation.".into()),
    }
}

/// # Safety
/// All string arguments must point to NUL-terminated UTF-8 for the duration of the call.
/// Release the returned allocation exactly once with `tcode_mobile_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcode_mobile_call(
    op: *const c_char,
    dir: *const c_char,
    device: *const c_char,
    platform: *const c_char,
    handle: u64,
    argument: *const c_char,
) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        let [op, dir, device, platform, argument] =
            [op, dir, device, platform, argument].map(|ptr| {
                if ptr.is_null() {
                    Ok("")
                } else {
                    // SAFETY: the caller keeps each NUL-terminated argument alive until return.
                    unsafe { CStr::from_ptr(ptr) }.to_str()
                }
            });
        let invalid = |_| "Invalid UTF-8 argument.".to_string();
        call(
            op.map_err(invalid)?,
            dir.map_err(invalid)?,
            device.map_err(invalid)?,
            platform.map_err(invalid)?,
            handle,
            argument.map_err(invalid)?,
        )
    })
    .unwrap_or_else(|_| Err("Native connection failed.".into()));
    CString::new(serde_json::to_string(&result).expect("JSON value"))
        .expect("JSON escapes NUL")
        .into_raw()
}

/// # Safety
/// `value` must be an unfreed allocation returned by `tcode_mobile_call`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcode_mobile_free(value: *mut c_char) {
    if !value.is_null() {
        // SAFETY: the caller transfers back the result allocated by CString::into_raw.
        drop(unsafe { CString::from_raw(value) });
    }
}
