//! A remote MCP server over Streamable HTTP: each JSON-RPC message is POSTed, and the answer
//! comes back as JSON or as a stream of server-sent events.

use std::io::BufReader;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use reqwest::blocking::{Client, Response};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, CONTENT_TYPE};
use serde_json::Value;

use super::events::Events;
use super::{response_to, PROTOCOL_VERSION, REQUEST_TIMEOUT};
use crate::config::{EnvVar, McpServerConfig};

const SESSION: &str = "mcp-session-id";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

pub struct Http {
    client: Client,
    url: String,
    headers: HeaderMap,
    /// The session the server opened on `initialize`, sent back with every request.
    session: Option<String>,
}

impl Http {
    pub fn new(config: &McpServerConfig) -> Result<Self> {
        if config.url.trim().is_empty() {
            bail!("no URL set");
        }
        let client = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .build()?;
        Ok(Self {
            client,
            url: config.url.trim().to_string(),
            headers: header_map(&config.headers)?,
            session: None,
        })
    }

    pub fn request(&mut self, id: u64, message: &Value) -> Result<Value> {
        let response = self.post(message)?;
        let streamed = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("text/event-stream"));
        if streamed {
            return answer_in_stream(response, id);
        }
        let body: Value = response.json().context("the server's answer is not JSON")?;
        response_to(&body, id).unwrap_or_else(|| Err(anyhow!("the server sent no answer")))
    }

    pub fn notify(&mut self, message: &Value) -> Result<()> {
        self.post(message).map(drop)
    }

    fn post(&mut self, message: &Value) -> Result<Response> {
        let mut request = self
            .client
            .post(&self.url)
            .headers(self.headers.clone())
            .header(ACCEPT, "application/json, text/event-stream")
            .header("mcp-protocol-version", PROTOCOL_VERSION)
            .json(message);
        if let Some(session) = &self.session {
            request = request.header(SESSION, session);
        }
        let response = request
            .send()
            .with_context(|| format!("connecting to {}", self.url))?;
        if let Some(session) = response.headers().get(SESSION) {
            self.session = session.to_str().ok().map(str::to_string);
        }
        check(response)
    }
}

/// Ends the server's session; a server that keeps none just refuses.
impl Drop for Http {
    fn drop(&mut self) {
        if let Some(session) = &self.session {
            let _ = self
                .client
                .delete(&self.url)
                .headers(self.headers.clone())
                .header(SESSION, session)
                .send();
        }
    }
}

fn answer_in_stream(response: Response, id: u64) -> Result<Value> {
    for event in Events::new(BufReader::new(response)) {
        let Ok(message) = serde_json::from_str::<Value>(&event.data) else {
            continue;
        };
        if let Some(result) = response_to(&message, id) {
            return result;
        }
    }
    bail!("the stream ended without an answer")
}

/// The response, or an error with its status and the start of its body.
pub(super) fn check(response: Response) -> Result<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let body: String = response
        .text()
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect();
    bail!("the server answered {status}: {body}")
}

/// The configured headers; a name or value HTTP can't carry is an error naming it.
pub(super) fn header_map(headers: &[EnvVar]) -> Result<HeaderMap> {
    let mut map = HeaderMap::new();
    for header in headers.iter().filter(|h| !h.key.trim().is_empty()) {
        let name = HeaderName::from_bytes(header.key.trim().as_bytes())
            .with_context(|| format!("`{}` is not a valid header name", header.key))?;
        let value = HeaderValue::from_str(header.value.trim())
            .with_context(|| format!("the `{}` header's value is not valid", header.key))?;
        map.insert(name, value);
    }
    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(key: &str, value: &str) -> EnvVar {
        EnvVar {
            key: key.into(),
            value: value.into(),
        }
    }

    #[test]
    fn headers_are_checked_and_blank_rows_skipped() {
        let map = header_map(&[header("Authorization", "Bearer x"), header(" ", "")]).unwrap();
        assert_eq!(map.len(), 1);
        assert_eq!(map["authorization"], "Bearer x");
        assert!(header_map(&[header("bad name", "x")]).is_err());
    }

    #[test]
    fn a_server_without_a_url_is_refused() {
        let config = McpServerConfig::default();
        assert!(Http::new(&config).is_err());
    }
}
