//! Reads a config file as JSON values, whatever it was written in: JSON with comments and
//! trailing commas (VS Code, Zed), TOML (Codex) or YAML (Hermes, Continue).

use anyhow::{Context, Result};
use serde_json::{Map, Number, Value};
use yaml_rust::{Yaml, YamlLoader};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Json,
    Toml,
    Yaml,
}

pub fn parse(text: &str, format: Format) -> Result<Value> {
    match format {
        Format::Json => serde_json::from_str(&strip_jsonc(text)).context("not valid JSON"),
        Format::Toml => {
            let value: toml::Value = toml::from_str(text).context("not valid TOML")?;
            serde_json::to_value(value).context("TOML that doesn't fit JSON")
        }
        Format::Yaml => {
            let docs = YamlLoader::load_from_str(text).context("not valid YAML")?;
            Ok(docs.first().map_or(Value::Null, yaml_to_json))
        }
    }
}

/// Drops `//` and `/* */` comments and trailing commas outside strings.
fn strip_jsonc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => skip_line(&mut chars),
            ('/', Some('*')) => skip_block(&mut chars),
            _ => out.push(c),
        }
    }
    drop_trailing_commas(&out)
}

fn skip_line(chars: &mut std::iter::Peekable<std::str::Chars>) {
    for c in chars.by_ref() {
        if c == '\n' {
            break;
        }
    }
}

fn skip_block(chars: &mut std::iter::Peekable<std::str::Chars>) {
    chars.next();
    let mut last = ' ';
    for c in chars.by_ref() {
        if last == '*' && c == '/' {
            break;
        }
        last = c;
    }
}

/// Removes a comma whose next non-space character closes an object or list; comments are
/// already gone and strings are left alone.
fn drop_trailing_commas(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut escaped = false;
    for (i, &c) in chars.iter().enumerate() {
        if in_string {
            in_string = escaped || c != '"';
            escaped = !escaped && c == '\\';
        } else if c == '"' {
            in_string = true;
        } else if c == ',' {
            let next = chars[i + 1..].iter().find(|c| !c.is_whitespace());
            if matches!(next, Some('}') | Some(']')) {
                continue;
            }
        }
        out.push(c);
    }
    out
}

fn yaml_to_json(yaml: &Yaml) -> Value {
    match yaml {
        Yaml::String(s) | Yaml::Real(s) => Value::String(s.clone()),
        Yaml::Integer(n) => Value::Number(Number::from(*n)),
        Yaml::Boolean(b) => Value::Bool(*b),
        Yaml::Array(list) => Value::Array(list.iter().map(yaml_to_json).collect()),
        Yaml::Hash(hash) => {
            let map: Map<String, Value> = hash
                .iter()
                .filter_map(|(k, v)| Some((yaml_key(k)?, yaml_to_json(v))))
                .collect();
            Value::Object(map)
        }
        _ => Value::Null,
    }
}

fn yaml_key(key: &Yaml) -> Option<String> {
    match key {
        Yaml::String(s) | Yaml::Real(s) => Some(s.clone()),
        Yaml::Integer(n) => Some(n.to_string()),
        Yaml::Boolean(b) => Some(b.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn json_with_comments_and_trailing_commas_reads() {
        let text = r#"{
            // a comment with "quotes"
            "mcp": { "servers": { "a": { "command": "x", "url": "http://h//p", }, }, },
            /* block */ "s": "a // not a comment, ]",
        }"#;
        let value = parse(text, Format::Json).unwrap();
        assert_eq!(value["mcp"]["servers"]["a"]["url"], "http://h//p");
        assert_eq!(value["s"], "a // not a comment, ]");
    }

    #[test]
    fn toml_and_yaml_become_the_same_values() {
        let toml =
            "[mcp_servers.docs]\ncommand = \"npx\"\nargs = [\"-y\", \"d\"]\nenv = { K = \"1\" }\n";
        let from_toml = parse(toml, Format::Toml).unwrap();
        let yaml = "mcp_servers:\n  docs:\n    command: npx\n    args: [\"-y\", d]\n    env:\n      K: \"1\"\n";
        let from_yaml = parse(yaml, Format::Yaml).unwrap();
        let expected = json!({ "mcp_servers": { "docs": {
            "command": "npx", "args": ["-y", "d"], "env": { "K": "1" }
        } } });
        assert_eq!(from_toml, expected);
        assert_eq!(from_yaml, expected);
    }
}
