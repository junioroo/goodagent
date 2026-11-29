use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::llm::{LlmClient, Message, ServerError};
use crate::plan;

/// Recovery attempts allowed per step before it fails.
pub const MAX_ATTEMPTS: usize = 3;
const MAX_ERROR_BODY: usize = 2000;

pub enum Recovery {
    Retry,
    /// Shrink the conversation history, then retry.
    Compact,
    Split(Vec<String>),
    Fail,
}

impl Recovery {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Retry => "retry",
            Self::Compact => "compact",
            Self::Split(_) => "split",
            Self::Fail => "fail",
        }
    }
}

pub struct Decision {
    pub recovery: Recovery,
    pub reason: String,
}

/// What the model sees about the failed request. Deliberately small, so the decision
/// request still fits when the original failure was a context overflow.
pub struct Situation<'a> {
    pub error: &'a ServerError,
    /// What the failed request was for, e.g. `Step 2: search`.
    pub work: String,
    pub allow_split: bool,
    pub messages: usize,
    pub characters: usize,
    pub compactions: usize,
    pub attempt: usize,
}

#[derive(Deserialize)]
struct Reply {
    action: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    substeps: Vec<String>,
}

pub fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": { "type": "string", "enum": ["retry", "compact", "split", "fail"] },
            "reason": { "type": "string" },
            "substeps": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["action", "reason", "substeps"],
        "additionalProperties": false
    })
}

pub fn messages(situation: &Situation) -> Vec<Message> {
    let split = if situation.allow_split {
        "split: the step is too big for one request; list 2 to 5 smaller sub-steps in `substeps`."
    } else {
        "split is not allowed here."
    };
    let system = format!(
        "An agent's request to the LLM server failed. Choose the next action.\n\
- retry: the error looks temporary (overloaded, timeout, rate limit).\n\
- compact: the conversation is too large (context size exceeded); older history will be shrunk.\n\
- {split}\n\
- fail: nothing will fix it automatically.\n\
Give a one-sentence reason. Reply with JSON only: \
{{\"action\":\"retry|compact|split|fail\",\"reason\":\"...\",\"substeps\":[]}}"
    );
    let s = situation;
    let user = format!(
        "{work}\nHTTP status: {status}\nError body: {body}\n\
Conversation: {messages} messages, about {characters} characters. \
Compactions already done: {compactions}. Attempt {attempt} of {max}.",
        work = s.work,
        status = s.error.status,
        body = truncate(&s.error.body),
        messages = s.messages,
        characters = s.characters,
        compactions = s.compactions,
        attempt = s.attempt,
        max = MAX_ATTEMPTS,
    );
    vec![Message::system(&system), Message::user(&user)]
}

/// Asks the model what to do about the failed request.
pub fn decide(llm: &LlmClient, force_json: bool, situation: &Situation) -> Result<Decision> {
    let messages = messages(situation);
    let reply = if force_json {
        llm.chat_structured(&messages, "recovery", &schema())?
    } else {
        llm.chat(&messages, &[])?
    };
    parse(&reply.content, situation.allow_split)
}

pub fn parse(raw: &str, allow_substeps: bool) -> Result<Decision> {
    let reply: Reply = serde_json::from_str(plan::extract_json(raw)?)
        .context("recovery reply is not valid JSON")?;
    let substeps: Vec<String> = reply
        .substeps
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let recovery = match reply.action.as_str() {
        "retry" => Recovery::Retry,
        "compact" => Recovery::Compact,
        "split" if allow_substeps && !substeps.is_empty() => Recovery::Split(substeps),
        "split" | "fail" => Recovery::Fail,
        other => bail!("unknown recovery action `{other}`"),
    };
    Ok(Decision {
        recovery,
        reason: reply.reason.trim().to_string(),
    })
}

fn truncate(text: &str) -> String {
    text.chars().take(MAX_ERROR_BODY).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_compact_decision() {
        let raw = r#"{"action":"compact","reason":"context exceeded","substeps":[]}"#;
        let decision = parse(raw, true).unwrap();
        assert!(matches!(decision.recovery, Recovery::Compact));
        assert_eq!(decision.reason, "context exceeded");
    }

    #[test]
    fn split_needs_permission_and_substeps() {
        let raw = r#"{"action":"split","reason":"big","substeps":["a","b"]}"#;
        assert!(matches!(parse(raw, true).unwrap().recovery, Recovery::Split(s) if s.len() == 2));
        assert!(matches!(
            parse(raw, false).unwrap().recovery,
            Recovery::Fail
        ));
        let empty = r#"{"action":"split","reason":"big","substeps":[]}"#;
        assert!(matches!(
            parse(empty, true).unwrap().recovery,
            Recovery::Fail
        ));
    }

    #[test]
    fn decision_prompt_carries_the_error_but_not_the_history() {
        let error = ServerError {
            status: 400,
            body: r#"{"error":{"type":"exceed_context_size_error"}}"#.into(),
        };
        let situation = Situation {
            error: &error,
            work: "Step 1: search".into(),
            allow_split: false,
            messages: 40,
            characters: 400_000,
            compactions: 0,
            attempt: 1,
        };
        let user = &messages(&situation)[1].content;
        assert!(user.contains("exceed_context_size_error"));
        assert!(user.starts_with("Step 1: search"));
        assert!(user.contains("400000 characters"));
        assert!(messages(&situation)[0]
            .content
            .contains("split is not allowed"));
    }
}
