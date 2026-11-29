//! Short learnings kept across runs and chats. Each one is global (added to every prompt) or
//! belongs to one project folder (added only in code chats for that folder).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::config;

/// Oldest entries of a scope are dropped beyond these, so the prompt sections stay small.
pub const MAX_GLOBAL: usize = 50;
pub const MAX_PER_PROJECT: usize = 30;
pub const MAX_CHARS: usize = 300;
/// Learnings sent with every request: the newest global ones and the newest of the project.
pub const PROMPT_GLOBAL: usize = 20;
pub const PROMPT_PER_PROJECT: usize = 15;

/// Workers and the UI all read-modify-write the same file.
static FILE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The model called the `remember` tool.
    Tool,
    /// The step reviewer or the after-reply check extracted it.
    Review,
    User,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Self::Tool => "model",
            Self::Review => "reviewer",
            Self::User => "you",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: u64,
    pub text: String,
    pub source: Source,
    pub created_at: u64,
    /// The project folder it belongs to; `None` is global. Older files have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Memory {
    #[serde(default)]
    pub entries: Vec<MemoryEntry>,
}

impl Memory {
    /// Adds a learning to `project` (`None` for global) unless it is empty or already known
    /// there or globally. Returns whether it was added.
    pub fn add(&mut self, text: &str, source: Source, project: Option<&str>, now: u64) -> bool {
        let text = clean(text);
        if text.is_empty() || self.knows(&text, project) {
            return false;
        }
        let id = self.entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        self.entries.push(MemoryEntry {
            id,
            text,
            source,
            created_at: now,
            project: project.map(str::to_string),
        });
        self.trim(project);
        true
    }

    pub fn update(&mut self, id: u64, text: &str) {
        let text = clean(text);
        if text.is_empty() {
            return self.remove(id);
        }
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.text = text;
        }
    }

    pub fn remove(&mut self, id: u64) {
        self.entries.retain(|e| e.id != id);
    }

    /// Moves an entry to another scope; the oldest of that scope go when it is full.
    pub fn move_to(&mut self, id: u64, project: Option<&str>) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.project = project.map(str::to_string);
            self.trim(project);
        }
    }

    pub fn clear(&mut self, project: Option<&str>) {
        self.entries.retain(|e| e.project.as_deref() != project);
    }

    /// The entries of one scope, oldest first.
    pub fn in_scope(&self, project: Option<&str>) -> Vec<MemoryEntry> {
        self.entries
            .iter()
            .filter(|e| e.project.as_deref() == project)
            .cloned()
            .collect()
    }

    /// Project folders that have learnings, sorted.
    pub fn projects(&self) -> Vec<String> {
        let mut projects: Vec<String> = self
            .entries
            .iter()
            .filter_map(|e| e.project.clone())
            .collect();
        projects.sort();
        projects.dedup();
        projects
    }

    /// The text appended to system prompts: global learnings, plus the project's when given.
    pub fn prompt_section(&self, project: Option<&str>) -> String {
        let global = section(
            "Learnings from earlier work (use them when relevant):",
            newest(&self.in_scope(None), PROMPT_GLOBAL),
        );
        let local = project.map_or_else(String::new, |project| {
            section(
                "Learnings for this project folder:",
                newest(&self.in_scope(Some(project)), PROMPT_PER_PROJECT),
            )
        });
        [global, local]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    fn knows(&self, text: &str, project: Option<&str>) -> bool {
        let wanted = text.to_lowercase();
        self.entries.iter().any(|e| {
            let visible = e.project.is_none() || e.project.as_deref() == project;
            visible && e.text.to_lowercase() == wanted
        })
    }

    fn trim(&mut self, project: Option<&str>) {
        let cap = if project.is_some() {
            MAX_PER_PROJECT
        } else {
            MAX_GLOBAL
        };
        let count = self.in_scope(project).len();
        let mut excess = count.saturating_sub(cap);
        self.entries.retain(|e| {
            let drop = excess > 0 && e.project.as_deref() == project;
            if drop {
                excess -= 1;
            }
            !drop
        });
    }
}

/// The last `count` entries; entries are kept oldest first.
fn newest(entries: &[MemoryEntry], count: usize) -> &[MemoryEntry] {
    &entries[entries.len().saturating_sub(count)..]
}

fn section(title: &str, entries: &[MemoryEntry]) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = entries.iter().map(|e| format!("- {}", e.text)).collect();
    format!("{title}\n{}", lines.join("\n"))
}

/// How a project folder is named in the memory file.
pub fn project_key(folder: &Path) -> String {
    folder.to_string_lossy().into_owned()
}

pub fn load() -> Memory {
    let _guard = FILE_LOCK.lock();
    read()
}

/// Loads, changes and saves the memory file while holding the lock.
pub fn change<T>(apply: impl FnOnce(&mut Memory) -> T) -> Result<T> {
    let _guard = FILE_LOCK.lock();
    let mut memory = read();
    let result = apply(&mut memory);
    write(&memory)?;
    Ok(result)
}

pub fn remember(text: &str, source: Source, project: Option<&str>) -> Result<bool> {
    change(|memory| memory.add(text, source, project, unix_now()))
}

