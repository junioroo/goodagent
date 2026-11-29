//! Summarizes the older part of a conversation once it nears the context size. The switch and
//! the size are read on every request, so a change in the header applies to running work.

use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use anyhow::Result;

use crate::compact;
use crate::llm::{LlmClient, Message};
use crate::touched;

/// Compaction starts at this share of the context size, or sooner at the `every` setting.
const TRIGGER_PERCENT: usize = 80;
/// Messages at the end that are always kept as they are.
const KEEP_RECENT: usize = 6;
const CHARS_PER_TOKEN: usize = 4;
const MESSAGE_CHARS: usize = 1500;
/// Tool results shorter than this are not worth clearing.
const CLEAR_MIN_CHARS: usize = 500;
pub const CLEARED: &str = "[Old tool result cleared to save context. Call the tool again if \
you need it.]";
const SUMMARY_START: &str = "Summary of the earlier conversation (compacted to fit the context; \nsearch_history and read_history get back details it leaves out):";
const SUMMARY_PROMPT: &str = "Write a detailed summary of the conversation below, paying close \
attention to the user's explicit requests and the assistant's previous actions. It replaces the \
conversation, so it must keep the technical details, code patterns and decisions needed to carry \
on without redoing work. Go through the conversation in order, give special weight to what the \
user corrected or asked to do differently, and check the summary is accurate and complete. Use \
these sections, in order, as plain text:\n\
1. Primary request and intent: everything the user explicitly asked for, in detail.\n\
2. Key technical concepts: technologies, frameworks and ideas discussed.\n\
3. Files and code: files read, changed or created (with paths), why each matters, and short \
snippets for the most recent work.\n\
4. Errors and fixes: each error and how it was fixed, including the user's feedback.\n\
5. Problem solving: problems solved and any troubleshooting still going on.\n\
6. All user messages: every message from the user (not tool results), briefly; keep \
constraints and safety instructions word for word.\n\
7. Pending tasks: what the user asked for that is not done yet.\n\
8. Current work: exactly what was being done just before this summary, with file names.\n\
9. Next step: the next step in line with the user's latest request, if any. Don't add \
unrelated or already finished work.";
/// Rough words per 100 tokens, for asking the summary to fit the size set in settings.
const WORDS_PER_100_TOKENS: usize = 75;

static ENABLED: AtomicBool = AtomicBool::new(true);
static CONTEXT: AtomicUsize = AtomicUsize::new(64_000);
static EVERY: AtomicUsize = AtomicUsize::new(30_000);
static SUMMARY: AtomicUsize = AtomicUsize::new(5_000);

/// Token sizes from settings: the context size, the size that starts a summary (0 = only the
/// share of the context size) and how long the summary may be.
#[derive(Clone, Copy)]
pub struct Sizes {
    pub context: usize,
    pub every: usize,
    pub summary: usize,
}

impl Sizes {
    /// The token count that starts a summary.
    pub fn trigger(&self) -> usize {
        let share = self.context * TRIGGER_PERCENT / 100;
        match self.every {
            0 => share,
            every => every.min(share),
        }
    }
}

pub fn configure(enabled: bool, sizes: Sizes) {
    ENABLED.store(enabled, Ordering::Relaxed);
    CONTEXT.store(sizes.context, Ordering::Relaxed);
    EVERY.store(sizes.every, Ordering::Relaxed);
    SUMMARY.store(sizes.summary, Ordering::Relaxed);
}

/// The token count that triggers compaction, or `None` when autocompact is off.
pub fn limit() -> Option<usize> {
    let sizes = Sizes {
        context: CONTEXT.load(Ordering::Relaxed),
        every: EVERY.load(Ordering::Relaxed),
        summary: SUMMARY.load(Ordering::Relaxed),
    };
    let on = ENABLED.load(Ordering::Relaxed) && sizes.context > 0;
    on.then_some(sizes.trigger())
}

/// The context size set in settings.
pub fn context_size() -> usize {
    CONTEXT.load(Ordering::Relaxed)
}

/// The conversation size: the server's count for the last reply plus an estimate for the
/// messages added after it, or an estimate of everything when the server sent no count.
#[derive(Default)]
pub struct Gauge {
    tokens: usize,
    messages: usize,
}

