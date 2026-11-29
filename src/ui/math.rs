//! LaTeX math in replies ($...$, $$...$$, \(...\), \[...\]) turned into readable Unicode text
//! before markdown rendering, which would otherwise eat its backslashes, `_` and `*`.

use std::borrow::Cow;

use super::latex;

/// `text` with its math converted; code spans and fenced blocks are left alone.
pub fn render(text: &str) -> Cow<'_, str> {
    if !text.contains('$') && !text.contains("\\(") && !text.contains("\\[") {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut prose = String::new();
    let mut fence: Option<&str> = None;
    for line in text.split_inclusive('\n') {
        let marker = fence_marker(line);
        match (fence, marker) {
            (None, Some(m)) => {
                out.push_str(&convert(&std::mem::take(&mut prose)));
                fence = Some(m);
                out.push_str(line);
            }
            (Some(open), Some(m)) if m == open => {
                fence = None;
                out.push_str(line);
            }
            (Some(_), _) => out.push_str(line),
            (None, None) => prose.push_str(line),
        }
    }
    out.push_str(&convert(&prose));
    Cow::Owned(out)
}

/// "```" or "~~~" when the line opens or closes a fenced code block.
fn fence_marker(line: &str) -> Option<&'static str> {
    let line = line.trim_start();
    ["```", "~~~"].into_iter().find(|m| line.starts_with(m))
}

/// Converts the math in text outside fenced blocks, skipping inline code.
fn convert(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let (piece, used) =
            next_piece(rest).unwrap_or_else(|| (rest[..c.len_utf8()].into(), c.len_utf8()));
        out.push_str(&piece);
        rest = &rest[used..];
    }
    out
}

/// The output for a code span, escaped dollar or formula at the start of `rest`, and the bytes
/// it used; None for plain text.
fn next_piece(rest: &str) -> Option<(String, usize)> {
    if rest.starts_with('`') {
        let used = code_span(rest);
        return Some((rest[..used].to_string(), used));
    }
    if rest.starts_with("\\$") {
        return Some(("\\$".into(), 2));
    }
    for (open, close, block) in [
        ("$$", "$$", true),
        ("\\[", "\\]", true),
        ("\\(", "\\)", false),
    ] {
        if let Some(inner) = rest.strip_prefix(open) {
            let end = inner.find(close)?;
            let math = latex::to_unicode(&inner[..end]);
            return Some((shown(&math, block), open.len() + end + close.len()));
        }
    }
    let end = inline_dollar(rest)?;
    let math = latex::to_unicode(&rest[1..end]);
    Some((shown(&math, false), end + 1))
}

/// The length of the code span at the start of `rest` (all of it when it never closes).
fn code_span(rest: &str) -> usize {
    let ticks = rest.chars().take_while(|&c| c == '`').count();
    let marker = &rest[..ticks];
    rest[ticks..]
        .find(marker)
        .map_or(rest.len(), |end| ticks + end + ticks)
}

/// Where the closing `$` of an inline formula at the start of `rest` is. Like pandoc: the
/// opening `$` is followed by a non-space, the closing one follows a non-space and is not
/// followed by a digit (so "$5 and $10" stays money), and both are on one line.
fn inline_dollar(rest: &str) -> Option<usize> {
    let inner = rest.strip_prefix('$')?;
    if inner.starts_with(char::is_whitespace) || inner.starts_with('$') {
        return None;
    }
    let line = inner.split('\n').next()?;
    let mut search = 0;
    while let Some(found) = line[search..].find('$') {
        let at = search + found;
        let before = line[..at].chars().next_back();
        let after = line[at + 1..].chars().next();
        let closes = before.is_some_and(|c| !c.is_whitespace() && c != '\\')
            && !after.is_some_and(|c| c.is_ascii_digit());
        if closes {
            return Some(at + 1);
        }
        search = at + 1;
    }
    None
}

/// The converted formula escaped for markdown; a block formula on its own paragraph.
fn shown(math: &str, block: bool) -> String {
    let escaped = escape(math);
    if block {
        format!("\n\n{escaped}\n\n")
    } else {
        escaped
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\`*_[]<>#|~$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_math_becomes_unicode_text() {
        assert_eq!(
            render(r"a table of $\sim 2\times10^{8}$ entries"),
            "a table of ∼ 2×10⁸ entries"
        );
    }

    #[test]
    fn every_delimiter_is_converted_and_blocks_get_their_own_paragraph() {
        assert_eq!(render(r"so \(x^2\) holds"), "so x² holds");
        assert_eq!(render(r"see $$a \le b$$ here"), "see \n\na ≤ b\n\n here");
        assert_eq!(render("\\[\\frac{1}{2}\\]"), "\n\n1/2\n\n");
    }

    #[test]
    fn markdown_characters_in_formulas_are_escaped() {
        assert_eq!(render(r"$a_{ij} * b_{x+y}$"), r"aᵢⱼ \* b\_(x+y)");
    }

    #[test]
    fn money_and_escaped_dollars_stay_as_written() {
        assert_eq!(render("costs $5 and $10 now"), "costs $5 and $10 now");
        assert_eq!(render(r"only \$3 or $ 4"), r"only \$3 or $ 4");
    }

    #[test]
    fn code_is_left_alone() {
        let text = "run `echo $HOME$` then\n```sh\nx=$((1+2))$\n```\nand $x^2$";
        assert_eq!(
            render(text),
            "run `echo $HOME$` then\n```sh\nx=$((1+2))$\n```\nand x²"
        );
    }

    #[test]
    fn text_without_math_is_not_copied() {
        assert!(matches!(render("plain **bold**"), Cow::Borrowed(_)));
    }
}
