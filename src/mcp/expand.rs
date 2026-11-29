//! `${NAME}` and `${NAME:-default}` in a server's settings, filled from the environment when
//! it starts. Configs copied from other tools often keep their API keys this way.

use crate::config::{EnvVar, McpServerConfig};

pub fn config(config: &McpServerConfig) -> McpServerConfig {
    let vars = |list: &[EnvVar]| -> Vec<EnvVar> {
        list.iter()
            .map(|v| EnvVar {
                key: v.key.clone(),
                value: text(&v.value, lookup),
            })
            .collect()
    };
    McpServerConfig {
        command: text(&config.command, lookup),
        args: config.args.iter().map(|a| text(a, lookup)).collect(),
        env: vars(&config.env),
        url: text(&config.url, lookup),
        headers: vars(&config.headers),
        ..config.clone()
    }
}

fn lookup(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Replaces each `${NAME}` with `get(NAME)`, or its `:-default`, or nothing.
fn text(input: &str, get: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        let Some(len) = rest[start..].find('}') else {
            break;
        };
        out.push_str(&rest[..start]);
        let inner = &rest[start + 2..start + len];
        let (name, default) = inner.split_once(":-").unwrap_or((inner, ""));
        out.push_str(&get(name).unwrap_or_else(|| default.to_string()));
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(name: &str) -> Option<String> {
        (name == "TOKEN").then(|| "abc".to_string())
    }

    #[test]
    fn variables_are_filled_in_with_defaults_for_missing_ones() {
        assert_eq!(text("Bearer ${TOKEN}", get), "Bearer abc");
        assert_eq!(text("${MISSING:-8080}", get), "8080");
        assert_eq!(text("${MISSING}x", get), "x");
        assert_eq!(text("no vars", get), "no vars");
        assert_eq!(text("open ${ never", get), "open ${ never");
    }
}