/// The system prompt with the current learnings appended.
pub fn with_learnings(system_prompt: &str, project: Option<&str>) -> String {
    match load().prompt_section(project) {
        section if section.is_empty() => system_prompt.to_string(),
        section => format!("{system_prompt}\n\n{section}"),
    }
}

fn read() -> Memory {
    fs::read_to_string(path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn write(memory: &Memory) -> Result<()> {
    let path = path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).context("creating data directory")?;
    }
    let json = serde_json::to_string_pretty(memory)?;
    fs::write(path, json).context("writing memory file")
}

pub fn path() -> PathBuf {
    config::data_dir().join("memory.json")
}

fn clean(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(MAX_CHARS).collect()
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPO: Option<&str> = Some("C:\\repo");

    #[test]
    fn skips_empty_and_duplicate_learnings() {
        let mut memory = Memory::default();
        assert!(memory.add("Site X needs login", Source::Tool, None, 1));
        assert!(!memory.add("  site x needs   LOGIN ", Source::Review, None, 2));
        assert!(!memory.add("   ", Source::User, None, 3));
        assert_eq!(memory.entries.len(), 1);
    }

    #[test]
    fn a_global_fact_is_not_repeated_in_a_project_but_projects_are_separate() {
        let mut memory = Memory::default();
        memory.add("tests need --features db", Source::Tool, REPO, 0);
        assert!(!memory.add("tests need --features db", Source::Tool, REPO, 0));
        assert!(memory.add(
            "tests need --features db",
            Source::Tool,
            Some("D:\\other"),
            0
        ));
        memory.add("site X needs login", Source::Tool, None, 0);
        assert!(!memory.add("site X needs login", Source::Tool, REPO, 0));
    }

    #[test]
    fn each_scope_keeps_only_its_newest_entries() {
        let mut memory = Memory::default();
        for n in 0..MAX_GLOBAL + 3 {
            memory.add(&format!("fact {n}"), Source::User, None, 0);
        }
        for n in 0..MAX_PER_PROJECT + 2 {
            memory.add(&format!("repo fact {n}"), Source::User, REPO, 0);
        }
        assert_eq!(memory.in_scope(None).len(), MAX_GLOBAL);
        assert_eq!(memory.in_scope(None)[0].text, "fact 3");
        assert_eq!(memory.in_scope(REPO).len(), MAX_PER_PROJECT);
        assert_eq!(memory.in_scope(REPO)[0].text, "repo fact 2");
    }

    #[test]
    fn entries_move_between_scopes() {
        let mut memory = Memory::default();
        memory.add("one", Source::User, None, 0);
        memory.move_to(1, REPO);
        assert!(memory.in_scope(None).is_empty());
        assert_eq!(memory.projects(), ["C:\\repo"]);
        memory.clear(REPO);
        assert!(memory.entries.is_empty());
    }

    #[test]
    fn old_files_without_a_project_load_as_global() {
        let raw = r#"{"entries":[{"id":1,"text":"a","source":"tool","created_at":0}]}"#;
        let memory: Memory = serde_json::from_str(raw).unwrap();
        assert_eq!(memory.in_scope(None).len(), 1);
    }

    #[test]
    fn long_learnings_are_cut() {
        let mut memory = Memory::default();
        memory.add(&"a".repeat(MAX_CHARS * 2), Source::Tool, None, 0);
        assert_eq!(memory.entries[0].text.len(), MAX_CHARS);
    }

    #[test]
    fn updating_to_empty_removes_the_entry() {
        let mut memory = Memory::default();
        memory.add("one", Source::User, None, 0);
        memory.add("two", Source::User, None, 0);
        memory.update(1, "uno");
        memory.update(2, " ");
        assert_eq!(memory.entries.len(), 1);
        assert_eq!(memory.entries[0].text, "uno");
    }

    /// Up to 80 learnings, about 24,000 characters, went into every request.
    #[test]
    fn the_prompt_sends_only_the_newest_learnings() {
        let mut memory = Memory::default();
        for n in 0..30 {
            memory.add(&format!("global {n}"), Source::User, None, 0);
            memory.add(&format!("repo {n}"), Source::User, REPO, 0);
        }
        let section = memory.prompt_section(REPO);
        assert_eq!(section.matches("- global").count(), PROMPT_GLOBAL);
        assert_eq!(section.matches("- repo").count(), PROMPT_PER_PROJECT);
        assert!(
            section.contains("- global 29")
                && !section.contains(
                    "- global 9
"
                )
        );
        assert_eq!(memory.in_scope(None).len(), 30, "everything stays stored");
    }

    #[test]
    fn the_prompt_has_the_project_section_only_for_that_project() {
        let mut memory = Memory::default();
        assert_eq!(memory.prompt_section(REPO), "");
        memory.add("global one", Source::User, None, 0);
        memory.add("repo one", Source::User, REPO, 0);
        let global = memory.prompt_section(None);
        assert!(global.ends_with("\n- global one"));
        let repo = memory.prompt_section(REPO);
        assert!(repo.contains("- global one\n\nLearnings for this project folder:\n- repo one"));
    }
}
