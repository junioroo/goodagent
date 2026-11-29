use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::agent::Task;
use crate::llm::Message;
use crate::plan;

const MAX_LAST_REPLY: usize = 6000;

/// Whether the whole goal was achieved once every step has finished.
#[derive(Deserialize)]
pub struct GoalVerdict {
    pub reached: bool,
    #[serde(default)]
    pub reason: String,
    /// Extra steps that would finish the goal when it was not reached.
    #[serde(default)]
    pub followups: Vec<String>,
}

pub fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "reached": { "type": "boolean" },
            "reason": { "type": "string" },
            "followups": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["reached", "reason", "followups"],
        "additionalProperties": false
    })
}

pub fn messages(task: &Task, overview: &str, last_reply: &str) -> Vec<Message> {
    let system = "You check whether an agent achieved the user's goal. Judge from the plan's step \
results and the agent's last reply. If the goal is reached, set reached to true. If not, set it to \
false and list 1 to 5 concrete follow-up steps that would finish it. Give a one-sentence reason. \
Reply with JSON only: {\"reached\":true,\"reason\":\"...\",\"followups\":[]}";
    let input = match task.input.trim() {
        "" => String::new(),
        input => format!("\n\nInput:\n{input}"),
    };
    let user = format!(
        "Goal:\n{goal}{input}\n\nPlan and step results:\n{overview}\n\nLast reply:\n{last}",
        goal = task.goal.trim(),
        last = truncate(last_reply),
    );
    vec![Message::system(system), Message::user(&user)]
}

pub fn parse(raw: &str) -> Result<GoalVerdict> {
    let mut verdict: GoalVerdict = serde_json::from_str(plan::extract_json(raw)?)
        .context("goal check reply is not valid JSON")?;
    verdict.reason = verdict.reason.trim().to_string();
    verdict.followups = verdict
        .followups
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    Ok(verdict)
}

fn truncate(text: &str) -> String {
    let count = text.chars().count();
    if count <= MAX_LAST_REPLY {
        return text.to_string();
    }
    let tail: String = text.chars().skip(count - MAX_LAST_REPLY).collect();
    format!("... {tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_not_reached_with_followups() {
        let raw = r#"{"reached":false,"reason":"no summary","followups":["write summary"," "]}"#;
        let verdict = parse(raw).unwrap();
        assert!(!verdict.reached);
        assert_eq!(verdict.followups, vec!["write summary"]);
    }

    #[test]
    fn prompt_has_goal_step_results_and_last_reply() {
        let task = Task {
            goal: "find prices".into(),
            input: String::new(),
        };
        let user = &messages(&task, "1. [done] search (result: found 3)", "Prices: ...")[1].content;
        assert!(user.contains("find prices"));
        assert!(user.contains("found 3"));
        assert!(user.contains("Prices: ..."));
    }
}
