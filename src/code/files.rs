use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};

const MAX_READ: usize = 60_000;
/// Lines one read returns; the model reads further with offset and limit.
const MAX_LINES: usize = 2000;
const MAX_MATCHES: usize = 100;
const MAX_SEARCH_FILE: u64 = 1_000_000;
const SKIPPED_DIRS: [&str; 3] = ["target", "node_modules", "dist"];

/// Resolves a path given by the model inside `root`; absolute paths and `..` escapes fail.
pub fn resolve(root: &Path, relative: &str) -> Result<PathBuf> {
    let mut resolved = root.to_path_buf();
    for component in Path::new(relative.trim()).components() {
        match component {
            Component::Normal(part) => resolved.push(part),
            Component::CurDir => {}
            Component::ParentDir if resolved != root => {
                resolved.pop();
            }
            _ => bail!("`{relative}` is outside the project folder"),
        }
    }
    Ok(resolved)
}

pub fn read(root: &Path, relative: &str) -> Result<String> {
    let text = read_text(root, relative)?;
    let total = text.lines().count();
    if total > MAX_LINES {
        let head: Vec<&str> = text.lines().take(MAX_LINES).collect();
        return Ok(format!(
            "{}\n[showing lines 1-{MAX_LINES} of {total}; read the rest with offset and limit]",
            clip(&head.join("\n"))
        ));
    }
    if text.len() <= MAX_READ {
        return Ok(text);
    }
    Ok(format!(
        "{}\n[truncated: file has {} bytes and {} lines; read the rest with offset and limit]",
        clip(&text),
        text.len(),
        text.lines().count()
    ))
}

/// `limit` lines from line `offset` (1-based), under a header with the range shown.
pub fn read_lines(
    root: &Path,
    relative: &str,
    offset: usize,
    limit: Option<usize>,
) -> Result<String> {
    let text = read_text(root, relative)?;
    let total = text.lines().count();
    let start = offset.max(1);
    if start > total {
        bail!("`{relative}` has only {total} lines");
    }
    let lines: Vec<&str> = text
        .lines()
        .skip(start - 1)
        .take(limit.unwrap_or(MAX_LINES).min(MAX_LINES))
        .collect();
    let end = start + lines.len() - 1;
    let body = lines.join("\n");
    Ok(format!("[lines {start}-{end} of {total}]\n{}", clip(&body)))
}

fn read_text(root: &Path, relative: &str) -> Result<String> {
    let path = resolve(root, relative)?;
    fs::read_to_string(&path).with_context(|| format!("could not read `{relative}`"))
}

fn clip(text: &str) -> &str {
    &text[..floor_char_boundary(text, MAX_READ)]
}

pub fn list(root: &Path, relative: &str) -> Result<String> {
    let path = resolve(root, relative)?;
    let mut names: Vec<String> = fs::read_dir(&path)
        .with_context(|| format!("could not list `{relative}`"))?
        .filter_map(|entry| entry.ok())
        .map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            if is_dir {
                format!("{name}/")
            } else {
                name
            }
        })
        .collect();
    names.sort();
    Ok(if names.is_empty() {
        "(empty folder)".into()
    } else {
        names.join("\n")
    })
}

/// Case-insensitive plain-text search; returns `path:line: text` lines.
pub fn search(root: &Path, relative: &str, query: &str) -> Result<String> {
    if query.trim().is_empty() {
        bail!("query is empty");
    }
    let start = resolve(root, relative)?;
    let query = query.to_lowercase();
    let mut matches = Vec::new();
    visit_files(&start, &mut |path| {
        search_file(root, path, &query, &mut matches);
        matches.len() < MAX_MATCHES
    });
    if matches.is_empty() {
        return Ok("No matches.".into());
    }
    let mut text = matches.join("\n");
    if matches.len() >= MAX_MATCHES {
        text.push_str(&format!("\n[stopped after {MAX_MATCHES} matches]"));
    }
    Ok(text)
}

/// Calls `visit` on every file under `dir`, skipping hidden and build folders, until it
/// returns false; returns false when it was stopped.
pub fn visit_files(dir: &Path, visit: &mut dyn FnMut(&Path) -> bool) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return true;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        let keep_going = if !path.is_dir() {
            visit(&path)
        } else if skipped_dir(&entry.file_name().to_string_lossy()) {
            true
        } else {
            visit_files(&path, visit)
        };
        if !keep_going {
            return false;
        }
    }
    true
}

/// Hidden and build folders that searches and the file tree leave out.
pub fn skipped_dir(name: &str) -> bool {
    name.starts_with('.') || SKIPPED_DIRS.contains(&name)
}

fn search_file(root: &Path, path: &Path, query: &str, matches: &mut Vec<String>) {
    let small = fs::metadata(path).is_ok_and(|m| m.len() <= MAX_SEARCH_FILE);
    let Some(text) = small.then(|| fs::read_to_string(path).ok()).flatten() else {
        return;
    };
    let shown = display_path(root, path);
    for (number, line) in text.lines().enumerate() {
        if matches.len() >= MAX_MATCHES {
            return;
        }
        if line.to_lowercase().contains(query) {
            matches.push(format!("{shown}:{}: {}", number + 1, line.trim()));
        }
    }
}

pub fn write(root: &Path, relative: &str, content: &str) -> Result<String> {
    let path = resolve(root, relative)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, content).with_context(|| format!("could not write `{relative}`"))?;
    Ok(format!("Wrote {} bytes to {relative}.", content.len()))
}

/// Adds `content` to the end of the file, creating it when missing; for files too long to
/// write in one call.
pub fn append(root: &Path, relative: &str, content: &str) -> Result<String> {
    let text = appended(root, relative, content)?;
    write(root, relative, &text)?;
    Ok(format!(
        "Appended {} bytes to {relative} ({} bytes now).",
        content.len(),
        text.len()
    ))
}

