//! Where other apps keep their MCP servers, and which part of each file lists them.

use std::path::{Path, PathBuf};

use super::formats::Format;

/// Which part of a file holds the servers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pick {
    /// The server lists at these JSON pointers.
    At(&'static [&'static str]),
    /// Claude Code: `mcpServers`, and each project's under `projects`.
    ClaudeCode,
    /// Gemini CLI: `mcpServers`, where a bare `url` means the SSE transport.
    Gemini,
    /// OpenHands: transport lists in the object at this JSON pointer.
    OpenHands(&'static str),
}

pub struct Source {
    pub app: String,
    pub path: PathBuf,
    pub format: Format,
    pub pick: Pick,
}

const MCP_SERVERS: Pick = Pick::At(&["/mcpServers"]);

/// The user's home and config folders, and the project folders open in GoodAgent.
pub struct Places<'a> {
    pub home: &'a Path,
    pub config: &'a Path,
    pub projects: &'a [PathBuf],
}

pub fn all(places: &Places) -> Vec<Source> {
    let mut sources = user_sources(places.home, places.config);
    for project in places.projects {
        sources.extend(project_sources(project));
    }
    sources.extend(continue_blocks(places.home));
    sources
}

fn source(app: &str, path: PathBuf, format: Format, pick: Pick) -> Source {
    Source {
        app: app.to_string(),
        path,
        format,
        pick,
    }
}

fn user_sources(home: &Path, config: &Path) -> Vec<Source> {
    let json = |app: &str, path: PathBuf, pick: Pick| source(app, path, Format::Json, pick);
    let vscode = config.join("Code").join("User");
    let storage = vscode.join("globalStorage");
    vec![
        json("Claude Code", home.join(".claude.json"), Pick::ClaudeCode),
        json("Claude Code (managed)", managed_mcp(), MCP_SERVERS),
        source(
            "OpenHands",
            home.join(".openhands/config.toml"),
            Format::Toml,
            Pick::OpenHands("/mcp"),
        ),
        json(
            "OpenHands",
            home.join(".openhands/settings.json"),
            Pick::OpenHands("/mcp_config"),
        ),
        json("OpenHands", home.join(".openhands/mcp.json"), MCP_SERVERS),
        json(
            "Claude Desktop",
            config.join("Claude").join("claude_desktop_config.json"),
            MCP_SERVERS,
        ),
        json("Cursor", home.join(".cursor").join("mcp.json"), MCP_SERVERS),
        json("VS Code", vscode.join("mcp.json"), Pick::At(&["/servers"])),
        json(
            "VS Code",
            vscode.join("settings.json"),
            Pick::At(&["/mcp/servers"]),
        ),
        json(
            "Cline",
            storage.join("saoudrizwan.claude-dev/settings/cline_mcp_settings.json"),
            MCP_SERVERS,
        ),
        json(
            "Roo Code",
            storage.join("rooveterinaryinc.roo-cline/settings/mcp_settings.json"),
            MCP_SERVERS,
        ),
        json(
            "Windsurf",
            home.join(".codeium/windsurf/mcp_config.json"),
            MCP_SERVERS,
        ),
        json(
            "Gemini CLI",
            home.join(".gemini/settings.json"),
            Pick::Gemini,
        ),
        json("Oh My Pi", home.join(".omp/agent/mcp.json"), MCP_SERVERS),
        json("Pi", home.join(".pi/agent/mcp.json"), MCP_SERVERS),
        json(
            "opencode",
            home.join(".config/opencode/opencode.json"),
            Pick::At(&["/mcp"]),
        ),
        json(
            "opencode",
            home.join(".config/opencode/opencode.jsonc"),
            Pick::At(&["/mcp"]),
        ),
        json(
            "Zed",
            zed_settings(home, config),
            Pick::At(&["/context_servers"]),
        ),
        json("Kiro", home.join(".kiro/settings/mcp.json"), MCP_SERVERS),
        json("Amazon Q", home.join(".aws/amazonq/mcp.json"), MCP_SERVERS),
        json("LM Studio", home.join(".lmstudio/mcp.json"), MCP_SERVERS),
        source(
            "Codex",
            home.join(".codex/config.toml"),
            Format::Toml,
            Pick::At(&["/mcp_servers"]),
        ),
        source(
            "Hermes",
            home.join(".hermes/config.yaml"),
            Format::Yaml,
            Pick::At(&["/mcp_servers"]),
        ),
        source(
            "Continue",
            home.join(".continue/config.yaml"),
            Format::Yaml,
            MCP_SERVERS,
        ),
    ]
}

