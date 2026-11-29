//! One server entry from another tool's config, in any of the shapes those tools use, turned
//! into GoodAgent's server settings.

use serde_json::{Map, Value};

use crate::config::{EnvVar, McpServerConfig, McpTransport};

/// The servers under `servers`: an object keyed by name, or a list of entries with a `name`.
pub fn servers(servers: &Value) -> Vec<McpServerConfig> {
    match servers {
        Value::Object(map) => map
            .iter()
            .filter_map(|(name, entry)| server(name, entry))
            .collect(),
        Value::Array(list) => list
            .iter()
            .filter_map(|entry| server(entry["name"].as_str()?, entry))
            .collect(),
        _ => Vec::new(),
    }
}

/// None for an entry with neither a command nor a URL.
pub fn server(name: &str, entry: &Value) -> Option<McpServerConfig> {
    let entry = entry.as_object()?;
    let url = text(entry, &["url", "serverUrl", "httpUrl"]);
    let (command, args) = command(entry);
    if url.is_empty() && command.is_empty() {
        return None;
    }
    let transport = transport(entry, &url);
    Some(McpServerConfig {
        name: name.to_string(),
        transport,
        command: if transport == McpTransport::Stdio {
            command
        } else {
            String::new()
        },
        args: if transport == McpTransport::Stdio {
            args
        } else {
            Vec::new()
        },
        env: pairs(entry, &["env", "environment"]),
        url: if transport == McpTransport::Stdio {
            String::new()
        } else {
            url
        },
        headers: headers(entry),
        enabled: enabled(entry),
    })
}

/// The program and its arguments: `command` with `args`, opencode's command list, or Zed's
/// `{ path, args }`.
fn command(entry: &Map<String, Value>) -> (String, Vec<String>) {
    let mut args = strings(entry.get("args"));
    match entry.get("command") {
        Some(Value::String(command)) => (command.clone(), args),
        Some(Value::Array(parts)) => {
            let mut parts = strings(Some(&Value::Array(parts.clone())));
            let program = if parts.is_empty() {
                String::new()
            } else {
                parts.remove(0)
            };
            parts.extend(args);
            (program, parts)
        }
        Some(Value::Object(zed)) => {
            args = strings(zed.get("args"));
            (
                zed.get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                args,
            )
        }
        _ => (String::new(), args),
    }
}

fn transport(entry: &Map<String, Value>, url: &str) -> McpTransport {
    let kind = text(entry, &["type", "transport"]).to_lowercase();
    match kind.as_str() {
        "sse" => McpTransport::Sse,
        "http" | "streamable-http" | "streamablehttp" | "streamable_http" | "remote" => {
            McpTransport::Http
        }
        _ if url.is_empty() => McpTransport::Stdio,
        _ if url.trim_end_matches('/').ends_with("/sse") => McpTransport::Sse,
        _ => McpTransport::Http,
    }
}

/// Headers as written, plus Codex's `bearer_token_env_var` as an Authorization header.
fn headers(entry: &Map<String, Value>) -> Vec<EnvVar> {
    let mut headers = pairs(entry, &["headers", "http_headers", "requestInit"]);
    if let Some(var) = entry.get("bearer_token_env_var").and_then(Value::as_str) {
        headers.push(EnvVar {
            key: "Authorization".into(),
            value: format!("Bearer ${{{var}}}"),
        });
    }
    headers
}

fn enabled(entry: &Map<String, Value>) -> bool {
    let disabled = entry
        .get("disabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let enabled = entry
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    enabled && !disabled
}

/// The first of `keys` holding text.
fn text(entry: &Map<String, Value>, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|k| entry.get(*k).and_then(Value::as_str))
        .unwrap_or("")
        .trim()
        .to_string()
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|v| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .collect()
}

/// Key/value pairs from the first of `keys` that is an object; a nested `headers` object
/// (fetch-style `requestInit`) is looked into too.
fn pairs(entry: &Map<String, Value>, keys: &[&str]) -> Vec<EnvVar> {
    let Some(map) = keys
        .iter()
        .find_map(|k| entry.get(*k).and_then(Value::as_object))
    else {
        return Vec::new();
    };
    let map = map.get("headers").and_then(Value::as_object).unwrap_or(map);
    map.iter()
        .map(|(key, value)| EnvVar {
            key: key.clone(),
            value: match value {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn one(entry: Value) -> McpServerConfig {
        server("s", &entry).expect("a server")
    }

    #[test]
    fn a_local_server_keeps_command_args_and_env() {
        let s = one(json!({ "command": "npx", "args": ["-y", "pkg"], "env": { "KEY": "v" } }));
        assert_eq!(s.transport, McpTransport::Stdio);
        assert_eq!((s.command.as_str(), s.args.len()), ("npx", 2));
        assert_eq!(s.env[0].key, "KEY");
        assert!(s.enabled);
    }

    #[test]
    fn remote_servers_get_their_transport_from_type_or_url() {
        let http = one(json!({ "type": "http", "url": "https://x/mcp", "headers": { "A": "b" } }));
        assert_eq!(
            (http.transport, http.headers.len()),
            (McpTransport::Http, 1)
        );
        assert!(http.command.is_empty());
        let sse = one(json!({ "url": "https://x/sse" }));
        assert_eq!(sse.transport, McpTransport::Sse);
        let windsurf = one(json!({ "serverUrl": "https://x/mcp" }));
        assert_eq!(windsurf.transport, McpTransport::Http);
    }

    #[test]
    fn opencode_and_zed_commands_are_split_into_program_and_args() {
        let open =
            one(json!({ "type": "local", "command": ["uvx", "srv"], "environment": { "K": "1" } }));
        assert_eq!(
            (open.command.as_str(), open.args.clone()),
            ("uvx", vec!["srv".to_string()])
        );
        assert_eq!(open.env[0].key, "K");
        let zed = one(json!({ "command": { "path": "node", "args": ["s.js"] } }));
        assert_eq!((zed.command.as_str(), zed.args.len()), ("node", 1));
    }

    #[test]
    fn codex_bearer_variables_become_an_authorization_header() {
        let s = one(json!({ "url": "https://x/mcp", "bearer_token_env_var": "TOKEN" }));
        assert_eq!(s.headers[0].value, "Bearer ${TOKEN}");
    }

    #[test]
    fn disabled_entries_import_turned_off_and_empty_ones_not_at_all() {
        assert!(!one(json!({ "command": "x", "disabled": true })).enabled);
        assert!(server("s", &json!({ "note": "nothing" })).is_none());
        let list = servers(&json!([{ "name": "a", "command": "x" }, { "command": "nameless" }]));
        assert_eq!(list.len(), 1);
    }
}
