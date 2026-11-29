//! Starts every streamed reply (chat, code and step chat replies, agent steps) with the text
//! set in settings: the request ends with an assistant message holding it, which the server
//! continues. Checks, summaries and goal updates are not streamed and never get it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value};

pub const DEFAULT_TEXT: &str = "Sure! Here are the steps:\n\n1.";

static ENABLED: AtomicBool = AtomicBool::new(false);
static TEXT: Mutex<String> = Mutex::new(String::new());

/// Read on every request, so a change applies to running work.
pub fn configure(enabled: bool, text: &str) {
    ENABLED.store(enabled, Ordering::Relaxed);
    if let Ok(mut current) = TEXT.lock() {
        if *current != text {
            *current = text.to_string();
        }
    }
}

/// The prefill text while the switch is on and the text isn't blank.
pub fn active() -> Option<String> {
    if !ENABLED.load(Ordering::Relaxed) {
        return None;
    }
    let text = TEXT.lock().ok()?.clone();
    usable(text)
}

fn usable(text: String) -> Option<String> {
    (!text.trim().is_empty()).then_some(text)
}

/// Ends the request body's messages with `text` as the start of the reply. llama.cpp continues
/// a trailing assistant message on its own; vLLM needs the two flags, others ignore them.
pub fn apply(body: &mut Value, text: &str) {
    if let Some(messages) = body["messages"].as_array_mut() {
        messages.push(json!({ "role": "assistant", "content": text }));
    }
    body["continue_final_message"] = json!(true);
    body["add_generation_prompt"] = json!(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_ends_with_the_prefill_and_asks_to_continue_it() {
        let mut body = json!({ "messages": [{ "role": "user", "content": "hi" }] });
        apply(&mut body, DEFAULT_TEXT);
        let last = &body["messages"][1];
        assert_eq!(last["role"], "assistant");
        assert_eq!(last["content"], "Sure! Here are the steps:\n\n1.");
        assert_eq!(body["continue_final_message"], true);
        assert_eq!(body["add_generation_prompt"], false);
    }

    #[test]
    fn blank_text_means_no_prefill() {
        assert_eq!(usable(" \n".into()), None);
        assert_eq!(usable("Step 1:".into()).as_deref(), Some("Step 1:"));
    }
}
