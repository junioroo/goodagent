use serde::{Deserialize, Serialize};

use super::run::Entry;
use crate::autocompact;
use crate::goal::Goal;
use crate::llm::Message;

/// One user message and the reply to it. Turns with the same parent are alternative branches.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Turn {
    pub text: String,
    /// What is shown: the user message, then the reply's entries.
    pub entries: Vec<Entry>,
    /// What the model saw and said in this turn, for the history of later turns.
    pub messages: Vec<Message>,
    parent: usize,
    children: Vec<usize>,
    /// The child shown on the current path.
    active: usize,
    /// The reply stopped at the tool turn limit and can be continued.
    #[serde(default)]
    pub stopped: bool,
    /// The reply is still running; still set after reopening, it was cut off by closing the app.
    #[serde(default)]
    pub unfinished: bool,
    /// Autocompact replaced the start of the history up to and including this turn.
    #[serde(default)]
    summary: Option<Summary>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Summary {
    text: String,
    /// How many messages of that history the summary replaces.
    cut: usize,
}

impl Turn {
    /// Drops the reply after the last tool result (or the whole reply when no tool ran), so
    /// it can be asked for again without redoing the work before it.
    pub fn drop_last_reply(&mut self) {
        let user_message = usize::from(self.messages.first().is_some_and(|m| m.role == "user"));
        let messages = self.messages.iter().rposition(|m| m.role == "tool");
        self.messages
            .truncate(messages.map_or(user_message, |i| i + 1));
        let entries = self
            .entries
            .iter()
            .rposition(|e| matches!(e, Entry::ToolResult { .. }));
        self.entries.truncate(entries.map_or(0, |i| i + 1));
        self.stopped = false;
    }
}

/// A conversation where every message can branch. Turn 0 is an empty root.
#[derive(Clone, Serialize, Deserialize)]
pub struct ChatTree {
    turns: Vec<Turn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    goal: Option<Goal>,
    /// Messages queued while a reply ran, so closing the app keeps them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    queued: Vec<String>,
}

impl Default for ChatTree {
    fn default() -> Self {
        Self {
            turns: vec![Turn::default()],
            goal: None,
            queued: Vec::new(),
        }
    }
}

impl ChatTree {
    pub fn goal(&self) -> Option<&Goal> {
        self.goal.as_ref()
    }

    pub fn set_goal(&mut self, goal: Option<Goal>) {
        self.goal = goal;
    }

    pub fn queued(&self) -> &[String] {
        &self.queued
    }

    pub fn set_queued(&mut self, queued: Vec<String>) {
        self.queued = queued;
    }

    pub fn is_empty(&self) -> bool {
        self.turns.len() == 1
    }

    pub fn turn(&self, id: usize) -> &Turn {
        &self.turns[id]
    }

    pub fn turn_mut(&mut self, id: usize) -> &mut Turn {
        &mut self.turns[id]
    }

    /// The turns shown, from the first message to the newest on the active branches.
    pub fn path(&self) -> Vec<usize> {
        let mut path = Vec::new();
        let mut node = &self.turns[0];
        while let Some(&child) = node.children.get(node.active) {
            path.push(child);
            node = &self.turns[child];
        }
        path
    }

    pub fn last(&self) -> usize {
        self.path().last().copied().unwrap_or(0)
    }

    pub fn parent(&self, id: usize) -> usize {
        self.turns[id].parent
    }

    /// Adds a turn under `parent` and makes it the active branch.
    pub fn add(&mut self, parent: usize, text: &str) -> usize {
        let id = self.turns.len();
        let user = Entry::User {
            goal: text.to_string(),
            input: String::new(),
        };
        self.turns.push(Turn {
            text: text.to_string(),
            entries: vec![user],
            parent,
            ..Turn::default()
        });
        let parent = &mut self.turns[parent];
        parent.children.push(id);
        parent.active = parent.children.len() - 1;
        id
    }

    /// The branch position of a turn among its siblings: (1-based index, count).
    pub fn branch(&self, id: usize) -> (usize, usize) {
        let parent = &self.turns[self.turns[id].parent];
        let index = parent.children.iter().position(|&c| c == id).unwrap_or(0);
        (index + 1, parent.children.len())
    }

