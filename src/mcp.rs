use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

use crate::config::McpServerConfig;

const PROTOCOL_VERSION: &str = "2025-06-18";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

pub struct McpTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// Minimal MCP client speaking newline-delimited JSON-RPC over a child process's stdio.
pub struct McpClient {
    child: Child,
    stdin: ChildStdin,
    incoming: Receiver<Value>,
    next_id: u64,
}

impl McpClient {
    pub fn connect(config: &McpServerConfig) -> Result<Self> {
        let mut child = spawn(config)?;
        let stdin = child.stdin.take().context("MCP server has no stdin")?;
        let stdout = child.stdout.take().context("MCP server has no stdout")?;
        let mut client = Self {
            child,
            stdin,
            incoming: read_messages(stdout),
            next_id: 1,
        };
        client.initialize()?;
        Ok(client)
    }

    pub fn list_tools(&mut self) -> Result<Vec<McpTool>> {
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = cursor.map_or_else(|| json!({}), |c| json!({ "cursor": c }));
            let result = self.request("tools/list", params)?;
            tools.extend(parse_tools(&result));
            cursor = result["nextCursor"].as_str().map(str::to_string);
            if cursor.is_none() {
                return Ok(tools);
            }
        }
    }

    pub fn call_tool(&mut self, name: &str, arguments: Value) -> Result<String> {
        let result = self.request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )?;
        let text = content_to_text(&result["content"]);
        if result["isError"].as_bool().unwrap_or(false) {
            bail!("tool reported an error: {text}");
        }
        Ok(text)
    }

    fn initialize(&mut self) -> Result<()> {
        self.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "goodagent", "version": env!("CARGO_PKG_VERSION") },
            }),
        )?;
        self.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        self.await_response(id)
            .with_context(|| format!("MCP request `{method}` failed"))
    }

    fn await_response(&self, id: u64) -> Result<Value> {
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let message = match self.incoming.recv_timeout(remaining) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => bail!("timed out"),
                Err(RecvTimeoutError::Disconnected) => bail!("server exited"),
            };
            if message["id"].as_u64() != Some(id) || message.get("method").is_some() {
                continue;
            }
            if let Some(error) = message.get("error") {
                bail!("{error}");
            }
            return Ok(message["result"].clone());
        }
    }

    fn send(&mut self, message: &Value) -> Result<()> {
        writeln!(self.stdin, "{message}").context("writing to MCP server")?;
        self.stdin.flush().context("flushing MCP server stdin")
    }
}

impl Drop for McpClient {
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
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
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

fn parse_tools(result: &Value) -> Vec<McpTool> {
    result["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| {
            Some(McpTool {
                name: tool["name"].as_str()?.to_string(),
                description: tool["description"].as_str().unwrap_or_default().to_string(),
                input_schema: tool
                    .get("inputSchema")
                    .cloned()
                    .unwrap_or_else(|| json!({ "type": "object" })),
            })
        })
        .collect()
}

fn content_to_text(content: &Value) -> String {
    let Some(items) = content.as_array() else {
        return content.to_string();
    };
    items
        .iter()
        .map(|item| match item["text"].as_str() {
            Some(text) => text.to_string(),
            None => format!("[{} content]", item["type"].as_str().unwrap_or("unknown")),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn probe(config: &McpServerConfig) -> Result<Vec<String>> {
    let mut client = McpClient::connect(config)?;
    let tools = client.list_tools()?;
    if tools.is_empty() {
        return Err(anyhow!("connected, but the server exposes no tools"));
    }
    Ok(tools.into_iter().map(|t| t.name).collect())
}
