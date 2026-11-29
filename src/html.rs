//! Minimal HTML-to-text conversion so raw pages don't flood the model's context.

const SKIPPED_ELEMENTS: [&str; 4] = ["script", "style", "noscript", "svg"];
const BLOCK_TAGS: [&str; 16] = [
    "p", "div", "br", "li", "ul", "ol", "tr", "table", "section", "article", "header", "footer",
    "h1", "h2", "h3", "h4",
];
const MIN_TAGS_FOR_HTML: usize = 5;

/// True for whole documents, or text with enough markup that it is clearly HTML.
pub fn looks_like_html(text: &str) -> bool {
    let head: String = text
        .chars()
        .take(512)
        .collect::<String>()
        .to_ascii_lowercase();
    if head.contains("<!doctype html") || head.contains("<html") {
        return true;
    }
    text.matches("</").count() >= MIN_TAGS_FOR_HTML
}

pub fn strip(html: &str) -> String {
    let mut text = String::with_capacity(html.len() / 2);
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        rest = skip_markup(&rest[start..], &mut text);
    }
    text.push_str(rest);
    tidy(&decode_entities(&text))
}

/// Consumes one tag (or comment / skipped element) at the start of `rest` and returns the
/// remaining input. Block-level tags leave a line break behind.
fn skip_markup<'a>(rest: &'a str, text: &mut String) -> &'a str {
    if let Some(after) = rest.strip_prefix("<!--") {
        return after.find("-->").map_or("", |end| &after[end + 3..]);
    }
    let Some(end) = rest.find('>') else {
        return "";
    };
    let name = tag_name(&rest[1..end]);
    let after = &rest[end + 1..];
    if SKIPPED_ELEMENTS.contains(&name.as_str()) && !rest[1..].starts_with('/') {
        return skip_element(after, &name);
    }
    if BLOCK_TAGS.contains(&name.as_str()) {
        text.push('\n');
    }
    after
}

fn skip_element<'a>(rest: &'a str, name: &str) -> &'a str {
    let closing = format!("</{name}");
    let lower = rest.to_ascii_lowercase();
    match lower.find(&closing) {
        Some(at) => rest[at..].find('>').map_or("", |end| &rest[at + end + 1..]),
        None => "",
    }
}

fn tag_name(tag: &str) -> String {
    tag.trim_start_matches('/')
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase()
}

fn decode_entities(text: &str) -> String {
    [
        ("&nbsp;", " "),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&apos;", "'"),
        ("&amp;", "&"),
    ]
    .iter()
    .fold(text.to_string(), |acc, (entity, ch)| {
        acc.replace(entity, ch)
    })
}

/// Collapses runs of spaces and drops empty lines.
fn tidy(text: &str) -> String {
    text.lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_tags_scripts_styles_and_entities() {
        let html = "<!DOCTYPE html><html><head><style>p{color:red}</style>\
<script>alert('x')</script></head><body><!-- note --><h1>Title</h1>\
<p>Fish &amp; chips&nbsp;<a href=\"/x\">here</a></p><ul><li>one</li><li>two</li></ul></body></html>";
        assert_eq!(strip(html), "Title\nFish & chips here\none\ntwo");
    }

    #[test]
    fn detects_html_but_not_plain_text() {
        assert!(looks_like_html("<!doctype html><p>x</p>"));
        assert!(looks_like_html(
            "<div><p>a</p><p>b</p><p>c</p><p>d</p><p>e</p></div>"
        ));
        assert!(!looks_like_html("a < b and c > d"));
    }
}
