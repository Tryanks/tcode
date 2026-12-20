use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use tcode_client::speech::SAMPLE_RATE;
use tcode_protocol::DictationUpdate;
pub(crate) use transcribe_cpp::Backend;
use transcribe_cpp::{
    Itn, Model, ModelOptions, RunOptions, Session, SessionOptions, VadSessionOptions,
};

use crate::model::ModelFiles;

const SECOND: usize = SAMPLE_RATE as usize;
const FRAME: usize = 512;

pub(crate) enum Heard {
    Audio(Vec<f32>),
    End,
}

pub(crate) fn transcribe(
    files: &ModelFiles,
    backend: Backend,
    audio: &Receiver<Heard>,
    mut tell: impl FnMut(DictationUpdate),
) -> Result<(), transcribe_cpp::Error> {
    let model = Model::load_with(
        files.recognizer(),
        &ModelOptions {
            backend,
            ..ModelOptions::default()
        },
    )?;
    let threads = std::thread::available_parallelism().map_or(1, |cores| cores.get().min(4));
    let mut recognizer = Recognizer {
        session: model.session_with(&SessionOptions {
            n_threads: threads as i32,
            ..SessionOptions::default()
        })?,
        options: RunOptions {
            itn: Itn::On,
            ..RunOptions::default()
        },
        before: None,
        took: Duration::ZERO,
        at: Instant::now(),
    };
    let mut speech = Model::load(files.speech_detector())?
        .vad_session_with(&VadSessionOptions { n_threads: 1 })?;
    let mut phrases = Phrases::default();
    let mut waiting = Vec::new();
    let mut previewed = 0;
    let mut ended = false;
    while !ended {
        let Ok(first) = audio.recv() else {
            return Ok(());
        };
        for heard in std::iter::once(first).chain(audio.try_iter()) {
            match heard {
                Heard::Audio(samples) => waiting.extend(samples),
                Heard::End => ended = true,
            }
        }
        let (frames, rest) = waiting.as_chunks::<FRAME>();
        for frame in frames {
            for speaking in speech.stream_feed(frame)?.probs {
                if let Some(phrase) = phrases.hear(frame, speaking) {
                    tell(DictationUpdate::Phrase(recognizer.phrase(&phrase)?));
                    previewed = 0;
                }
            }
        }
        waiting = rest.to_vec();
        if let Some(phrase) = phrases.speaking()
            && phrase.len() >= previewed + SECOND / 2
            && recognizer.rested()
            && !ended
        {
            previewed = phrase.len();
            tell(DictationUpdate::Hypothesis(recognizer.preview(phrase)?));
        }
    }
    if let Some(mut phrase) = phrases.finish() {
        phrase.extend(waiting);
        tell(DictationUpdate::Phrase(recognizer.phrase(&phrase)?));
    }
    tell(DictationUpdate::Finished);
    Ok(())
}

struct Recognizer {
    session: Session,
    options: RunOptions,
    before: Option<char>,
    took: Duration,
    at: Instant,
}

impl Recognizer {
    fn rested(&self) -> bool {
        self.at.elapsed() >= self.took * 6
    }

    fn preview(&mut self, audio: &[f32]) -> Result<String, transcribe_cpp::Error> {
        let start = Instant::now();
        let text = self.session.run(audio, &self.options)?.text;
        self.at = Instant::now();
        self.took = self.at - start;
        if !text.contains(char::is_alphanumeric) {
            return Ok(String::new());
        }
        Ok(written(self.before, &text))
    }

    fn phrase(&mut self, audio: &[f32]) -> Result<String, transcribe_cpp::Error> {
        let text = self.preview(audio)?;
        self.before = text.chars().last().or(self.before);
        Ok(text)
    }
}

fn written(before: Option<char>, text: &str) -> String {
    let mut written = String::new();
    let mut last = before;
    for word in text.split_whitespace() {
        if last.is_some_and(spaced) && word.starts_with(spaced) {
            written.push(' ');
        }
        written.push_str(word);
        last = word.chars().last();
    }
    written
}

