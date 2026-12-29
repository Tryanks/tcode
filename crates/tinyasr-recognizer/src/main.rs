// SPDX-License-Identifier: GPL-3.0-or-later
// tcode-tinyasr recognizes speech with tinyasr (https://github.com/dkaraush/tinyasr), whose
// crate it links is licensed GPL-3.0-or-later; this program is therefore distributed under the
// GNU General Public License, version 3 or later (see LICENSE).

use std::io::{Read as _, Write as _};

use serde_json::json;

const SAMPLE_BYTES: usize = 2;

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(asr), Some(vad), Some(language)) = (args.next(), args.next(), args.next()) else {
        tell(&json!({ "failed": "usage: tcode-tinyasr <model.tzf> <silero_vad.onnx> <language>" }));
        std::process::exit(2);
    };
    if let Err(error) = recognize(&asr, &vad, &language) {
        tell(&json!({ "failed": error }));
        std::process::exit(1);
    }
}

fn recognize(asr: &str, vad: &str, language: &str) -> Result<(), String> {
    let read =
        |path: &str| std::fs::read(path).map_err(|error| format!("could not read {path}: {error}"));
    let (asr, vad) = (read(asr)?, read(vad)?);
    let mut models = tinyasr::Models::load(tinyasr::Files {
        asr: &asr,
        vad: &vad,
    })?;
    drop((asr, vad));
    if !models.langs().contains(&language) {
        return Err(format!(
            "the model does not recognize {language}; it has {}",
            models.langs().join(", ")
        ));
    }
    models.set_threads(std::thread::available_parallelism().map_or(1, |cores| cores.get().min(4)));
    let mut session = tinyasr::Session::new(&models, &[language], tinyasr::Options::default());
    let mut stdin = std::io::stdin().lock();
    let mut pcm = vec![0; tinyasr::SAMPLE_RATE as usize / 10 * SAMPLE_BYTES];
    let mut waiting = Vec::new();
    loop {
        let read = match stdin.read(&mut pcm) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("could not read the audio: {error}")),
        };
        waiting.extend_from_slice(&pcm[..read]);
        let (samples, rest) = waiting.as_chunks::<SAMPLE_BYTES>();
        let samples: Vec<f32> = samples
            .iter()
            .map(|&sample| f32::from(i16::from_le_bytes(sample)) / 32768.)
            .collect();
        waiting = rest.to_vec();
        report(session.push(&samples));
    }
    report(session.finish());
    Ok(())
}

fn report(events: Vec<tinyasr::Event>) {
    for event in events {
        match event {
            tinyasr::Event::Commit(words) => tell(&json!({ "commit": text(&words) })),
            tinyasr::Event::Partial { open, tail } => {
                tell(&json!({ "partial": text(&[open, tail].concat()) }))
            }
            tinyasr::Event::Replace(_)
            | tinyasr::Event::Language(_)
            | tinyasr::Event::Eou { .. } => {}
        }
    }
}

fn text(words: &[tinyasr::Word]) -> String {
    let mut text = String::new();
    for word in words {
        if !text.is_empty() && !word.join {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
    text
}

fn tell(line: &serde_json::Value) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}
