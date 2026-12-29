use std::{path::Path, rc::Rc, sync::Arc};

use async_channel::Sender;
use tcode_client::speech::{
    Capture, Microphone, MicrophoneRecognizer, ModelSpeech, Opening, SpeechError,
};

#[cfg(target_os = "android")]
use crate::ThreadTranscriber as LocalTranscriber;
#[cfg(not(target_os = "android"))]
use crate::WorkerTranscriber as LocalTranscriber;

pub fn model_speech(
    data_dir: &Path,
    interface_language: &str,
    microphone: impl Microphone + 'static,
) -> ModelSpeech {
    let model = crate::ModelStore::new(data_dir, interface_language);
    ModelSpeech {
        recognizer: Rc::new(MicrophoneRecognizer::new(
            Rc::new(microphone),
            Arc::new(LocalTranscriber::new(model.clone())),
        )),
        model: Arc::new(model),
    }
}

type Audio = Sender<Result<Vec<f32>, SpeechError>>;

pub struct DeviceMicrophone;

impl Microphone for DeviceMicrophone {
    fn open(&self) -> Opening {
        Box::pin(async {
            #[cfg(target_os = "macos")]
            tcode_client::speech::request_microphone().await?;
            let (sender, opened) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let (audio, heard) = async_channel::unbounded();
                let _ = sender.send_blocking(record(audio).map(|stream| (stream, heard)));
            });
            let (stream, audio) = opened
                .recv()
                .await
                .map_err(|_| SpeechError::Input("the microphone did not open".into()))??;
            Ok(Capture {
                sample_rate: stream.sample_rate,
                audio,
                stream: Box::new(stream),
            })
        })
    }
}

struct Stream<T> {
    sample_rate: u32,
    _playing: T,
}

fn input_error(error: impl std::fmt::Display) -> SpeechError {
    SpeechError::Input(error.to_string())
}

#[cfg(target_os = "linux")]
fn record(
    audio: Audio,
) -> Result<Stream<(pulseaudio::Client, pulseaudio::RecordStream)>, SpeechError> {
    use pulseaudio::protocol;
    use tcode_client::speech::{LEVEL_PERIOD, SAMPLE_RATE};

    let fragment =
        (f64::from(SAMPLE_RATE) * LEVEL_PERIOD.as_secs_f64()) as u32 * size_of::<f32>() as u32;
    let client = pulseaudio::Client::from_env(c"Tcode").map_err(input_error)?;
    let recording = client.create_record_stream(
        protocol::RecordStreamParams {
            sample_spec: protocol::SampleSpec {
                format: protocol::SampleFormat::Float32Le,
                channels: 1,
                sample_rate: SAMPLE_RATE,
            },
            channel_map: protocol::ChannelMap::mono(),
            source_name: Some(protocol::DEFAULT_SOURCE.to_owned()),
            buffer_attr: protocol::stream::BufferAttr {
                fragment_size: fragment,
                ..Default::default()
            },
            flags: protocol::stream::StreamFlags {
                adjust_latency: true,
                ..Default::default()
            },
            ..Default::default()
        },
        move |bytes: &[u8]| {
            let samples = bytes
                .as_chunks()
                .0
                .iter()
                .map(|&sample| f32::from_le_bytes(sample))
                .collect();
            let _ = audio.try_send(Ok(samples));
        },
    );
    let stream = smol::block_on(recording).map_err(|error| match error {
        pulseaudio::ClientError::ServerError(protocol::PulseError::NoEntity) => {
            SpeechError::NoInputDevice
        }
        error => input_error(error),
    })?;
    Ok(Stream {
        sample_rate: SAMPLE_RATE,
        _playing: (client, stream),
    })
}

#[cfg(not(target_os = "linux"))]
fn record(audio: Audio) -> Result<Stream<cpal::Stream>, SpeechError> {
    use cpal::traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _};

    let device = cpal::default_host()
        .default_input_device()
        .ok_or(SpeechError::NoInputDevice)?;
    let supported = device.default_input_config().map_err(cpal_error)?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let sample_rate = config.sample_rate;
    let stream = match format {
        cpal::SampleFormat::F32 => input::<f32>(&device, config, audio),
        cpal::SampleFormat::F64 => input::<f64>(&device, config, audio),
        cpal::SampleFormat::U8 => input::<u8>(&device, config, audio),
        cpal::SampleFormat::I16 => input::<i16>(&device, config, audio),
        cpal::SampleFormat::I24 => input::<cpal::I24>(&device, config, audio),
        cpal::SampleFormat::I32 => input::<i32>(&device, config, audio),
        cpal::SampleFormat::I64 => input::<i64>(&device, config, audio),
        other => {
            return Err(SpeechError::Input(format!(
                "unsupported sample format {other}"
            )));
        }
    }
    .map_err(cpal_error)?;
    stream.play().map_err(cpal_error)?;
    Ok(Stream {
        sample_rate,
        _playing: stream,
    })
}

#[cfg(not(target_os = "linux"))]
fn cpal_error(error: cpal::Error) -> SpeechError {
    match error.kind() {
        cpal::ErrorKind::DeviceNotAvailable => SpeechError::NoInputDevice,
        cpal::ErrorKind::PermissionDenied => SpeechError::PermissionDenied,
        _ => input_error(error),
    }
}

#[cfg(not(target_os = "linux"))]
fn input<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    audio: Audio,
) -> Result<cpal::Stream, cpal::Error>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    use cpal::{Sample as _, traits::DeviceTrait as _};

    let channels = usize::from(config.channels.max(1));
    let failed = audio.clone();
    device.build_input_stream(
        config,
        move |samples: &[T], _| {
            let mono = samples
                .chunks(channels)
                .map(|frame| {
                    frame
                        .iter()
                        .map(|&sample| f32::from_sample(sample))
                        .sum::<f32>()
                        / frame.len() as f32
                })
                .collect();
            let _ = audio.try_send(Ok(mono));
        },
        move |error| {
            let _ = failed.try_send(Err(cpal_error(error)));
        },
        None,
    )
}
