//! MCP servers that come with installed Claude Code plugins.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::Value;

use super::entry;
use super::formats::{self, Format};
use crate::config::McpServerConfig;

const ROOT_VAR: &str = "${CLAUDE_PLUGIN_ROOT}";

/// An installed plugin: its name and the folder of its installed version.
pub struct Plugin {
    pub name: String,
    pub folder: PathBuf,
}

/// The plugins in `root/cache/<marketplace>/<plugin>/<version>`, newest live version each.
pub fn installed(root: &Path) -> Vec<Plugin> {
    folders(&root.join("cache"))
        .into_iter()
        .flat_map(|marketplace| folders(&marketplace))
        .filter_map(|plugin| {
            Some(Plugin {
                name: plugin.file_name()?.to_string_lossy().into_owned(),
                folder: newest_version(&plugin)?,
            })
        })
        .collect()
}

fn folders(path: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(path) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect()
}

/// Versions with an `.orphaned_at` marker are left over from an update or uninstall.
fn newest_version(plugin: &Path) -> Option<PathBuf> {
    folders(plugin)
        .into_iter()
        .filter(|v| !v.join(".orphaned_at").exists())
        .max_by_key(|v| v.metadata().and_then(|m| m.modified()).ok())
}

/// The plugin's servers: `.mcp.json`, then the manifest's `mcpServers` (an inline map, a
/// `./file.json` path, or a list of both); a later name replaces an earlier one.
pub fn servers(folder: &Path) -> Result<Vec<McpServerConfig>> {
    let mut maps = Vec::new();
    let mcp_json = folder.join(".mcp.json");
    if mcp_json.is_file() {
        maps.push(read_map(&mcp_json)?);
    }
    let manifest = folder.join(".claude-plugin").join("plugin.json");
    if manifest.is_file() {
        for item in as_list(take_servers(read_json(&manifest)?)) {
            maps.extend(declared_map(folder, item)?);
        }
    }
    let mut servers: Vec<McpServerConfig> = Vec::new();
    for server in maps.iter().flat_map(entry::servers) {
        servers.retain(|s| s.name != server.name);
        servers.push(fill_root(server, folder));
    }
    Ok(servers)
}

fn as_list(value: Value) -> Vec<Value> {
    match value {
        Value::Array(items) => items,
        Value::Null => Vec::new(),
        other => vec![other],
    }
}

/// An inline map, or the map in a `.json` file; bundles (`.mcpb`, `.dxt`, URLs) are skipped.
fn declared_map(folder: &Path, item: Value) -> Result<Option<Value>> {
    match item {
        Value::String(path) if path.ends_with(".json") && !path.contains("://") => {
            Ok(Some(read_map(&folder.join(path))?))
        }
        Value::Object(_) => Ok(Some(item)),
        _ => Ok(None),
    }
}

fn read_json(path: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(path).with_context(|| path.display().to_string())?;
    formats::parse(&text, Format::Json).with_context(|| path.display().to_string())
}

/// The servers map of a file: under `mcpServers`, or the whole file.
fn read_map(path: &Path) -> Result<Value> {
    let value = read_json(path)?;
    Ok(if value.get("mcpServers").is_some() {
        take_servers(value)
    } else {
        value
    })
}

fn take_servers(mut value: Value) -> Value {
    value
        .get_mut("mcpServers")
        .map(Value::take)
        .unwrap_or_default()
}

fn fill_root(mut server: McpServerConfig, folder: &Path) -> McpServerConfig {
    let root = folder.to_string_lossy();
    let fill = |text: &mut String| *text = text.replace(ROOT_VAR, &root);
    fill(&mut server.command);
    server.args.iter_mut().for_each(fill);
    server.env.iter_mut().for_each(|var| fill(&mut var.value));
    server
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::McpTransport;
    use std::fs;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn fake_plugins(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("goodagent_plugins_{name}"));
        let _ = fs::remove_dir_all(&root);
        let plugin = root.join("cache/market/deploy");
        write(&plugin.join("0.9.0/.orphaned_at"), "");
        write(
            &plugin.join("0.9.0/.mcp.json"),
            r#"{ "mcpServers": { "old": { "command": "x" } } }"#,
        );
        let current = plugin.join("1.0.0");
        write(
            &current.join(".mcp.json"),
            r#"{ "mcpServers": { "api": { "command": "${CLAUDE_PLUGIN_ROOT}/bin/api", "args": ["${CLAUDE_PLUGIN_ROOT}/conf"], "env": { "DIR": "${CLAUDE_PLUGIN_ROOT}" } } } }"#,
        );
        write(
            &current.join(".claude-plugin/plugin.json"),
            r#"{ "name": "deploy", "mcpServers": ["./more.json", { "inline": { "type": "http", "url": "https://h/mcp" } }, "./bundle.mcpb"] }"#,
        );
        write(
            &current.join("more.json"),
            r#"{ "docs": { "command": "uvx" } }"#,
        );
        root
    }

    #[test]
    fn installed_plugins_skip_versions_marked_for_removal() {
        let root = fake_plugins("installed");
        let plugins = installed(&root);
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0].name, "deploy");
        assert!(plugins[0].folder.ends_with("1.0.0"));
    }

    #[test]
    fn a_plugins_servers_come_from_its_mcp_json_and_manifest_with_its_root_filled_in() {
        let root = fake_plugins("servers");
        let folder = root.join("cache/market/deploy/1.0.0");
        let servers = servers(&folder).unwrap();
        let names: Vec<&str> = servers.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["api", "docs", "inline"]);
        let base = folder.to_string_lossy();
        assert_eq!(servers[0].command, format!("{base}/bin/api"));
        assert_eq!(servers[0].args, [format!("{base}/conf")]);
        assert_eq!(servers[0].env[0].value, base);
        assert_eq!(servers[2].transport, McpTransport::Http);
    }
}
