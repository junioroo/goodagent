use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::agent::{StepOutcome, StepRequest, Task};
use crate::learn;
use crate::llm::Message;
use crate::plan;

const MAX_TOOL_OUTPUT: usize = 1500;

#[derive(Deserialize)]
struct Review {
    verdict: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    substeps: Vec<String>,
    #[serde(default)]
    learnings: Vec<String>,
}

pub struct ReviewResult {
    pub outcome: StepOutcome,
    /// Reusable facts worth keeping in memory.
    pub learnings: Vec<String>,
}

/// JSON schema of the reviewer reply, used to force structured output.
pub fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "verdict": { "type": "string", "enum": ["done", "failed", "needs_substeps"] },
            "reason": { "type": "string" },
            "substeps": { "type": "array", "items": { "type": "string" } },
            "learnings": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["verdict", "reason", "substeps", "learnings"],
        "additionalProperties": false
    })
}

pub fn messages(task: &Task, request: &StepRequest, transcript: &str, known: &str) -> Vec<Message> {
    let substeps = if request.allow_substeps {
        "needs_substeps: the step is too big or only partly done, and 2 to 5 smaller concrete \
sub-steps would finish the remaining work. List them in `substeps`."
    } else {
        "Sub-steps are not allowed for this step, so never answer needs_substeps."
    };
    let system = format!(
        "You review one step of an agent's plan. Judge only whether this step was achieved, based \
on the transcript of the agent's work.\n- done: the step was achieved.\n- failed: the step could \
not be achieved.\n- {substeps}\nGive a one-sentence reason.\n{rules}\nReply with JSON only: {{\"verdict\":\"done|failed|needs_substeps\",\
\"reason\":\"...\",\"substeps\":[],\"learnings\":[]}}",
        rules = learn::rules(false)
    );
    let user = format!(
        "Goal: {goal}\n\nPlan:\n{overview}\n\nStep under review: {label}. {text}\n\nKnown learnings:\n{known}\n\nTranscript:\n{transcript}",
        goal = task.goal.trim(),
        overview = request.overview,
        label = request.label,
        text = request.text,
    );
    vec![Message::system(&system), Message::user(&user)]
}

/// The agent's work on one step as plain text: replies, tool calls and (truncated) results.
pub fn transcript(messages: &[Message]) -> String {
    let mut lines = Vec::new();
    for message in messages {
        match message.role.as_str() {
            "assistant" => {
                if !message.content.trim().is_empty() {
                    lines.push(format!("assistant: {}", message.content.trim()));
                }
                for call in &message.tool_calls {
                    let f = &call.function;
                    lines.push(format!("tool call: {}({})", f.name, f.arguments));
                }
            }
            "tool" => lines.push(format!("tool result: {}", truncate(&message.content))),
            _ => {}
        }
    }
    lines.join("\n")
}

pub fn parse(raw: &str, allow_substeps: bool) -> Result<ReviewResult> {
    let review: Review =
        serde_json::from_str(plan::extract_json(raw)?).context("review reply is not valid JSON")?;
    let reason = review.reason.trim().to_string();
    let outcome = match review.verdict.as_str() {
        "done" => StepOutcome::Done(reason),
        "failed" => StepOutcome::Failed(reason),
        "needs_substeps" => split(reason, review.substeps, allow_substeps),
        other => bail!("unknown review verdict `{other}`"),
    };
    let learnings = learn::tidy(review.learnings);
    Ok(ReviewResult { outcome, learnings })
}

fn split(reason: String, substeps: Vec<String>, allowed: bool) -> StepOutcome {
    let substeps: Vec<String> = substeps
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if !allowed {
        return StepOutcome::Failed(format!("needs to be broken down further: {reason}"));
    }
    if substeps.is_empty() {
        return StepOutcome::Failed(format!(
            "reviewer asked for sub-steps but listed none: {reason}"
        ));
    }
    StepOutcome::Split { reason, substeps }
}

fn truncate(text: &str) -> String {
    if text.chars().count() <= MAX_TOOL_OUTPUT {
        return text.to_string();
    }
    let head: String = text.chars().take(MAX_TOOL_OUTPUT).collect();
    format!("{head}... (truncated)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_substeps_becomes_a_split() {
        let raw = r#"{"verdict":"needs_substeps","reason":"too big","substeps":["a"," ","b"]}"#;
        let outcome = parse(raw, true).unwrap().outcome;
        assert!(matches!(outcome, StepOutcome::Split { substeps, .. } if substeps == ["a", "b"]));
    }

    #[test]
    fn substeps_of_substeps_count_as_failed() {
        let raw = r#"{"verdict":"needs_substeps","reason":"too big","substeps":["a"]}"#;
        assert!(matches!(
            parse(raw, false).unwrap().outcome,
            StepOutcome::Failed(_)
        ));
    }

    #[test]
    fn done_and_failed_keep_the_reason() {
        let done = parse(r#"{"verdict":"done","reason":"ok","substeps":[]}"#, true)
            .unwrap()
            .outcome;
        assert!(matches!(done, StepOutcome::Done(r) if r == "ok"));
        let failed = parse(r#"{"verdict":"failed","reason":"no","substeps":[]}"#, true)
            .unwrap()
            .outcome;
        assert!(matches!(failed, StepOutcome::Failed(r) if r == "no"));
    }

    #[test]
    fn learnings_are_trimmed_and_blank_ones_dropped() {
        let raw = r#"{"verdict":"done","reason":"ok","substeps":[],"learnings":[" Site X needs login ",""]}"#;
        assert_eq!(parse(raw, true).unwrap().learnings, ["Site X needs login"]);
    }
}
