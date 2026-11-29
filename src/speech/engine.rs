//! Runs Nemotron ASR on this machine: NVIDIA's script installs NeMo-Speech.cpp when asked,
//! `nemo-speech pull` downloads (or checks) the model, then `nemo-speech serve` answers
//! `/v1/audio/transcriptions` until the app closes.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

use crate::code::shell;
use crate::config::SpeechSettings;

const MODEL: &str = "nemotron-3.5";
const PROGRAM: &str = if cfg!(windows) {
    "nemo-speech.exe"
} else {
    "nemo-speech"
};
/// The model is about 750 MB; the download may be slow.
const PULL_TIMEOUT: Duration = Duration::from_secs(60 * 60);
const INSTALL_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const READY_TIMEOUT: Duration = Duration::from_secs(180);
const POLL: Duration = Duration::from_millis(500);
const TEST_SETUP: &str = "tests do not install or download anything";
const INSTALL_SCRIPT: &str =
    "irm https://github.com/NVIDIA/NeMo-Speech.cpp/raw/main/scripts/install.ps1 | iex";
pub const NOT_FOUND: &str = "NeMo-Speech.cpp was not found. Click Install & start in Settings › \
Speech, install it with NVIDIA's script (irm \
https://github.com/NVIDIA/NeMo-Speech.cpp/raw/main/scripts/install.ps1 | iex), or set its path there.";

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Stopped,
    Installing,
    Downloading,
    Starting,
    Ready,
    Failed(String),
}

impl State {
    /// A short line for the mic button and the settings page.
    pub fn describe(&self) -> Option<String> {
        match self {
            State::Stopped => None,
            State::Installing => Some("Nemotron: installing NeMo-Speech.cpp…".into()),
            State::Downloading => Some("Nemotron: downloading or checking the model…".into()),
            State::Starting => Some("Nemotron: starting the speech server…".into()),
            State::Ready => Some("Nemotron: ready".into()),
            State::Failed(err) => Some(format!("Nemotron failed: {err}")),
        }
    }
}

/// The local speech server; it is stopped when the last handle is dropped.
#[derive(Clone)]
pub struct Engine {
    state: Arc<Mutex<State>>,
    child: Arc<Mutex<Option<Child>>>,
}

impl Default for Engine {
    fn default() -> Self {
        Self {
            state: Arc::new(Mutex::new(State::Stopped)),
            child: Arc::default(),
        }
    }
}

impl Engine {
    pub fn state(&self) -> State {
        self.state
            .lock()
            .map(|s| s.clone())
            .unwrap_or(State::Stopped)
    }

    /// Starts download and server in the background unless they already run or are ready.
    pub fn start(&self, settings: &SpeechSettings) {
        self.launch(settings, false);
    }

    /// Like `start`, but installs NeMo-Speech.cpp first when it is missing (Windows only).
    pub fn install_and_start(&self, settings: &SpeechSettings) {
        self.launch(settings, cfg!(windows));
    }

    fn launch(&self, settings: &SpeechSettings, install: bool) {
        if self.is_busy() || self.state() == State::Ready {
            return;
        }
        let program = locate(&settings.engine_path);
        if program.is_none() && !install {
            self.set(State::Failed(NOT_FOUND.into()));
            return;
        }
        self.set(match program {
            Some(_) => State::Downloading,
            None => State::Installing,
        });
        let engine = self.clone();
        let port = settings.engine_port;
        thread::spawn(move || {
            if let Err(err) = engine.setup(program, port) {
                engine.set(State::Failed(format!("{err:#}")));
            }
        });
    }

    fn is_busy(&self) -> bool {
        matches!(
            self.state(),
            State::Installing | State::Downloading | State::Starting
        )
    }

    /// Blocks until the server is ready; fails when it failed or was never started.
    pub fn wait_ready(&self) -> Result<()> {
        loop {
            match self.state() {
                State::Ready => return Ok(()),
                State::Failed(err) => bail!(err),
                State::Stopped => bail!("the local speech server is not running"),
                State::Installing | State::Downloading | State::Starting => thread::sleep(POLL),
            }
        }
    }

