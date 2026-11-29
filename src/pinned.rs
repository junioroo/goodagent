//! Notes that go into the system prompt of every request instead of the history (the goal, the
//! latest plan), so a summary never replaces them.

use crate::llm::Message;

/// The messages to send: `messages` with `notes` added to the leading system prompt.
pub fn apply(messages: &[Message], notes: &[String]) -> Vec<Message> {
    let mut messages = messages.to_vec();
    let text: String = notes.iter().map(|note| format!("\n\n{note}")).collect();
    if text.is_empty() {
        return messages;
    }
    match messages.first_mut().filter(|m| m.role == "system") {
        Some(system) => system.content.push_str(&text),
        None => messages.insert(0, Message::system(text.trim_start())),
    }
    messages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_join_the_system_prompt_without_changing_the_history() {
        let history = vec![Message::system("be brief"), Message::user("hi")];
        let sent = apply(&history, &["goal".into(), "plan".into()]);
        assert_eq!(history[0].content, "be brief");
        assert_eq!(sent[0].content, "be brief\n\ngoal\n\nplan");
        assert_eq!(sent.len(), 2);
    }

    #[test]
    fn without_a_system_prompt_the_notes_become_one() {
        let sent = apply(&[Message::user("hi")], &["goal".into()]);
        assert_eq!(sent[0].role, "system");
        assert_eq!(sent[0].content, "goal");
        assert_eq!(apply(&[Message::user("hi")], &[]).len(), 1);
    }
}
