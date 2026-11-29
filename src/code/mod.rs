//! Built-in tools for code mode: files and shell commands inside one project folder.

mod changes;
pub mod files;
mod glob;
pub mod jobs;
pub mod plan;
mod risk;
mod shell;
mod workspace;

pub use changes::{ChangeLog, FileChange, FileSummary, Rollback};
pub use files::skipped_dir;
pub use plan::Review as PlanReview;
pub use risk::Risk;
pub use workspace::{Answer, Approvals, CodeFlags, Request, Workspace};

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

const READ_FILE: &str = "read_file";
const LIST_DIR: &str = "list_dir";
const SEARCH: &str = "search";
const GLOB: &str = "glob";
const WRITE_FILE: &str = "write_file";
const EDIT_FILE: &str = "edit_file";
const RUN_COMMAND: &str = "run_command";
const COMMAND_OUTPUT: &str = "command_output";
const STOP_COMMAND: &str = "stop_command";

const TOOLS: [&str; 9] = [
    READ_FILE,
    LIST_DIR,
    SEARCH,
    GLOB,
    WRITE_FILE,
    EDIT_FILE,
    RUN_COMMAND,
    COMMAND_OUTPUT,
    STOP_COMMAND,
];

static NEXT_OWNER: AtomicUsize = AtomicUsize::new(1);

struct CodeTools {
    root: PathBuf,
    /// Tags this workspace's background commands.
    owner: usize,
}

impl Drop for CodeTools {
    fn drop(&mut self) {
        jobs::stop_owner(self.owner);
    }
}

impl CodeTools {
    fn new(root: PathBuf) -> Self {
        let owner = NEXT_OWNER.fetch_add(1, Ordering::Relaxed);
        Self { root, owner }
    }

    fn handles(name: &str) -> bool {
        TOOLS.contains(&name)
    }

    /// Writes and commands change the user's machine, so the user approves each one.
    fn needs_approval(name: &str) -> bool {
        [WRITE_FILE, EDIT_FILE, RUN_COMMAND].contains(&name)
    }

    /// What a write or edit would do to its file; None for other tools.
    fn preview(&self, name: &str, arguments: &Value) -> Result<Option<FileChange>> {
        let text = |key: &str| arguments[key].as_str().unwrap_or_default();
        let raw_path = arguments["path"].as_str().unwrap_or_default();
        let root = &self.root;
        let after = match name {
            WRITE_FILE if flag(arguments, "append") => {
                files::appended(root, raw_path, text("content"))?
            }
            WRITE_FILE => text("content").to_string(),
            EDIT_FILE => files::edited(root, raw_path, text("old_text"), text("new_text"))?,
            _ => return Ok(None),
        };
        Ok(Some(FileChange {
            path: files::normalize(root, raw_path)?,
            before: files::snapshot(root, raw_path)?,
            after,
        }))
    }

    fn call(&self, name: &str, arguments: &Value) -> Result<String> {
        let text = |key: &str| arguments[key].as_str().unwrap_or_default();
        let path = arguments["path"].as_str().unwrap_or(".");
        let root = &self.root;
        let id = || number(arguments, "id").ok_or_else(|| anyhow!("id is missing"));
        match name {
            READ_FILE => read(root, path, arguments),
            LIST_DIR => files::list(root, path),
            SEARCH => files::search(root, path, text("query")),
            GLOB => glob::find(root, text("pattern")),
            WRITE_FILE if flag(arguments, "append") => files::append(root, path, text("content")),
            WRITE_FILE => files::write(root, path, text("content")),
            EDIT_FILE => files::edit(root, path, text("old_text"), text("new_text")),
            RUN_COMMAND if flag(arguments, "background") => {
                jobs::start(self.owner, root, text("command"))
            }
            RUN_COMMAND => shell::run(root, text("command")),
            COMMAND_OUTPUT => jobs::output(self.owner, id()?),
            STOP_COMMAND => jobs::stop(self.owner, id()?),
            _ => Err(anyhow!("unknown tool `{name}`")),
        }
    }
}

/// The whole file, or a range of lines when `offset` or `limit` is given.
fn read(root: &std::path::Path, path: &str, arguments: &Value) -> Result<String> {
    let offset = number(arguments, "offset");
    let limit = number(arguments, "limit");
    if offset.is_none() && limit.is_none() {
        return files::read(root, path);
    }
    files::read_lines(root, path, offset.unwrap_or(1), limit)
}

