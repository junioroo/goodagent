use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::chat_tree::ChatTree;
use super::code_plan::CodePlan;
use crate::code::FileChange;
use crate::config;

const MAX_LISTED: usize = 30;

/// A chat or code conversation with all its branches, saved under `chats/`.
#[derive(Serialize, Deserialize)]
pub struct SavedChat {
    /// "chat" or "code".
    pub kind: String,
    /// The project folder of a code chat.
    #[serde(default)]
    pub folder: String,
    pub title: String,
    pub updated_at: u64,
    pub tree: ChatTree,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<CodeState>,
}

/// `SavedChat` borrowed from the open chat, so saving writes it without copying it first.
#[derive(Serialize)]
pub struct ChatFile<'a> {
    pub kind: &'a str,
    pub folder: &'a str,
    pub title: String,
    pub updated_at: u64,
    pub tree: &'a ChatTree,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<CodeFile<'a>>,
}

/// `CodeState` borrowed from the open code chat.
#[derive(Serialize)]
pub struct CodeFile<'a> {
    pub plan: Option<&'a CodePlan>,
    pub changes: &'a [FileChange],
    pub todos: &'a [crate::code::todo::Todo],
}

/// What a code chat needs besides the conversation to be picked up again.
#[derive(Default, Serialize, Deserialize)]
pub struct CodeState {
    #[serde(default)]
    pub plan: Option<CodePlan>,
    /// Every file change, so diffs and rollback still work after reopening.
    #[serde(default)]
    pub changes: Vec<FileChange>,
    /// The model's todo list.
    #[serde(default)]
    pub todos: Vec<crate::code::todo::Todo>,
}

/// The fields the chat list shows; the rest of the file is skipped, not kept in memory.
#[derive(Deserialize)]
struct ChatHeader {
    kind: String,
    #[serde(default)]
    folder: String,
    title: String,
    updated_at: u64,
}

fn read_header(path: &Path) -> Result<ChatHeader> {
    let file = std::io::BufReader::new(fs::File::open(path)?);
    serde_json::from_reader(file).context("chat file is not valid")
}

pub struct ChatSummary {
    pub path: PathBuf,
    pub title: String,
    pub updated_at: u64,
}

/// Writes a temp file and renames it over the chat, so closing the app mid-write keeps
/// the previous version intact.
pub fn save(path: &Path, chat: &impl Serialize) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string(chat)?;
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, json).with_context(|| format!("could not write {}", temp.display()))?;
    fs::rename(&temp, path).with_context(|| format!("could not write {}", path.display()))
}

pub fn load(path: &Path) -> Result<SavedChat> {
    let text = fs::read_to_string(path)?;
    serde_json::from_str(&text).context("chat file is not valid")
}

pub fn delete(path: &Path) -> Result<()> {
    fs::remove_file(path).with_context(|| format!("could not delete {}", path.display()))
}

/// A fresh file name for a new chat.
pub fn new_path(now_millis: u128) -> PathBuf {
    chats_dir().join(format!("{now_millis}.json"))
}

/// The newest chats of a kind (and folder, for code), newest first.
pub fn list(kind: &str, folder: &str) -> Vec<ChatSummary> {
    list_in(&chats_dir(), kind, folder)
}

