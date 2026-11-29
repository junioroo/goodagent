//! Dictation into input boxes: the mic button records, holding Ctrl+Space records into the
//! focused box, and the transcript replaces what was dictated so far while recording.
//!
//! The app owns the recorder (`Dictation`); the input boxes talk to it through `Shared` in the
//! context's data, like the input toolbar's picks.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, Id, Key, Modifiers, Response, RichText};

use super::icons::Icon;
use super::widgets;
use crate::config::SpeechSettings;
use crate::speech::engine::{Engine, State, NOT_FOUND};
use crate::speech::{self, Recorder, Update};
use crate::theme;

const REDRAW: Duration = Duration::from_millis(100);

/// What the input boxes and the app share during a frame.
#[derive(Default)]
struct Shared {
    /// The box being dictated into.
    target: Option<Id>,
    /// The box's text when recording started; the transcript goes after it.
    base: Option<String>,
    transcript: String,
    /// Bumped on each new transcript, so a box applies it once and keeps typing after.
    version: usize,
    applied: usize,
    recording: bool,
    /// Stopped, waiting for the final transcript.
    finishing: bool,
    error: Option<String>,
    /// The input box that had focus last, for Ctrl+Space.
    last_focus: Option<Id>,
    /// A mic button was clicked this frame.
    toggled: Option<Id>,
    /// The local Nemotron server's state, when it is used.
    engine_status: Option<String>,
    /// "Install & start" was clicked in the settings.
    engine_requested: bool,
    engine_ready: bool,
    /// What the Test button in Settings › Speech heard.
    test_text: String,
}

impl Shared {
    /// Puts the newest transcript into `text` when `id` is the box being dictated into.
    fn apply(&mut self, id: Id, text: &mut String) {
        if self.target != Some(id) {
            return;
        }
        let base = self.base.get_or_insert_with(|| text.clone()).clone();
        if self.version != self.applied {
            *text = join(&base, &self.transcript);
            self.applied = self.version;
        }
        if !self.recording && !self.finishing {
            self.target = None;
            self.base = None;
        }
    }

    fn set_transcript(&mut self, text: String) {
        self.transcript = text;
        self.version += 1;
    }
}

/// The text before dictation, then the transcript, with a space between them when needed.
fn join(base: &str, transcript: &str) -> String {
    if base.is_empty() || transcript.is_empty() || base.ends_with(char::is_whitespace) {
        format!("{base}{transcript}")
    } else {
        format!("{base} {transcript}")
    }
}

type Handle = Arc<Mutex<Shared>>;

fn shared(ctx: &egui::Context) -> Handle {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Handle>(Id::new("dictation"))
            .clone()
    })
}

fn with<R>(ctx: &egui::Context, f: impl FnOnce(&mut Shared) -> R) -> R {
    let handle = shared(ctx);
    let mut state = handle.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut state)
}

/// The recorder and the live transcription, owned by the app.
#[derive(Default)]
pub struct Dictation {
    recorder: Option<Recorder>,
    stop: Option<Arc<AtomicBool>>,
    updates: Option<Receiver<Update>>,
    /// Ctrl+Space was held last frame.
    held: bool,
    /// The local Nemotron server; stopped when the app closes.
    engine: Engine,
}

impl Dictation {
    /// Runs before the input boxes are drawn: transcripts, Ctrl+Space and mic clicks. Returns
    /// true when a mic click found no NeMo-Speech program, to open the speech settings.
    pub fn begin(&mut self, ctx: &egui::Context, settings: &SpeechSettings) -> bool {
        self.sync_engine(ctx, settings);
        self.receive(ctx);
        self.push_to_talk(ctx, settings);
        let clicked = with(ctx, |s| s.toggled.take());
        if let Some(id) = clicked {
            self.toggle(ctx, id, settings);
        }
        if self.recorder.is_some() || with(ctx, |s| s.finishing) {
            ctx.request_repaint_after(REDRAW);
        }
        clicked.is_some() && self.engine.state() == State::Failed(NOT_FOUND.into())
    }