/// The system prompt for a code conversation in `root`.
pub fn system_prompt(root: &std::path::Path) -> String {
    format!(
        "You are a careful coding assistant working in the project folder `{}`. \
         Paths are relative to that folder. Before changing code, look at it with glob, \
         list_dir, search and read_file; read large files in parts with offset and limit. \
         Prefer small edits with edit_file over rewriting whole files. \
         Start servers, watchers and other long-running commands with run_command and \
         background true, check them with command_output and stop them when done. \
         A tool call that is too long gets cut off and fails, so write a new file longer than \
         {MAX_WRITE_LINES} lines in parts with write_file and append. \
         Follow the project's existing style. Every file change and command needs the user's \
         approval; if one is denied, ask the user how to continue instead of retrying it. \
         When a plan is approved, call step_done after finishing each step. \
         Set each command's risk honestly; in auto mode only risk none runs without asking. \
         After changing code, run the project's checks or tests when it has them. Be concise.\n\n{}",
        root.display(),
        crate::prompts::ASK_WHEN_UNCLEAR
    )
}

/// Every code tool, including the plan tools.
pub fn specs() -> Vec<Value> {
    let mut specs = file_specs();
    specs.extend(plan::specs());
    specs
}

/// The file and command tools without the plan tools, for agent steps.
pub fn tool_specs() -> Vec<Value> {
    file_specs()
}

pub fn is_tool(name: &str) -> bool {
    CodeTools::handles(name)
}

pub fn is_plan_tool(name: &str) -> bool {
    [plan::PROPOSE_PLAN, plan::STEP_DONE].contains(&name)
}

fn file_specs() -> Vec<Value> {
    vec![
        read_spec(),
        spec(
            GLOB,
            "Find files by path pattern, e.g. `src/**/*.rs` or `*.toml`. `*` and `?` match within one folder name, `**` any number of folders; case-insensitive. Skips hidden folders, target and node_modules.",
            &[("pattern", "Path pattern relative to the project folder")],
        ),
        spec(
            LIST_DIR,
            "List a folder; sub-folders end with `/`.",
            &[("path", "Folder path, `.` for the project root")],
        ),
        spec(
            SEARCH,
            "Find lines containing a text (case-insensitive) in files under a folder. Skips hidden folders, target and node_modules.",
            &[("path", "Folder to search, `.` for all"), ("query", "Text to find")],
        ),
        write_spec(),
        spec(
            EDIT_FILE,
            "Replace one exact piece of text in a file. old_text must appear exactly once; include enough surrounding lines. Needs user approval.",
            &[
                ("path", "File path"),
                ("old_text", "Exact text to replace"),
                ("new_text", "Replacement text"),
            ],
        ),
        command_spec(),
        spec(
            COMMAND_OUTPUT,
            "Show whether a background command is still running and the output it printed since the last check.",
            &[("id", "The id run_command returned")],
        ),
        spec(
            STOP_COMMAND,
            "Stop a background command and the programs it started.",
            &[("id", "The id run_command returned")],
        ),
    ]
}

fn read_spec() -> Value {
    let mut spec = spec(
        READ_FILE,
        "Read a text file. Give offset and limit to read only part of a large file.",
        &[("path", "File path")],
    );
    optional(
        &mut spec,
        "offset",
        "integer",
        "First line to read, 1-based",
    );
    optional(&mut spec, "limit", "integer", "Number of lines to read");
    spec
}

fn command_spec() -> Value {
    let mut spec = spec(
        RUN_COMMAND,
        "Run a shell command in the project folder (cmd on Windows, sh elsewhere) and return its exit code and output. Times out after 120 seconds unless background is true. Needs user approval unless auto mode is on and the risk is none.",
        &[
            ("command", "The command line"),
            ("risk", "One of: none (read-only: ls, git status, cargo check, tests), low (changes only build output or caches), medium (changes project files, installs packages, git commit), high (deletes, pushes, touches anything outside the folder, or runs downloaded scripts)"),
        ],
    );
    optional(
        &mut spec,
        "background",
        "boolean",
        "Start the command and return its id at once instead of waiting, for servers, watchers and other long-running commands",
    );
    spec
}

fn optional(spec: &mut Value, key: &str, kind: &str, description: &str) {
    spec["function"]["parameters"]["properties"][key] =
        json!({ "type": kind, "description": description });
}

