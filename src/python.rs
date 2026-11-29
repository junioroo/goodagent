//! `run_python`: runs a short Python script for exact math, statistics, dates and data work.
//! It runs without asking, in a fresh temporary folder, and is stopped after a timeout.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::code::shell;

pub const RUN_PYTHON: &str = "run_python";
const TIMEOUT: Duration = Duration::from_secs(30);
/// Windows' "python" app alias exits with this when Python is not installed.
const STORE_ALIAS_EXIT: &str = "9009";
const NOT_FOUND: &str = "Python was not found. Install Python 3 and make sure `python` (or \
`py` on Windows) is on PATH.";
const NO_OUTPUT: &str = "(no output: print the result)";

static RUNS: AtomicUsize = AtomicUsize::new(0);

pub fn spec() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": RUN_PYTHON,
            "description": "Run a short Python 3 script and get what it prints. Always use it for math, even simple arithmetic, and for statistics, percentages, dates and times, unit conversions and checking numbers; never work numbers out in your head. print() every result you need. The standard library is available (math, statistics, fractions, decimal, datetime, itertools); other packages may not be installed. Runs in an empty temporary folder, without asking the user, and stops after 30 seconds. Don't use it to change files, install packages or reach the network.",
            "parameters": {
                "type": "object",
                "properties": {
                    "code": { "type": "string", "description": "The Python 3 script" }
                },
                "required": ["code"]
            }
        }
    })
}

pub fn run(code: &str) -> Result<String> {
    run_with(code, TIMEOUT)
}

fn run_with(code: &str, timeout: Duration) -> Result<String> {
    if code.trim().is_empty() {
        bail!("code is empty");
    }
    let dir = fresh_dir()?;
    let script = dir.join("script.py");
    fs::write(&script, code).context("could not write the script")?;
    let result = run_script(&dir, &script, timeout);
    let _ = fs::remove_dir_all(&dir);
    result
}

/// Tries each interpreter in turn; one that is missing moves on to the next.
fn run_script(dir: &Path, script: &Path, timeout: Duration) -> Result<String> {
    for &(program, args) in interpreters() {
        let mut command = Command::new(program);
        command.args(args).arg("-I").arg(script);
        hide_window(&mut command);
        match shell::run_program(command, dir, timeout) {
            Ok((code, _)) if code == STORE_ALIAS_EXIT => continue,
            Ok((code, output)) => return Ok(result_text(&code, &output)),
            Err(err) if is_missing(&err) => continue,
            Err(err) => return Err(err),
        }
    }
    bail!(NOT_FOUND)
}

fn interpreters() -> &'static [(&'static str, &'static [&'static str])] {
    if cfg!(windows) {
        &[("python", &[]), ("py", &["-3"])]
    } else {
        &[("python3", &[]), ("python", &[])]
    }
}

fn is_missing(err: &anyhow::Error) -> bool {
    err.chain()
        .filter_map(|cause| cause.downcast_ref::<std::io::Error>())
        .any(|io| io.kind() == std::io::ErrorKind::NotFound)
}

/// What the model sees: the output, with the exit code only when the script failed.
fn result_text(code: &str, output: &str) -> String {
    let output = shell::tail(output.trim_end());
    match (code, output.is_empty()) {
        ("0", true) => NO_OUTPUT.to_string(),
        ("0", false) => output,
        _ => format!("exit code: {code}\n{output}"),
    }
}

fn fresh_dir() -> Result<PathBuf> {
    let run = RUNS.fetch_add(1, Ordering::Relaxed);
    let name = format!("goodagent_python_{}_{run}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    fs::create_dir_all(&dir).context("could not create a temporary folder")?;
    Ok(dir)
}

#[cfg(windows)]
fn hide_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_command: &mut Command) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// None when this machine has no Python, so the test has nothing to check.
    fn python(code: &str, timeout: Duration) -> Option<Result<String>> {
        match run_with(code, timeout) {
            Err(err) if err.to_string() == NOT_FOUND => None,
            result => Some(result),
        }
    }

    #[test]
    fn prints_come_back_and_failures_show_the_exit_code() {
        let Some(sum) = python("print(sum(range(101)))", TIMEOUT) else {
            return;
        };
        assert_eq!(sum.unwrap(), "5050");
        let failed = python("raise SystemExit(3)", TIMEOUT).unwrap().unwrap();
        assert!(failed.starts_with("exit code: 3"), "{failed}");
    }

    #[test]
    fn long_scripts_are_stopped_at_the_timeout() {
        let Some(result) = python("while True: pass", Duration::from_secs(1)) else {
            return;
        };
        assert!(result.unwrap_err().to_string().contains("timed out"));
    }

    #[test]
    fn results_without_output_ask_for_print() {
        assert_eq!(result_text("0", " \n"), NO_OUTPUT);
        assert_eq!(result_text("0", "42\n"), "42");
        assert_eq!(result_text("1", "boom"), "exit code: 1\nboom");
        assert!(run("  ").is_err());
    }

    #[test]
    fn a_missing_program_is_told_apart_from_other_errors() {
        let missing = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::NotFound))
            .context("could not start the command");
        assert!(is_missing(&missing));
        assert!(!is_missing(&anyhow::anyhow!("timed out after 30 seconds")));
    }
}