fn spaced(c: char) -> bool {
    !matches!(
        c,
        '\u{3000}'..='\u{30ff}'
            | '\u{3400}'..='\u{9fff}'
            | '\u{f900}'..='\u{faff}'
            | '\u{ff00}'..='\u{ffef}'
            | '\u{20000}'..='\u{3ffff}'
    )
}

#[derive(Default)]
struct Phrases {
    heard: Vec<f32>,
    speaking: bool,
    silent: usize,
}

impl Phrases {
    const LEAD: usize = 10 * FRAME;
    const PAUSE: usize = 16;
    const LONG: usize = 15 * SECOND;
    const LONG_PAUSE: usize = 4;
    const LIMIT: usize = 28 * SECOND;
    const CUT_WITHIN: usize = 156 * FRAME;

    fn hear(&mut self, frame: &[f32; FRAME], speaking: f32) -> Option<Vec<f32>> {
        self.heard.extend_from_slice(frame);
        if !self.speaking && speaking < 0.5 {
            let lead = self.heard.len().saturating_sub(Self::LEAD);
            self.heard.drain(..lead);
            return None;
        }
        self.speaking = true;
        self.silent = if speaking < 0.35 { self.silent + 1 } else { 0 };
        let pause = if self.heard.len() > Self::LONG {
            Self::LONG_PAUSE
        } else {
            Self::PAUSE
        };
        if self.silent >= pause {
            return std::mem::take(self).finish();
        }
        if self.heard.len() > Self::LIMIT {
            let rest = self.heard.split_off(self.quietest());
            return Some(std::mem::replace(&mut self.heard, rest));
        }
        None
    }

    fn quietest(&self) -> usize {
        let energy = |frame: &[f32; FRAME]| frame.iter().map(|sample| sample * sample).sum::<f32>();
        let from = self.heard.len() - Self::CUT_WITHIN;
        let (frames, _) = self.heard[from..].as_chunks::<FRAME>();
        let quietest = (0..frames.len())
            .min_by(|&a, &b| energy(&frames[a]).total_cmp(&energy(&frames[b])))
            .unwrap_or_default();
        from + (quietest + 1) * FRAME
    }

    fn speaking(&self) -> Option<&[f32]> {
        self.speaking.then_some(&self.heard)
    }

    fn finish(self) -> Option<Vec<f32>> {
        self.speaking.then_some(self.heard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_put_together_the_way_their_script_is_written() {
        assert_eq!(
            written(None, "画面 の ボタン を API で"),
            "画面のボタンをAPIで"
        );
        assert_eq!(written(Some('.'), "How are you?"), " How are you?");
        assert_eq!(
            written(Some('。'), "然后运行 test suite"),
            "然后运行test suite"
        );
        assert_eq!(
            written(Some('.'), "안녕하세요 여러분"),
            " 안녕하세요 여러분"
        );
    }

    #[test]
    fn speech_is_cut_at_its_pauses_and_before_the_model_s_limit_without_losing_any() {
        let mut phrases = Phrases::default();
        let mut cut = Vec::new();
        let mut heard = 0;
        let mut hear = |seconds: f32, speaking: f32| {
            for _ in 0..(seconds * SECOND as f32) as usize / FRAME {
                heard += 1;
                cut.extend(phrases.hear(&[heard as f32; FRAME], speaking));
            }
            heard
        };
        let before = hear(3., 0.);
        hear(2., 1.);
        hear(0.3, 0.);
        hear(2., 1.);
        hear(0.6, 0.);
        let last = hear(32., 1.);
        cut.extend(phrases.finish());

        let spans: Vec<_> = cut
            .iter()
            .map(|phrase| (phrase[0] as usize, phrase[phrase.len() - 1] as usize))
            .collect();
        let [first, second, third] = spans[..] else {
            panic!("{spans:?}");
        };
        assert!(first.0 <= before);
        assert_eq!((second.0, third.0), (first.1 + 1, second.1 + 1));
        assert_eq!(third.1, last);
        assert!(cut.iter().all(|phrase| phrase.len() <= 30 * SECOND));
    }
}
