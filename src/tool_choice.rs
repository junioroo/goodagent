//! Which tools each mode may use, chosen in Settings › Tools. Every tool is on unless the
//! user turned it off, so new tools and new MCP tools start on.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToolMode {
    Chat,
    Code,
    Agent,
}

impl ToolMode {
    pub const ALL: [ToolMode; 3] = [ToolMode::Chat, ToolMode::Code, ToolMode::Agent];

    pub fn label(self) -> &'static str {
        match self {
            ToolMode::Chat => "Chat",
            ToolMode::Code => "Code",
            ToolMode::Agent => "Agent",
        }
    }
}

/// The tools turned off, by mode.
#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct ToolSettings {
    #[serde(default)]
    pub chat_off: BTreeSet<String>,
    #[serde(default)]
    pub code_off: BTreeSet<String>,
    #[serde(default)]
    pub agent_off: BTreeSet<String>,
}

impl ToolSettings {
    fn off(&self, mode: ToolMode) -> &BTreeSet<String> {
        match mode {
            ToolMode::Chat => &self.chat_off,
            ToolMode::Code => &self.code_off,
            ToolMode::Agent => &self.agent_off,
        }
    }

    pub fn is_on(&self, mode: ToolMode, name: &str) -> bool {
        !self.off(mode).contains(name)
    }

    pub fn set(&mut self, mode: ToolMode, name: &str, on: bool) {
        let off = match mode {
            ToolMode::Chat => &mut self.chat_off,
            ToolMode::Code => &mut self.code_off,
            ToolMode::Agent => &mut self.agent_off,
        };
        if on {
            off.remove(name);
        } else {
            off.insert(name.to_string());
        }
    }

    /// The tool definitions `mode` may send to the model.
    pub fn apply(&self, mode: ToolMode, mut specs: Vec<Value>) -> Vec<Value> {
        specs.retain(|spec| self.is_on(mode, spec["function"]["name"].as_str().unwrap_or("")));
        specs
    }
}

/// A built-in tool as the Tools tab lists it.
pub struct ToolInfo {
    pub name: &'static str,
    pub group: &'static str,
    pub about: &'static str,
    pub modes: &'static [ToolMode],
    /// The mode leans on it; turning it off shows a warning.
    pub core: bool,
}

const ALL: &[ToolMode] = &[ToolMode::Chat, ToolMode::Code, ToolMode::Agent];
const CHAT_AGENT: &[ToolMode] = &[ToolMode::Chat, ToolMode::Agent];
const CODE_AGENT: &[ToolMode] = &[ToolMode::Code, ToolMode::Agent];
const CODE: &[ToolMode] = &[ToolMode::Code];
const AGENT: &[ToolMode] = &[ToolMode::Agent];

const fn tool(
    name: &'static str,
    group: &'static str,
    about: &'static str,
    modes: &'static [ToolMode],
    core: bool,
) -> ToolInfo {
    ToolInfo {
        name,
        group,
        about,
        modes,
        core,
    }
}

pub const BUILT_IN: &[ToolInfo] = &[
    tool(
        "remember",
        "General",
        "Saves a learning to memory",
        ALL,
        false,
    ),
    tool(
        "run_python",
        "General",
        "Runs Python for math, dates and data",
        ALL,
        false,
    ),
    tool(
        "strip_html",
        "General",
        "Turns HTML into plain text",
        CHAT_AGENT,
        false,
    ),
    tool(
        "search_history",
        "General",
        "Searches summarized older messages",
        ALL,
        false,
    ),
    tool(
        "read_history",
        "General",
        "Reads summarized older messages",
        ALL,
        false,
    ),
    tool("task", "General", "Hands a task to a sub-agent", ALL, false),
    tool(
        "ask_user",
        "General",
        "Asks you questions during a run",
        AGENT,
        false,
    ),
    tool(
        "web_search",
        "Web",
        "Searches the web (needs a SearXNG URL)",
        ALL,
        false,
    ),
    tool(
        "web_fetch",
        "Web",
        "Reads a web page (needs a SearXNG URL)",
        ALL,
        false,
    ),
    tool(
        "read_file",
        "Files & commands",
        "Reads a file",
        CODE_AGENT,
        true,
    ),
    tool(
        "glob",
        "Files & commands",
        "Finds files by name pattern",
        CODE_AGENT,
        false,
    ),
    tool(
        "list_dir",
        "Files & commands",
        "Lists a folder",
        CODE_AGENT,
        false,
    ),
    tool(
        "search",
        "Files & commands",
        "Finds text in files",
        CODE_AGENT,
        false,
    ),
    tool(
        "write_file",
        "Files & commands",
        "Creates or replaces a file",
        CODE_AGENT,
        true,
    ),
    tool(
        "edit_file",
        "Files & commands",
        "Replaces text in a file",
        CODE_AGENT,
        true,
    ),
    tool(
        "run_command",
        "Files & commands",
        "Runs a shell command",
        CODE_AGENT,
        false,
    ),
    tool(
        "command_output",
        "Files & commands",
        "Reads a background command's output",
        CODE_AGENT,
        false,
    ),
    tool(
        "stop_command",
        "Files & commands",
        "Stops a background command",
        CODE_AGENT,
        false,
    ),
    tool(
        "propose_plan",
        "Planning",
        "Proposes a plan for your approval (plan before changes)",
        CODE,
        true,
    ),
    tool(
        "todo_write",
        "Planning",
        "Keeps the todo list above the input",
        CODE,
        false,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spec(name: &str) -> Value {
        json!({ "function": { "name": name } })
    }

    fn names(specs: &[Value]) -> Vec<&str> {
        specs
            .iter()
            .map(|s| s["function"]["name"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn turned_off_tools_leave_only_their_mode() {
        let mut tools = ToolSettings::default();
        tools.set(ToolMode::Code, "run_command", false);
        let specs = || vec![spec("read_file"), spec("run_command")];
        assert_eq!(names(&tools.apply(ToolMode::Code, specs())), ["read_file"]);
        assert_eq!(
            names(&tools.apply(ToolMode::Agent, specs())),
            ["read_file", "run_command"]
        );
        tools.set(ToolMode::Code, "run_command", true);
        assert!(tools.is_on(ToolMode::Code, "run_command"));
        assert_eq!(tools, ToolSettings::default());
    }

    #[test]
    fn older_settings_without_tools_have_everything_on() {
        let tools: ToolSettings = serde_json::from_str("{}").unwrap();
        assert!(tools.is_on(ToolMode::Chat, "anything"));
    }

    /// The list must name the tools the modes really send, or a switch would do nothing.
    #[test]
    fn the_list_matches_the_real_tool_names() {
        let mut real: Vec<String> = crate::code::specs()
            .into_iter()
            .chain(crate::history::specs())
            .chain(crate::web::specs("http://localhost:8888"))
            .chain([
                crate::subagent::spec(),
                crate::questions::spec(),
                crate::python::spec(),
            ])
            .map(|s| s["function"]["name"].as_str().unwrap().to_string())
            .collect();
        real.extend([
            crate::tools::REMEMBER.into(),
            crate::tools::STRIP_HTML.into(),
        ]);
        for info in BUILT_IN {
            assert!(
                real.iter().any(|n| n == info.name),
                "{} is not a tool",
                info.name
            );
        }
        for name in &real {
            assert!(
                BUILT_IN.iter().any(|i| i.name == name),
                "{name} is not listed"
            );
        }
    }
}
