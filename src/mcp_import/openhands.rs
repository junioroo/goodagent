//! OpenHands lists servers by transport: `sse_servers`, `shttp_servers` and `stdio_servers`.

use serde_json::Value;

use super::entry;
use crate::config::{EnvVar, McpServerConfig, McpTransport};

/// The servers in an OpenHands `mcp` table (config.toml) or `mcp_config` object (settings.json).
pub fn servers(mcp: &Value) -> Vec<McpServerConfig> {
    let remote = |key: &str, transport| {
        list(&mcp[key])
            .iter()
            .filter_map(move |item| remote_server(item, transport))
            .collect::<Vec<_>>()
    };
    let mut servers = remote("sse_servers", McpTransport::Sse);
    servers.extend(remote("shttp_servers", McpTransport::Http));
    servers.extend(entry::servers(&mcp["stdio_servers"]));
    servers
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// A bare URL or `{ url, api_key }`, named after the URL's host.
fn remote_server(item: &Value, transport: McpTransport) -> Option<McpServerConfig> {
    let url = item.as_str().or_else(|| item["url"].as_str())?.trim();
    if url.is_empty() {
        return None;
    }
    let headers = item["api_key"]
        .as_str()
        .map(|key| EnvVar {
            key: "Authorization".into(),
            value: format!("Bearer {key}"),
        })
        .into_iter()
        .collect();
    Some(McpServerConfig {
        name: host(url).to_string(),
        transport,
        url: url.to_string(),
        headers,
        enabled: true,
        ..Default::default()
    })
}

fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', ':', '?']).next().unwrap_or(rest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::McpTransport;
    use crate::mcp_import::formats::{self, Format};

    #[test]
    fn each_transport_list_becomes_servers() {
        let toml = r#"
[mcp]
sse_servers = ["https://events.example.com/sse", { url = "https://other.example.com/sse", api_key = "k" }]
shttp_servers = [{ url = "https://api.example.com/mcp" }]
stdio_servers = [{ name = "fetch", command = "uvx", args = ["mcp-server-fetch"], env = { DEBUG = "1" } }]
"#;
        let value = formats::parse(toml, Format::Toml).unwrap();
        let servers = servers(&value["mcp"]);
        let found: Vec<(&str, McpTransport)> = servers
            .iter()
            .map(|s| (s.name.as_str(), s.transport))
            .collect();
        assert_eq!(
            found,
            [
                ("events.example.com", McpTransport::Sse),
                ("other.example.com", McpTransport::Sse),
                ("api.example.com", McpTransport::Http),
                ("fetch", McpTransport::Stdio),
            ]
        );
        assert!(servers.iter().all(|s| s.enabled));
        assert_eq!(servers[1].headers[0].value, "Bearer k");
        assert_eq!(servers[3].args, ["mcp-server-fetch"]);
        assert_eq!(servers[3].env[0].key, "DEBUG");
    }
}
