//! When a reply ends without tool calls, a separate request checks whether the request was
//! really carried out; if not, the model is told what is missing and keeps going.

use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::llm::{LlmClient, Message};
use crate::plan;

/// Times per reply or step the model is sent back to work.
pub const MAX_ROUNDS: usize = 3;
/// The end of the transcript the checker sees; the latest work matters most.
const MAX_TRANSCRIPT: usize = 30_000;
static ENABLED: AtomicBool = AtomicBool::new(true);

pub fn configure(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

/// Whether a reply that ended without tool calls should be checked: always when it is on,
/// except when the reply ends with a question for the user, who has to answer first.
pub fn needs_check(reply: &str) -> bool {
    ENABLED.load(Ordering::Relaxed) && !reply.trim_end().ends_with('?')
}

#[derive(Deserialize)]
pub struct Verdict {
    pub done: bool,
    #[serde(default)]
    pub missing: String,
}

pub fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "done": { "type": "boolean" },
            "missing": { "type": "string" }
        },
        "required": ["done", "missing"],
        "additionalProperties": false
    })
}

const SYSTEM: &str = "You check whether an assistant finished what it was asked to do. Read \
the request and the transcript of its work, and judge only from what the transcript shows was \
actually done, not from what the assistant claims or promised.\n\
Answer done: true when the request was fully carried out, or when nothing more can be done \
without the user: the assistant asked the user a question it needs answered, the user denied a \
change or rejected a plan, or the assistant explained why it cannot be done.\n\
Answer done: false when part of the request is still undone, the assistant said it would do \
something next but stopped, or work it started was left broken (for example failing checks it \
did not fix). Then list in `missing`, in one or two sentences, exactly what is still to do.\n\
Reply with JSON only: {\"done\":true,\"missing\":\"\"}";

pub fn messages(request: &str, transcript: &str) -> Vec<Message> {
    let user = format!(
        "Request:\n{}\n\nTranscript:\n{}",
        request.trim(),
        tail(transcript)
    );
    vec![Message::system(SYSTEM), Message::user(&user)]
}

pub fn parse(raw: &str) -> Result<Verdict> {
    let mut verdict: Verdict =
        serde_json::from_str(plan::extract_json(raw)?).context("check reply is not valid JSON")?;
    verdict.missing = verdict.missing.trim().to_string();
    Ok(verdict)
}

pub fn check(
    llm: &LlmClient,
    force_json: bool,
    request: &str,
    transcript: &str,
) -> Result<Verdict> {
    let messages = messages(request, transcript);
    let reply = if force_json {
        llm.chat_structured(&messages, "done_check", &schema())?
    } else {
        llm.chat(&messages, &[])?
    };
    parse(&reply.content)
}

const NUDGE_START: &str = "You stopped before the request was finished.";

/// For the checks list: a failed check counts as passed, since the work is left as it is.
pub fn passed(verdict: &Result<Verdict>) -> bool {
    verdict.as_ref().map_or(true, |v| v.done)
}

pub fn summary(verdict: &Result<Verdict>) -> String {
    match verdict {
        Ok(v) if v.done => "done".into(),
        Ok(v) => format!("not done: {}", v.missing),
        Err(err) => format!("check failed: {err:#}"),
    }
}

/// The message that sends the model back to work.
pub fn nudge(missing: &str) -> String {
    format!(
        "{NUDGE_START} Still to do: {missing}\nContinue working on it now; only stop when it is \
done or you need the user's answer."
    )
}

pub fn is_nudge(text: &str) -> bool {
    text.starts_with(NUDGE_START)
}

pub fn notice(missing: &str, round: usize) -> String {
    format!("Not done yet ({round}/{MAX_ROUNDS}): {missing} Continuing.")
}

fn tail(text: &str) -> &str {
    let mut start = text.len().saturating_sub(MAX_TRANSCRIPT);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_verdict_and_trims_what_is_missing() {
        let verdict = parse(r#"{"done":false,"missing":" run the tests "}"#).unwrap();
        assert!(!verdict.done);
        assert_eq!(verdict.missing, "run the tests");
        assert!(parse(r#"{"done":true}"#).unwrap().done);
        assert!(parse("not json").is_err());
    }

    #[test]
    fn every_reply_is_checked_except_a_question_for_the_user() {
        configure(true);
        assert!(needs_check(""));
        assert!(needs_check("  Done.  "));
        assert!(needs_check(
            "I fixed the parser and all 12 tests pass now; the bug was an off-by-one."
        ));
        assert!(!needs_check("Should I also update the docs?  "));
    }

    #[test]
    fn the_checker_sees_the_request_and_the_end_of_long_work() {
        let long = "x".repeat(MAX_TRANSCRIPT) + "the end";
        let messages = messages("fix the bug", &long);
        assert!(messages[1].content.starts_with("Request:\nfix the bug"));
        assert!(messages[1].content.ends_with("the end"));
        assert!(messages[1].content.len() < MAX_TRANSCRIPT + 100);
    }
}
