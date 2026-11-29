//! What a conversation's agents are doing, for the right sidebar's Status tab: the current
//! activity, the main agent and each sub-agent with a live feed, a timeline of recent events
//! and counters. Fed from the events the UI already receives; kept for this app session only.

use std::collections::VecDeque;
use std::time::Instant;

use crate::subagent;

const MAX_TIMELINE: usize = 100;
const MAX_FEED: usize = 200;
const PROMPT_PREVIEW: usize = 80;
const ARGS_PREVIEW: usize = 120;
const RESULT_LINES: usize = 3;

/// The parts of a worker event the tracker needs.
pub enum Signal<'a> {
    Text,
    Thinking,
    ToolCall {
        name: &'a str,
        arguments: &'a str,
    },
    ToolResult {
        name: &'a str,
        output: &'a str,
    },
    /// A reply a sub-agent wrote between its tool calls.
    SubAgentReply(&'a str),
    Error(&'a str),
    Compacted,
    /// A milestone worth listing, e.g. a finished step.
    Note(String),
}

/// What the view knows that events don't say.
#[derive(Default)]
pub struct Flags {
    pub busy: bool,
    pub paused: bool,
    /// What the agent waits for from the user, e.g. "your approval".
    pub waiting: Option<&'static str>,
    pub checking: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stream {
    Thinking,
    Writing,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FeedKind {
    Reply,
    Call,
    Result { ok: bool },
}

/// One thing a sub-agent did, shortened for the sidebar.
pub struct Feed {
    pub kind: FeedKind,
    pub text: String,
}

pub struct SubAgent {
    /// The first line of the prompt, cut short.
    pub prompt: String,
    pub full_prompt: String,
    pub started: Instant,
    pub ended: Option<Instant>,
    pub calls: usize,
    pub feed: VecDeque<Feed>,
    pub report: Option<String>,
}

impl SubAgent {
    fn push(&mut self, kind: FeedKind, text: String) {
        self.feed.push_back(Feed { kind, text });
        if self.feed.len() > MAX_FEED {
            self.feed.pop_front();
        }
    }
}

pub struct Event {
    pub at: Instant,
    pub text: String,
    pub ok: bool,
}

#[derive(Default)]
pub struct Tracker {
    stream: Option<Stream>,
    /// The tool running in the conversation, and the one a sub-agent runs inside it.
    tool: Option<(String, Instant)>,
    sub_tool: Option<(String, Instant)>,
    since: Option<Instant>,
    /// The main agent's latest tool call, shortened.
    pub last_call: Option<String>,
    pub subagents: Vec<SubAgent>,
    /// Newest first.
    pub timeline: VecDeque<Event>,
    pub tool_calls: usize,
    pub errors: usize,
    pub started: Option<Instant>,
    /// An error came while the Status tab wasn't open.
    pub unseen_error: bool,
}

impl Tracker {
    pub fn observe(&mut self, signal: Signal) {
        let now = Instant::now();
        self.started.get_or_insert(now);
        match signal {
            Signal::Text => self.stream_to(Stream::Writing, now),
            Signal::Thinking => self.stream_to(Stream::Thinking, now),
            Signal::ToolCall { name, arguments } => self.tool_call(name, arguments, now),
            Signal::ToolResult { name, output } => self.tool_result(name, output, now),
            Signal::SubAgentReply(text) => {
                if let Some(agent) = self.running_subagent() {
                    agent.push(FeedKind::Reply, text.trim().to_string());
                }
            }
            Signal::Error(text) => {
                self.errors += 1;
                self.unseen_error = true;
                self.log(format!("error: {}", first_line(text)), false);
            }
            Signal::Compacted => self.log("context compacted".into(), true),
            Signal::Note(text) => self.log(text, true),
        }
    }

    fn running_subagent(&mut self) -> Option<&mut SubAgent> {
        self.subagents.iter_mut().rev().find(|a| a.ended.is_none())
    }

    fn stream_to(&mut self, stream: Stream, now: Instant) {
        if self.stream != Some(stream) {
            self.stream = Some(stream);
            self.since = Some(now);
        }
    }

    fn tool_call(&mut self, name: &str, arguments: &str, now: Instant) {
        self.tool_calls += 1;
        self.stream = None;
        let call = format!("{name}({})", preview(arguments, ARGS_PREVIEW));
        if let Some(inner) = name.strip_prefix(subagent::CALL_PREFIX) {
            self.sub_tool = Some((inner.to_string(), now));
            if let Some(agent) = self.running_subagent() {
                agent.calls += 1;
                let call = format!("{inner}({})", preview(arguments, ARGS_PREVIEW));
                agent.push(FeedKind::Call, call);
            }
            return;
        }
        self.last_call = Some(call);
        if name == subagent::TASK {
            let full_prompt = prompt_text(arguments);
            let prompt = preview(&full_prompt, PROMPT_PREVIEW);
            self.log(format!("sub-agent started: {prompt}"), true);
            self.subagents.push(SubAgent {
                prompt,
                full_prompt,
                started: now,
                ended: None,
                calls: 0,
                feed: VecDeque::new(),
                report: None,
            });
        }
        self.tool = Some((name.to_string(), now));
    }

    fn tool_result(&mut self, name: &str, output: &str, now: Instant) {
        let ok = !output.trim_start().starts_with("Error");
        let inside = name.starts_with(subagent::CALL_PREFIX);
        let slot = match inside {
            true => &mut self.sub_tool,
            false => &mut self.tool,
        };
        let took = slot.take().map(|(_, at)| now - at).unwrap_or_default();
        if inside {
            if let Some(agent) = self.running_subagent() {
                agent.push(FeedKind::Result { ok }, head(output, RESULT_LINES));
            }
        }
        if name == subagent::TASK {
            if let Some(agent) = self.running_subagent() {
                agent.ended = Some(now);
                agent.report = Some(output.trim().to_string());
            }
        }
        if !ok {
            self.errors += 1;
            self.unseen_error = true;
        }
        let state = if ok { "ok" } else { "error" };
        self.log(format!("{name} {state} · {:.1}s", took.as_secs_f32()), ok);
        self.since = Some(now);
    }

    fn log(&mut self, text: String, ok: bool) {
        let at = Instant::now();
        self.timeline.push_front(Event { at, text, ok });
        self.timeline.truncate(MAX_TIMELINE);
    }

    /// What the agent does now, and since when when that is known.
    pub fn activity(&self, flags: &Flags) -> (String, Option<Instant>) {
        if flags.paused {
            return ("Paused".into(), None);
        }
        if let Some(what) = flags.waiting {
            return (format!("Waiting for {what}"), None);
        }
        if flags.checking {
            return ("Checking whether it's done".into(), None);
        }
        if !flags.busy {
            return ("Idle".into(), None);
        }
        self.busy_activity()
    }

    fn busy_activity(&self) -> (String, Option<Instant>) {
        match (&self.tool, &self.sub_tool) {
            (Some((_, at)), Some((inner, _))) => (format!("Sub-agent running {inner}"), Some(*at)),
            (Some((name, at)), None) if name == subagent::TASK => {
                ("Sub-agent working".into(), Some(*at))
            }
            (Some((name, at)), None) => (format!("Running {name}"), Some(*at)),
            _ => match self.stream {
                Some(Stream::Thinking) => ("Thinking".into(), self.since),
                Some(Stream::Writing) => ("Writing the reply".into(), self.since),
                None => ("Waiting for the model".into(), self.since),
            },
        }
    }

    /// A reply ended: nothing is running any more, sub-agents included.
    pub fn finished(&mut self) {
        self.stream = None;
        self.tool = None;
        self.sub_tool = None;
        let now = Instant::now();
        for agent in self.subagents.iter_mut().filter(|a| a.ended.is_none()) {
            agent.ended = Some(now);
        }
    }
}

fn prompt_text(arguments: &str) -> String {
    serde_json::from_str::<serde_json::Value>(arguments)
        .ok()
        .and_then(|v| v["prompt"].as_str().map(|s| s.trim().to_string()))
        .unwrap_or_default()
}

/// The first line of `text`, cut to `max` characters.
fn preview(text: &str, max: usize) -> String {
    let line = first_line(text);
    match line.char_indices().nth(max) {
        Some((cut, _)) => format!("{}…", &line[..cut]),
        None => line.to_string(),
    }
}

/// The first `lines` lines of `text`, with a note of how many more there were.
fn head(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.trim().lines().collect();
    let shown: Vec<String> = all
        .iter()
        .take(lines)
        .map(|l| preview(l, ARGS_PREVIEW))
        .collect();
    match all.len().saturating_sub(lines) {
        0 => shown.join("\n"),
        more => format!("{}\n… {more} more lines", shown.join("\n")),
    }
}

fn first_line(text: &str) -> &str {
    text.trim().lines().next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn busy() -> Flags {
        Flags {
            busy: true,
            ..Flags::default()
        }
    }

    fn call<'a>(name: &'a str, arguments: &'a str) -> Signal<'a> {
        Signal::ToolCall { name, arguments }
    }

    fn result<'a>(name: &'a str, output: &'a str) -> Signal<'a> {
        Signal::ToolResult { name, output }
    }

    #[test]
    fn the_activity_follows_the_reply_and_its_tools() {
        let mut tracker = Tracker::default();
        let activity = |t: &Tracker| t.activity(&busy()).0;
        assert_eq!(activity(&tracker), "Waiting for the model");
        tracker.observe(Signal::Thinking);
        assert_eq!(activity(&tracker), "Thinking");
        tracker.observe(call("read_file", "{}"));
        assert_eq!(activity(&tracker), "Running read_file");
        tracker.observe(result("read_file", "text"));
        assert_eq!(activity(&tracker), "Waiting for the model");
        tracker.observe(Signal::Text);
        assert_eq!(activity(&tracker), "Writing the reply");
        assert_eq!(tracker.activity(&Flags::default()).0, "Idle");
        let waiting = Flags {
            waiting: Some("your approval"),
            ..busy()
        };
        assert_eq!(tracker.activity(&waiting).0, "Waiting for your approval");
    }

    #[test]
    fn sub_agents_count_their_own_calls() {
        let mut tracker = Tracker::default();
        tracker.observe(call("task", r#"{"prompt":"find the login code\nmore"}"#));
        tracker.observe(call("task/grep", "{}"));
        assert_eq!(tracker.activity(&busy()).0, "Sub-agent running grep");
        tracker.observe(result("task/grep", "found"));
        assert_eq!(tracker.activity(&busy()).0, "Sub-agent working");
        tracker.observe(result("task", "report"));
        let agent = &tracker.subagents[0];
        assert_eq!(agent.prompt, "find the login code");
        assert_eq!(agent.calls, 1);
        assert!(agent.ended.is_some());
        assert_eq!(tracker.tool_calls, 2);
    }

    #[test]
    fn a_sub_agent_feed_holds_its_replies_calls_results_and_report() {
        let mut tracker = Tracker::default();
        tracker.observe(call("task", r#"{"prompt":"find the login code"}"#));
        tracker.observe(Signal::SubAgentReply(" Looking in src. "));
        tracker.observe(call("task/grep", r#"{"pattern":"login"}"#));
        tracker.observe(result("task/grep", "a\nb\nc\nd\ne"));
        tracker.observe(call("task/read_file", "{}"));
        tracker.observe(result("task/read_file", "Error: missing"));
        tracker.observe(result("task", "Login is in src/auth.rs:12"));
        let agent = &tracker.subagents[0];
        let kinds: Vec<FeedKind> = agent.feed.iter().map(|f| f.kind).collect();
        assert_eq!(
            kinds,
            [
                FeedKind::Reply,
                FeedKind::Call,
                FeedKind::Result { ok: true },
                FeedKind::Call,
                FeedKind::Result { ok: false },
            ]
        );
        assert_eq!(agent.feed[0].text, "Looking in src.");
        assert_eq!(agent.feed[1].text, r#"grep({"pattern":"login"})"#);
        assert_eq!(agent.feed[2].text, "a\nb\nc\n… 2 more lines");
        assert_eq!(agent.report.as_deref(), Some("Login is in src/auth.rs:12"));
        assert_eq!(agent.full_prompt, "find the login code");
        assert_eq!(
            tracker.last_call.as_deref(),
            Some(r#"task({"prompt":"find the login code"})"#)
        );
    }

    #[test]
    fn a_stopped_reply_ends_its_sub_agents() {
        let mut tracker = Tracker::default();
        tracker.observe(call("task", r#"{"prompt":"x"}"#));
        tracker.finished();
        assert!(tracker.subagents[0].ended.is_some());
    }

    #[test]
    fn errors_are_counted_and_flagged_until_seen() {
        let mut tracker = Tracker::default();
        tracker.observe(call("run_command", "{}"));
        tracker.observe(result("run_command", "Error: exit 1"));
        tracker.observe(Signal::Error("server down\ndetails"));
        assert_eq!(tracker.errors, 2);
        assert!(tracker.unseen_error);
        assert_eq!(tracker.timeline[0].text, "error: server down");
        assert!(tracker.timeline[1].text.starts_with("run_command error"));
        assert!(!tracker.timeline[1].ok);
    }

    #[test]
    fn the_timeline_keeps_the_newest_events() {
        let mut tracker = Tracker::default();
        for n in 0..(MAX_TIMELINE + 5) {
            tracker.observe(Signal::Note(format!("note {n}")));
        }
        assert_eq!(tracker.timeline.len(), MAX_TIMELINE);
        assert_eq!(
            tracker.timeline[0].text,
            format!("note {}", MAX_TIMELINE + 4)
        );
    }
}
