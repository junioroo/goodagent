//! Picks reusable learnings out of finished work. Shared by the agent's step reviewer and the
//! check that runs after every chat and code reply; both see what memory already holds so
//! only new facts are kept. In code mode each learning also gets a scope: the project folder
//! or global.

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::llm::{LlmClient, Message};
use crate::memory;
use crate::plan;

pub const MAX_LEARNINGS: usize = 2;

const BASE_RULES: &str = "In `learnings`, list at most 2 facts, and usually none. Include a \
fact only when all of these hold: it is new (not in the known learnings, and not a rewording, \
narrower case or obvious consequence of one); it will help future work rather than only this \
conversation; what actually happened in the transcript proves it, rather than it being a guess \
or general knowledge; and it fits in one specific sentence. Never include passwords, keys, \
tokens or personal data. When in doubt, leave it out.";
const GLOBAL_ONLY: &str = " Keep only facts that help unrelated tasks too (how a website, API \
or tool behaves, what access or login method worked, a pitfall to avoid).";
const WITH_SCOPE: &str = " Give each a scope: \"project\" when it only matters in this project \
folder (its code, build, tests or layout), \"global\" when it helps unrelated tasks too (how a \
website, API or tool behaves, an access method, a pitfall).";

/// How to fill `learnings`; with a project, each learning gets a scope.
pub fn rules(with_project: bool) -> String {
    let extra = if with_project {
        WITH_SCOPE
    } else {
        GLOBAL_ONLY
    };
    format!("{BASE_RULES}{extra}")
}

/// A learning and whether it belongs to the project rather than to global memory.
#[derive(Debug, PartialEq, Eq)]
pub struct Learning {
    pub text: String,
    pub project: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Item {
    Scoped {
        text: String,
        #[serde(default)]
        scope: String,
    },
    Plain(String),
}

#[derive(Deserialize)]
struct Reply {
    #[serde(default)]
    learnings: Vec<Item>,
}

/// What memory holds now, for the prompts: global, plus the project's when given.
pub fn known(project: Option<&str>) -> String {
    let memory = memory::load();
    let list = |entries: Vec<memory::MemoryEntry>| match entries.is_empty() {
        true => "(none)".to_string(),
        false => entries
            .iter()
            .map(|entry| format!("- {}", entry.text))
            .collect::<Vec<_>>()
            .join("\n"),
    };
    let global = list(memory.in_scope(None));
    match project {
        Some(project) => format!(
            "Global:\n{global}\n\nThis project:\n{}",
            list(memory.in_scope(Some(project)))
        ),
        None => global,
    }
}

pub fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "learnings": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "text": { "type": "string" },
                        "scope": { "type": "string", "enum": ["global", "project"] }
                    },
                    "required": ["text", "scope"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["learnings"],
        "additionalProperties": false
    })
}

pub fn messages(transcript: &str, known: &str, with_project: bool) -> Vec<Message> {
    let system = format!(
        "You read the transcript of an assistant's work and pick out learnings worth keeping in \
long-term memory.\n{}\nReply with JSON only: {{\"learnings\":[{{\"text\":\"...\",\
\"scope\":\"global\"}}]}}",
        rules(with_project)
    );
    let user = format!("Known learnings:\n{known}\n\nTranscript:\n{transcript}");
    vec![Message::system(&system), Message::user(&user)]
}

/// Without a project every learning is global.
pub fn parse(raw: &str, with_project: bool) -> Result<Vec<Learning>> {
    let reply: Reply = serde_json::from_str(plan::extract_json(raw)?)
        .context("learnings reply is not valid JSON")?;
    let learnings = reply
        .learnings
        .into_iter()
        .map(|item| match item {
            Item::Scoped { text, scope } => Learning {
                text: text.trim().to_string(),
                project: with_project && scope == "project",
            },
            Item::Plain(text) => Learning {
                text: text.trim().to_string(),
                project: false,
            },
        })
        .filter(|learning| !learning.text.is_empty())
        .take(MAX_LEARNINGS)
        .collect();
    Ok(learnings)
}

/// For the checks list: what the check found.
pub fn summary(found: &Result<Vec<Learning>>) -> String {
    match found {
        Ok(learnings) if learnings.is_empty() => "nothing new".into(),
        Ok(learnings) => learnings
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("; "),
        Err(err) => format!("check failed: {err:#}"),
    }
}

/// Trimmed, without blanks, at most `MAX_LEARNINGS`.
pub fn tidy(learnings: Vec<String>) -> Vec<String> {
    learnings
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(MAX_LEARNINGS)
        .collect()
}

/// Asks for the learnings in `transcript`; `project` is the code folder, if any.
pub fn extract(
    llm: &LlmClient,
    force_json: bool,
    transcript: &str,
    project: Option<&str>,
) -> Result<Vec<Learning>> {
    let with_project = project.is_some();
    let messages = messages(transcript, &known(project), with_project);
    let reply = if force_json {
        llm.chat_structured(&messages, "learnings", &schema())?
    } else {
        llm.chat(&messages, &[])?
    };
    parse(&reply.content, with_project)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn learning(text: &str, project: bool) -> Learning {
        Learning {
            text: text.into(),
            project,
        }
    }

    #[test]
    fn learnings_are_trimmed_capped_and_scoped() {
        let raw = r#"{"learnings":[{"text":" a ","scope":"project"},{"text":"","scope":"global"},"b","c"]}"#;
        assert_eq!(
            parse(raw, true).unwrap(),
            [learning("a", true), learning("b", false)]
        );
        assert_eq!(parse(raw, false).unwrap()[0], learning("a", false));
        assert!(parse(r#"{"learnings":[]}"#, true).unwrap().is_empty());
    }

    #[test]
    fn the_prompt_shows_what_memory_already_holds() {
        let messages = messages("assistant: did it", "- site X needs login", true);
        assert!(messages[0].content.contains("it is new"));
        assert!(messages[0].content.contains("\"project\" when"));
        assert!(messages[1].content.contains("- site X needs login"));
        assert!(messages[1].content.ends_with("assistant: did it"));
        assert!(rules(false).contains("unrelated tasks too"));
    }
}