/// The file's text after appending `content`.
pub fn appended(root: &Path, relative: &str, content: &str) -> Result<String> {
    let before = snapshot(root, relative)?.unwrap_or_default();
    Ok(before + content)
}

/// Replaces `old` with `new`; `old` must appear exactly once.
pub fn edit(root: &Path, relative: &str, old: &str, new: &str) -> Result<String> {
    let text = edited(root, relative, old, new)?;
    fs::write(resolve(root, relative)?, text)?;
    Ok(format!("Edited {relative}."))
}

/// The file's text after an `edit`, without writing it.
pub fn edited(root: &Path, relative: &str, old: &str, new: &str) -> Result<String> {
    let path = resolve(root, relative)?;
    let text = fs::read_to_string(&path).with_context(|| format!("could not read `{relative}`"))?;
    match text.matches(old).count() {
        _ if old.is_empty() => Err(anyhow!("old_text is empty")),
        0 => Err(anyhow!("old_text was not found in `{relative}`")),
        1 => Ok(text.replacen(old, new, 1)),
        n => Err(anyhow!(
            "old_text appears {n} times in `{relative}`; include more surrounding text"
        )),
    }
}

/// The file's full text, or None when it does not exist.
pub fn snapshot(root: &Path, relative: &str) -> Result<Option<String>> {
    let path = resolve(root, relative)?;
    if !path.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(&path).with_context(|| format!("could not read `{relative}`"))?;
    Ok(Some(text))
}

/// Writes `text`, or deletes the file when `text` is None.
pub fn restore(root: &Path, relative: &str, text: Option<&str>) -> Result<()> {
    match text {
        Some(text) => write(root, relative, text).map(|_| ()),
        None => {
            let path = resolve(root, relative)?;
            fs::remove_file(&path).with_context(|| format!("could not delete `{relative}`"))
        }
    }
}

/// The path as `dir/file` relative to the root, so `./a.rs` and `a.rs` match.
pub fn normalize(root: &Path, relative: &str) -> Result<String> {
    Ok(display_path(root, &resolve(root, relative)?))
}

pub fn display_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn floor_char_boundary(text: &str, index: usize) -> usize {
    (0..=index)
        .rev()
        .find(|&i| text.is_char_boundary(i))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("goodagent_files_{name}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn resolve_stays_inside_the_root() {
        let root = Path::new("/project");
        assert_eq!(
            resolve(root, "src/../main.rs").unwrap(),
            root.join("main.rs")
        );
        assert!(resolve(root, "../secret").is_err());
        assert!(resolve(root, "src/../../secret").is_err());
    }

    #[test]
    fn resolve_rejects_absolute_paths() {
        let absolute = if cfg!(windows) { "C:\\Windows" } else { "/etc" };
        assert!(resolve(Path::new("/project"), absolute).is_err());
    }

    #[test]
    fn write_read_and_edit() {
        let root = temp_root("edit");
        write(&root, "src/a.txt", "one two two").unwrap();
        assert_eq!(read(&root, "src/a.txt").unwrap(), "one two two");
        assert!(edit(&root, "src/a.txt", "two", "x").is_err());
        assert!(edit(&root, "src/a.txt", "three", "x").is_err());
        edit(&root, "src/a.txt", "one", "zero").unwrap();
        assert_eq!(read(&root, "src/a.txt").unwrap(), "zero two two");
    }

    /// A whole long file went into the context, up to 60,000 characters.
    #[test]
    fn reads_stop_at_2000_lines() {
        let root = temp_root("long");
        let text: String = (1..=2500)
            .map(|n| {
                format!(
                    "{n}
"
                )
            })
            .collect();
        write(&root, "a.txt", &text).unwrap();
        let whole = read(&root, "a.txt").unwrap();
        assert!(
            whole.ends_with(
                "2000
[showing lines 1-2000 of 2500; read the rest with offset and limit]"
            ),
            "{}",
            &whole[whole.len() - 120..]
        );
        let part = read_lines(&root, "a.txt", 2, None).unwrap();
        assert!(part.starts_with(
            "[lines 2-2001 of 2500]
2
"
        ));
    }

    #[test]
    fn read_lines_returns_a_range_with_a_header() {
        let root = temp_root("lines");
        write(&root, "a.txt", "one\ntwo\nthree\nfour\n").unwrap();
        assert_eq!(
            read_lines(&root, "a.txt", 2, Some(2)).unwrap(),
            "[lines 2-3 of 4]\ntwo\nthree"
        );
        assert_eq!(
            read_lines(&root, "a.txt", 3, None).unwrap(),
            "[lines 3-4 of 4]\nthree\nfour"
        );
        assert!(read_lines(&root, "a.txt", 9, None).is_err());
    }

    #[test]
    fn append_builds_a_file_in_parts() {
        let root = temp_root("append");
        append(&root, "src/big.py", "part one\n").unwrap();
        append(&root, "src/big.py", "part two\n").unwrap();
        assert_eq!(read(&root, "src/big.py").unwrap(), "part one\npart two\n");
        assert_eq!(
            appended(&root, "src/big.py", "three").unwrap(),
            "part one\npart two\nthree"
        );
    }

    #[test]
    fn list_and_search() {
        let root = temp_root("search");
        write(&root, "src/main.rs", "fn main() {\n    Hello();\n}").unwrap();
        write(&root, "target/out.rs", "hello").unwrap();
        assert_eq!(list(&root, ".").unwrap(), "src/\ntarget/");
        assert_eq!(
            search(&root, ".", "hello").unwrap(),
            "src/main.rs:2: Hello();"
        );
    }
}
