//! The files section of the right sidebar: the project or run folder as a tree. Files the
//! model changed are green; clicking a file opens a read-only preview.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};

use super::file_manager;
use super::icons::{self, Icon};
use crate::code::skipped_dir;
use crate::theme;

const MAX_ITEMS: usize = 500;
const MAX_PREVIEW: usize = 200_000;

#[derive(Clone)]
struct Item {
    name: String,
    path: PathBuf,
    dir: bool,
}

struct Preview {
    title: String,
    text: String,
}

/// Folder listings are cached until reload is clicked or the folder changes.
#[derive(Default)]
pub struct FileTree {
    root: Option<PathBuf>,
    cache: HashMap<PathBuf, Vec<Item>>,
    preview: Option<Preview>,
}

impl FileTree {
    /// `changed` holds paths relative to `root`, with `/` separators.
    pub fn show(&mut self, ui: &mut egui::Ui, root: &Path, changed: &[String]) {
        if self.root.as_deref() != Some(root) {
            self.root = Some(root.to_path_buf());
            self.cache.clear();
        }
        ui.horizontal(|ui| {
            let name = root.file_name().unwrap_or_default().to_string_lossy();
            ui.label(theme::muted(name).small())
                .on_hover_text(root.display().to_string());
            let reload = icons::button(ui, Icon::RotateCw, icons::SMALL, theme::muted_color());
            if reload.on_hover_text("reload").clicked() {
                self.cache.clear();
            }
        });
        self.folder(ui, root, root, changed);
        self.show_preview(ui.ctx());
    }

    fn folder(&mut self, ui: &mut egui::Ui, root: &Path, dir: &Path, changed: &[String]) {
        let items = self.items(dir);
        if items.is_empty() {
            ui.label(theme::muted("(empty)").small());
        }
        for item in items {
            if item.dir {
                let shown = egui::CollapsingHeader::new(&item.name)
                    .id_salt(&item.path)
                    .show(ui, |ui| self.folder(ui, root, &item.path, changed));
                explorer_menu(&shown.header_response, &item);
            } else {
                self.file(ui, root, &item, changed);
            }
        }
    }

    fn file(&mut self, ui: &mut egui::Ui, root: &Path, item: &Item, changed: &[String]) {
        let relative = relative(root, &item.path);
        let text = if changed.contains(&relative) {
            RichText::new(&item.name).color(theme::green())
        } else {
            RichText::new(&item.name)
        };
        let label = ui.selectable_label(false, text);
        explorer_menu(&label, item);
        if label.clicked() {
            self.preview = Some(Preview {
                title: relative,
                text: preview_text(&item.path),
            });
        }
    }

    fn items(&mut self, dir: &Path) -> Vec<Item> {
        self.cache
            .entry(dir.to_path_buf())
            .or_insert_with(|| list(dir))
            .clone()
    }

    fn show_preview(&mut self, ctx: &egui::Context) {
        let Some(preview) = &self.preview else {
            return;
        };
        let mut open = true;
        egui::Window::new(&preview.title)
            .open(&mut open)
            .default_size([640.0, 520.0])
            .show(ctx, |ui| {
                egui::ScrollArea::both()
                    .drag_to_scroll(false)
                    .show(ui, |ui| {
                        ui.label(RichText::new(&preview.text).monospace());
                    });
            });
        if !open {
            self.preview = None;
        }
    }
}

/// Right-click on a tree item: a folder opens in the file manager, a file shows selected there.
fn explorer_menu(response: &egui::Response, item: &Item) {
    response.context_menu(|ui| {
        let label = if item.dir {
            "open in Explorer"
        } else {
            "show in Explorer"
        };
        if ui.button(label).clicked() {
            if item.dir {
                file_manager::open_folder(&item.path);
            } else {
                file_manager::reveal(&item.path);
            }
            ui.close_menu();
        }
    });
}

/// Folders first, then files, each sorted by name; hidden and build folders are left out.
fn list(dir: &Path) -> Vec<Item> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items: Vec<Item> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| Item {
            name: entry.file_name().to_string_lossy().into_owned(),
            dir: entry.file_type().is_ok_and(|t| t.is_dir()),
            path: entry.path(),
        })
        .filter(|item| !(item.dir && skipped_dir(&item.name)))
        .take(MAX_ITEMS)
        .collect();
    items.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.cmp(&b.name)));
    items
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn preview_text(path: &Path) -> String {
    let Ok(bytes) = fs::read(path) else {
        return "(could not read the file)".into();
    };
    let shown = &bytes[..bytes.len().min(MAX_PREVIEW)];
    match std::str::from_utf8(shown) {
        Ok(text) if bytes.len() > MAX_PREVIEW => format!("{text}\n[cut: the file is longer]"),
        Ok(text) => text.to_string(),
        Err(err) if err.valid_up_to() + 4 >= shown.len() => {
            String::from_utf8_lossy(shown).into_owned()
        }
        Err(_) => "(binary file)".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_come_first_and_build_folders_are_left_out() {
        let root = std::env::temp_dir().join("goodagent_file_tree_test");
        let _ = fs::remove_dir_all(&root);
        for dir in ["src", "target", ".git"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(root.join("Cargo.toml"), "").unwrap();
        fs::write(root.join(".env"), "").unwrap();
        let names: Vec<String> = list(&root).into_iter().map(|i| i.name).collect();
        assert_eq!(
            names,
            [String::from("src"), ".env".into(), "Cargo.toml".into()]
        );
        assert_eq!(relative(&root, &root.join("src").join("a.rs")), "src/a.rs");
    }

    #[test]
    fn binary_files_are_not_shown() {
        let path = std::env::temp_dir().join("goodagent_preview_test.bin");
        fs::write(
            &path,
            [0xff, 0xfe, 0x00, 0x01, 0xff, 0xff, 0x80, 0x80, 0x80, 0x80],
        )
        .unwrap();
        assert_eq!(preview_text(&path), "(binary file)");
        fs::write(&path, "fn main() {}").unwrap();
        assert_eq!(preview_text(&path), "fn main() {}");
    }
}
