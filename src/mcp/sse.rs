//! A remote MCP server over the older HTTP + server-sent events transport: a GET stream names
//! the URL to POST messages to, and the answers come back on that stream.

use std::io::BufReader;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::blocking::{Client, Response};
use reqwest::header::{HeaderMap, ACCEPT};
use reqwest::Url;
use serde_json::Value;

use super::events::Events;
use super::http::{check, header_map};
use super::{await_response, REQUEST_TIMEOUT};
use crate::config::McpServerConfig;

const ENDPOINT_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

pub struct Sse {
    client: Client,
    /// Where messages are POSTed, as the stream named it.
    endpoint: Url,
    headers: HeaderMap,
    incoming: Receiver<Value>,
}

impl Sse {
    pub fn connect(config: &McpServerConfig) -> Result<Self> {
        let url = Url::parse(config.url.trim()).context("the URL is not valid")?;
        let headers = header_map(&config.headers)?;
        // No overall timeout: the stream stays open for the whole session.
        let client = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(None)
            .build()?;
        let stream = client
            .get(url.clone())
            .headers(headers.clone())
            .header(ACCEPT, "text/event-stream")
            .send()
            .with_context(|| format!("connecting to {url}"))?;
        let (endpoint_tx, endpoint_rx) = mpsc::channel();
        let (tx, incoming) = mpsc::channel();
        read_stream(check(stream)?, endpoint_tx, tx);
        let path = endpoint_rx
            .recv_timeout(ENDPOINT_TIMEOUT)
            .context("the server didn't say where to send messages")?;
        Ok(Self {
            endpoint: url.join(&path).context("the server named a bad endpoint")?,
            client,
            headers,
            incoming,
        })
    }

    pub fn request(&mut self, id: u64, message: &Value) -> Result<Value> {
        self.notify(message)?;
        await_response(&self.incoming, id)
    }

    pub fn notify(&mut self, message: &Value) -> Result<()> {
        let response = self
            .client
            .post(self.endpoint.clone())
            .headers(self.headers.clone())
            .timeout(REQUEST_TIMEOUT)
            .json(message)
            .send()
            .context("sending to the server")?;
        check(response).map(drop)
    }
}

/// Reads the stream in the background: the `endpoint` event goes to `endpoint`, messages to
/// `messages`.
fn read_stream(stream: Response, endpoint: Sender<String>, messages: Sender<Value>) {
    thread::spawn(move || {
        for event in Events::new(BufReader::new(stream)) {
            if event.kind == "endpoint" {
                let _ = endpoint.send(event.data);
                continue;
            }
            let Ok(message) = serde_json::from_str::<Value>(&event.data) else {
                continue;
            };
            if messages.send(message).is_err() {
                break;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bad_url_is_refused_before_connecting() {
        let config = McpServerConfig {
            url: "not a url".into(),
            ..Default::default()
        };
        assert!(Sse::connect(&config).is_err());
    }

    #[test]
    fn the_endpoint_may_be_relative_to_the_stream_url() {
        let url = Url::parse("https://example.com/mcp/sse").unwrap();
        let joined = url.join("/messages?session=1").unwrap();
        assert_eq!(joined.as_str(), "https://example.com/messages?session=1");
    }
}
