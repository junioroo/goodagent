use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

const TIMEOUT: Duration = Duration::from_secs(120);
const MAX_OUTPUT: usize = 20_000;

/// Runs a shell command in `root` and returns its exit code and output.
pub fn run(root: &Path, command: &str) -> Result<String> {
    if command.trim().is_empty() {
        bail!("command is empty");
    }
    let (code, output) = run_program(shell(command), root, TIMEOUT)?;
    Ok(format!("exit code: {code}\n{}", tail(&output)))
}

/// Runs `program` in `root`, stopping it after `timeout`; returns its exit code and output.
pub fn run_program(
    mut program: Command,
    root: &Path,
    timeout: Duration,
) -> Result<(String, String)> {
    let mut child = program
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not start the command")?;
    let stdout = read_in_background(child.stdout.take());
    let stderr = read_in_background(child.stderr.take());
    let code = wait(&mut child, timeout)?;
    Ok((code, format!("{}{}", join(stdout), join(stderr))))
}

#[cfg(windows)]
fn shell(command: &str) -> Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = Command::new("cmd");
    cmd.arg("/C")
        .raw_arg(command)
        .creation_flags(CREATE_NO_WINDOW);
    cmd
}

#[cfg(not(windows))]
fn shell(command: &str) -> Command {
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(command);
    cmd
}

/// A shell for a command that keeps running; on Unix it gets its own process group so
/// `kill_tree` reaches the programs it starts.
pub fn background(command: &str) -> Command {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let mut cmd = shell(command);
        cmd.process_group(0);
        cmd
    }
    #[cfg(not(unix))]
    shell(command)
}

/// Kills the shell and every program it started (dev servers usually run as children).
pub fn kill_tree(child: &mut Child) {
    let pid = child.id().to_string();
    #[cfg(windows)]
    let _ = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    };
    #[cfg(not(windows))]
    let _ = Command::new("kill")
        .args(["-TERM", &format!("-{pid}")])
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

fn wait(child: &mut Child, timeout: Duration) -> Result<String> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status
                .code()
                .map_or_else(|| "none".into(), |c| c.to_string()));
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            bail!("timed out after {} seconds", timeout.as_secs());
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Pipes are drained on threads so a chatty command cannot block on a full pipe.
fn read_in_background(pipe: Option<impl Read + Send + 'static>) -> JoinHandle<String> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

fn join(handle: JoinHandle<String>) -> String {
    handle.join().unwrap_or_default()
}

/// Keeps the end of long output, where errors and summaries usually are.
pub fn tail(output: &str) -> String {
    let count = output.chars().count();
    if count <= MAX_OUTPUT {
        return output.to_string();
    }
    let kept: String = output.chars().skip(count - MAX_OUTPUT).collect();
    format!("[output truncated, showing the end]\n{kept}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_in_the_root_and_reports_the_exit_code() {
        let root = std::env::temp_dir();
        let output = run(&root, "echo hi").unwrap();
        assert!(output.starts_with("exit code: 0\n"));
        assert!(output.contains("hi"));
        assert!(run(&root, "exit 3").unwrap().starts_with("exit code: 3"));
    }

    #[test]
    fn tail_keeps_the_end() {
        let long = "a".repeat(MAX_OUTPUT) + "end";
        assert!(tail(&long).ends_with("end"));
        assert!(tail(&long).starts_with("[output truncated"));
        assert_eq!(tail("short"), "short");
    }
}