fn list_in(dir: &Path, kind: &str, folder: &str) -> Vec<ChatSummary> {
    let Ok(files) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut chats: Vec<ChatSummary> = files
        .filter_map(|file| file.ok().map(|f| f.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| Some((read_header(&path).ok()?, path)))
        .filter(|(chat, _)| chat.kind == kind && chat.folder == folder)
        .map(|(chat, path)| ChatSummary {
            path,
            title: chat.title,
            updated_at: chat.updated_at,
        })
        .collect();
    chats.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
    chats.truncate(MAX_LISTED);
    chats
}

fn chats_dir() -> PathBuf {
    config::data_dir().join("chats")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(kind: &str, folder: &str, title: &str, updated_at: u64) -> SavedChat {
        let mut tree = ChatTree::default();
        tree.add(0, title);
        SavedChat {
            kind: kind.into(),
            folder: folder.into(),
            title: title.into(),
            updated_at,
            tree,
            code: None,
        }
    }

    /// Listing parsed every chat in full (messages, tool output) just to show titles.
    #[test]
    fn listing_reads_only_the_title_fields() {
        let dir = std::env::temp_dir().join("goodagent_chat_header_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let raw = r#"{"kind":"chat","folder":"","title":"big","updated_at":5,"tree":"not loaded"}"#;
        fs::write(dir.join("1.json"), raw).unwrap();
        let listed = list_in(&dir, "chat", "");
        assert_eq!(listed.len(), 1, "the tree is not parsed for the list");
        assert_eq!((listed[0].title.as_str(), listed[0].updated_at), ("big", 5));
    }

    #[test]
    fn a_chat_saved_without_copying_loads_back_the_same() {
        let path = std::env::temp_dir().join("goodagent_chat_file_test.json");
        let mut tree = ChatTree::default();
        tree.add(0, "fix it");
        let todos = crate::code::todo::from_steps(&["edit".into()]);
        let file = ChatFile {
            kind: "code",
            folder: "C:/p",
            title: tree.title(),
            updated_at: 3,
            tree: &tree,
            code: Some(CodeFile {
                plan: None,
                changes: &[],
                todos: &todos,
            }),
        };
        save(&path, &file).unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!(
            (loaded.kind.as_str(), loaded.folder.as_str()),
            ("code", "C:/p")
        );
        assert_eq!(loaded.tree.title(), "fix it");
        assert_eq!(loaded.code.unwrap().todos, todos);
    }

    #[test]
    fn lists_matching_chats_newest_first() {
        let dir = std::env::temp_dir().join("goodagent_chat_store_test");
        let _ = fs::remove_dir_all(&dir);
        save(&dir.join("1.json"), &chat("chat", "", "old", 1)).unwrap();
        save(&dir.join("2.json"), &chat("chat", "", "new", 2)).unwrap();
        save(&dir.join("3.json"), &chat("code", "C:/p", "code", 3)).unwrap();
        save(&dir.join("4.json"), &chat("chat", "", "again", 4)).unwrap();
        fs::rename(dir.join("4.json"), dir.join("4.json.tmp")).unwrap();
        let titles: Vec<String> = list_in(&dir, "chat", "")
            .into_iter()
            .map(|c| c.title)
            .collect();
        assert_eq!(titles, vec!["new", "old"]);
        assert_eq!(list_in(&dir, "code", "C:/p").len(), 1);
        let loaded = load(&dir.join("2.json")).unwrap();
        assert_eq!(loaded.tree.title(), "new");
        assert!(loaded.code.is_none());
    }

    #[test]
    fn a_code_chat_keeps_its_plan_changes_and_todos() {
        let path = std::env::temp_dir().join("goodagent_code_state_test.json");
        let mut saved = chat("code", "C:/p", "fix", 1);
        let change = FileChange {
            path: "a.rs".into(),
            before: None,
            after: "fn a() {}".into(),
        };
        saved.code = Some(CodeState {
            plan: Some(CodePlan::proposed(crate::code::plan::Proposal {
                steps: vec!["edit a.rs".into()],
                ..Default::default()
            })),
            changes: vec![change],
            todos: crate::code::todo::from_steps(&["edit a.rs".into()]),
        });
        save(&path, &saved).unwrap();
        let code = load(&path).unwrap().code.unwrap();
        assert_eq!(code.plan.unwrap().steps, vec!["edit a.rs"]);
        assert_eq!(code.changes[0].after, "fn a() {}");
        assert_eq!(code.todos[0].content, "edit a.rs");
    }
}
