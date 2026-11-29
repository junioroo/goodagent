//! The model's task list in code mode: it writes the whole list with `todo_write` as it works,
//! and the list is shown to the user and sent with every request.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const TODO_WRITE: &str = "todo_write";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Pending,
    InProgress,
    Completed,
}

impl Status {
    fn parse(text: &str) -> Result<Self> {
        match text.trim() {
            "pending" => Ok(Self::Pending),
            "in_progress" => Ok(Self::InProgress),
            "completed" => Ok(Self::Completed),
            other => bail!("unknown status `{other}`: use pending, in_progress or completed"),
        }
    }

    fn mark(self) -> &'static str {
        match self {
            Self::Pending => "[ ]",
            Self::InProgress => "[in progress]",
            Self::Completed => "[done]",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Todo {
    pub content: String,
    pub status: Status,
}

/// An approved plan's steps as a fresh list.
pub fn from_steps(steps: &[String]) -> Vec<Todo> {
    steps
        .iter()
        .map(|step| Todo {
            content: step.clone(),
            status: Status::Pending,
        })
        .collect()
}

/// The list with the item named `item` (case and outer spaces ignored) set to `status`; an
/// item set in progress takes over from the one that was. None when no item has that name.
pub fn mark(todos: &[Todo], item: &str, status: Status) -> Option<Vec<Todo>> {
    let wanted = item.trim().to_lowercase();
    let index = todos
        .iter()
        .position(|t| t.content.trim().to_lowercase() == wanted)?;
    let mut todos = todos.to_vec();
    if status == Status::InProgress {
        for todo in todos.iter_mut().filter(|t| t.status == Status::InProgress) {
            todo.status = Status::Pending;
        }
    }
    todos[index].status = status;
    Some(todos)
}

/// The list of a `todo_write` call; blank items are dropped.
pub fn parse(arguments: &Value) -> Result<Vec<Todo>> {
    let Some(items) = arguments["todos"].as_array() else {
        bail!("todos must be a list of {{content, status}} items");
    };
    let mut todos = Vec::new();
    for item in items {
        let content = item["content"].as_str().unwrap_or_default().trim();
        if !content.is_empty() {
            let status = Status::parse(item["status"].as_str().unwrap_or("pending"))?;
            todos.push(Todo {
                content: content.to_string(),
                status,
            });
        }
    }
    if in_progress(&todos) > 1 {
        bail!("only one item may be in_progress at a time");
    }
    Ok(todos)
}

fn in_progress(todos: &[Todo]) -> usize {
    count(todos, Status::InProgress)
}

pub fn completed(todos: &[Todo]) -> usize {
    count(todos, Status::Completed)
}

fn count(todos: &[Todo], status: Status) -> usize {
    todos.iter().filter(|todo| todo.status == status).count()
}

/// The first item not completed yet.
pub fn next_open(todos: &[Todo]) -> Option<usize> {
    todos
        .iter()
        .position(|todo| todo.status != Status::Completed)
}

/// The list as the model sees it with every request.
pub fn note(todos: &[Todo]) -> String {
    let items: String = todos
        .iter()
        .enumerate()
        .map(|(i, todo)| format!("\n{}. {} {}", i + 1, todo.status.mark(), todo.content))
        .collect();
    format!("Your todo list (update it with todo_write as you work):{items}")
}

pub fn spec() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": TODO_WRITE,
            "description": "Create and update your task list for this conversation; the user sees it and follows your progress. Each call replaces the whole list.\n\
    Use it when a task needs 3 or more distinct steps, when the user gives several tasks, or when new instructions arrive (add them right away). When a plan is approved its steps become the list.\n\
    Don't use it for a single straightforward task, a task of fewer than 3 trivial steps, or a purely informational question.\n\
    Rules:\n\
    - Mark an item in_progress before you start it. Exactly one item is in_progress at a time.\n\
    - Mark an item completed immediately after finishing it; never batch several completions.\n\
    - Only mark an item completed when it is fully done: never while tests fail, the change is partial, errors are unresolved or needed files are missing. If blocked, keep it in_progress and add an item for what must be resolved.\n\
    - Add follow-up items you discover, split large items, and remove items that no longer apply.\n\
    - Keep items specific and actionable, written as imperatives, e.g. \"Run the tests\".",
            "parameters": {
                "type": "object",
                "properties": {
                    "todos": {
                        "type": "array",
                        "description": "The whole list, in order",
                        "items": {
                            "type": "object",
                            "properties": {
                                "content": { "type": "string", "description": "What to do, as an imperative" },
                                "status": { "type": "string", "enum": ["pending", "in_progress", "completed"] }
                            },
                            "required": ["content", "status"]
                        }
                    }
                },
                "required": ["todos"]
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[(&str, Status)]) -> Vec<Todo> {
        items
            .iter()
            .map(|(content, status)| Todo {
                content: content.to_string(),
                status: *status,
            })
            .collect()
    }

    /// A finished sub-agent left its item pending until the model wrote the list again.
    #[test]
    fn a_sub_agent_moves_its_item_by_itself() {
        let todos = list(&[
            ("Read the code", Status::InProgress),
            ("Add tests", Status::Pending),
        ]);
        let started = mark(&todos, " add TESTS ", Status::InProgress).unwrap();
        assert_eq!(started[1].status, Status::InProgress);
        assert_eq!(
            started[0].status,
            Status::Pending,
            "only one item is in progress"
        );
        let done = mark(&started, "Add tests", Status::Completed).unwrap();
        assert_eq!(done[1].status, Status::Completed);
        assert!(
            mark(&todos, "Deploy", Status::Completed).is_none(),
            "no such item"
        );
    }

    #[test]
    fn a_list_is_parsed_without_blank_items() {
        let raw = json!({ "todos": [
            { "content": " read ", "status": "completed" },
            { "content": " ", "status": "pending" },
            { "content": "edit", "status": "in_progress" },
        ]});
        let todos = parse(&raw).unwrap();
        assert_eq!(todos.len(), 2);
        assert_eq!(todos[0].content, "read");
        assert_eq!(next_open(&todos), Some(1));
        assert_eq!(completed(&todos), 1);
        assert_eq!(
            note(&todos),
            "Your todo list (update it with todo_write as you work):\n1. [done] read\n2. [in progress] edit"
        );
    }

    #[test]
    fn two_items_in_progress_or_an_unknown_status_are_refused() {
        let two = json!({ "todos": [
            { "content": "a", "status": "in_progress" },
            { "content": "b", "status": "in_progress" },
        ]});
        assert!(parse(&two).is_err());
        let unknown = json!({ "todos": [{ "content": "a", "status": "done" }] });
        assert!(parse(&unknown).is_err());
        assert!(parse(&json!({})).is_err());
    }
}
