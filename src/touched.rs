//! Files the conversation read or changed, ranked by importance, so their current content can
//! follow a summary instead of being lost with the tool calls it replaced.

use std::fs;
use std::path::Path;

use crate::code::files;
use crate::llm::Message;

/// Starts each file's line in the section; earlier sections are read back through it.
const MARK: &str = "### file: ";
const MAX_FILES: usize = 20;
/// Content of the top files, in characters (about 8k tokens).
const CONTENT_BUDGET: usize = 32_000;
const HEADING: &str = "Important files, most important first (edited, then read more than \
once, then read once; newest first). Content is as it is now:";
const LEFT_OUT: &str = "(content left out to fit; read it again if needed)";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Touch {
    pub path: String,
    pub edits: usize,
    pub reads: usize,
    /// Position of the latest touch, for newest first.
    last: usize,
}

enum Kind {
    Read,
    Edit,
}

/// The touched files, most important first: edited, then read more than once, then read once,
/// each newest first. Counts from earlier summaries carry over.
pub fn ranked(messages: &[Message]) -> Vec<Touch> {
    let mut touches: Vec<Touch> = Vec::new();
    for (index, message) in messages.iter().enumerate() {
        for (path, edits, reads) in earlier(&message.content) {
            add(&mut touches, path, (edits, reads), index);
        }
        for call in &message.tool_calls {
            if let Some((kind, path)) = classify(&call.function.name, &call.function.arguments) {
                let counts = match kind {
                    Kind::Edit => (1, 0),
                    Kind::Read => (0, 1),
                };
                add(&mut touches, path, counts, index);
            }
        }
    }
    touches.sort_by_key(|t| std::cmp::Reverse((tier(t), t.last)));
    touches.truncate(MAX_FILES);
    touches
}

/// The section added after a summary; empty when no file was touched. Content is read from
/// `root` (the code tools' folder); without one only the paths are listed.
pub fn section(touches: &[Touch], root: Option<&Path>) -> String {
    if touches.is_empty() {
        return String::new();
    }
    let mut budget = CONTENT_BUDGET;
    let mut text = format!("\n\n{HEADING}");
    for touch in touches {
        text.push_str(&format!(
            "\n{MARK}{} (edited {}, read {})",
            touch.path, touch.edits, touch.reads
        ));
        if let Some(content) = root.and_then(|root| read(root, &touch.path)) {
            text.push('\n');
            text.push_str(&fit(&content, &mut budget));
        }
    }
    text
}

fn tier(touch: &Touch) -> usize {
    match (touch.edits, touch.reads) {
        (1.., _) => 2,
        (0, 2..) => 1,
        _ => 0,
    }
}

fn add(touches: &mut Vec<Touch>, path: String, (edits, reads): (usize, usize), last: usize) {
    match touches.iter_mut().find(|t| t.path == path) {
        Some(touch) => {
            touch.edits += edits;
            touch.reads += reads;
            touch.last = last;
        }
        None => touches.push(Touch {
            path,
            edits,
            reads,
            last,
        }),
    }
}

/// A file tool call and its path, judged by the tool's name; other calls are None.
fn classify(name: &str, arguments: &str) -> Option<(Kind, String)> {
    let name = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    let kind = if has(&["write", "edit", "create", "replace", "patch"]) {
        Kind::Edit
    } else if has(&["read", "view", "open"]) {
        Kind::Read
    } else {
        return None;
    };
    let arguments: serde_json::Value = serde_json::from_str(arguments).ok()?;
    let path = arguments["path"]
        .as_str()
        .or_else(|| arguments["file_path"].as_str())?;
    Some((kind, path.trim().to_string())).filter(|(_, p)| !p.is_empty())
}

/// The files and counts listed by an earlier section in `content`.
fn earlier(content: &str) -> Vec<(String, usize, usize)> {
    content
        .lines()
        .filter_map(|line| line.strip_prefix(MARK))
        .filter_map(parse_line)
        .collect()
}

fn parse_line(line: &str) -> Option<(String, usize, usize)> {
    let (path, counts) = line.rsplit_once(" (edited ")?;
    let (edits, reads) = counts.strip_suffix(')')?.split_once(", read ")?;
    Some((path.to_string(), edits.parse().ok()?, reads.parse().ok()?))
}

fn read(root: &Path, path: &str) -> Option<String> {
    fs::read_to_string(files::resolve(root, path).ok()?).ok()
}

/// The content in a fenced block when it fits what is left of `budget`.
fn fit(content: &str, budget: &mut usize) -> String {
    if content.len() > *budget {
        return LEFT_OUT.to_string();
    }
    *budget -= content.len();
    format!("```\n{}\n```", content.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::{FunctionCall, ToolCall};

    fn call(name: &str, path: &str) -> Message {
        let mut message = Message::assistant("");
        message.tool_calls.push(ToolCall {
            id: "c".into(),
            kind: "function".into(),
            function: FunctionCall {
                name: name.into(),
                arguments: format!("{{\"path\":\"{path}\"}}"),
            },
        });
        message
    }

    fn order(messages: &[Message]) -> Vec<String> {
        ranked(messages).into_iter().map(|t| t.path).collect()
    }

    #[test]
    fn edited_files_come_first_then_files_read_twice_then_newest() {
        let messages = [
            call("read_file", "twice.rs"),
            call("edit_file", "edited.rs"),
            call("read_file", "twice.rs"),
            call("read_file", "old.rs"),
            call("read_file", "new.rs"),
            call("list_dir", "src"),
        ];
        assert_eq!(
            order(&messages),
            ["edited.rs", "twice.rs", "new.rs", "old.rs"]
        );
    }

    #[test]
    fn counts_carry_over_from_an_earlier_section() {
        let touches = vec![Touch {
            path: "a.rs".into(),
            edits: 2,
            reads: 3,
            last: 0,
        }];
        let summary = Message::user(&format!("Summary{}", section(&touches, None)));
        let ranked = ranked(&[summary, call("read_file", "a.rs")]);
        assert_eq!((ranked[0].edits, ranked[0].reads), (2, 4));
    }

    #[test]
    fn content_is_left_out_once_the_budget_is_spent() {
        let mut budget = 10;
        assert!(fit("short", &mut budget).contains("short"));
        assert_eq!(fit("too long now", &mut budget), LEFT_OUT);
        assert_eq!(budget, 5);
    }

    #[test]
    fn without_touched_files_there_is_no_section() {
        assert_eq!(section(&[], None), "");
    }

    #[test]
    fn content_is_read_from_the_root() {
        let root = std::env::temp_dir().join(format!("touched-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.rs"), "fn main() {}").unwrap();
        let touches = ranked(&[call("edit_file", "a.rs"), call("read_file", "../x")]);
        let text = section(&touches, Some(&root));
        let _ = fs::remove_dir_all(&root);
        assert!(text.contains("### file: a.rs (edited 1, read 0)\n```\nfn main() {}\n```"));
        assert!(text.contains("### file: ../x (edited 0, read 1)"));
        assert!(
            !text.contains("../x (edited 0, read 1)\n```"),
            "outside the root"
        );
    }
}
