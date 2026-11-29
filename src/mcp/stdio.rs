//! A local MCP server: newline-delimited JSON-RPC over a child process's stdin and stdout.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio as Pipe};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use anyhow::{Context, Result};
use serde_json::Value;

use crate::config::McpServerConfig;

pub struct Stdio {
    child: Child,
    stdin: ChildStdin,
    incoming: Receiver<Value>,
}

impl Stdio {
    pub fn start(config: &McpServerConfig) -> Result<Self> {
        let mut child = spawn(config)?;
        let stdin = child.stdin.take().context("MCP server has no stdin")?;
        let stdout = child.stdout.take().context("MCP server has no stdout")?;
        Ok(Self {
            child,
            stdin,
            incoming: read_messages(stdout),
        })
    }

    pub fn request(&mut self, id: u64, message: &Value) -> Result<Value> {
        self.send(message)?;
        super::await_response(&self.incoming, id)
    }

    pub fn send(&mut self, message: &Value) -> Result<()> {
        writeln!(self.stdin, "{message}").context("writing to MCP server")?;
        self.stdin.flush().context("flushing MCP server stdin")
    }
}

impl Drop for Stdio {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn(config: &McpServerConfig) -> Result<Child> {
    let mut command = base_command(config);
    for var in config.env.iter().filter(|v| !v.key.is_empty()) {
        command.env(&var.key, &var.value);
    }
    command
        .stdin(Pipe::piped())
        .stdout(Pipe::piped())
        .stderr(Pipe::null())
        .spawn()
        .with_context(|| format!("starting `{}`", config.command))
}

/// On Windows, launchers like `npx`/`uvx` are `.cmd` shims, so run through `cmd /C`
/// and keep the console window hidden.
#[cfg(windows)]
fn base_command(config: &McpServerConfig) -> Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let mut command = Command::new("cmd");
    command
        .arg("/C")
        .arg(&config.command)
        .args(&config.args)
        .creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(not(windows))]
fn base_command(config: &McpServerConfig) -> Command {
    let mut command = Command::new(&config.command);
    command.args(&config.args);
    command
}

fn read_messages(stdout: ChildStdout) -> Receiver<Value> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if tx.send(message).is_err() {
                break;
            }
        }
    });
    rx
}
