use anyhow::{bail, Result};
use serde_json::{json, Value};

use crate::plan::heading;

pub const PROPOSE_PLAN: &str = "propose_plan";
pub const STEP_DONE: &str = "step_done";

/// Added to the user's message while plan-first is on.
pub const PLAN_FIRST_NOTE: &str = "\n\n[Plan first: read and search the code you need first, \
then call propose_plan and wait for approval before changing files or running commands. The plan \
must be concrete enough to carry out without exploring again. Give it a short title and a \
description of 2 to 4 sentences: what will be built, the approach, and the instructions that apply \
to every step (conventions to follow, what not to touch). Each step is one action and says:\n\
- Files: the exact paths, and the functions or types it touches, as you found them while reading.\n\
- Change: what exactly to add, change or remove, not \"improve\" or \"refactor\".\n\
- Verify: the command or test that shows the step works (build, test name).\n\
- Done when: what must be true to call it finished, and what it must not touch.\n\
Only include what the user asked for. If the request is unclear or could be read more than one \
way, do not propose a plan yet: ask your questions, end your reply, and propose the plan after \
the answers. Questions that need no changes can be answered directly.]";

pub const NOT_APPROVED: &str = "Not allowed yet: plan-first is on. Call propose_plan and wait \
for the user's approval before changing files or running commands.";

/// A plan as the model proposed it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Proposal {
    pub title: String,
    /// The approach and the instructions that apply to every step.
    pub description: String,
    pub steps: Vec<String>,
}

/// The approved plan and which steps are done; sent with every request, so a summary of the
/// messages that proposed it cannot lose it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pinned {
    pub title: String,
    pub description: String,
    pub steps: Vec<String>,
    pub done: Vec<bool>,
}

impl Pinned {
    pub fn new(plan: Proposal) -> Self {
        Self {
            title: plan.title,
            description: plan.description,
            done: vec![false; plan.steps.len()],
            steps: plan.steps,
        }
    }

    pub fn mark_done(&mut self, index: usize) {
        if let Some(done) = self.done.get_mut(index) {
            *done = true;
        }
    }

    pub fn next_open(&self) -> Option<usize> {
        self.done.iter().position(|done| !done)
    }

    pub fn note(&self) -> String {
        let steps: String = self
            .steps
            .iter()
            .enumerate()
            .map(|(i, step)| {
                let mark = if self.done.get(i) == Some(&true) {
                    "[done]"
                } else {
                    "[ ]"
                };
                format!("\n{}. {mark} {step}", i + 1)
            })
            .collect();
        format!(
            "The latest approved plan (call step_done after finishing each step):\n{}Steps:{steps}",
            heading(&self.title, &self.description)
        )
    }
}

const CONTINUE_START: &str = "[The approved plan is not finished.]";

/// Sent when the model ends a reply while a step of the approved plan is still open.
pub fn continue_note(index: usize, step: &str) -> String {
    format!(
        "{CONTINUE_START} Carry on with step {}: {step}\nCall step_done when it is finished. If \
it cannot be done, say why and stop.",
        index + 1
    )
}

pub fn is_continue_note(text: &str) -> bool {
    text.starts_with(CONTINUE_START)
}

pub fn starting_notice(index: usize, delay: std::time::Duration) -> String {
    format!("Starting step {} in {}s", index + 1, delay.as_secs())
}

/// The user's answer to a proposed plan: the plan as they left it, their notes and message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Review {
    pub title: String,
    pub description: String,
    pub steps: Vec<String>,
    /// One per step; blank when the step has no note.
    pub notes: Vec<String>,
    pub message: String,
}

pub fn approved_reply(review: &Review) -> String {
    format!(
        "The user approved this plan:\n{}\nCarry it out in order, following the description \
         and their notes. Call step_done with the step number after finishing each step.",
        numbered(review)
    )
}

impl Review {
    /// The plan the user left, as proposed text without the notes.
    pub fn plan(&self) -> Proposal {
        Proposal {
            title: self.title.clone(),
            description: self.description.clone(),
            steps: self.steps.clone(),
        }
    }
}

/// The user asked about the plan or wants changes instead of approving it.
pub fn discuss_reply(review: &Review) -> String {
    format!(
        "Not approved yet. The user wrote about the plan:\n{}\n\nThe plan as they left it:\n{}\n\
         Reply to them, then call propose_plan again with the plan (revised if they asked for \
         changes) and wait for approval. Only read files until a plan is approved.",
        review.message.trim(),
        numbered(review)
    )
}

pub const REJECTED: &str = "The user rejected the plan. Ask them what to change.";

