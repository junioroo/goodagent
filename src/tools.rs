use std::collections::HashMap;

use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};

use crate::config::{McpServerConfig, Settings};
use crate::html;
use crate::mcp::{McpClient, McpTool};
use crate::memory::{self, Source};
use crate::{python, web};

const MAX_TOOL_NAME: usize = 64;
pub const STRIP_HTML: &str = "strip_html";
pub const REMEMBER: &str = "remember";
const STRIPPED_NOTE: &str = "[HTML converted to plain text]
";

struct Route {
    client: usize,
    tool: String,
}

/// All tools from the enabled MCP servers, exposed to the LLM as `server__tool` functions,
/// plus the built-in `strip_html`, `remember` and web tools.
pub struct Toolbox {
    clients: Vec<McpClient>,
    routes: HashMap<String, Route>,
    pub specs: Vec<Value>,
    /// SearXNG address for `web_search`; empty when search is off.
    searxng: String,
    /// The code-mode project folder, for `remember` with scope project.
    project: Option<String>,
}

impl Toolbox {
    /// Connects every enabled server; failures are reported through `on_error` and skipped.
    pub fn connect(settings: &Settings, mut on_error: impl FnMut(String)) -> Self {
        let mut specs = vec![strip_html_spec(), remember_spec(), python::spec()];
        specs.extend(web::specs(&settings.searxng_url));
        let mut toolbox = Self {
            clients: Vec::new(),
            routes: HashMap::new(),
            specs,
            searxng: settings.searxng_url.clone(),
            project: None,
        };
        for server in settings.mcp_servers.iter().filter(|s| s.enabled) {
            if let Err(err) = toolbox.add_server(server) {
                on_error(format!("MCP server `{}`: {err:#}", server.name));
            }
        }
        toolbox
    }

    pub fn set_project(&mut self, project: Option<String>) {
        self.project = project;
    }

    pub fn count(&self) -> usize {
        self.specs.len()
    }

    /// One `- name: description` line per tool, for the planner prompt.
    pub fn describe(&self) -> String {
        self.specs
            .iter()
            .map(|spec| {
                let function = &spec["function"];
                format!(
                    "- {}: {}",
                    function["name"].as_str().unwrap_or_default(),
                    function["description"].as_str().unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Runs a tool. HTML in MCP results is converted to plain text before the model sees it.
    pub fn call(&mut self, name: &str, raw_arguments: &str) -> Result<String> {
        let arguments = parse_arguments(raw_arguments)?;
        if name == STRIP_HTML {
            let input = arguments["html"].as_str().unwrap_or_default();
            return Ok(html::strip(input));
        }
        let text = |key: &str| arguments[key].as_str().unwrap_or_default();
        match name {
            REMEMBER => return remember(&arguments, self.project.as_deref()),
            python::RUN_PYTHON => return python::run(text("code")),
            web::FETCH => return web::fetch(text("url")),
            web::SEARCH => return web::search(&self.searxng, text("query")),
            _ => {}
        }
        let route = self
            .routes
            .get(name)
            .ok_or_else(|| anyhow!("unknown tool `{name}`"))?;
        let output = self.clients[route.client].call_tool(&route.tool, arguments)?;
        Ok(strip_if_html(output))
    }

    fn add_server(&mut self, server: &McpServerConfig) -> Result<()> {
        let mut client = McpClient::connect(server)?;
        let tools = client.list_tools()?;
        let index = self.clients.len();
        self.clients.push(client);
        for tool in tools {
            self.register(index, &server.name, tool);
        }
        Ok(())
    }

    fn register(&mut self, client: usize, server: &str, tool: McpTool) {
        let name = function_name(server, &tool.name);
        self.specs.push(json!({
            "type": "function",
            "function": {
                "name": name,
                "description": tool.description,
                "parameters": tool.input_schema,
            }
        }));
        self.routes.insert(
            name,
            Route {
                client,
                tool: tool.name,
            },
        );
    }
}

/// The tools without `strip_html`, for code mode, where HTML results are converted anyway.
pub fn without_html_tool(mut specs: Vec<Value>) -> Vec<Value> {
    specs.retain(|spec| spec["function"]["name"] != STRIP_HTML);
    specs
}

fn strip_html_spec() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": STRIP_HTML,
            "description": "Convert HTML to readable plain text (removes tags, scripts, styles and comments, decodes entities). Use it on raw HTML you got without a tool, e.g. pasted in the input. Tool results that are HTML are already converted automatically.",
            "parameters": {
                "type": "object",
                "properties": { "html": { "type": "string", "description": "The HTML to convert" } },
                "required": ["html"]
            }
        }
    })
}

fn remember_spec() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": REMEMBER,
            "description": "Save one short learning to long-term memory so future runs and chats can use it, e.g. how a website or tool behaves, what access or login method worked, or a pitfall to avoid. Keep it to one reusable sentence. Never save passwords, API keys, tokens or other secrets, and never save personal data.",
            "parameters": {
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "The learning, one sentence" },
                    "scope": {
                        "type": "string",
                        "enum": ["global", "project"],
                        "description": "project: only useful in the current project folder (its code, build, tests or layout), used in code mode; global (default): helps unrelated tasks too"
                    }
                },
                "required": ["text"]
            }
        }
    })
}

/// Saves to the project when asked and there is one (code mode), otherwise globally.
fn remember(arguments: &Value, project: Option<&str>) -> Result<String> {
    let text = arguments["text"].as_str().unwrap_or_default();
    let scope = project.filter(|_| arguments["scope"].as_str() == Some("project"));
    let reply = match (memory::remember(text, Source::Tool, scope)?, scope) {
        (true, Some(_)) => "Saved to this project's memory.",
        (true, None) => "Saved to global memory.",
        (false, _) => "Not saved: empty or already in memory.",
    };
    Ok(reply.to_string())
}

fn strip_if_html(output: String) -> String {
    if html::looks_like_html(&output) {
        format!("{STRIPPED_NOTE}{}", html::strip(&output))
    } else {
        output
    }
}

/// OpenAI-style function names must match `^[a-zA-Z0-9_-]{1,64}$`.
pub fn function_name(server: &str, tool: &str) -> String {
    format!("{server}__{tool}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(MAX_TOOL_NAME)
        .collect()
}

pub fn parse_arguments(raw: &str) -> Result<Value> {
    if raw.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(raw).context(
        "tool arguments are not valid JSON; the call was probably cut off for being too long. \
         Send long content in smaller parts (write_file with append true)",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// strip_html was sent with every code request though tool results are converted anyway.
    #[test]
    fn code_mode_drops_the_html_tool_only() {
        let specs = without_html_tool(vec![strip_html_spec(), remember_spec()]);
        let names: Vec<_> = specs
            .iter()
            .map(|s| s["function"]["name"].clone())
            .collect();
        assert_eq!(names, vec![json!(REMEMBER)]);
    }
}