    /// Stops the local speech server; called when the app closes.
    pub fn shut_down(&mut self) {
        self.engine.stop();
    }

    /// Starts the local server when asked from the settings, and shares its state.
    fn sync_engine(&mut self, ctx: &egui::Context, settings: &SpeechSettings) {
        if with(ctx, |s| std::mem::take(&mut s.engine_requested)) {
            self.engine.install_and_start(settings);
        }
        let state = self.engine.state();
        if matches!(
            state,
            State::Installing | State::Downloading | State::Starting
        ) {
            ctx.request_repaint_after(REDRAW * 5);
        }
        with(ctx, |s| {
            s.engine_status = state.describe();
            s.engine_ready = state == State::Ready;
        });
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let Some(updates) = &self.updates else {
            return;
        };
        while let Ok(update) = updates.try_recv() {
            with(ctx, |s| match update {
                Update::Partial(text) => s.set_transcript(text),
                Update::Final(text) => {
                    s.set_transcript(text);
                    s.finishing = false;
                }
                Update::Error(err) => {
                    s.error = Some(err);
                    s.finishing = false;
                }
            });
        }
        if !with(ctx, |s| s.recording || s.finishing) {
            self.updates = None;
        }
        if with(ctx, |s| s.error.is_some() && s.recording) {
            self.stop(ctx);
        }
    }

    /// Holding Ctrl+Space records into the box that had focus last.
    fn push_to_talk(&mut self, ctx: &egui::Context, settings: &SpeechSettings) {
        let held = ctx.input(|i| i.modifiers.ctrl && i.key_down(Key::Space));
        ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Space));
        match (self.held, held) {
            (false, true) => {
                if let Some(id) = with(ctx, |s| s.last_focus) {
                    self.start(ctx, id, settings);
                }
            }
            (true, false) => self.stop(ctx),
            _ => {}
        }
        self.held = held;
    }

    fn toggle(&mut self, ctx: &egui::Context, id: Id, settings: &SpeechSettings) {
        if self.recorder.is_some() {
            self.stop(ctx);
        } else {
            self.start(ctx, id, settings);
        }
    }

    fn start(&mut self, ctx: &egui::Context, id: Id, settings: &SpeechSettings) {
        if self.recorder.is_some() || with(ctx, |s| s.finishing) {
            return;
        }
        self.engine.start(settings);
        if let State::Failed(err) = self.engine.state() {
            with(ctx, |s| s.error = Some(err));
            return;
        }
        let recorder = match Recorder::start() {
            Ok(recorder) => recorder,
            Err(err) => {
                with(ctx, |s| s.error = Some(format!("{err:#}")));
                return;
            }
        };
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        let audio = recorder.audio();
        let engine = self.engine.clone();
        speech::transcribe_live(
            audio,
            settings.clone(),
            engine,
            stop.clone(),
            tx,
            move || wake.request_repaint(),
        );
        (self.recorder, self.stop, self.updates) = (Some(recorder), Some(stop), Some(rx));
        with(ctx, |s| {
            *s = Shared {
                last_focus: s.last_focus,
                engine_status: s.engine_status.take(),
                engine_ready: s.engine_ready,
                test_text: std::mem::take(&mut s.test_text),
                target: Some(id),
                recording: true,
                ..Shared::default()
            }
        });
    }

    fn stop(&mut self, ctx: &egui::Context) {
        let Some(recorder) = self.recorder.take() else {
            return;
        };
        drop(recorder);
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        with(ctx, |s| {
            s.recording = false;
            s.finishing = s.error.is_none();
        });
    }
}

/// A mic click, handled by the app on the next frame.
fn toggle(ctx: &egui::Context, id: Id) {
    with(ctx, |s| {
        s.toggled = Some(id);
        s.error = None;
    });
    ctx.request_repaint();
}

