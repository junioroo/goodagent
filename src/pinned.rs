//! Notes sent with every request instead of kept in the history (the goal, the plan, the todo
//! list), so a summary never replaces them. They go on the latest user message: the system
//! prompt and earlier messages stay the same, so the server can reuse its cache for them.

use crate::llm::Message;

/// The messages to send: `messages` with `notes` added to the latest user message, or to the
/// system prompt when there is none.
pub fn apply(messages: &[Message], notes: &[String]) -> Vec<Message> {
    let mut messages = messages.to_vec();
    if notes.is_empty() {
        return messages;
    }
    let text = notes.join("\n\n");
    if let Some(user) = messages.iter_mut().rev().find(|m| m.role == "user") {
        user.content.push_str(&format!(
            "\n\n<system-reminder>\n{text}\n</system-reminder>"
        ));
        return messages;
    }
    match messages.first_mut().filter(|m| m.role == "system") {
        Some(system) => system.content.push_str(&format!("\n\n{text}")),
        None => messages.insert(0, Message::system(&text)),
    }
    messages
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Notes in the system prompt changed the start of every request, so the server could not
    /// reuse its cache once the todo list changed.
    #[test]
    fn notes_go_on_the_latest_user_message_and_leave_the_rest_alone() {
        let history = vec![
            Message::system("be brief"),
            Message::user("first"),
            Message::assistant("ok"),
            Message::user("second"),
            Message::assistant("working"),
        ];
        let sent = apply(&history, &["goal".into(), "plan".into()]);
        assert_eq!(sent[0].content, "be brief");
        assert_eq!(sent[1].content, "first");
        assert_eq!(
            sent[3].content,
            "second\n\n<system-reminder>\ngoal\n\nplan\n</system-reminder>"
        );
        assert_eq!(history[3].content, "second", "the history is not changed");
        assert_eq!(sent.len(), history.len());
    }

    #[test]
    fn without_a_user_message_the_notes_join_the_system_prompt() {
        let sent = apply(&[Message::system("be brief")], &["goal".into()]);
        assert_eq!(sent[0].content, "be brief\n\ngoal");
        let sent = apply(&[], &["goal".into()]);
        assert_eq!(
            (sent[0].role.as_str(), sent[0].content.as_str()),
            ("system", "goal")
        );
        assert_eq!(apply(&[Message::user("hi")], &[])[0].content, "hi");
    }
}
