use anyhow::{bail, Result};
use serde_json::{json, Value};

/// The tool a step uses to ask the user before guessing.
pub const ASK_USER: &str = "ask_user";
pub const MAX_QUESTIONS: usize = 3;
const SKIPPED: &str = "The user skipped the questions. Make reasonable assumptions, say which \
ones you made, and continue.";

pub fn spec() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": ASK_USER,
            "description": "Ask the user short clarifying questions when something important is unclear or ambiguous and guessing could waste the step. The run pauses until the user answers. Do not use it for things you can find out with other tools.",
            "parameters": {
                "type": "object",
                "properties": {
                    "questions": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "1 to 3 short questions"
                    }
                },
                "required": ["questions"]
            }
        }
    })
}

/// The questions of an `ask_user` call.
pub fn parse(arguments: &Value) -> Result<Vec<String>> {
    let questions = arguments["questions"]
        .as_array()
        .map(|list| list.iter().filter_map(Value::as_str).map(String::from))
        .map(|list| clean(list.collect()))
        .unwrap_or_default();
    if questions.is_empty() {
        bail!("ask_user needs at least one question");
    }
    Ok(questions)
}

/// Non-blank questions, at most `MAX_QUESTIONS`.
pub fn clean(questions: Vec<String>) -> Vec<String> {
    questions
        .into_iter()
        .map(|q| q.trim().to_string())
        .filter(|q| !q.is_empty())
        .take(MAX_QUESTIONS)
        .collect()
}

/// The user's reply as the model gets it; `None` means the questions were skipped.
pub fn reply(questions: &[String], answers: Option<&[String]>) -> String {
    let Some(answers) = answers else {
        return SKIPPED.to_string();
    };
    let pairs = questions.iter().zip(answers).map(|(question, answer)| {
        let answer = answer.trim();
        let answer = if answer.is_empty() {
            "(no answer)"
        } else {
            answer
        };
        format!("Q: {question}\nA: {answer}")
    });
    format!(
        "The user answered:\n{}",
        pairs.collect::<Vec<_>>().join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_keeps_up_to_three_non_blank_questions() {
        let arguments = json!({ "questions": ["a?", " ", "b?", "c?", "d?"] });
        assert_eq!(parse(&arguments).unwrap(), vec!["a?", "b?", "c?"]);
        assert!(parse(&json!({ "questions": [] })).is_err());
        assert!(parse(&json!({})).is_err());
    }

    #[test]
    fn reply_pairs_questions_with_answers() {
        let questions = vec!["Which file?".to_string(), "Tests?".to_string()];
        let answers = vec!["main.rs".to_string(), " ".to_string()];
        let text = reply(&questions, Some(&answers));
        assert!(text.contains("Q: Which file?\nA: main.rs"));
        assert!(text.contains("Q: Tests?\nA: (no answer)"));
        assert_eq!(reply(&questions, None), SKIPPED);
    }
}