    /// Shows the previous (-1) or next (+1) sibling of a turn.
    pub fn switch(&mut self, id: usize, step: isize) {
        let parent = self.turns[id].parent;
        let parent = &mut self.turns[parent];
        let last = parent.children.len().saturating_sub(1) as isize;
        parent.active = (parent.active as isize + step).clamp(0, last) as usize;
    }

    /// The model messages of the turns before `parent`'s children, i.e. up to and including it,
    /// with the newest summary on the way standing in for the messages it replaced.
    pub fn history(&self, parent: usize) -> Vec<Message> {
        let full = self.full_history(parent);
        match self.summary(parent) {
            Some(summary) if summary.cut <= full.len() => {
                let mut history = vec![autocompact::summary_message(&summary.text)];
                history.extend_from_slice(&full[summary.cut..]);
                history
            }
            _ => full,
        }
    }

    /// The messages the newest summary up to `parent` replaced, oldest first.
    pub fn replaced(&self, parent: usize) -> Vec<Message> {
        let mut full = self.full_history(parent);
        match self.summary(parent) {
            Some(summary) if summary.cut <= full.len() => {
                full.truncate(summary.cut);
                full
            }
            _ => Vec::new(),
        }
    }

    /// Records that autocompact replaced all but the last `kept` messages of `id`'s history.
    pub fn record_summary(&mut self, id: usize, text: String, kept: usize) {
        let full = self.full_history(id).len();
        let replaced = self.summary(id).map_or(0, |s| s.cut);
        if kept <= full.saturating_sub(replaced) {
            let cut = full - kept;
            self.turns[id].summary = Some(Summary { text, cut });
        }
    }

    /// Replaces the content of the tool results `ids` on `id`'s path with `placeholder`.
    pub fn clear_results(&mut self, id: usize, ids: &[String], placeholder: &str) {
        for turn in self.chain(id) {
            let messages = self.turns[turn].messages.iter_mut();
            for message in messages.filter(|m| m.role == "tool") {
                if message
                    .tool_call_id
                    .as_ref()
                    .is_some_and(|c| ids.contains(c))
                {
                    message.content = placeholder.to_string();
                }
            }
        }
    }

    /// The turns from `id` up to the first one, newest first.
    fn chain(&self, mut id: usize) -> Vec<usize> {
        let mut chain = Vec::new();
        while id != 0 {
            chain.push(id);
            id = self.turns[id].parent;
        }
        chain
    }

    fn full_history(&self, id: usize) -> Vec<Message> {
        self.chain(id)
            .iter()
            .rev()
            .flat_map(|&id| self.turns[id].messages.iter().cloned())
            .collect()
    }

    fn summary(&self, id: usize) -> Option<&Summary> {
        self.chain(id)
            .into_iter()
            .find_map(|id| self.turns[id].summary.as_ref())
    }