/// Asks the app to download the Nemotron model and start its server (Settings › Speech).
pub fn request_engine_start(ctx: &egui::Context) {
    with(ctx, |s| s.engine_requested = true);
    ctx.request_repaint();
}

/// The local Nemotron server's state, for the settings page.
pub fn engine_status(ctx: &egui::Context) -> Option<String> {
    with(ctx, |s| s.engine_status.clone())
}

/// Call after an input box's text edit: remembers focus for Ctrl+Space and fills in the
/// transcript when this box is being dictated into.
pub fn attach(ctx: &egui::Context, id: Id, edit: &Response, text: &mut String) {
    with(ctx, |s| {
        if edit.has_focus() {
            s.last_focus = Some(id);
        }
        s.apply(id, text);
    });
}

/// The mic button of the input box `id`: red while recording into it.
pub fn mic_button(ui: &mut egui::Ui, id: Id) {
    let (recording, finishing, error) = with(ui.ctx(), |s| {
        let here = s.target == Some(id);
        (here && s.recording, here && s.finishing, s.error.clone())
    });
    if finishing {
        ui.add(egui::Spinner::new().size(16.0));
        return;
    }
    let (fill, color) = if recording {
        (theme::red(), theme::on_accent())
    } else {
        (theme::hover(), theme::text())
    };
    let tip = if recording {
        "Recording. Click to stop dictating."
    } else {
        "Dictate with local Nemotron: click to start, or hold Ctrl+Space."
    };
    let tip = match with(ui.ctx(), |s| s.engine_status.clone()) {
        Some(status) => format!("{tip}\n{status}"),
        None => tip.to_string(),
    };
    let button = widgets::round_button(ui, Icon::Mic, fill, color);
    if button.on_hover_text(tip).clicked() {
        toggle(ui.ctx(), id);
    }
    if let Some(error) = error.filter(|_| !recording) {
        ui.label(RichText::new(error).color(theme::red()).small())
            .on_hover_text("dictation failed");
    }
}

const TEST_BOX: &str = "speech_test";
const NOT_RUNNING: &str =
    "The speech server is not running. Click Install & start first, and wait for \"ready\".";

/// Settings › Speech: records from the mic until Stop, then shows what Nemotron heard.
pub fn test_button(ui: &mut egui::Ui) {
    let id = Id::new(TEST_BOX);
    let (recording, finishing) = with(ui.ctx(), |s| {
        let here = s.target == Some(id);
        (here && s.recording, here && s.finishing)
    });
    if finishing {
        ui.add(egui::Spinner::new().size(16.0));
    } else if ui.button(if recording { "Stop" } else { "Test" }).clicked() {
        click_test(ui.ctx(), id, recording);
    }
}

fn click_test(ctx: &egui::Context, id: Id, recording: bool) {
    if !recording && !with(ctx, |s| s.engine_ready) {
        with(ctx, |s| s.error = Some(NOT_RUNNING.into()));
        return;
    }
    if !recording {
        with(ctx, |s| s.test_text.clear());
    }
    toggle(ctx, id);
}

