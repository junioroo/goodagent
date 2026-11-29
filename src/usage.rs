//! How full a conversation's context is, shared between its worker and the UI.

use std::sync::{Arc, Mutex, MutexGuard};

use crate::llm::Message;

const CHARS_PER_TOKEN: usize = 4;

/// Estimated tokens per kind of message.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Parts {
    pub system: usize,
    pub user: usize,
    pub replies: usize,
    pub tool_calls: usize,
    pub tool_results: usize,
}

impl Parts {
    pub fn of(messages: &[Message]) -> Self {
        let mut parts = Self::default();
        for message in messages {
            let text = message.content.len() / CHARS_PER_TOKEN;
            match message.role.as_str() {
                "system" => parts.system += text,
                "user" => parts.user += text,
                "tool" => parts.tool_results += text,
                _ => parts.replies += text,
            }
            let calls: usize = message
                .tool_calls
                .iter()
                .map(|c| c.function.name.len() + c.function.arguments.len())
                .sum();
            parts.tool_calls += calls / CHARS_PER_TOKEN;
        }
        parts
    }

    /// `(label, tokens)` in display order.
    pub fn rows(&self) -> [(&'static str, usize); 5] {
        [
            ("system prompt", self.system),
            ("your messages", self.user),
            ("replies", self.replies),
            ("tool calls", self.tool_calls),
            ("tool results", self.tool_results),
        ]
    }
}

/// The extra requests that judge or mine the work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckKind {
    /// Whether a reply or step really finished.
    Finish,
    StepReview,
    GoalCheck,
    Learnings,
    /// Rewriting the conversation's goal and status after a turn.
    GoalUpdate,
}

impl CheckKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Finish => "finish check",
            Self::StepReview => "step review",
            Self::GoalCheck => "goal check",
            Self::Learnings => "learnings",
            Self::GoalUpdate => "goal update",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Check {
    pub kind: CheckKind,
    /// Passed: finished, step done, goal reached, or learnings saved without error.
    pub passed: bool,
    pub detail: String,
    /// Unix seconds.
    pub at: u64,
}

/// Checks kept per conversation, newest last.
const MAX_CHECKS: usize = 50;

#[derive(Clone, Default)]
pub struct Usage {
    /// Size at the latest request: the server's count plus an estimate for newer messages.
    pub tokens: usize,
    pub parts: Parts,
    pub compactions: usize,
    /// Size when it last compacted.
    pub compacted_at: usize,
    pub checks: Vec<Check>,
    /// The check running now.
    pub checking: Option<CheckKind>,
    /// The messages of the latest request, as sent.
    pub request: Arc<Vec<Message>>,
    /// Tool definitions sent with it.
    pub tools: usize,
    /// Model requests made in this conversation since it opened.
    pub requests: usize,
}

#[derive(Clone, Default)]
pub struct Meter(Arc<Mutex<Usage>>);

impl Meter {
    fn lock(&self) -> MutexGuard<'_, Usage> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn set(&self, tokens: usize, messages: &[Message]) {
        let mut usage = self.lock();
        usage.tokens = tokens;
        usage.parts = Parts::of(messages);
        usage.request = Arc::new(messages.to_vec());
    }

    pub fn request_sent(&self) {
        self.lock().requests += 1;
    }

    pub fn set_tools(&self, tools: usize) {
        self.lock().tools = tools;
    }

    pub fn check_started(&self, kind: CheckKind) {
        self.lock().checking = Some(kind);
    }

    pub fn check_finished(&self, kind: CheckKind, passed: bool, detail: impl Into<String>) {
        let mut usage = self.lock();
        usage.checking = None;
        usage.checks.push(Check {
            kind,
            passed,
            detail: detail.into(),
            at: unix_now(),
        });
        let excess = usage.checks.len().saturating_sub(MAX_CHECKS);
        usage.checks.drain(..excess);
    }

    pub fn compacted(&self, tokens: usize) {
        let mut usage = self.lock();
        usage.compactions += 1;
        usage.compacted_at = tokens;
    }

    pub fn tokens(&self) -> usize {
        self.lock().tokens
    }

    pub fn usage(&self) -> Usage {
        self.lock().clone()
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_are_recorded_and_the_running_one_cleared() {
        let meter = Meter::default();
        meter.check_started(CheckKind::Finish);
        assert_eq!(meter.usage().checking, Some(CheckKind::Finish));
        meter.check_finished(CheckKind::Finish, false, "run the tests");
        let usage = meter.usage();
        assert_eq!(usage.checking, None);
        assert_eq!(usage.checks[0].detail, "run the tests");
        meter.set(10, &[Message::user("hi")]);
        assert_eq!(meter.usage().request.len(), 1);
    }

    #[test]
    fn parts_split_by_kind_of_message() {
        let messages = vec![
            Message::system(&"s".repeat(40)),
            Message::user(&"u".repeat(8)),
            Message::assistant(&"a".repeat(12)),
            Message::tool("c", "t".repeat(400)),
        ];
        let parts = Parts::of(&messages);
        assert_eq!(
            parts,
            Parts {
                system: 10,
                user: 2,
                replies: 3,
                tool_calls: 0,
                tool_results: 100
            }
        );
    }

    #[test]
    fn the_meter_keeps_compactions() {
        let meter = Meter::default();
        meter.set(500, &[]);
        meter.compacted(52_000);
        let usage = meter.usage();
        assert_eq!(
            (usage.tokens, usage.compactions, usage.compacted_at),
            (500, 1, 52_000)
        );
    }
}
