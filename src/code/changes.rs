use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::files;
use crate::diff;

/// One file write or edit: the content before (None for a new file) and after.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    pub before: Option<String>,
    pub after: String,
}

pub struct FileSummary {
    pub path: String,
    pub added: usize,
    pub removed: usize,
    pub created: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Rollback {
    Done,
    /// The file changed after the last recorded change; nothing was restored.
    Conflict,
}

/// Every file change in one code chat, so each file can be diffed and rolled back.
pub struct ChangeLog {
    root: PathBuf,
    changes: Vec<FileChange>,
    /// Bumped on every record and rollback, so views know when to recompute diffs.
    version: usize,
}

impl ChangeLog {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            changes: Vec::new(),
            version: 0,
        }
    }

    /// A log of changes saved earlier, e.g. with a reopened chat.
    pub fn with_changes(root: PathBuf, changes: Vec<FileChange>) -> Self {
        Self {
            root,
            version: changes.len(),
            changes,
        }
    }

    pub fn changes(&self) -> &[FileChange] {
        &self.changes
    }

    pub fn record(&mut self, change: FileChange) {
        self.changes.push(change);
        self.version += 1;
    }

    pub fn version(&self) -> usize {
        self.version
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Changed files in the order they were first changed.
    pub fn paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = Vec::new();
        for change in &self.changes {
            if !paths.contains(&change.path) {
                paths.push(change.path.clone());
            }
        }
        paths
    }

    /// The changed files, most recently changed first.
    fn recent_paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = Vec::new();
        for change in self.changes.iter().rev() {
            if !paths.contains(&change.path) {
                paths.push(change.path.clone());
            }
        }
        paths
    }

    /// The content before the first change, and after the last one.
    pub fn net(&self, path: &str) -> Option<(Option<&str>, &str)> {
        let mut changes = self.changes.iter().filter(|c| c.path == path);
        let first = changes.next()?;
        let last = changes.next_back().unwrap_or(first);
        Some((first.before.as_deref(), last.after.as_str()))
    }

    /// Each changed file's net counts, most recently changed first.
    pub fn summary(&self) -> Vec<FileSummary> {
        self.recent_paths()
            .into_iter()
            .filter_map(|path| {
                let (before, after) = self.net(&path)?;
                let (added, removed) = diff::counts(&diff::lines(before.unwrap_or(""), after));
                Some(FileSummary {
                    created: before.is_none(),
                    path,
                    added,
                    removed,
                })
            })
            .collect()
    }

    /// Restores the file to before the chat changed it. Unless `force`, a file that changed
    /// since the last recorded change is left alone.
    pub fn rollback(&mut self, path: &str, force: bool) -> Result<Rollback> {
        let Some((before, after)) = self.net(path) else {
            return Ok(Rollback::Done);
        };
        let current = files::snapshot(&self.root, path)?;
        if !force && current.as_deref() != Some(after) {
            return Ok(Rollback::Conflict);
        }
        files::restore(&self.root, path, before)?;
        self.changes.retain(|c| c.path != path);
        self.version += 1;
        Ok(Rollback::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(name: &str) -> (PathBuf, ChangeLog) {
        let root = std::env::temp_dir().join(format!("goodagent_changes_{name}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        (root.clone(), ChangeLog::new(root))
    }

    fn change(log: &mut ChangeLog, root: &std::path::Path, path: &str, after: &str) {
        let before = files::snapshot(root, path).unwrap();
        files::write(root, path, after).unwrap();
        log.record(FileChange {
            path: path.into(),
            before,
            after: after.into(),
        });
    }

    #[test]
    fn rollback_restores_the_content_before_the_first_change() {
        let (root, mut log) = setup("restore");
        files::write(&root, "a.txt", "one\n").unwrap();
        change(&mut log, &root, "a.txt", "two\n");
        change(&mut log, &root, "a.txt", "three\nfour\n");
        let summary = &log.summary()[0];
        assert_eq!(
            (summary.added, summary.removed, summary.created),
            (2, 1, false)
        );
        assert_eq!(log.rollback("a.txt", false).unwrap(), Rollback::Done);
        assert_eq!(
            files::snapshot(&root, "a.txt").unwrap().as_deref(),
            Some("one\n")
        );
        assert!(log.is_empty());
    }

    #[test]
    fn the_summary_lists_the_most_recently_changed_file_first() {
        let (root, mut log) = setup("recent");
        change(&mut log, &root, "a.txt", "1\n");
        change(&mut log, &root, "b.txt", "1\n");
        change(&mut log, &root, "a.txt", "2\n");
        let order: Vec<String> = log.summary().into_iter().map(|f| f.path).collect();
        assert_eq!(order, ["a.txt", "b.txt"]);
    }

    #[test]
    fn rollback_deletes_a_created_file() {
        let (root, mut log) = setup("created");
        change(&mut log, &root, "new.txt", "hi\n");
        assert!(log.summary()[0].created);
        log.rollback("new.txt", false).unwrap();
        assert_eq!(files::snapshot(&root, "new.txt").unwrap(), None);
    }

    #[test]
    fn a_file_changed_since_needs_force() {
        let (root, mut log) = setup("conflict");
        change(&mut log, &root, "a.txt", "model\n");
        files::write(&root, "a.txt", "user edit\n").unwrap();
        assert_eq!(log.rollback("a.txt", false).unwrap(), Rollback::Conflict);
        assert_eq!(log.paths(), vec!["a.txt"]);
        assert_eq!(log.rollback("a.txt", true).unwrap(), Rollback::Done);
        assert_eq!(files::snapshot(&root, "a.txt").unwrap(), None);
    }
}
