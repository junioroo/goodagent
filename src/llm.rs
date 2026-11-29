use std::fmt;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use reqwest::blocking::{Client, RequestBuilder, Response};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};

use crate::config::ProviderSettings;
use crate::prefill;
use crate::thinking::Thinking;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub content: String,
    #[serde(
        default,
        deserialize_with = "null_as_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolCall {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "type", default = "function_kind")]
    pub kind: String,
    pub function: FunctionCall,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    #[serde(default)]
    pub arguments: String,
}

impl Message {
    pub fn system(content: &str) -> Self {
        Self::plain("system", content)
    }

    pub fn user(content: &str) -> Self {
        Self::plain("user", content)
    }

    pub fn assistant(content: &str) -> Self {
        Self::plain("assistant", content)
    }

    pub fn tool(call_id: &str, content: String) -> Self {
        Self {
            tool_call_id: Some(call_id.to_string()),
            ..Self::plain("tool", &content)
        }
    }

    fn plain(role: &str, content: &str) -> Self {
        Self {
            role: role.to_string(),
            content: content.to_string(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        }
    }
}

pub struct LlmClient {
    http: Client,
    settings: ProviderSettings,
    /// Tokens the server counted for the last request and its reply; 0 when it sent none.
    last_tokens: AtomicUsize,
}

impl LlmClient {
    pub fn new(settings: &ProviderSettings) -> Result<Self> {
        if settings.model.trim().is_empty() {
            bail!("No model selected. Pick one in Settings.");
        }
        Ok(Self {
            http: http_client()?,
            settings: settings.clone(),
            last_tokens: AtomicUsize::new(0),
        })
    }

    pub fn chat(&self, messages: &[Message], tools: &[Value]) -> Result<Message> {
        self.complete(self.completion_body(messages, tools, false, None))
    }

    /// Asks the server to constrain the reply to `schema` (OpenAI `json_schema` response format).
    pub fn chat_structured(
        &self,
        messages: &[Message],
        name: &str,
        schema: &Value,
    ) -> Result<Message> {
        self.complete(self.completion_body(messages, &[], false, Some((name, schema))))
    }

    /// The server's token count for the last request and its reply, when it sent one.
    pub fn last_tokens(&self) -> Option<usize> {
        Some(self.last_tokens.load(Ordering::Relaxed)).filter(|&t| t > 0)
    }

    fn record_usage(&self, response: &Value) {
        if let Some(tokens) = usage_tokens(response) {
            self.last_tokens.store(tokens, Ordering::Relaxed);
        }
    }

    fn complete(&self, body: Value) -> Result<Message> {
        self.last_tokens.store(0, Ordering::Relaxed);
        let response = send_json(self.post(&body))?;
        self.record_usage(&response);
        let message = response
            .pointer("/choices/0/message")
            .cloned()
            .ok_or_else(|| anyhow!("response has no choices: {response}"))?;
        serde_json::from_value(message).context("parsing assistant message")
    }

    /// Streams the reply over SSE, calling `on_delta` for each text or thinking chunk.
    /// Returning `false` from `on_delta` stops reading and keeps the partial reply.
    pub fn chat_stream(
        &self,
        messages: &[Message],
        tools: &[Value],
        mut on_delta: impl FnMut(StreamDelta) -> bool,
    ) -> Result<Message> {
        self.last_tokens.store(0, Ordering::Relaxed);
        let mut body = self.completion_body(messages, tools, true, None);
        let mut reply = StreamedReply::default();
        if let Some(text) = prefill::active() {
            prefill::apply(&mut body, &text);
            reply.content = text.clone();
            on_delta(StreamDelta::Text(text));
        }
        let response = send(self.post(&body))?;
        for line in BufReader::new(response).lines() {
            let line = line.context("reading LLM stream")?;
            let Some(data) = line.strip_prefix("data:").map(str::trim) else {
                continue;
            };
            if data == "[DONE]" {
                break;
            }
            let chunk: Value =
                serde_json::from_str(data).context("LLM stream chunk is not JSON")?;
            if let Some(error) = chunk.get("error") {
                bail!("LLM server error: {error}");
            }
            self.record_usage(&chunk);
            let keep_going = reply.apply(&chunk).into_iter().all(&mut on_delta);
            if !keep_going {
                break;
            }
        }
        Ok(reply.into_message())
    }

