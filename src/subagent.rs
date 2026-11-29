//! The `task` tool: a sub-agent with the caller's tools works in a fresh context and only
//! its final report goes back, so exploration doesn't fill the caller's context.

use anyhow::Result;
use serde_json::{json, Value};

use crate::code;
use crate::history;
use crate::llm::{self, Message, ToolCall};
use crate::questions::ASK_USER;

pub const TASK: &str = "task";
/// Put before a sub-agent's tool names in the transcript.
pub const CALL_PREFIX: &str = "task/";
/// Messages a sub-agent's compaction keeps: its system prompt and task.
pub const FIXED: usize = 2;

const NOTE: &str = "\n\nYou are a sub-agent: another assistant gave you the task below and \
cannot see your work, only your final reply. Complete the task fully: don't gold-plate it, but \
don't leave it half done. Search broadly when you don't know where something is, then narrow \
down; if one approach finds nothing, try others and check several places and naming styles. \
Use read_file when you know the path. Don't create files unless the task needs them; prefer \
editing existing files and never create docs or README files. You are the agent for this task: \
do it yourself rather than handing it on. Don't ask questions; make reasonable assumptions and \
state them. End with a concise report of what you did and found (files, paths, line numbers, \
results); the caller passes it on, so include only what matters.";
const STOPPED: &str = "The sub-agent stopped before finishing.";

/// What a sub-agent needs from the conversation that started it.
pub trait Worker {
    fn ask(&mut self, messages: &[Message], specs: &[Value]) -> Result<Message>;
    fn run_tool(&mut self, call: &ToolCall) -> Message;
    /// False once stopped or at the tool turn limit.
    fn keep_going(&self, turns: usize) -> bool;
    /// Shrinks `messages` when they near the context size; what a summary replaced goes to
    /// `archive`.
    fn fit(&mut self, messages: &mut Vec<Message>, archive: &mut Vec<Message>) -> Result<()>;
    /// Shows a problem that doesn't stop the sub-agent.
    fn warn(&mut self, text: String);
    /// Shows a reply the sub-agent wrote between its tool calls, for the Status tab.
    fn replied(&mut self, text: &str);
}

/// The `task` tool with a `todo` field, for code mode, where tasks can tick off the todo list.
pub fn spec_with_todo() -> Value {
    let mut spec = spec();
    spec["function"]["parameters"]["properties"]["todo"] = json!({
        "type": "string",
        "description": "Optional: the exact text of the todo item this task does. It shows in progress while the sub-agent works and completed when it finishes, so don't mark it yourself."
    });
    spec
}

/// False when the sub-agent stopped before finishing (turn limit or stop).
pub fn finished(report: &str) -> bool {
    !report.starts_with(STOPPED)
}

pub fn spec() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": TASK,
            "description": "Hand a self-contained task to a sub-agent. It works in its own fresh context with your tools (changes still need the user's approval) and returns only its final report. Use it for broad searches or exploration that would fill your context, or for an independent piece of work. Don't use it for a few reads, one search, a short edit or a check you can do yourself, and don't start several for one small task. It can't see this conversation, so the prompt must be self-contained: the goal, file paths and line numbers, what you already ruled out, and whether it should change code or only research. Never write \"based on your findings, fix it\"; say exactly what to do. Its report is not shown to the user, so pass on what matters. Don't redo its work, but check its actual changes before calling the work done.",
            "parameters": {
                "type": "object",
                "properties": {
                    "prompt": { "type": "string", "description": "The task, with all the context the sub-agent needs" }
                },
                "required": ["prompt"]
            }
        }
    })
}

/// The caller's tools without `task` itself, the plan tools and `ask_user`.
pub fn tools_for(specs: &[Value]) -> Vec<Value> {
    specs
        .iter()
        .filter(|spec| {
            let name = spec["function"]["name"].as_str().unwrap_or_default();
            ![TASK, ASK_USER].contains(&name) && !code::is_plan_tool(name)
        })
        .cloned()
        .collect()
}

/// History tools read the sub-agent's own archive; other calls go to the worker.
fn run_call(worker: &mut impl Worker, call: &ToolCall, archive: &[Message]) -> Message {
    let name = &call.function.name;
    if !history::handles(name) {
        return worker.run_tool(call);
    }
    let output = history::call(archive, name, &call.function.arguments)
        .unwrap_or_else(|err| format!("Error: {err:#}"));
    Message::tool(&call.id, output)
}

