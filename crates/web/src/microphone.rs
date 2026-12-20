use tcode_client::speech::{Capture, Microphone, Opening, SpeechError, Unavailable};
use wasm_bindgen::{JsCast as _, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;

use crate::host::{js_error, window};

pub(crate) struct BrowserMicrophone;

impl Microphone for BrowserMicrophone {
    fn availability(&self) -> Result<(), Unavailable> {
        if window().is_secure_context() {
            Ok(())
        } else {
            Err(Unavailable::InsecurePage)
        }
    }

    fn open(&self) -> Opening {
        Box::pin(open())
    }
}

struct Recording {
    stream: web_sys::MediaStream,
    context: Option<web_sys::AudioContext>,
    _heard: Option<Closure<dyn FnMut(web_sys::MessageEvent)>>,
}

impl Drop for Recording {
    fn drop(&mut self) {
        for track in self.stream.get_tracks().iter() {
            track.unchecked_into::<web_sys::MediaStreamTrack>().stop();
        }
        if let Some(context) = &self.context {
            let _ = context.close();
        }
    }
}

fn input(error: JsValue) -> SpeechError {
    SpeechError::Input(js_error(error))
}

fn refused(error: JsValue) -> SpeechError {
    match error
        .dyn_ref::<web_sys::DomException>()
        .map(|error| error.name())
    {
        Some(name) if name == "NotAllowedError" || name == "SecurityError" => {
            SpeechError::PermissionDenied
        }
        Some(name) if name == "NotFoundError" || name == "OverconstrainedError" => {
            SpeechError::NoInputDevice
        }
        _ => input(error),
    }
}

async fn open() -> Result<Capture, SpeechError> {
    let devices = window()
        .navigator()
        .media_devices()
        .map_err(|_| SpeechError::Unsupported)?;
    let constraints = web_sys::MediaStreamConstraints::new();
    constraints.set_audio_bool(true);
    let asked = devices
        .get_user_media_with_constraints(&constraints)
        .map_err(refused)?;
    let mut recording = Recording {
        stream: JsFuture::from(asked)
            .await
            .map_err(refused)?
            .unchecked_into(),
        context: None,
        _heard: None,
    };
    let context = web_sys::AudioContext::new().map_err(input)?;
    recording.context = Some(context.clone());
    JsFuture::from(context.resume().map_err(input)?)
        .await
        .map_err(input)?;
    let document = window().document().ok_or(SpeechError::Unsupported)?;
    let base = document.base_uri().map_err(input)?.unwrap_or_default();
    let module = web_sys::Url::new_with_base("microphone.js", &base).map_err(input)?;
    let worklet = context.audio_worklet().map_err(input)?;
    JsFuture::from(worklet.add_module(&module.href()).map_err(input)?)
        .await
        .map_err(input)?;
    let node = web_sys::AudioWorkletNode::new(&context, "tcode-microphone").map_err(input)?;
    let (audio, heard) = async_channel::unbounded();
    let listen =
        Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
            let samples = js_sys::Float32Array::new(&event.data()).to_vec();
            let _ = audio.try_send(Ok(samples));
        });
    node.port()
        .map_err(input)?
        .set_onmessage(Some(listen.as_ref().unchecked_ref()));
    recording._heard = Some(listen);
    context
        .create_media_stream_source(&recording.stream)
        .map_err(input)?
        .connect_with_audio_node(&node)
        .map_err(input)?;
    node.connect_with_audio_node(&context.destination())
        .map_err(input)?;
    Ok(Capture {
        sample_rate: context.sample_rate() as u32,
        audio: heard,
        stream: Box::new(recording),
    })
}
