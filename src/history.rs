//! The `search_history` and `read_history` tools: they let the model get back the messages a
//! summary replaced, which are kept in an archive in their original order.

use anyhow::{bail, Result};
use serde_json::{json, Value};

use crate::llm::Message;
use crate::tools;

pub const SEARCH: &str = "search_history";
pub const READ: &str = "read_history";
const MAX_MATCHES: usize = 10;
/// Characters shown around a match.
const SNIPPET: usize = 160;
const MAX_READ: usize = 20_000;
const EMPTY: &str = "Nothing has been summarized yet: the whole conversation is still in context.";

pub fn handles(name: &str) -> bool {
    [SEARCH, READ].contains(&name)
}

pub fn specs() -> Vec<Value> {
    vec![
        spec(
            SEARCH,
            "Search the earlier messages that a summary replaced (your replies, tool calls and \
results, the user's messages). Returns numbered snippets, newest first; read one in full with \
read_history. Use it when the summary leaves out a detail you need.",
            json!({ "query": { "type": "string", "description": "Words to look for (case is ignored)" } }),
        ),
        spec(
            READ,
            "Read one earlier message that a summary replaced, in full, by the number \
search_history gave.",
            json!({ "number": { "type": "integer", "description": "The message number" } }),
        ),
    ]
}

fn spec(name: &str, description: &str, properties: Value) -> Value {
    let required: Vec<&String> = properties
        .as_object()
        .map_or(Vec::new(), |p| p.keys().collect());
    json!({
        "type": "function",
        "function": {
            "name": name,
            "description": description,
            "parameters": { "type": "object", "properties": properties, "required": required }
        }
    })
}

pub fn call(archive: &[Message], name: &str, raw: &str) -> Result<String> {
    if archive.is_empty() {
        return Ok(EMPTY.into());
    }
    let arguments = tools::parse_arguments(raw)?;
    match name {
        SEARCH => Ok(search(
            archive,
            arguments["query"].as_str().unwrap_or_default(),
        )),
        READ => read(archive, &arguments["number"]),
        _ => bail!("unknown history tool {name}"),
    }
}

fn search(archive: &[Message], query: &str) -> String {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return "Give words to search for.".into();
    }
    let matches: Vec<String> = archive
        .iter()
        .enumerate()
        .rev()
        .filter_map(|(index, message)| {
            let text = text(message);
            let at = text.to_lowercase().find(&query)?;
            Some(format!(
                "#{} {}: {}",
                index + 1,
                message.role,
                snippet(&text, at)
            ))
        })
        .take(MAX_MATCHES)
        .collect();
    if matches.is_empty() {
        return format!("No earlier message mentions \"{query}\".");
    }
    matches.join("\n")
}

fn read(archive: &[Message], number: &Value) -> Result<String> {
    let number = number
        .as_u64()
        .or_else(|| number.as_str().and_then(|s| s.trim().parse().ok()));
    let Some(message) = number.and_then(|n| archive.get((n as usize).checked_sub(1)?)) else {
        bail!(
            "no earlier message with that number (1 to {})",
            archive.len()
        );
    };
    Ok(format!(
        "{}: {}",
        message.role,
        clip(&text(message), MAX_READ)
    ))
}

/// The content and tool calls of a message as one text.
fn text(message: &Message) -> String {
    let calls: String = message
        .tool_calls
        .iter()
        .map(|c| format!("\n[called {}({})]", c.function.name, c.function.arguments))
        .collect();
    format!("{}{calls}", message.content)
}

/// About `SNIPPET` characters of `text` around byte `at`, on one line.
fn snippet(text: &str, at: usize) -> String {
    let start = text[..at]
        .char_indices()
        .rev()
        .nth(SNIPPET / 2)
        .map_or(0, |(i, _)| i);
    let part: String = text[start..].chars().take(SNIPPET).collect();
    let part = part.split_whitespace().collect::<Vec<_>>().join(" ");
    let lead = if start > 0 { "..." } else { "" };
    format!("{lead}{part}...")
}

fn clip(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}\n... (cut at {limit} characters)", &text[..end]),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive() -> Vec<Message> {
        vec![
            Message::user("please fix the Parser bug"),
            Message::assistant("looking at parser.rs"),
            Message::tool("c", "fn parse() { todo!() }".into()),
        ]
    }

    #[test]
    fn search_finds_matches_newest_first_with_their_numbers() {
        let found = call(&archive(), SEARCH, r#"{"query":"parser"}"#).unwrap();
        let lines: Vec<&str> = found.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("#2 assistant: looking at parser.rs"));
        assert!(lines[1].starts_with("#1 user: please fix the Parser bug"));
    }

    #[test]
    fn search_says_when_nothing_matches() {
        let found = call(&archive(), SEARCH, r#"{"query":"lexer"}"#).unwrap();
        assert!(found.starts_with("No earlier message"));
    }

    #[test]
    fn read_returns_a_message_in_full_by_number() {
        let read = call(&archive(), READ, r#"{"number":3}"#).unwrap();
        assert_eq!(read, "tool: fn parse() { todo!() }");
        assert!(call(&archive(), READ, r#"{"number":4}"#).is_err());
        assert!(call(&archive(), READ, r#"{"number":0}"#).is_err());
    }

    #[test]
    fn an_empty_archive_says_nothing_was_summarized() {
        assert_eq!(call(&[], SEARCH, r#"{"query":"x"}"#).unwrap(), EMPTY);
    }

    #[test]
    fn snippets_stay_short_around_the_match() {
        let text = format!("{}needle{}", "a ".repeat(200), "b ".repeat(200));
        let at = text.find("needle").unwrap();
        let part = snippet(&text, at);
        assert!(part.starts_with("...") && part.contains("needle"));
        assert!(part.chars().count() < SNIPPET + 10);
    }
}