    /// Installs the program when there is none, then downloads the model and starts the server.
    fn setup(&self, program: Option<PathBuf>, port: u16) -> Result<()> {
        // Tests must never install programs or download models on the machine running them.
        if cfg!(test) {
            bail!(TEST_SETUP);
        }
        let program = match program {
            Some(program) => program,
            None => {
                install()?;
                locate("")
                    .context("NeMo-Speech.cpp was installed, but nemo-speech was not found")?
            }
        };
        self.set(State::Downloading);
        self.run(&program, port)
    }

    fn run(&self, program: &Path, port: u16) -> Result<()> {
        let (code, output) = shell::run_program(
            command(program, &pull_args()),
            &std::env::temp_dir(),
            PULL_TIMEOUT,
        )
        .context("could not download the model")?;
        if code != "0" {
            bail!(
                "model download failed (exit code {code}): {}",
                shell::tail(output.trim())
            );
        }
        self.set(State::Starting);
        let child = command(program, &serve_args(port))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("could not start nemo-speech serve")?;
        if let Ok(mut slot) = self.child.lock() {
            *slot = Some(child);
        }
        let url = format!("http://127.0.0.1:{port}/ready");
        wait_until(|| is_ready(&url), || self.server_alive(), READY_TIMEOUT)?;
        self.set(State::Ready);
        Ok(())
    }

    fn server_alive(&self) -> bool {
        let Ok(mut slot) = self.child.lock() else {
            return false;
        };
        slot.as_mut()
            .is_some_and(|child| matches!(child.try_wait(), Ok(None)))
    }

    fn set(&self, state: State) {
        if let Ok(mut current) = self.state.lock() {
            *current = state;
        }
    }

    /// Stops the server; dictation starts it again when needed.
    pub fn stop(&self) {
        if let Ok(mut slot) = self.child.lock() {
            if let Some(mut child) = slot.take() {
                shell::kill_tree(&mut child);
            }
        }
        self.set(State::Stopped);
    }
}

/// Stops the server with the app: the last handle is the one the app owns.
impl Drop for Engine {
    fn drop(&mut self) {
        if Arc::strong_count(&self.child) == 1 {
            self.stop();
        }
    }
}

/// Runs NVIDIA's install script hidden; it installs to %LOCALAPPDATA%\Programs\NeMoSpeech.
fn install() -> Result<()> {
    let program = Path::new("powershell");
    let (code, output) = shell::run_program(
        command(program, &install_args()),
        &std::env::temp_dir(),
        INSTALL_TIMEOUT,
    )
    .context("could not run NVIDIA's install script")?;
    if code != "0" {
        bail!(
            "installing NeMo-Speech.cpp failed (exit code {code}): {}",
            shell::tail(output.trim())
        );
    }
    Ok(())
}