    fn completion_body(
        &self,
        messages: &[Message],
        tools: &[Value],
        stream: bool,
        schema: Option<(&str, &Value)>,
    ) -> Value {
        let mut body = json!({
            "model": self.settings.model,
            "messages": sendable(messages),
            "temperature": self.settings.temperature,
            "stream": stream,
        });
        if stream {
            body["stream_options"] = json!({ "include_usage": true });
        }
        if !tools.is_empty() {
            body["tools"] = json!(tools);
        }
        if let Some((name, schema)) = schema {
            body["response_format"] = json!({
                "type": "json_schema",
                "json_schema": { "name": name, "strict": true, "schema": schema },
            });
        }
        Thinking::current().apply(&mut body);
        body
    }

    fn post(&self, body: &Value) -> RequestBuilder {
        let request = self.http.post(endpoint(&self.settings, "chat/completions"));
        authorize(request, &self.settings).json(body)
    }
}

/// How long connecting to the LLM server may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// Some local servers omit tool call ids; the follow-up tool messages need one.
/// Stands in for tool arguments that were cut off mid-stream.
const CUT_OFF_ARGUMENTS: &str = r#"{"error":"arguments were cut off"}"#;

/// The messages with cut-off tool arguments replaced: servers such as llama-server parse the
/// arguments of earlier calls and reject the whole request when one is not valid JSON.
fn sendable(messages: &[Message]) -> Vec<Message> {
    let mut messages = messages.to_vec();
    let calls = messages.iter_mut().flat_map(|m| m.tool_calls.iter_mut());
    for call in calls {
        let arguments = call.function.arguments.trim();
        if !arguments.is_empty() && serde_json::from_str::<Value>(arguments).is_err() {
            call.function.arguments = CUT_OFF_ARGUMENTS.to_string();
        }
    }
    messages
}

/// `usage.total_tokens`, or prompt plus completion tokens.
fn usage_tokens(response: &Value) -> Option<usize> {
    let usage = response.get("usage")?;
    let count = |key: &str| usage[key].as_u64().map(|n| n as usize);
    count("total_tokens")
        .or_else(|| Some(count("prompt_tokens")? + count("completion_tokens").unwrap_or(0)))
}

pub fn ensure_call_ids(calls: &mut [ToolCall], salt: usize) {
    for (i, call) in calls.iter_mut().enumerate() {
        if call.id.is_empty() {
            call.id = format!("call_{salt}_{i}");
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum StreamDelta {
    Text(String),
    /// Reasoning text; shown to the user but never sent back to the model.
    Thinking(String),
}

/// Rebuilds an assistant message from streamed `delta` chunks.
#[derive(Default)]
struct StreamedReply {
    content: String,
    tool_calls: Vec<ToolCall>,
}

impl StreamedReply {
    /// Applies one chunk and returns the new thinking and content text in it.
    fn apply(&mut self, chunk: &Value) -> Vec<StreamDelta> {
        let Some(delta) = chunk.pointer("/choices/0/delta") else {
            return Vec::new();
        };
        for call in delta["tool_calls"].as_array().into_iter().flatten() {
            self.apply_tool_call(call);
        }
        let mut deltas = Vec::new();
        if let Some(thinking) =
            non_empty(&delta["reasoning_content"]).or(non_empty(&delta["reasoning"]))
        {
            deltas.push(StreamDelta::Thinking(thinking.to_string()));
        }
        if let Some(text) = non_empty(&delta["content"]) {
            self.content.push_str(text);
            deltas.push(StreamDelta::Text(text.to_string()));
        }
        deltas
    }

    fn apply_tool_call(&mut self, delta: &Value) {
        let index = delta["index"].as_u64().map_or(0, |i| i as usize);
        while self.tool_calls.len() <= index {
            self.tool_calls.push(ToolCall::empty());
        }
        let call = &mut self.tool_calls[index];
        if let Some(id) = delta["id"].as_str() {
            call.id = id.to_string();
        }
        if let Some(name) = delta.pointer("/function/name").and_then(Value::as_str) {
            call.function.name.push_str(name);
        }
        match delta.pointer("/function/arguments") {
            Some(Value::String(args)) => call.function.arguments.push_str(args),
            Some(Value::Null) | None => {}
            Some(args) => call.function.arguments.push_str(&args.to_string()),
        }
    }

    fn into_message(self) -> Message {
        Message {
            role: "assistant".to_string(),
            content: self.content,
            tool_calls: self.tool_calls,
            tool_call_id: None,
        }
    }
}

impl ToolCall {
    fn empty() -> Self {
        Self {
            id: String::new(),
            kind: function_kind(),
            function: FunctionCall {
                name: String::new(),
                arguments: String::new(),
            },
        }
    }
}

pub fn list_models(settings: &ProviderSettings) -> Result<Vec<String>> {
    let request = http_client()?.get(endpoint(settings, "models"));
    let response = send_json(authorize(request, settings))?;
    let models = response["data"]
        .as_array()
        .ok_or_else(|| anyhow!("unexpected /models response: {response}"))?
        .iter()
        .filter_map(|m| m["id"].as_str().map(str::to_string))
        .collect();
    Ok(models)
}

/// Replies may stream for as long as they take (stop ends them); only connecting gives up, so a
/// server that is down fails fast. The blocking client's default 30 s total limit is turned off.
fn http_client() -> Result<Client> {
    Client::builder()
        .timeout(None)
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
        .context("building HTTP client")
}

/// Accepts either the API root (`.../v1`) or a full endpoint URL pasted from server docs.
fn endpoint(settings: &ProviderSettings, path: &str) -> String {
    let base = settings.base_url.trim().trim_end_matches('/');
    let base = ["/chat/completions", "/models"]
        .iter()
        .find_map(|suffix| base.strip_suffix(suffix))
        .unwrap_or(base);
    format!("{base}/{path}")
}

fn authorize(request: RequestBuilder, settings: &ProviderSettings) -> RequestBuilder {
    if settings.api_key.is_empty() {
        request
    } else {
        request.bearer_auth(&settings.api_key)
    }
}

/// An HTTP error status from the LLM server, kept typed so callers can react to it.
#[derive(Debug)]
pub struct ServerError {
    pub status: u16,
    pub body: String,
}

impl fmt::Display for ServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LLM server returned {}: {}", self.status, self.body)
    }
}

impl std::error::Error for ServerError {}

fn send(request: RequestBuilder) -> Result<Response> {
    let response = request.send().context("request to LLM server failed")?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().unwrap_or_default();
        return Err(ServerError {
            status: status.as_u16(),
            body,
        }
        .into());
    }
    Ok(response)
}

fn send_json(request: RequestBuilder) -> Result<Value> {
    let text = send(request)?.text().context("reading LLM response")?;
    serde_json::from_str(&text).context("LLM response is not JSON")
}

fn non_empty(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.is_empty())
}

