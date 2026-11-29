//! Finds MCP servers set up in other apps (Claude Code, Cursor, VS Code, Codex, Hermes, Oh My
//! Pi and more) so they can be added to GoodAgent, and reads pasted config snippets.

mod entry;
mod formats;
mod openhands;
mod plugins;
mod sources;

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use serde_json::Value;

use crate::config::{McpServerConfig, McpTransport};
pub use formats::Format;
use sources::{Pick, Places, Source};

/// A server found in another app's config.
pub struct Found {
    /// The app, and the project for project files, e.g. "Cursor" or "Claude Code · api".
    pub app: String,
    pub file: PathBuf,
    pub server: McpServerConfig,
}

/// A file that exists but couldn't be read.
pub struct Problem {
    pub app: String,
    pub file: PathBuf,
    pub error: String,
}

/// Every server in every known config file on this machine and in `projects`.
pub fn scan(projects: &[PathBuf]) -> (Vec<Found>, Vec<Problem>) {
    let home = dirs::home_dir().unwrap_or_default();
    let config = dirs::config_dir().unwrap_or_else(|| home.join(".config"));
    let places = Places {
        home: &home,
        config: &config,
        projects,
    };
    let (mut found, mut problems) = (Vec::new(), Vec::new());
    for source in sources::all(&places)
        .into_iter()
        .filter(|s| s.path.is_file())
    {
        match read(&source) {
            Ok(servers) => found.extend(servers.into_iter().map(|server| Found {
                app: source.app.clone(),
                file: source.path.clone(),
                server,
            })),
            Err(err) => problems.push(Problem {
                app: source.app.clone(),
                file: source.path.clone(),
                error: format!("{err:#}"),
            }),
        }
    }
    plugin_servers(&home, &mut found, &mut problems);
    (found, problems)
}

fn read(source: &Source) -> Result<Vec<McpServerConfig>> {
    let text = std::fs::read_to_string(&source.path)?;
    let value = formats::parse(&text, source.format)?;
    Ok(pick(&value, source.pick))
}

fn pick(value: &Value, pick: Pick) -> Vec<McpServerConfig> {
    match pick {
        Pick::At(pointers) => pointers
            .iter()
            .filter_map(|p| value.pointer(p))
            .flat_map(entry::servers)
            .collect(),
        Pick::ClaudeCode => claude_code(value),
        Pick::Gemini => entry::servers(&gemini_types(&value["mcpServers"])),
        Pick::OpenHands(pointer) => value
            .pointer(pointer)
            .map(openhands::servers)
            .unwrap_or_default(),
    }
}

/// Servers that come with installed Claude Code plugins, labelled with the plugin.
fn plugin_servers(home: &Path, found: &mut Vec<Found>, problems: &mut Vec<Problem>) {
    for plugin in plugins::installed(&home.join(".claude").join("plugins")) {
        let app = format!("Claude Code · plugin {}", plugin.name);
        match plugins::servers(&plugin.folder) {
            Ok(servers) => found.extend(servers.into_iter().map(|server| Found {
                app: app.clone(),
                file: plugin.folder.clone(),
                server,
            })),
            Err(err) => problems.push(Problem {
                app,
                file: plugin.folder,
                error: format!("{err:#}"),
            }),
        }
    }
}

/// The user's servers and every project's, named after the project when they'd clash.
fn claude_code(value: &Value) -> Vec<McpServerConfig> {
    let mut servers = entry::servers(&value["mcpServers"]);
    let projects = value["projects"].as_object().into_iter().flatten();
    for (path, project) in projects {
        let name = Path::new(path)
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        for mut server in entry::servers(&project["mcpServers"]) {
            if servers.iter().any(|s| s.name == server.name) {
                server.name = format!("{} ({name})", server.name);
            }
            servers.push(server);
        }
    }
    servers
}

/// Gemini CLI uses `httpUrl` for Streamable HTTP and `url` for the SSE transport.
fn gemini_types(servers: &Value) -> Value {
    let mut servers = servers.clone();
    for entry in servers
        .as_object_mut()
        .into_iter()
        .flat_map(|m| m.values_mut())
    {
        if let Some(entry) = entry.as_object_mut() {
            if entry.contains_key("url") && !entry.contains_key("type") {
                entry.insert("type".into(), "sse".into());
            }
        }
    }
    servers
}