fn install_args() -> Vec<String> {
    [
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        INSTALL_SCRIPT,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn pull_args() -> Vec<String> {
    vec!["pull".into(), MODEL.into()]
}

fn serve_args(port: u16) -> Vec<String> {
    [
        "serve",
        "--asr-model",
        MODEL,
        "--host",
        "127.0.0.1",
        "--port",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain([port.to_string(), "--no-ui".into()])
    .collect()
}

fn command(program: &Path, args: &[String]) -> Command {
    let mut command = Command::new(program);
    command.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// The configured program, else `nemo-speech` on PATH, else NVIDIA's default install folder.
fn locate(configured: &str) -> Option<PathBuf> {
    if !configured.trim().is_empty() {
        let path = PathBuf::from(configured.trim());
        return path.is_file().then_some(path);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut folders: Vec<PathBuf> = std::env::split_paths(&path).collect();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        folders.push(
            PathBuf::from(local)
                .join("Programs")
                .join("NeMoSpeech")
                .join("bin"),
        );
    }
    find_in(&folders, PROGRAM)
}

fn find_in(folders: &[PathBuf], program: &str) -> Option<PathBuf> {
    folders
        .iter()
        .map(|f| f.join(program))
        .find(|p| p.is_file())
}

fn is_ready(url: &str) -> bool {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(2))
        .build();
    client
        .ok()
        .and_then(|c| c.get(url).send().ok())
        .is_some_and(|r| r.status().is_success())
}

/// Polls `ready` until it is true; fails when `alive` turns false or `timeout` passes.
fn wait_until(ready: impl Fn() -> bool, alive: impl Fn() -> bool, timeout: Duration) -> Result<()> {
    let started = Instant::now();
    loop {
        if ready() {
            return Ok(());
        }
        if !alive() {
            bail!("nemo-speech serve stopped while starting; run `nemo-speech doctor` to check it");
        }
        if started.elapsed() > timeout {
            bail!(
                "the speech server was not ready after {} seconds",
                timeout.as_secs()
            );
        }
        thread::sleep(POLL.min(timeout));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn the_server_runs_nemotron_on_the_chosen_port_without_the_web_ui() {
        assert_eq!(pull_args(), ["pull", "nemotron-3.5"]);
        assert_eq!(
            serve_args(8090),
            [
                "serve",
                "--asr-model",
                "nemotron-3.5",
                "--host",
                "127.0.0.1",
                "--port",
                "8090",
                "--no-ui"
            ]
        );
    }

    #[test]
    fn the_install_runs_nvidias_script_without_prompts() {
        let args = install_args();
        assert!(args.contains(&"-NonInteractive".to_string()));
        assert_eq!(args.last().map(String::as_str), Some(INSTALL_SCRIPT));
        assert!(INSTALL_SCRIPT.contains("NVIDIA/NeMo-Speech.cpp"));
    }

    /// A test once ran NVIDIA's real installer through the settings button.
    #[test]
    fn tests_never_install_or_download() {
        let engine = Engine::default();
        let err = engine.setup(None, 8090).unwrap_err();
        assert_eq!(err.to_string(), TEST_SETUP);
    }

    #[test]
    fn an_install_in_progress_keeps_the_engine_busy() {
        let engine = Engine::default();
        engine.set(State::Installing);
        assert!(engine.is_busy());
        engine.start(&SpeechSettings::default());
        assert_eq!(engine.state(), State::Installing, "a second click waits");
        assert!(State::Installing.describe().unwrap().contains("installing"));
    }

    #[test]
    fn the_program_is_found_in_the_first_folder_that_has_it() {
        let root = std::env::temp_dir().join("goodagent_engine_find_test");
        let (empty, with) = (root.join("empty"), root.join("with"));
        let _ = std::fs::create_dir_all(&empty);
        let _ = std::fs::create_dir_all(&with);
        std::fs::write(with.join(PROGRAM), "").unwrap();
        assert_eq!(
            find_in(&[empty.clone(), with.clone()], PROGRAM),
            Some(with.join(PROGRAM))
        );
        assert_eq!(find_in(&[empty], PROGRAM), None);
        let configured = with.join(PROGRAM).display().to_string();
        assert_eq!(locate(&format!(" {configured} ")), Some(with.join(PROGRAM)));
        assert_eq!(
            locate("C:/missing/nemo-speech.exe"),
            None,
            "a wrong path is not found"
        );
    }

    #[test]
    fn waiting_ends_when_ready_or_when_the_server_dies() {
        let polls = Cell::new(0);
        let ready = || {
            polls.set(polls.get() + 1);
            polls.get() >= 2
        };
        assert!(wait_until(ready, || true, Duration::from_secs(5)).is_ok());
        let died = wait_until(|| false, || false, Duration::from_secs(5)).unwrap_err();
        assert!(died.to_string().contains("stopped while starting"));
        let slow = wait_until(|| false, || true, Duration::ZERO).unwrap_err();
        assert!(slow.to_string().contains("not ready"));
    }

    #[test]
    fn waiting_for_a_failed_or_stopped_engine_reports_why() {
        let engine = Engine::default();
        assert!(engine.wait_ready().is_err());
        engine.set(State::Failed("no GPU".into()));
        assert_eq!(engine.wait_ready().unwrap_err().to_string(), "no GPU");
        engine.set(State::Ready);
        assert!(engine.wait_ready().is_ok());
    }
}