fn function_kind() -> String {
    "function".to_string()
}

/// Local servers often send `null` for empty fields; treat it as the default value.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(base_url: &str) -> ProviderSettings {
        ProviderSettings {
            base_url: base_url.to_string(),
            ..Default::default()
        }
    }

    fn call_with(arguments: &str) -> Message {
        let mut call = ToolCall::empty();
        call.function.name = "write_file".into();
        call.function.arguments = arguments.into();
        Message {
            tool_calls: vec![call],
            ..Message::assistant("")
        }
    }

    #[test]
    fn cut_off_tool_arguments_are_not_sent_back() {
        let broken = call_with(r#"{"path":"a.py","content":"import math\n"#);
        let fine = call_with(r#"{"path":"b.py","content":"x"}"#);
        let sent = sendable(&[broken, fine.clone()]);
        let arguments = &sent[0].tool_calls[0].function.arguments;
        assert!(
            serde_json::from_str::<Value>(arguments).is_ok(),
            "{arguments}"
        );
        assert_eq!(
            sent[1].tool_calls[0].function.arguments,
            fine.tool_calls[0].function.arguments
        );
    }

    #[test]
    fn endpoint_accepts_full_chat_completions_url() {
        let s = settings("http://127.0.0.1:8888/v1/chat/completions");
        assert_eq!(
            endpoint(&s, "chat/completions"),
            "http://127.0.0.1:8888/v1/chat/completions"
        );
        assert_eq!(endpoint(&s, "models"), "http://127.0.0.1:8888/v1/models");
    }

    #[test]
    fn streamed_reply_merges_content_and_tool_call_chunks() {
        let chunks = [
            json!({"choices":[{"delta":{"content":"Hel"}}]}),
            json!({"choices":[{"delta":{"content":"lo"}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"fs__read","arguments":"{\"pa"}}]}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"th\":1}"}}]}}]}),
        ];
        let mut reply = StreamedReply::default();
        let deltas: Vec<_> = chunks.iter().flat_map(|c| reply.apply(c)).collect();
        let message = reply.into_message();
        assert_eq!(
            deltas,
            vec![
                StreamDelta::Text("Hel".into()),
                StreamDelta::Text("lo".into())
            ]
        );
        assert_eq!(message.content, "Hello");
        assert_eq!(message.tool_calls[0].id, "c1");
        assert_eq!(message.tool_calls[0].function.name, "fs__read");
        assert_eq!(message.tool_calls[0].function.arguments, "{\"path\":1}");
    }

    #[test]
    fn streamed_reply_reports_thinking_separately_from_content() {
        let chunks = [
            json!({"choices":[{"delta":{"content":"","reasoning_content":"The user"}}]}),
            json!({"choices":[{"delta":{"reasoning":" wants hi"}}]}),
            json!({"choices":[{"delta":{"content":"Hi!"}}]}),
        ];
        let mut reply = StreamedReply::default();
        let deltas: Vec<_> = chunks.iter().flat_map(|c| reply.apply(c)).collect();
        assert_eq!(
            deltas,
            vec![
                StreamDelta::Thinking("The user".into()),
                StreamDelta::Thinking(" wants hi".into()),
                StreamDelta::Text("Hi!".into()),
            ]
        );
        assert_eq!(reply.into_message().content, "Hi!");
    }

    #[test]
    fn structured_request_sends_strict_json_schema() {
        let client = LlmClient::new(&ProviderSettings {
            model: "m".into(),
            ..Default::default()
        })
        .unwrap();
        let schema = json!({"type": "object"});
        let body = client.completion_body(&[], &[], false, Some(("plan", &schema)));
        assert_eq!(body["response_format"]["type"], "json_schema");
        assert_eq!(body["response_format"]["json_schema"]["name"], "plan");
        assert_eq!(body["response_format"]["json_schema"]["strict"], true);
        assert_eq!(body["response_format"]["json_schema"]["schema"], schema);
        let plain = client.completion_body(&[], &[], false, None);
        assert!(plain.get("response_format").is_none());
    }

    #[test]
    fn usage_is_read_from_the_total_or_its_parts() {
        let total =
            json!({"usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}});
        assert_eq!(usage_tokens(&total), Some(15));
        let parts = json!({"usage": {"prompt_tokens": 10, "completion_tokens": 5}});
        assert_eq!(usage_tokens(&parts), Some(15));
        assert_eq!(usage_tokens(&json!({"usage": null})), None);
        assert_eq!(usage_tokens(&json!({"choices": []})), None);
    }

    #[test]
    fn streamed_requests_ask_for_usage() {
        let client = LlmClient::new(&ProviderSettings {
            model: "m".into(),
            ..Default::default()
        })
        .unwrap();
        let body = client.completion_body(&[], &[], true, None);
        assert_eq!(body["stream_options"]["include_usage"], true);
        assert!(client
            .completion_body(&[], &[], false, None)
            .get("stream_options")
            .is_none());
    }

    #[test]
    fn endpoint_joins_plain_base_url() {
        let s = settings("http://127.0.0.1:8888/v1/");
        assert_eq!(endpoint(&s, "models"), "http://127.0.0.1:8888/v1/models");
    }
}