/// The Test button's transcript, or why it failed, under the button.
pub fn test_result(ui: &mut egui::Ui) {
    let id = Id::new(TEST_BOX);
    let (text, error) = with(ui.ctx(), |s| {
        let mut text = std::mem::take(&mut s.test_text);
        s.apply(id, &mut text);
        s.test_text = text.clone();
        (text, s.error.clone().filter(|_| !s.recording))
    });
    if let Some(error) = error {
        ui.add(egui::Label::new(RichText::new(error).color(theme::red()).small()).wrap());
    } else if !text.is_empty() {
        ui.add(egui::Label::new(format!("Heard: {text}")).wrap());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_test_button_needs_a_running_server() {
        let ctx = egui::Context::default();
        let id = Id::new(TEST_BOX);
        click_test(&ctx, id, false);
        assert_eq!(
            with(&ctx, |s| s.error.clone()).as_deref(),
            Some(NOT_RUNNING)
        );
        assert_eq!(with(&ctx, |s| s.toggled), None, "nothing records");
        with(&ctx, |s| {
            s.engine_ready = true;
            s.test_text = "old".into();
        });
        click_test(&ctx, id, false);
        assert_eq!(with(&ctx, |s| s.toggled), Some(id));
        assert_eq!(with(&ctx, |s| s.test_text.clone()), "");
    }

    #[test]
    fn the_test_transcript_shows_under_the_button() {
        let painted = crate::ui::sidebar::tests::painted_text(|ui| {
            with(ui.ctx(), |s| {
                s.target = Some(Id::new(TEST_BOX));
                s.set_transcript("hello there".into());
            });
            test_result(ui);
        });
        assert!(painted.contains("Heard: hello there"), "{painted}");
    }

    fn missing_program() -> SpeechSettings {
        SpeechSettings {
            engine_path: "C:/missing/nemo-speech.exe".into(),
            ..Default::default()
        }
    }

    /// The request is handled on the next frame, which never came until the mouse moved.
    #[test]
    fn download_and_mic_clicks_ask_for_the_next_frame() {
        let ctx = egui::Context::default();
        let idle = || {
            for _ in 0..3 {
                let _ = ctx.run(egui::RawInput::default(), |_| {});
            }
            assert!(!ctx.has_requested_repaint(), "settled");
        };
        idle();
        let _ = ctx.run(egui::RawInput::default(), request_engine_start);
        assert!(ctx.has_requested_repaint(), "download request");
        idle();
        let _ = ctx.run(egui::RawInput::default(), |ctx| toggle(ctx, Id::new("box")));
        assert!(ctx.has_requested_repaint(), "mic click");
    }

    #[test]
    fn a_start_request_from_the_settings_shows_the_engine_state() {
        let ctx = egui::Context::default();
        let mut dictation = Dictation::default();
        request_engine_start(&ctx);
        assert!(!dictation.begin(&ctx, &missing_program()));
        let status = engine_status(&ctx).unwrap_or_default();
        assert!(status.starts_with("Nemotron"), "{status}");
    }

    /// Without the program a click only showed an error; it now opens the speech settings.
    #[test]
    fn a_click_without_the_program_asks_to_open_the_speech_settings() {
        let ctx = egui::Context::default();
        let mut dictation = Dictation::default();
        with(&ctx, |s| s.toggled = Some(Id::new("box")));
        assert!(dictation.begin(&ctx, &missing_program()));
        assert!(!dictation.begin(&ctx, &missing_program()), "once per click");
        assert!(dictation.recorder.is_none());
        assert!(with(&ctx, |s| s.error.clone()).is_some());
    }

    #[test]
    fn the_transcript_follows_the_text_typed_before() {
        assert_eq!(join("", "hello"), "hello");
        assert_eq!(join("fix", "the login"), "fix the login");
        assert_eq!(join("fix ", "it"), "fix it");
        assert_eq!(join("fix", ""), "fix");
    }

    #[test]
    fn only_the_target_box_gets_the_transcript_once_per_update() {
        let (box_a, box_b) = (Id::new("a"), Id::new("b"));
        let mut state = Shared {
            target: Some(box_a),
            recording: true,
            ..Shared::default()
        };
        let mut text = "note:".to_string();
        state.apply(box_a, &mut text);
        state.set_transcript("one two".into());
        state.apply(box_a, &mut text);
        assert_eq!(text, "note: one two");
        text.push('!');
        state.apply(box_a, &mut text);
        assert_eq!(text, "note: one two!", "typing between updates is kept");
        let mut other = "b".to_string();
        state.apply(box_b, &mut other);
        assert_eq!(other, "b");
        state.recording = false;
        state.set_transcript("one two three".into());
        state.apply(box_a, &mut text);
        assert_eq!(text, "note: one two three");
        assert_eq!(state.target, None, "done once the final text is in");
    }
}