impl Gauge {
    pub fn record(&mut self, tokens: Option<usize>, messages: usize) {
        *self = Self {
            tokens: tokens.unwrap_or(0),
            messages,
        };
    }

    pub fn estimate(&self, messages: &[Message]) -> usize {
        match messages.get(self.messages..) {
            Some(newer) if self.tokens > 0 => self.tokens + estimate(newer),
            _ => estimate(messages),
        }
    }
}

fn estimate(messages: &[Message]) -> usize {
    compact::size(messages) / CHARS_PER_TOKEN
}

/// Clears long tool results in `messages[range]`; returns their call ids.
pub fn clear_old_results(messages: &mut [Message], range: Range<usize>) -> Vec<String> {
    let mut cleared = Vec::new();
    for message in &mut messages[range] {
        let long = message.content.chars().count() >= CLEAR_MIN_CHARS;
        if message.role == "tool" && long {
            message.content = CLEARED.to_string();
            cleared.extend(message.tool_call_id.clone());
        }
    }
    cleared
}

/// Where the kept part starts: a few messages from the end, never on a tool result.
/// `None` when nothing after `from` is old enough to summarize.
pub fn cut(messages: &[Message], from: usize) -> Option<usize> {
    let mut cut = messages.len().checked_sub(KEEP_RECENT)?;
    while cut > from && messages[cut].role == "tool" {
        cut -= 1;
    }
    (cut > from).then_some(cut)
}

pub fn is_summary(message: &Message) -> bool {
    message.role == "user" && message.content.starts_with(SUMMARY_START)
}

pub fn summary_message(summary: &str) -> Message {
    Message::user(&format!("{SUMMARY_START}\n{summary}"))
}

pub fn notice(tokens: usize) -> String {
    format!("Conversation compacted (about {tokens} tokens): older messages were summarized")
}

/// For conversations without a server count (sub-agents): summarizes the messages after
/// `from` once the estimated size reaches the limit.
/// `root` is the code tools' folder, for the content of the touched files.
pub fn shrink(
    llm: &LlmClient,
    messages: &mut Vec<Message>,
    from: usize,
    (root, archive): (Option<&Path>, &mut Vec<Message>),
) -> Result<()> {
    let Some(limit) = limit() else {
        return Ok(());
    };
    let over = estimate(messages) >= limit;
    match cut(messages, from).filter(|_| over) {
        Some(to) => compact(llm, messages, from..to, (root, archive)).map(|_| ()),
        None => Ok(()),
    }
}

/// Replaces `messages[range]` with a summary of them followed by the touched files (content
/// read from `root`); returns that text. The replaced messages go to the end of `archive`, for
/// the history tools (earlier summaries among them are left out).
pub fn compact(
    llm: &LlmClient,
    messages: &mut Vec<Message>,
    range: Range<usize>,
    (root, archive): (Option<&Path>, &mut Vec<Message>),
) -> Result<String> {
    let budget = CONTEXT.load(Ordering::Relaxed).max(1000) * CHARS_PER_TOKEN / 2;
    let reply = llm.chat(&summary_request(&messages[range.clone()], budget), &[])?;
    let files = touched::section(&touched::ranked(messages), root);
    let summary = format!("{}{files}", reply.content.trim());
    let replaced = messages.splice(range, [summary_message(&summary)]);
    archive.extend(replaced.filter(|m| !is_summary(m)));
    Ok(summary)
}

fn summary_request(older: &[Message], budget: usize) -> Vec<Message> {
    let transcript: String = older.iter().map(render).collect();
    vec![
        Message::system(&summary_prompt()),
        Message::user(tail(&transcript, budget)),
    ]
}

fn summary_prompt() -> String {
    let words = SUMMARY.load(Ordering::Relaxed).max(100) * WORDS_PER_100_TOKENS / 100;
    format!("{SUMMARY_PROMPT} Under {words} words.")
}

fn render(message: &Message) -> String {
    let calls: String = message
        .tool_calls
        .iter()
        .map(|c| {
            format!(
                "\n[called {}({})]",
                c.function.name,
                clip(&c.function.arguments, 300)
            )
        })
        .collect();
    format!(
        "{}: {}{calls}\n\n",
        message.role,
        clip(&message.content, MESSAGE_CHARS)
    )
}

