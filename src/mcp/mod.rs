//! A minimal MCP client: JSON-RPC over a local program's stdio, Streamable HTTP, or the older
//! HTTP + server-sent events transport.

mod events;
mod expand;
mod http;
mod sse;
mod stdio;
#[cfg(test)]
mod test_server;

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

use crate::config::{McpServerConfig, McpTransport};

const PROTOCOL_VERSION: &str = "2025-06-18";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

pub struct McpTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

enum Transport {
    Stdio(stdio::Stdio),
    Http(http::Http),
    Sse(sse::Sse),
}

impl Transport {
    fn open(config: &McpServerConfig) -> Result<Self> {
        let config = expand::config(config);
        Ok(match config.transport {
            McpTransport::Stdio => Transport::Stdio(stdio::Stdio::start(&config)?),
            McpTransport::Http => Transport::Http(http::Http::new(&config)?),
            McpTransport::Sse => Transport::Sse(sse::Sse::connect(&config)?),
        })
    }

    fn request(&mut self, id: u64, message: &Value) -> Result<Value> {
        match self {
            Transport::Stdio(t) => t.request(id, message),
            Transport::Http(t) => t.request(id, message),
            Transport::Sse(t) => t.request(id, message),
        }
    }

    fn notify(&mut self, message: &Value) -> Result<()> {
        match self {
            Transport::Stdio(t) => t.send(message),
            Transport::Http(t) => t.notify(message),
            Transport::Sse(t) => t.notify(message),
        }
    }
}

pub struct McpClient {
    transport: Transport,
    next_id: u64,
}

impl McpClient {
    pub fn connect(config: &McpServerConfig) -> Result<Self> {
        let mut client = Self {
            transport: Transport::open(config)?,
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
        self.transport
            .notify(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        self.transport
            .request(id, &message)
            .with_context(|| format!("MCP request `{method}` failed"))
    }
}

/// The result when `message` answers request `id`; None for other messages.
fn response_to(message: &Value, id: u64) -> Option<Result<Value>> {
    if message["id"].as_u64() != Some(id) || message.get("method").is_some() {
        return None;
    }
    Some(match message.get("error") {
        Some(error) => Err(anyhow!("{error}")),
        None => Ok(message["result"].clone()),
    })
}

/// Waits for the answer to request `id` among the messages a server sends.
fn await_response(incoming: &Receiver<Value>, id: u64) -> Result<Value> {
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let message = match incoming.recv_timeout(remaining) {
            Ok(message) => message,
            Err(RecvTimeoutError::Timeout) => bail!("timed out"),
            Err(RecvTimeoutError::Disconnected) => bail!("the server closed the connection"),
        };
        if let Some(result) = response_to(&message, id) {
            return result;
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_answer_to_the_request_counts() {
        let answer = json!({ "jsonrpc": "2.0", "id": 2, "result": { "ok": true } });
        assert!(
            response_to(&answer, 1).is_none(),
            "another request's answer"
        );
        let notice = json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" });
        assert!(response_to(&notice, 2).is_none(), "a server request");
        assert_eq!(
            response_to(&answer, 2).unwrap().unwrap(),
            json!({ "ok": true })
        );
        let failed = json!({ "jsonrpc": "2.0", "id": 3, "error": { "message": "no" } });
        assert!(response_to(&failed, 3).unwrap().is_err());
    }

    /// Initialize, the initialized notice and tools/list, the last one only in the session.
    #[test]
    fn a_streamable_http_server_lists_its_tools_within_its_session() {
        let config = McpServerConfig {
            transport: McpTransport::Http,
            url: test_server::start(3),
            ..Default::default()
        };
        let mut client = McpClient::connect(&config).unwrap();
        let tools = client.list_tools().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "echo");
    }
}
