use crate::llm::Message;

const LIGHT_LIMIT: usize = 2000;
const HARD_LIMIT: usize = 300;

/// Shrinks the conversation so it fits the model's context again.
///
/// Level 1 drops the messages of earlier steps (their results live on in the plan overview)
/// and truncates long contents; later levels truncate harder. `keep` leading messages (system
/// prompt and task) are never touched. Returns the new index where the current step starts.
pub fn compact(messages: &mut Vec<Message>, keep: usize, step_start: usize, level: usize) -> usize {
    let mut start = step_start;
    if level <= 1 && step_start > keep {
        messages.drain(keep..step_start);
        start = keep;
    }
    let limit = if level <= 1 { LIGHT_LIMIT } else { HARD_LIMIT };
    for message in messages.iter_mut().skip(keep) {
        if message.role != "user" {
            truncate(&mut message.content, limit);
        }
    }
    start
}

pub fn size(messages: &[Message]) -> usize {
    messages
        .iter()
        .map(|m| {
            m.content.len()
                + m.tool_calls
                    .iter()
                    .map(|c| c.function.arguments.len())
                    .sum::<usize>()
        })
        .sum()
}

fn truncate(text: &mut String, limit: usize) {
    if text.chars().count() <= limit {
        return;
    }
    let head: String = text.chars().take(limit).collect();
    *text = format!("{head}\n... (truncated to fit the context)");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation() -> Vec<Message> {
        vec![
            Message::system("sys"),
            Message::user("task"),
            Message::user("old step"),
            Message::tool("c1", "x".repeat(5000)),
            Message::user("current step"),
            Message::tool("c2", "y".repeat(5000)),
        ]
    }

    #[test]
    fn first_compaction_drops_earlier_steps_and_truncates() {
        let mut messages = conversation();
        let start = compact(&mut messages, 2, 4, 1);
        assert_eq!(start, 2);
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[2].content, "current step");
        assert!(messages[3].content.chars().count() < 2100);
    }

    #[test]
    fn later_compaction_truncates_harder_and_keeps_messages() {
        let mut messages = conversation();
        let start = compact(&mut messages, 2, 4, 2);
        assert_eq!(start, 4);
        assert_eq!(messages.len(), 6);
        assert!(messages[5].content.chars().count() < 400);
    }
}
