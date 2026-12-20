use rubato::{
    Async, FixedAsync, Indexing, Resampler as _, SincInterpolationParameters, WindowFunction,
    audioadapter_buffers::direct::InterleavedSlice,
};

use super::SAMPLE_RATE;

const CHUNK: usize = 480;

pub(super) struct Resampler {
    inner: Async<f32>,
    waiting: Vec<f32>,
}

impl Resampler {
    pub(super) fn new(sample_rate: u32) -> Result<Self, String> {
        let inner = Async::new_sinc(
            f64::from(SAMPLE_RATE) / f64::from(sample_rate),
            1.0,
            &SincInterpolationParameters::new(128, WindowFunction::BlackmanHarris2),
            CHUNK,
            1,
            FixedAsync::Input,
        )
        .map_err(|error| format!("cannot record at {sample_rate} Hz: {error}"))?;
        Ok(Self {
            inner,
            waiting: Vec::with_capacity(CHUNK),
        })
    }

    pub(super) fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        let mut resampled = Vec::new();
        for &sample in samples {
            self.waiting.push(sample);
            if self.waiting.len() == CHUNK {
                resampled.extend(self.resample(CHUNK));
            }
        }
        resampled
    }

    pub(super) fn finish(mut self) -> Vec<f32> {
        let rest = self.waiting.len();
        self.resample(rest)
    }

    fn resample(&mut self, samples: usize) -> Vec<f32> {
        self.waiting.resize(CHUNK, 0.);
        let input = InterleavedSlice::new(&self.waiting, 1, CHUNK)
            .expect("the buffer holds one channel of a whole chunk");
        let indexing = Indexing {
            partial_len: Some(samples),
            ..Indexing::default()
        };
        let resampled = self
            .inner
            .process(&input, Some(&indexing))
            .expect("the chunk has the size the resampler was built for")
            .take_data();
        self.waiting.clear();
        resampled
    }
}
