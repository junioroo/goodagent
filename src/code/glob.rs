//! Finds files by a path pattern such as `src/**/*.rs`.

use std::path::Path;

use anyhow::{bail, Result};

use super::files;

const MAX_FILES: usize = 200;

/// Project files whose path matches `pattern`: `*` and `?` match within one folder name,
/// `**` matches any number of folders. Case-insensitive.
pub fn find(root: &Path, pattern: &str) -> Result<String> {
    let pattern = pattern.trim().trim_start_matches("./").to_lowercase();
    if pattern.is_empty() {
        bail!("pattern is empty");
    }
    let segments: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let mut found = Vec::new();
    files::visit_files(root, &mut |path| {
        let shown = files::display_path(root, path);
        let lower = shown.to_lowercase();
        let parts: Vec<&str> = lower.split('/').collect();
        if path_matches(&segments, &parts) {
            found.push(shown);
        }
        found.len() < MAX_FILES
    });
    Ok(report(found))
}

fn report(mut found: Vec<String>) -> String {
    if found.is_empty() {
        return "No files match.".into();
    }
    found.sort();
    let mut text = found.join("\n");
    if found.len() >= MAX_FILES {
        text.push_str(&format!("\n[stopped after {MAX_FILES} files]"));
    }
    text
}

fn path_matches(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| path_matches(rest, &path[skip..])),
        Some((segment, rest)) => {
            path.first().is_some_and(|name| name_matches(segment, name))
                && path_matches(rest, &path[1..])
        }
    }
}

fn name_matches(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    wildcard(&pattern, &name)
}

fn wildcard(pattern: &[char], name: &[char]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some(('*', rest)) => (0..=name.len()).any(|skip| wildcard(rest, &name[skip..])),
        Some(('?', rest)) => !name.is_empty() && wildcard(rest, &name[1..]),
        Some((c, rest)) => name.first() == Some(c) && wildcard(rest, &name[1..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_stars_and_question_marks() {
        assert!(name_matches("*.rs", "main.rs"));
        assert!(name_matches("ma?n.*", "main.rs"));
        assert!(!name_matches("*.rs", "main.rsx"));
    }

    #[test]
    fn double_star_matches_any_depth() {
        let path = |p: &'static str| p.split('/').collect::<Vec<_>>();
        assert!(path_matches(&["**", "*.rs"], &path("main.rs")));
        assert!(path_matches(&["src", "**", "*.rs"], &path("src/ui/a/b.rs")));
        assert!(!path_matches(&["src", "*.rs"], &path("src/ui/b.rs")));
    }

    #[test]
    fn finds_project_files_and_skips_build_folders() {
        let root = std::env::temp_dir().join("goodagent_glob_test");
        let _ = std::fs::remove_dir_all(&root);
        files::write(&root, "src/ui/View.rs", "").unwrap();
        files::write(&root, "src/main.rs", "").unwrap();
        files::write(&root, "target/out.rs", "").unwrap();
        files::write(&root, "README.md", "").unwrap();
        assert_eq!(
            find(&root, "**/*.rs").unwrap(),
            "src/main.rs\nsrc/ui/View.rs"
        );
        assert_eq!(find(&root, "*.md").unwrap(), "README.md");
        assert_eq!(find(&root, "*.txt").unwrap(), "No files match.");
    }
}