fn numbered(review: &Review) -> String {
    let steps = review
        .steps
        .iter()
        .enumerate()
        .map(|(i, step)| match review.notes.get(i).map(|n| n.trim()) {
            Some(note) if !note.is_empty() => format!("{}. {step}\n   Note: {note}", i + 1),
            _ => format!("{}. {step}", i + 1),
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!("{}{steps}", heading(&review.title, &review.description))
}

/// The title, description and non-empty steps of a `propose_plan` call.
pub fn proposal(arguments: &Value) -> Result<Proposal> {
    let text = |key: &str| {
        arguments[key]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    Ok(Proposal {
        title: text("title"),
        description: text("description"),
        steps: steps(arguments)?,
    })
}

/// The non-empty steps of a `propose_plan` call.
pub fn steps(arguments: &Value) -> Result<Vec<String>> {
    let steps: Vec<String> = arguments["steps"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    if steps.is_empty() {
        bail!("steps must be a non-empty list of strings");
    }
    Ok(steps)
}

/// The 0-based index of a `step_done` call's 1-based `step`.
pub fn step_index(arguments: &Value) -> Result<usize> {
    let number = arguments["step"].as_u64().or_else(|| {
        arguments["step"]
            .as_str()
            .and_then(|s| s.trim().parse().ok())
    });
    match number {
        Some(n) if n >= 1 => Ok(n as usize - 1),
        _ => bail!("step must be a step number starting at 1"),
    }
}

pub fn specs() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": PROPOSE_PLAN,
                "description": "Show the user the plan of the code changes, one action per step, and wait for approval. Each step names its files and functions, the exact change, how to verify it and when it is done, e.g. \"src/auth.rs login(): return Err(Locked) after 5 failed tries. Verify: cargo test login_locks. Done when the test passes; don't touch signup.\" The reply says whether it was approved and gives the final steps (the user may edit them).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string", "description": "A short name for the plan" },
                        "description": { "type": "string", "description": "2 to 4 sentences: what will be built, the approach, and the instructions that apply to every step (conventions to follow, what not to touch)" },
                        "steps": { "type": "array", "items": { "type": "string" }, "description": "The steps, in order" }
                    },
                    "required": ["title", "description", "steps"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": STEP_DONE,
                "description": "Mark a step of the approved plan as finished.",
                "parameters": {
                    "type": "object",
                    "properties": { "step": { "type": "integer", "description": "Step number, starting at 1" } },
                    "required": ["step"]
                }
            }
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_drops_blanks_and_needs_one() {
        let parsed = steps(&json!({ "steps": [" read ", "", "edit"] })).unwrap();
        assert_eq!(parsed, vec!["read", "edit"]);
        assert!(steps(&json!({ "steps": [] })).is_err());
        assert!(steps(&json!({})).is_err());
    }

    fn review(message: &str) -> Review {
        Review {
            title: "Locking".into(),
            description: "Lock accounts. Keep the API.".into(),
            steps: vec!["read".into(), "edit".into()],
            notes: vec![" ".into(), "use sqlx".into()],
            message: message.into(),
        }
    }

    #[test]
    fn proposals_carry_title_and_description() {
        let raw = json!({ "title": " Locking ", "steps": ["a"] });
        let parsed = proposal(&raw).unwrap();
        assert_eq!(
            (parsed.title.as_str(), parsed.description.as_str()),
            ("Locking", "")
        );
        let mut pinned = Pinned::new(review("").plan());
        pinned.mark_done(0);
        let note = pinned.note();
        assert!(note.contains("Title: Locking\nDescription: Lock accounts. Keep the API.\n"));
        assert!(note.ends_with("Steps:\n1. [done] read\n2. [ ] edit"));
    }

    #[test]
    fn replies_list_steps_with_their_notes() {
        let approved = approved_reply(&review(""));
        assert!(approved.contains("Description: Lock accounts. Keep the API.\n1. read\n"));
        assert!(approved.contains("1. read\n2. edit\n   Note: use sqlx"));
        let discussed = discuss_reply(&review(" why step 2? "));
        assert!(discussed.contains("about the plan:\nwhy step 2?\n"));
        assert!(discussed.contains("2. edit\n   Note: use sqlx"));
        assert!(discussed.contains("call propose_plan again"));
    }

    #[test]
    fn step_index_is_zero_based() {
        assert_eq!(step_index(&json!({ "step": 2 })).unwrap(), 1);
        assert_eq!(step_index(&json!({ "step": "1" })).unwrap(), 0);
        assert!(step_index(&json!({ "step": 0 })).is_err());
    }
}
