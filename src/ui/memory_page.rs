use eframe::egui::{self, RichText};

use super::edit_menu;
use super::run_log;
use crate::memory::{self, MemoryEntry, Source, MAX_GLOBAL, MAX_PER_PROJECT};
use crate::theme;

const MAX_WIDTH: f32 = 960.0;

enum MemoryOp {
    Add(String),
    Update(u64, String),
    Remove(u64),
    /// Move an entry to a project folder, or to global with `None`.
    Move(u64, Option<String>),
    Clear,
}

/// Global learnings or one project folder's, picked at the top; loaded from disk when the
/// page is opened.
#[derive(Default)]
pub struct MemoryPage {
    /// The project folder shown; `None` is global.
    scope: Option<String>,
    entries: Vec<MemoryEntry>,
    /// Folders with learnings, plus the current code folder.
    projects: Vec<String>,
    /// Code mode's folder when the page was opened.
    current_project: Option<String>,
    draft: String,
    /// The entry being edited and its draft text.
    editing: Option<(u64, String)>,
    /// True after "clear all" was clicked, until confirmed or cancelled.
    confirm_clear: bool,
    error: Option<String>,
}

impl MemoryPage {
    /// `current_project` is code mode's folder, offered even before it has learnings.
    pub fn refresh(&mut self, current_project: Option<String>) {
        let memory = memory::load();
        self.projects = memory.projects();
        self.current_project = current_project.clone();
        if let Some(current) = current_project.filter(|p| !self.projects.contains(p)) {
            self.projects.push(current);
        }
        self.entries = memory.in_scope(self.scope.as_deref());
        self.entries.reverse();
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        ui.set_max_width(MAX_WIDTH);
        self.scope_picker(ui);
        let cleared = self.show_header(ui);
        let added = self.show_add(ui).or(cleared);
        let changed = egui::ScrollArea::vertical()
            .drag_to_scroll(false)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut op = None;
                for index in 0..self.entries.len() {
                    op = op.or(ui.push_id(index, |ui| self.entry_card(ui, index)).inner);
                    ui.add_space(8.0);
                }
                op
            })
            .inner;
        if let Some(op) = added.or(changed) {
            self.apply(op);
        }
    }

    /// Global or one project folder; switching reloads the list.
    fn scope_picker(&mut self, ui: &mut egui::Ui) {
        let before = self.scope.clone();
        egui::ComboBox::from_id_salt("memory_scope")
            .selected_text(scope_name(self.scope.as_deref()))
            .width(420.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.scope, None, "global");
                for project in &self.projects {
                    ui.selectable_value(&mut self.scope, Some(project.clone()), project);
                }
            });
        if self.scope != before {
            self.editing = None;
            self.confirm_clear = false;
            self.reload();
        }
        ui.add_space(8.0);
    }

    fn reload(&mut self) {
        self.refresh(self.current_project.clone());
    }

    fn show_header(&mut self, ui: &mut egui::Ui) -> Option<MemoryOp> {
        let op = ui
            .horizontal(|ui| {
                ui.label(RichText::new("memory").heading().color(theme::text()));
                if ui.small_button("refresh").clicked() {
                    self.reload();
                }
                self.clear_buttons(ui)
            })
            .inner;
        let about = match self.scope {
            None => format!(
                "Global learnings, added to every run and chat, newest first (up to \
{MAX_GLOBAL})."
            ),
            Some(_) => format!(
                "Learnings for this project folder, added only in code chats for it, newest \
first (up to {MAX_PER_PROJECT})."
            ),
        };
        ui.label(theme::muted(format!(
            "{about} The model saves them with the remember tool, the reviewer after steps and \
the check after replies. Never store secrets here."
        )));
        ui.label(theme::muted(memory::path().display().to_string()).small());
        if let Some(error) = &self.error {
            ui.label(RichText::new(error).color(theme::red()).small());
        }
        ui.add_space(12.0);
        op
    }

    /// "clear all" asks for a second click before deleting every entry.
    fn clear_buttons(&mut self, ui: &mut egui::Ui) -> Option<MemoryOp> {
        if self.entries.is_empty() {
            return None;
        }
        if !self.confirm_clear {
            self.confirm_clear = ui.small_button("clear all").clicked();
            return None;
        }
        let confirm = egui::Button::new(RichText::new("confirm clear").color(theme::red())).small();
        let confirmed = ui.add(confirm).clicked();
        if ui.small_button("cancel").clicked() {
            self.confirm_clear = false;
        }
        confirmed.then_some(MemoryOp::Clear)
    }

    fn show_add(&mut self, ui: &mut egui::Ui) -> Option<MemoryOp> {
        let added = ui
            .horizontal(|ui| {
                // Right to left: the button takes its width first, the text box the rest.
                let layout = egui::Layout::right_to_left(egui::Align::Center);
                ui.with_layout(layout, |ui| {
                    let clicked = ui.add(theme::primary_button("add")).clicked();
                    let field = egui::TextEdit::singleline(&mut self.draft)
                        .hint_text("add a learning...")
                        .desired_width(ui.available_width());
                    let edit = ui.add(field);
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    edit_menu::attach(&edit, &mut self.draft);
                    clicked || enter
                })
                .inner
            })
            .inner;
        ui.add_space(12.0);
        (added && !self.draft.trim().is_empty())
            .then(|| MemoryOp::Add(std::mem::take(&mut self.draft)))
    }

    fn entry_card(&mut self, ui: &mut egui::Ui, index: usize) -> Option<MemoryOp> {
        let entry = &self.entries[index];
        let (id, details) = (entry.id, details(entry));
        theme::card_frame()
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let mut cancel = false;
                let op = match &mut self.editing {
                    Some((editing, text)) if *editing == id => match edit_view(ui, text) {
                        Some(true) => Some(MemoryOp::Update(id, text.clone())),
                        Some(false) => {
                            cancel = true;
                            None
                        }
                        None => None,
                    },
                    _ => self.read_view(ui, index),
                };
                if cancel {
                    self.editing = None;
                }
                ui.label(theme::muted(details).small());
                op
            })
            .inner
    }

    fn read_view(&mut self, ui: &mut egui::Ui, index: usize) -> Option<MemoryOp> {
        let (id, text) = (self.entries[index].id, self.entries[index].text.clone());
        ui.label(RichText::new(&text).color(theme::text()));
        let mut op = None;
        ui.horizontal(|ui| {
            if ui.small_button("edit").clicked() {
                self.editing = Some((id, text.clone()));
            }
            if ui.small_button("delete").clicked() {
                op = Some(MemoryOp::Remove(id));
            }
            op = op.take().or_else(|| self.move_button(ui, id));
        });
        op
    }

    /// Project entries move to global; global ones to a project folder picked from a menu.
    fn move_button(&self, ui: &mut egui::Ui, id: u64) -> Option<MemoryOp> {
        if self.scope.is_some() {
            return ui
                .small_button("move to global")
                .clicked()
                .then_some(MemoryOp::Move(id, None));
        }
        let mut op = None;
        ui.add_enabled_ui(!self.projects.is_empty(), |ui| {
            ui.menu_button("move to project", |ui| {
                for project in &self.projects {
                    if ui.button(project).clicked() {
                        op = Some(MemoryOp::Move(id, Some(project.clone())));
                        ui.close_menu();
                    }
                }
            })
            .response
            .on_disabled_hover_text("choose a folder in code mode first");
        });
        op
    }

    fn apply(&mut self, op: MemoryOp) {
        let scope = self.scope.as_deref();
        let result = match op {
            MemoryOp::Add(text) => memory::remember(&text, Source::User, scope).map(|_| ()),
            MemoryOp::Update(id, text) => memory::change(|m| m.update(id, &text)),
            MemoryOp::Remove(id) => memory::change(|m| m.remove(id)),
            MemoryOp::Move(id, to) => memory::change(|m| m.move_to(id, to.as_deref())),
            MemoryOp::Clear => memory::change(|m| m.clear(scope)),
        };
        self.confirm_clear = false;
        self.error = result
            .err()
            .map(|e| format!("Could not save memory: {e:#}"));
        self.editing = None;
        self.reload();
    }
}

fn scope_name(scope: Option<&str>) -> String {
    match scope {
        None => "global".into(),
        Some(project) => format!("project: {project}"),
    }
}

/// Text box with save and cancel: `Some(true)` to save, `Some(false)` to cancel.
fn edit_view(ui: &mut egui::Ui, text: &mut String) -> Option<bool> {
    let edit = ui.add(
        egui::TextEdit::multiline(text)
            .desired_rows(2)
            .desired_width(f32::INFINITY),
    );
    edit_menu::attach(&edit, text);
    ui.horizontal(|ui| {
        let save = ui.add(theme::primary_button("save")).clicked();
        let cancel = ui.small_button("cancel").clicked();
        match (save, cancel) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        }
    })
    .inner
}

fn details(entry: &MemoryEntry) -> String {
    format!(
        "{} · {} UTC",
        entry.source.name(),
        run_log::format_time(entry.created_at)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_add_button_stays_inside_the_page() {
        let mut page = MemoryPage::default();
        crate::ui::sidebar::tests::assert_fits(|ui| {
            page.show_add(ui);
        });
    }
}
