//! Speech to text: the microphone recorder, the transcription server client and the live loop
//! that re-transcribes the recording while it runs.

pub mod client;
pub mod engine;
mod recorder;
mod wav;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;

use crate::config::SpeechSettings;
pub use recorder::{Audio, Recorder};

/// How often the recording so far is sent again while it runs.
const INTERVAL: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(50);
/// New audio needed before sending again: half a second at 16 kHz.
const MIN_NEW_SAMPLES: usize = wav::RATE as usize / 2;

#[derive(Debug, PartialEq)]
pub enum Update {
    /// The transcript of the recording so far.
    Partial(String),
    /// The transcript of the whole recording, after it stopped.
    Final(String),
    Error(String),
}

/// Transcribes `audio` every `INTERVAL` until `stop` is set, then once more; `wake` runs after
/// each update so the UI redraws. Each request waits until the local `engine` is ready.
pub fn transcribe_live(
    audio: Audio,
    settings: SpeechSettings,
    engine: engine::Engine,
    stop: Arc<AtomicBool>,
    tx: Sender<Update>,
    wake: impl Fn() + Send + 'static,
) {
    thread::spawn(move || {
        let transcribe = |samples: &[f32]| {
            engine.wait_ready()?;
            client::transcribe(&settings, &wav::encode(samples))
        };
        live_loop(
            || audio.snapshot(),
            transcribe,
            &stop,
            INTERVAL,
            |update| {
                let _ = tx.send(update);
                wake();
            },
        );
    });
}

fn live_loop(
    mut snapshot: impl FnMut() -> Vec<f32>,
    mut transcribe: impl FnMut(&[f32]) -> Result<String>,
    stop: &AtomicBool,
    interval: Duration,
    mut send: impl FnMut(Update),
) {
    let mut sent = 0;
    loop {
        let stopping = wait(stop, interval);
        let samples = snapshot();
        if stopping {
            send(match transcribe(&samples) {
                Ok(text) => Update::Final(text),
                Err(err) => Update::Error(format!("{err:#}")),
            });
            return;
        }
        if samples.len() < sent + MIN_NEW_SAMPLES {
            continue;
        }
        sent = samples.len();
        match transcribe(&samples) {
            Ok(text) => send(Update::Partial(text)),
            Err(err) => {
                send(Update::Error(format!("{err:#}")));
                return;
            }
        }
    }
}

/// Waits up to `interval`; true as soon as `stop` is set.
fn wait(stop: &AtomicBool, interval: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < interval {
        if stop.load(Ordering::Relaxed) {
            return true;
        }
        thread::sleep(POLL);
    }
    stop.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_texts_come_while_recording_and_a_final_one_after_stop() {
        let stop = AtomicBool::new(false);
        let mut length = 0;
        let mut updates = Vec::new();
        live_loop(
            || {
                length += MIN_NEW_SAMPLES;
                vec![0.0; length]
            },
            |samples| Ok(format!("{} samples", samples.len())),
            &stop,
            Duration::ZERO,
            |update| {
                if updates.len() == 1 {
                    stop.store(true, Ordering::Relaxed);
                }
                updates.push(update);
            },
        );
        let half = MIN_NEW_SAMPLES;
        assert_eq!(
            updates,
            vec![
                Update::Partial(format!("{half} samples")),
                Update::Partial(format!("{} samples", half * 2)),
                Update::Final(format!("{} samples", half * 3)),
            ]
        );
    }

    #[test]
    fn a_server_error_ends_the_loop() {
        let stop = AtomicBool::new(false);
        let mut updates = Vec::new();
        live_loop(
            || vec![0.0; MIN_NEW_SAMPLES],
            |_| anyhow::bail!("server down"),
            &stop,
            Duration::ZERO,
            |update| updates.push(update),
        );
        assert_eq!(updates, vec![Update::Error("server down".into())]);
    }
}
