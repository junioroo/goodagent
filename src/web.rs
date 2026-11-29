//! Built-in `web_fetch` and, with a SearXNG address in settings, `web_search`.

use std::io::Read;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use reqwest::blocking::{Client, Response};
use serde_json::{json, Value};

use crate::html;

pub const FETCH: &str = "web_fetch";
pub const SEARCH: &str = "web_search";

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_DOWNLOAD: u64 = 3_000_000;
const MAX_TEXT: usize = 20_000;
const MAX_RESULTS: usize = 8;

/// The fetch tool, plus search when `searxng` is set.
pub fn specs(searxng: &str) -> Vec<Value> {
    let mut specs = vec![spec(
        FETCH,
        "Download a web page or file over http(s) and return its text; HTML is converted to plain text. Long pages are cut.",
        "url",
        "The full URL, starting with http:// or https://",
    )];
    if !searxng.trim().is_empty() {
        specs.push(spec(
            SEARCH,
            "Search the web. Returns titles, URLs and snippets; read a result with web_fetch.",
            "query",
            "What to search for",
        ));
    }
    specs
}

fn spec(name: &str, description: &str, param: &str, about: &str) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": name,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": { param: { "type": "string", "description": about } },
                "required": [param]
            }
        }
    })
}

pub fn fetch(url: &str) -> Result<String> {
    let url = url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        bail!("only http:// and https:// URLs can be fetched");
    }
    let response = client()?
        .get(url)
        .send()
        .with_context(|| format!("could not fetch {url}"))?;
    let status = response.status();
    let html = is_html(&response);
    let body = read_body(response)?;
    let text = if html || html::looks_like_html(&body) {
        html::strip(&body)
    } else {
        body
    };
    Ok(format!(
        "{url} (HTTP {})\n\n{}",
        status.as_u16(),
        clip(&text)
    ))
}

pub fn search(searxng: &str, query: &str) -> Result<String> {
    if query.trim().is_empty() {
        bail!("query is empty");
    }
    let address = format!("{}/search", searxng.trim().trim_end_matches('/'));
    let response = client()?
        .get(&address)
        .query(&[("q", query), ("format", "json")])
        .send()
        .with_context(|| format!("could not reach SearXNG at {address}"))?;
    if response.status().as_u16() == 403 {
        bail!("SearXNG refused JSON results; add `json` to search.formats in its settings.yml");
    }
    let results: Value = response
        .error_for_status()?
        .json()
        .context("SearXNG did not answer with JSON")?;
    Ok(format_results(&results))
}

fn format_results(results: &Value) -> String {
    let lines: Vec<String> = results["results"]
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_RESULTS)
        .map(|result| {
            let field = |key: &str| result[key].as_str().unwrap_or_default().trim().to_string();
            format!(
                "- {}\n  {}\n  {}",
                field("title"),
                field("url"),
                field("content")
            )
        })
        .collect();
    if lines.is_empty() {
        "No results.".into()
    } else {
        lines.join("\n")
    }
}

fn client() -> Result<Client> {
    Ok(Client::builder()
        .timeout(TIMEOUT)
        .user_agent("GoodAgent")
        .build()?)
}

fn is_html(response: &Response) -> bool {
    response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|kind| kind.contains("html"))
}

fn read_body(response: Response) -> Result<String> {
    let mut bytes = Vec::new();
    response.take(MAX_DOWNLOAD).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn clip(text: &str) -> String {
    match text.char_indices().nth(MAX_TEXT) {
        Some((end, _)) => format!(
            "{}\n[cut: the page has {} characters]",
            &text[..end],
            text.chars().count()
        ),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_is_offered_only_with_an_address() {
        let names = |specs: Vec<Value>| -> Vec<String> {
            specs
                .iter()
                .map(|s| s["function"]["name"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(names(specs("")), vec![FETCH]);
        assert_eq!(names(specs("http://localhost:8888")), vec![FETCH, SEARCH]);
    }

    #[test]
    fn results_list_title_url_and_snippet() {
        let results = json!({ "results": [
            { "title": "Rust", "url": "https://rust-lang.org", "content": "A language" },
            { "title": "Crates", "url": "https://crates.io" }
        ]});
        assert_eq!(
            format_results(&results),
            "- Rust\n  https://rust-lang.org\n  A language\n- Crates\n  https://crates.io\n  "
        );
        assert_eq!(format_results(&json!({ "results": [] })), "No results.");
    }

    #[test]
    fn only_web_urls_are_fetched() {
        assert!(fetch("file:///etc/passwd").is_err());
        assert!(fetch("C:\\secret.txt").is_err());
    }

    #[test]
    fn long_pages_are_cut() {
        let long = "a".repeat(MAX_TEXT + 5);
        assert!(clip(&long).ends_with(&format!("[cut: the page has {} characters]", MAX_TEXT + 5)));
        assert_eq!(clip("short"), "short");
    }
}
