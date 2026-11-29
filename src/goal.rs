//! The conversation's goal and where it stands. It is set from the first message, rewritten by
//! the model after each turn, never summarized, and added to the system prompt of every request.

use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::llm::{LlmClient, Message};
use crate::plan;

const MAX_FIRST: usize = 1000;
const MAX_REPLY: usize = 6000;
const FIRST_STATUS: &str = "Just started.";

const SYSTEM: &str = "You keep track of what the user wants from a conversation with an \
assistant. Given the current goal, the user's latest message and the assistant's latest reply, \
rewrite the goal so it covers everything the user asked for so far that still matters (merge \
new requests in, drop what the user abandoned), and write a short status: what is done, what \
is left, and anything blocking.\n\
Record only facts, never opinions. The goal holds only what the user asked for, in the user's \
own words where you can: no judgments of the request (good, risky, unclear, ambitious), no \
advice, no suggestions or approaches the user did not ask for, and nothing the assistant \
proposed unless the user agreed to it. The status holds only what the reply shows was done or \
not done: no praise, no criticism of the work, no guesses about quality and no recommendations. \
Keep each under 120 words. Reply with JSON only: {\"goal\":\"...\",\"status\":\"...\"}";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goal {
    pub text: String,
    pub status: String,
}

/// Shared between the UI, which may edit it, and the worker, which updates it.
pub type Shared = Arc<Mutex<Option<Goal>>>;

impl Goal {
    /// The goal set from the conversation's first message.
    pub fn first(message: &str) -> Self {
        Self {
            text: clip(message.trim(), MAX_FIRST),
            status: FIRST_STATUS.into(),
        }
    }
}

/// The goal as told to the model in the system prompt.
pub fn note(goal: &Goal) -> String {
    format!(
        "The user's goal for this conversation:\n{}\nStatus: {}",
        goal.text, goal.status
    )
}

/// True while the goal is still the untouched first message, so sending it adds nothing.
pub fn repeats_message(goal: &Goal, message: &str) -> bool {
    *goal == Goal::first(message)
}

pub fn read(shared: &Shared) -> Option<Goal> {
    shared.lock().ok().and_then(|goal| goal.clone())
}

pub fn write(shared: &Shared, goal: Option<Goal>) {
    if let Ok(mut current) = shared.lock() {
        *current = goal;
    }
}

/// Asks the model to rewrite `goal` after a turn with `request` and `reply`.
pub fn update(
    llm: &LlmClient,
    force_json: bool,
    goal: &Goal,
    (request, reply): (&str, &str),
) -> Result<Goal> {
    let messages = messages(goal, request, reply);
    let reply = if force_json {
        llm.chat_structured(&messages, "goal", &schema())?
    } else {
        llm.chat(&messages, &[])?
    };
    parse(&reply.content)
}

fn messages(goal: &Goal, request: &str, reply: &str) -> Vec<Message> {
    let user = format!(
        "Current goal:\n{}\nCurrent status: {}\n\nUser's latest message:\n{}\n\nAssistant's \
latest reply:\n{}",
        goal.text,
        goal.status,
        request.trim(),
        clip(reply.trim(), MAX_REPLY)
    );
    vec![Message::system(SYSTEM), Message::user(&user)]
}

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "goal": { "type": "string" },
            "status": { "type": "string" }
        },
        "required": ["goal", "status"],
        "additionalProperties": false
    })
}

#[derive(Deserialize)]
struct Reply {
    goal: String,
    status: String,
}

fn parse(raw: &str) -> Result<Goal> {
    let reply: Reply =
        serde_json::from_str(plan::extract_json(raw)?).context("goal reply is not valid JSON")?;
    let text = reply.goal.trim().to_string();
    anyhow::ensure!(!text.is_empty(), "the goal came back empty");
    Ok(Goal {
        text,
        status: reply.status.trim().to_string(),
    })
}

fn clip(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goal() -> Goal {
        Goal {
            text: "build a parser".into(),
            status: "lexer done".into(),
        }
    }

    #[test]
    fn the_note_holds_the_goal_and_status() {
        assert!(note(&goal()).ends_with("build a parser\nStatus: lexer done"));
    }

    #[test]
    fn the_first_goal_is_the_first_message() {
        let first = Goal::first("  fix the login bug \n");
        assert_eq!(first.text, "fix the login bug");
        assert_eq!(first.status, FIRST_STATUS);
        assert!(Goal::first(&"x".repeat(5000)).text.len() < 1100);
    }

    /// The untouched first goal only repeated the first message in every request.
    #[test]
    fn the_untouched_first_goal_repeats_the_first_message() {
        assert!(repeats_message(&Goal::first(" fix it "), "fix it"));
        assert!(!repeats_message(&goal(), "build a parser"));
        let edited = Goal {
            text: "fix it fast".into(),
            ..Goal::first("fix it")
        };
        assert!(!repeats_message(&edited, "fix it"));
    }

    #[test]
    fn replies_are_parsed_and_an_empty_goal_is_refused() {
        let parsed = parse("{\"goal\":\" a \",\"status\":\" b \"}").unwrap();
        assert_eq!(parsed.text, "a");
        assert_eq!(parsed.status, "b");
        assert!(parse("{\"goal\":\"\",\"status\":\"b\"}").is_err());
    }

    #[test]
    fn the_shared_goal_reads_back_what_was_written() {
        let shared = Shared::default();
        assert_eq!(read(&shared), None);
        write(&shared, Some(goal()));
        assert_eq!(read(&shared), Some(goal()));
    }
}