/// Long files go in parts: the first call writes, the next ones append.
const MAX_WRITE_LINES: usize = 300;

fn write_spec() -> Value {
    let description = format!(
        "Create or overwrite a file, or with append true add to its end. Keep each call under \
         {MAX_WRITE_LINES} lines: write a longer file in parts, the first without append and \
         the rest with append true. Needs user approval."
    );
    let mut spec = spec(
        WRITE_FILE,
        &description,
        &[
            ("path", "File path"),
            ("content", "The file content, or the part to add"),
        ],
    );
    optional(
        &mut spec,
        "append",
        "boolean",
        "Add content to the end of the file instead of replacing it",
    );
    spec
}

/// Flags may come as a boolean or, from some models, as the string "true".
fn flag(arguments: &Value, key: &str) -> bool {
    match &arguments[key] {
        Value::Bool(on) => *on,
        Value::String(text) => text.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// Numbers may come as a number or as a string.
fn number(arguments: &Value, key: &str) -> Option<usize> {
    match &arguments[key] {
        Value::Number(n) => n.as_u64().map(|n| n as usize),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn spec(name: &str, description: &str, params: &[(&str, &str)]) -> Value {
    let properties: serde_json::Map<String, Value> = params
        .iter()
        .map(|(key, about)| {
            (
                key.to_string(),
                json!({ "type": "string", "description": about }),
            )
        })
        .collect();
    let required: Vec<&str> = params.iter().map(|(key, _)| *key).collect();
    json!({
        "type": "function",
        "function": {
            "name": name,
            "description": description,
            "parameters": { "type": "object", "properties": properties, "required": required }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_file_appends_when_asked() {
        let root = std::env::temp_dir().join("goodagent_append_tool_test");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let tools = CodeTools::new(root);
        let first = json!({ "path": "a.txt", "content": "one\n" });
        let more = json!({ "path": "a.txt", "content": "two\n", "append": "true" });
        tools.call(WRITE_FILE, &first).unwrap();
        let preview = tools.preview(WRITE_FILE, &more).unwrap().unwrap();
        assert_eq!(preview.after, "one\ntwo\n");
        tools.call(WRITE_FILE, &more).unwrap();
        assert_eq!(
            tools.call(READ_FILE, &json!({ "path": "a.txt" })).unwrap(),
            "one\ntwo\n"
        );
    }

    #[test]
    fn only_changes_need_approval() {
        assert!(CodeTools::needs_approval(EDIT_FILE));
        assert!(CodeTools::needs_approval(RUN_COMMAND));
        assert!(!CodeTools::needs_approval(READ_FILE));
        assert!(CodeTools::handles(SEARCH));
        assert!(!CodeTools::handles("remember"));
    }

    #[test]
    fn specs_list_every_tool() {
        let names: Vec<String> = file_specs()
            .iter()
            .map(|s| s["function"]["name"].as_str().unwrap().to_string())
            .collect();
        assert!(names.iter().all(|n| CodeTools::handles(n)));
        assert_eq!(names.len(), TOOLS.len());
    }

    #[test]
    fn read_file_takes_a_line_range_as_numbers_or_strings() {
        let root = std::env::temp_dir().join("goodagent_read_range_test");
        let _ = std::fs::remove_dir_all(&root);
        let tools = CodeTools::new(root);
        tools
            .call(
                WRITE_FILE,
                &json!({ "path": "a.txt", "content": "1\n2\n3" }),
            )
            .unwrap();
        let read = |args: Value| tools.call(READ_FILE, &args).unwrap();
        assert_eq!(read(json!({ "path": "a.txt" })), "1\n2\n3");
        assert_eq!(
            read(json!({ "path": "a.txt", "offset": 2, "limit": "1" })),
            "[lines 2-2 of 3]\n2"
        );
    }

    #[test]
    fn background_commands_are_stopped_with_their_workspace() {
        let tools = CodeTools::new(std::env::temp_dir());
        let long = if cfg!(windows) {
            "ping -n 40 127.0.0.1"
        } else {
            "sleep 40"
        };
        let started = tools
            .call(RUN_COMMAND, &json!({ "command": long, "background": true }))
            .unwrap();
        assert!(started.starts_with("Started background command"));
        assert!(jobs::running().iter().any(|job| job.command == long));
        drop(tools);
        assert!(!jobs::running().iter().any(|job| job.command == long));
    }
}