/// Servers from text pasted from any app: a whole config with `mcpServers`, `servers`,
/// `mcp_servers`, `context_servers` or `mcp`, a bare map of servers, or a single entry.
pub fn parse_pasted(text: &str) -> Result<Vec<McpServerConfig>> {
    let value = [Format::Json, Format::Yaml, Format::Toml]
        .into_iter()
        .find_map(|format| formats::parse(text, format).ok().filter(Value::is_object))
        .ok_or_else(|| anyhow::anyhow!("not JSON, YAML or TOML"))?;
    let keys = [
        "/mcpServers",
        "/servers",
        "/mcp_servers",
        "/context_servers",
        "/mcp/servers",
        "/mcp",
    ];
    let mut servers: Vec<McpServerConfig> = keys
        .iter()
        .filter_map(|k| value.pointer(k))
        .flat_map(entry::servers)
        .collect();
    if servers.is_empty() {
        servers = entry::servers(&value);
    }
    if servers.is_empty() {
        servers.extend(entry::server("pasted", &value));
    }
    if servers.is_empty() {
        bail!("no MCP servers found in it");
    }
    Ok(servers)
}

/// Whether GoodAgent already has this server: the same name, command line or URL.
pub fn already_added(server: &McpServerConfig, existing: &[McpServerConfig]) -> bool {
    existing.iter().any(|e| {
        e.name == server.name
            || match (e.transport, server.transport) {
                (McpTransport::Stdio, McpTransport::Stdio) => {
                    e.command == server.command && e.args == server.args
                }
                (McpTransport::Stdio, _) | (_, McpTransport::Stdio) => false,
                _ => e.url == server.url,
            }
    })
}

/// The servers to add, without the ones already there or listed twice.
pub fn new_servers<'a>(
    picked: impl IntoIterator<Item = &'a McpServerConfig>,
    existing: &[McpServerConfig],
) -> Vec<McpServerConfig> {
    let mut added: Vec<McpServerConfig> = Vec::new();
    for server in picked {
        let known: Vec<McpServerConfig> = existing.iter().chain(&added).cloned().collect();
        if !already_added(server, &known) {
            added.push(server.clone());
        }
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn claude_code_project_servers_are_found_and_renamed_on_clashes() {
        let value = json!({
            "mcpServers": { "docs": { "command": "a" } },
            "projects": { "/work/api": { "mcpServers": { "docs": { "command": "b" }, "db": { "command": "c" } } } }
        });
        let names: Vec<String> = claude_code(&value).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["docs", "db", "docs (api)"]);
    }

    #[test]
    fn gemini_bare_urls_use_sse_and_http_urls_streamable_http() {
        let value = json!({ "mcpServers": {
            "old": { "url": "https://x/events" },
            "new": { "httpUrl": "https://x/mcp" }
        } });
        let servers = pick(&value, Pick::Gemini);
        let kind = |name: &str| servers.iter().find(|s| s.name == name).unwrap().transport;
        assert_eq!(kind("old"), McpTransport::Sse);
        assert_eq!(kind("new"), McpTransport::Http);
    }

    #[test]
    fn pasted_snippets_in_any_shape_give_servers() {
        let whole = r#"{ "mcpServers": { "a": { "command": "x" } } }"#;
        assert_eq!(parse_pasted(whole).unwrap()[0].name, "a");
        let bare = r#"{ "b": { "url": "https://h/mcp" } }"#;
        assert_eq!(parse_pasted(bare).unwrap()[0].name, "b");
        let single = r#"{ "command": "npx", "args": ["s"] }"#;
        assert_eq!(parse_pasted(single).unwrap()[0].name, "pasted");
        let yaml = "mcp_servers:\n  c:\n    command: uvx\n";
        assert_eq!(parse_pasted(yaml).unwrap()[0].name, "c");
        assert!(parse_pasted("{ \"x\": 1 }").is_err());
    }

    #[test]
    fn servers_already_there_or_picked_twice_are_skipped() {
        let local = |name: &str, command: &str| McpServerConfig {
            name: name.into(),
            command: command.into(),
            ..Default::default()
        };
        let existing = [local("docs", "npx")];
        let picked = [
            local("docs", "other"),
            local("copy", "npx"),
            local("db", "uvx"),
            local("db2", "uvx"),
        ];
        let added = new_servers(&picked, &existing);
        let names: Vec<&str> = added.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["db"]);
    }
}