/// Claude Code's servers set by an administrator for everyone on the machine.
fn managed_mcp() -> PathBuf {
    let folder = if cfg!(windows) {
        r"C:\Program Files\ClaudeCode"
    } else if cfg!(target_os = "macos") {
        "/Library/Application Support/ClaudeCode"
    } else {
        "/etc/claude-code"
    };
    Path::new(folder).join("managed-mcp.json")
}

/// Zed keeps settings in the config folder on Windows and in `~/.config/zed` elsewhere.
fn zed_settings(home: &Path, config: &Path) -> PathBuf {
    if cfg!(windows) {
        config.join("Zed").join("settings.json")
    } else {
        home.join(".config/zed/settings.json")
    }
}

fn project_sources(project: &Path) -> Vec<Source> {
    let name = project
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let app = |tool: &str| format!("{tool} · {name}");
    let json = |tool: &str, path: &str, pick: Pick| {
        source(&app(tool), project.join(path), Format::Json, pick)
    };
    vec![
        json("Claude Code", ".mcp.json", MCP_SERVERS),
        json("Cursor", ".cursor/mcp.json", MCP_SERVERS),
        json("VS Code", ".vscode/mcp.json", Pick::At(&["/servers"])),
        json("Gemini CLI", ".gemini/settings.json", Pick::Gemini),
        json("Oh My Pi", ".omp/mcp.json", MCP_SERVERS),
        json("Pi", ".pi/mcp.json", MCP_SERVERS),
        json("opencode", "opencode.json", Pick::At(&["/mcp"])),
        json("Kiro", ".kiro/settings/mcp.json", MCP_SERVERS),
        json("Roo Code", ".roo/mcp.json", MCP_SERVERS),
    ]
}

/// Continue's `~/.continue/mcpServers` folder: one YAML or JSON block per file.
fn continue_blocks(home: &Path) -> Vec<Source> {
    let Ok(files) = std::fs::read_dir(home.join(".continue").join("mcpServers")) else {
        return Vec::new();
    };
    files
        .filter_map(|file| file.ok().map(|f| f.path()))
        .filter_map(|path| {
            let format = match path.extension()?.to_str()? {
                "yaml" | "yml" => Format::Yaml,
                "json" => Format::Json,
                _ => return None,
            };
            Some(source("Continue", path, format, MCP_SERVERS))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_is_looked_for_in_home_config_and_projects() {
        let projects = [PathBuf::from("/work/app")];
        let places = Places {
            home: Path::new("/home/u"),
            config: Path::new("/home/u/.config"),
            projects: &projects,
        };
        let sources = all(&places);
        let has = |app: &str| sources.iter().any(|s| s.app == app);
        for app in [
            "Claude Code",
            "Cursor",
            "VS Code",
            "Codex",
            "Hermes",
            "Oh My Pi",
            "Zed",
            "Claude Code (managed)",
            "OpenHands",
        ] {
            assert!(has(app), "{app}");
        }
        let managed = sources
            .iter()
            .find(|s| s.app == "Claude Code (managed)")
            .unwrap();
        assert!(managed.path.ends_with("managed-mcp.json"));
        assert!(
            has("Claude Code · app"),
            "project files are labelled with the project"
        );
        let codex = sources.iter().find(|s| s.app == "Codex").unwrap();
        assert_eq!(codex.format, Format::Toml);
    }
}