/// Runs the task to the end and returns the sub-agent's final reply.
pub fn run(
    worker: &mut impl Worker,
    system: &str,
    prompt: &str,
    specs: &[Value],
) -> Result<String> {
    let mut messages = vec![
        Message::system(&format!("{system}{NOTE}")),
        Message::user(prompt),
    ];
    let mut turns = 0;
    let mut fit_failed = false;
    let mut archive = Vec::new();
    while worker.keep_going(turns) {
        turns += 1;
        if !fit_failed {
            if let Err(err) = worker.fit(&mut messages, &mut archive) {
                fit_failed = true;
                worker.warn(format!("Sub-agent autocompact failed: {err:#}"));
            }
        }
        let mut reply = worker.ask(&messages, specs)?;
        llm::ensure_call_ids(&mut reply.tool_calls, messages.len());
        if !reply.content.trim().is_empty() {
            worker.replied(&reply.content);
        }
        let calls = reply.tool_calls.clone();
        messages.push(reply);
        if calls.is_empty() {
            return Ok(last_reply(&messages));
        }
        for call in &calls {
            messages.push(run_call(worker, call, &archive));
        }
    }
    Ok(format!(
        "{STOPPED} Its last reply:\n{}",
        last_reply(&messages)
    ))
}

fn last_reply(messages: &[Message]) -> String {
    messages
        .iter()
        .rev()
        .find(|m| m.role == "assistant" && !m.content.trim().is_empty())
        .map_or_else(|| "(none)".into(), |m| m.content.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::FunctionCall;

    struct Fake {
        replies: Vec<Message>,
        ran: Vec<String>,
        said: Vec<String>,
        max_turns: usize,
    }

    impl Worker for Fake {
        fn ask(&mut self, messages: &[Message], _specs: &[Value]) -> Result<Message> {
            assert!(messages[0].content.ends_with(NOTE));
            Ok(self.replies.remove(0))
        }

        fn run_tool(&mut self, call: &ToolCall) -> Message {
            self.ran.push(call.function.name.clone());
            Message::tool(&call.id, "ok".into())
        }

        fn keep_going(&self, turns: usize) -> bool {
            turns < self.max_turns
        }

        fn fit(&mut self, _: &mut Vec<Message>, _: &mut Vec<Message>) -> Result<()> {
            Ok(())
        }

        fn warn(&mut self, _text: String) {}

        fn replied(&mut self, text: &str) {
            self.said.push(text.to_string());
        }
    }

    fn calling(name: &str) -> Message {
        let mut message = Message::assistant("looking");
        message.tool_calls = vec![ToolCall {
            id: String::new(),
            kind: "function".into(),
            function: FunctionCall {
                name: name.into(),
                arguments: "{}".into(),
            },
        }];
        message
    }

    #[test]
    fn runs_tools_until_the_final_reply() {
        let mut fake = Fake {
            replies: vec![calling("glob"), Message::assistant("found it in a.rs")],
            ran: Vec::new(),
            said: Vec::new(),
            max_turns: 10,
        };
        let report = run(&mut fake, "system", "find it", &[]).unwrap();
        assert_eq!(report, "found it in a.rs");
        assert_eq!(fake.ran, vec!["glob"]);
        assert_eq!(
            fake.said,
            ["looking", "found it in a.rs"],
            "each reply reaches the UI"
        );
    }

    #[test]
    fn a_stopped_sub_agent_says_so() {
        let mut fake = Fake {
            replies: vec![calling("glob")],
            ran: Vec::new(),
            said: Vec::new(),
            max_turns: 1,
        };
        let report = run(&mut fake, "system", "find it", &[]).unwrap();
        assert!(report.starts_with(STOPPED));
        assert!(report.ends_with("looking"));
    }

    #[test]
    fn code_mode_tasks_can_name_their_todo_and_stopped_ones_dont_finish_it() {
        let properties = &spec_with_todo()["function"]["parameters"]["properties"];
        assert!(properties["todo"].is_object());
        assert!(properties["prompt"].is_object());
        assert!(spec()["function"]["parameters"]["properties"]["todo"].is_null());
        assert!(finished("Found it in a.rs"));
        assert!(!finished(&format!("{STOPPED} Its last reply:\nlooking")));
    }

    #[test]
    fn sub_agents_get_neither_task_nor_plan_tools() {
        let named = |name: &str| json!({ "function": { "name": name } });
        let specs = [named(TASK), named("propose_plan"), named("read_file")];
        let kept = tools_for(&specs);
        assert_eq!(kept, vec![named("read_file")]);
    }
}