    /// The first user message, used as the chat's title.
    pub fn title(&self) -> String {
        self.path()
            .first()
            .map(|&id| self.turns[id].text.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping_the_last_reply_keeps_the_work_before_it() {
        let mut turn = Turn {
            entries: vec![
                Entry::Assistant("looking".into()),
                Entry::ToolCall {
                    name: "read_file".into(),
                    arguments: "{}".into(),
                },
                Entry::ToolResult {
                    name: "read_file".into(),
                    output: "text".into(),
                },
                Entry::Assistant("Fixing:".into()),
            ],
            messages: vec![
                Message::user("fix it"),
                Message::assistant("looking"),
                Message::tool("call_1", "text".into()),
                Message::assistant("Fixing:"),
            ],
            stopped: true,
            ..Turn::default()
        };
        turn.drop_last_reply();
        assert_eq!(turn.entries.len(), 3);
        assert_eq!(turn.messages.len(), 3);
        assert!(!turn.stopped);

        let mut plain = Turn {
            entries: vec![Entry::Assistant("hi".into())],
            messages: vec![Message::user("hello"), Message::assistant("hi")],
            ..Turn::default()
        };
        plain.drop_last_reply();
        assert!(plain.entries.is_empty());
        assert_eq!(plain.messages.len(), 1, "the user message stays");
    }

    fn answered(tree: &mut ChatTree, parent: usize, text: &str) -> usize {
        let id = tree.add(parent, text);
        tree.turn_mut(id).messages = vec![Message::user(text), Message::assistant("ok")];
        id
    }

    #[test]
    fn a_new_branch_becomes_active() {
        let mut tree = ChatTree::default();
        let first = answered(&mut tree, 0, "hi");
        let second = answered(&mut tree, first, "more");
        assert_eq!(tree.path(), vec![first, second]);
        let edited = answered(&mut tree, 0, "hello");
        assert_eq!(tree.path(), vec![edited]);
        assert_eq!(tree.branch(edited), (2, 2));
    }

    #[test]
    fn switching_keeps_each_branch_tail() {
        let mut tree = ChatTree::default();
        let first = answered(&mut tree, 0, "hi");
        let second = answered(&mut tree, first, "more");
        let edited = answered(&mut tree, 0, "hello");
        tree.switch(edited, -1);
        assert_eq!(tree.path(), vec![first, second]);
        tree.switch(first, -1);
        assert_eq!(tree.path(), vec![first, second]);
        tree.switch(first, 1);
        assert_eq!(tree.last(), edited);
    }

    #[test]
    fn history_follows_the_parents() {
        let mut tree = ChatTree::default();
        let first = answered(&mut tree, 0, "hi");
        answered(&mut tree, first, "more");
        let history = tree.history(first);
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].content, "hi");
        assert!(tree.history(0).is_empty());
        assert_eq!(tree.title(), "hi");
    }

    #[test]
    fn a_summary_replaces_the_history_before_it_on_its_branch_only() {
        let mut tree = ChatTree::default();
        let first = answered(&mut tree, 0, "one");
        let second = answered(&mut tree, first, "two");
        tree.record_summary(second, "earlier".into(), 2);
        let after = answered(&mut tree, second, "three");
        let history = tree.history(after);
        let contents: Vec<_> = history.iter().map(|m| m.content.as_str()).collect();
        assert!(contents[0].ends_with("earlier"));
        assert_eq!(contents[1..], ["two", "ok", "three", "ok"]);
        let edited = answered(&mut tree, first, "two again");
        assert_eq!(
            tree.history(edited).len(),
            4,
            "a sibling branch keeps everything"
        );
    }

    /// Results cleared by the worker came back on the next turn, since the UI sends the history.
    #[test]
    fn cleared_tool_results_stay_cleared_on_the_path() {
        let mut tree = ChatTree::default();
        let first = tree.add(0, "read");
        tree.turn_mut(first).messages = vec![
            Message::user("read"),
            Message::tool("c1", "long file".into()),
            Message::tool("c2", "other".into()),
        ];
        let second = answered(&mut tree, first, "next");
        tree.clear_results(second, &["c1".into()], "[cleared]");
        let contents: Vec<_> = tree
            .history(second)
            .into_iter()
            .map(|m| m.content)
            .collect();
        assert_eq!(contents[..3], ["read", "[cleared]", "other"]);
    }

    #[test]
    fn the_messages_a_summary_replaced_are_kept_for_recall() {
        let mut tree = ChatTree::default();
        let first = answered(&mut tree, 0, "one");
        assert!(tree.replaced(first).is_empty(), "nothing summarized yet");
        let second = answered(&mut tree, first, "two");
        tree.record_summary(second, "earlier".into(), 2);
        let after = answered(&mut tree, second, "three");
        let replaced = tree.replaced(after);
        let contents: Vec<_> = replaced.iter().map(|m| m.content.as_str()).collect();
        assert_eq!(contents, ["one", "ok"]);
    }

    #[test]
    fn a_later_summary_counts_from_the_whole_history() {
        let mut tree = ChatTree::default();
        let first = answered(&mut tree, 0, "one");
        let second = answered(&mut tree, first, "two");
        tree.record_summary(second, "earlier".into(), 2);
        let third = answered(&mut tree, second, "three");
        tree.record_summary(third, "newer".into(), 1);
        let history = tree.history(third);
        assert_eq!(history.len(), 2);
        assert!(history[0].content.ends_with("newer"));
        tree.record_summary(third, "too long".into(), 9);
        assert!(tree.history(third)[0].content.ends_with("newer"), "ignored");
    }
}
