//! How much the model reasons before answering. Read on every request, so a change in the
//! header applies to running chats and agent runs right away.

use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Thinking {
    /// Sends nothing; the server decides.
    #[default]
    Auto,
    Off,
    Low,
    Medium,
    High,
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

impl Thinking {
    pub const ALL: [Thinking; 5] = [
        Thinking::Auto,
        Thinking::Off,
        Thinking::Low,
        Thinking::Medium,
        Thinking::High,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Thinking::Auto => "auto",
            Thinking::Off => "off",
            Thinking::Low => "low",
            Thinking::Medium => "medium",
            Thinking::High => "high",
        }
    }

    pub fn current() -> Self {
        let index = CURRENT.load(Ordering::Relaxed) as usize;
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    pub fn make_current(self) {
        CURRENT.store(self as u8, Ordering::Relaxed);
    }

    /// `enable_thinking` for chat templates (llama.cpp, vLLM) and `reasoning_effort` for levels.
    pub fn apply(self, body: &mut Value) {
        let effort = match self {
            Thinking::Auto => return,
            Thinking::Off => None,
            Thinking::Low => Some("low"),
            Thinking::Medium => Some("medium"),
            Thinking::High => Some("high"),
        };
        body["chat_template_kwargs"] = json!({ "enable_thinking": effort.is_some() });
        if let Some(effort) = effort {
            body["reasoning_effort"] = json!(effort);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body_for(thinking: Thinking) -> Value {
        let mut body = json!({ "model": "m" });
        thinking.apply(&mut body);
        body
    }

    #[test]
    fn auto_sends_nothing() {
        assert_eq!(body_for(Thinking::Auto), json!({ "model": "m" }));
    }

    #[test]
    fn off_disables_thinking_without_an_effort() {
        let body = body_for(Thinking::Off);
        assert_eq!(
            body["chat_template_kwargs"]["enable_thinking"],
            json!(false)
        );
        assert!(body.get("reasoning_effort").is_none());
    }

    #[test]
    fn levels_enable_thinking_with_their_effort() {
        let body = body_for(Thinking::High);
        assert_eq!(body["chat_template_kwargs"]["enable_thinking"], json!(true));
        assert_eq!(body["reasoning_effort"], json!("high"));
    }
}