fn clip(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_string(),
    }
}

/// The last `budget` bytes of `text`, starting on a character boundary.
fn tail(text: &str, budget: usize) -> &str {
    let mut start = text.len().saturating_sub(budget);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Old tool results stayed at full size until a full summary replaced everything.
    #[test]
    fn long_old_tool_results_are_cleared_and_recent_ones_kept() {
        let long = "x".repeat(2000);
        let mut messages = vec![
            Message::system("s"),
            Message::tool("old", long.clone()),
            Message::tool("short", "ok".into()),
            Message::tool("recent", long.clone()),
        ];
        let cleared = clear_old_results(&mut messages, 1..3);
        assert_eq!(cleared, vec!["old".to_string()]);
        assert!(messages[1].content.starts_with("[Old tool result cleared"));
        assert_eq!(messages[2].content, "ok");
        assert_eq!(messages[3].content, long);
        assert!(
            clear_old_results(&mut messages, 1..3).is_empty(),
            "already cleared"
        );
    }

    fn conversation(roles: &[&str]) -> Vec<Message> {
        roles
            .iter()
            .map(|&role| match role {
                "tool" => Message::tool("c", "result".into()),
                "user" => Message::user("ask"),
                _ => Message::assistant("answer"),
            })
            .collect()
    }

    #[test]
    fn the_kept_part_never_starts_on_a_tool_result() {
        let roles = [
            "system",
            "user",
            "assistant",
            "user",
            "assistant",
            "tool",
            "tool",
            "tool",
            "assistant",
            "user",
            "assistant",
        ];
        let messages = conversation(&roles);
        assert_eq!(cut(&messages, 1), Some(4));
        assert_eq!(cut(&messages, 4), None, "nothing older to summarize");
        assert_eq!(cut(&messages[..5], 1), None);
    }

    #[test]
    fn summaries_are_told_apart_from_other_messages() {
        assert!(is_summary(&summary_message("earlier")));
        assert!(!is_summary(&Message::user("earlier")));
        assert!(summary_message("x").content.contains("search_history"));
    }

    #[test]
    fn the_gauge_adds_newer_messages_to_the_server_count() {
        let mut messages = vec![Message::user(&"x".repeat(400))];
        let mut gauge = Gauge::default();
        assert_eq!(
            gauge.estimate(&messages),
            100,
            "estimate without a server count"
        );
        gauge.record(Some(5000), 1);
        messages.push(Message::tool("c", "y".repeat(800)));
        assert_eq!(gauge.estimate(&messages), 5200);
        gauge.record(None, 2);
        assert_eq!(gauge.estimate(&messages), 300);
        gauge.record(Some(9000), 2);
        assert_eq!(gauge.estimate(&messages[..1]), 100, "history got shorter");
    }

    #[test]
    fn the_limit_follows_the_switch_and_the_size() {
        let sizes = |context, every| Sizes {
            context,
            every,
            summary: 5_000,
        };
        configure(true, sizes(64_000, 0));
        assert_eq!(limit(), Some(51_200));
        configure(true, sizes(64_000, 30_000));
        assert_eq!(limit(), Some(30_000), "the every setting comes first");
        configure(true, sizes(32_000, 30_000));
        assert_eq!(limit(), Some(25_600), "the context share comes first");
        configure(false, sizes(64_000, 30_000));
        assert_eq!(limit(), None);
        configure(true, sizes(0, 30_000));
        assert_eq!(limit(), None);
        configure(true, sizes(64_000, 30_000));
        assert!(summary_prompt().ends_with("Under 3750 words."));
    }

    #[test]
    fn the_summary_request_clips_long_messages_and_keeps_the_newest_text() {
        let older = vec![Message::user("first"), Message::tool("c", "é".repeat(5000))];
        let request = summary_request(&older, 100_000);
        assert_eq!(request[0].role, "system");
        assert!(request[1].content.contains("first"));
        assert!(request[1].content.chars().count() < 1700);
        assert_eq!(tail("abcé", 2), "é");
        assert_eq!(tail("abcé", 1), "");
    }
}
