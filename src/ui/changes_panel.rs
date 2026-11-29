use std::ops::Range;

use eframe::egui::{self, RichText};

use super::diff_view;
use crate::code::{ChangeLog, FileSummary, Rollback};
use crate::diff::Hunk;
use crate::theme;

const POPUP_SIZE: [f32; 2] = [920.0, 620.0];
const PAGE_SIZE: usize = 20;

#[derive(Clone, PartialEq, Eq)]
enum Target {
    File(String),
    All,
}

/// The files changed in a code chat, with their diffs and rollback.
#[derive(Default)]
pub struct ChangesPanel {
    /// The file whose diff popup is open, with its hunks for the log version they came from.
    open: Option<(String, usize, Vec<Hunk>)>,
    summary: Option<(usize, Vec<FileSummary>)>,
    /// A rollback stopped because files changed since; waiting for "restore anyway".
    conflict: Option<(Target, Vec<String>)>,
    error: Option<String>,
    /// The page of the file list shown, 0 being the most recent files.
    page: usize,
}

impl ChangesPanel {
    /// Draws the panel; returns the paths that were rolled back.
    pub fn show(&mut self, ui: &mut egui::Ui, log: &mut ChangeLog, enabled: bool) -> Vec<String> {
        if log.is_empty() {
            self.open = None;
            return Vec::new();
        }
        let mut target = None;
        theme::section(ui, "changed files", |ui| {
            ui.add_enabled_ui(enabled, |ui| target = self.contents(ui, log));
        });
        self.popup(ui.ctx(), log);
        match target {
            Some((target, force)) => self.rollback(log, target, force),
            None => Vec::new(),
        }
    }

    fn popup(&mut self, ctx: &egui::Context, log: &ChangeLog) {
        self.refresh_open(log);
        let Some((path, _, hunks)) = &self.open else {
            return;
        };
        let mut keep = true;
        egui::Window::new(format!("diff · {path}"))
            .id(egui::Id::new("changes_diff_popup"))
            .open(&mut keep)
            .collapsible(false)
            .resizable(true)
            .default_size(POPUP_SIZE)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .show(ctx, |ui| {
                let (added, removed) = hunks.iter().fold((0, 0), |(a, r), hunk| {
                    let (ha, hr) = crate::diff::counts(&hunk.lines);
                    (a + ha, r + hr)
                });
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("+{added}"))
                            .color(theme::green())
                            .strong(),
                    );
                    ui.label(
                        RichText::new(format!("-{removed}"))
                            .color(theme::red())
                            .strong(),
                    );
                    ui.label(theme::muted("since the chat's first change to this file").small());
                });
                ui.add_space(6.0);
                let height = ui.available_height();
                diff_view::show(ui, ("popup_diff", path), hunks, height);
            });
        if !keep {
            self.open = None;
        }
    }

    fn contents(&mut self, ui: &mut egui::Ui, log: &ChangeLog) -> Option<(Target, bool)> {
        if let Some(error) = &self.error {
            ui.label(RichText::new(error).color(theme::red()).small());
        }
        let mut target = self.conflict_prompt(ui);
        let version = log.version();
        if self.summary.as_ref().is_none_or(|(v, _)| *v != version) {
            self.summary = Some((version, log.summary()));
        }
        let files = self
            .summary
            .take()
            .map(|(_, files)| files)
            .unwrap_or_default();
        let shown = page_range(files.len(), &mut self.page);
        for file in &files[shown.clone()] {
            target = target.or(self.file_row(ui, log, file));
        }
        self.pager(ui, shown, files.len());
        self.summary = Some((version, files));
        if ui.small_button("rollback all").clicked() {
            target = Some((Target::All, false));
        }
        target
    }

    /// "1-20 of 312" with buttons to the newer and older pages; only when there are several.
    fn pager(&mut self, ui: &mut egui::Ui, shown: Range<usize>, total: usize) {
        if total <= PAGE_SIZE {
            return;
        }
        ui.horizontal(|ui| {
            let newer = ui.add_enabled(self.page > 0, egui::Button::new("< newer").small());
            if newer.clicked() {
                self.page -= 1;
            }
            let older = ui.add_enabled(shown.end < total, egui::Button::new("older >").small());
            if older.clicked() {
                self.page += 1;
            }
            let text = format!("{}-{} of {total}", shown.start + 1, shown.end);
            ui.label(theme::muted(text).small());
        });
    }

    fn file_row(
        &mut self,
        ui: &mut egui::Ui,
        log: &ChangeLog,
        file: &FileSummary,
    ) -> Option<(Target, bool)> {
        let is_open = self.open.as_ref().is_some_and(|(p, _, _)| *p == file.path);
        let mut target = None;
        ui.push_id(&file.path, |ui| {
            ui.horizontal(|ui| {
                let diff = egui::Button::new("diff").small().selected(is_open);
                if ui.add(diff).clicked() {
                    self.toggle(log, &file.path, is_open);
                }
                if ui.small_button("rollback").clicked() {
                    target = Some((Target::File(file.path.clone()), false));
                }
                ui.add(egui::Label::new(counts(file)).truncate());
            });
        });
        target
    }

    fn toggle(&mut self, log: &ChangeLog, path: &str, is_open: bool) {
        self.open = None;
        if !is_open {
            self.open = Some((path.to_string(), usize::MAX, Vec::new()));
            self.refresh_open(log);
        }
    }

    fn refresh_open(&mut self, log: &ChangeLog) {
        let Some((path, version, hunks)) = &mut self.open else {
            return;
        };
        if *version == log.version() {
            return;
        }
        match log.net(path) {
            Some((before, after)) => {
                *hunks = diff_view::hunks(before, after);
                *version = log.version();
            }
            // Rolled back: nothing left to show.
            None => self.open = None,
        }
    }

    fn conflict_prompt(&mut self, ui: &mut egui::Ui) -> Option<(Target, bool)> {
        let (target, paths) = self.conflict.as_ref()?;
        let text = format!("changed since the chat's last edit: {}", paths.join(", "));
        ui.label(RichText::new(text).color(theme::yellow()).small());
        let (restore, cancel) = ui
            .horizontal(|ui| {
                let restore = ui.small_button("restore anyway").clicked();
                (restore, ui.small_button("cancel").clicked())
            })
            .inner;
        let answer = restore.then(|| (target.clone(), true));
        if cancel {
            self.conflict = None;
        }
        answer
    }

    fn rollback(&mut self, log: &mut ChangeLog, target: Target, force: bool) -> Vec<String> {
        let paths = match &target {
            Target::File(path) => vec![path.clone()],
            Target::All => log.paths(),
        };
        let (mut restored, mut conflicts) = (Vec::new(), Vec::new());
        self.error = None;
        for path in paths {
            match log.rollback(&path, force) {
                Ok(Rollback::Done) => restored.push(path),
                Ok(Rollback::Conflict) => conflicts.push(path),
                Err(err) => self.error = Some(format!("{err:#}")),
            }
        }
        self.conflict = (!conflicts.is_empty()).then_some((target, conflicts));
        restored
    }
}

/// The files on `page`, which moves back to the last page when the list got shorter.
fn page_range(total: usize, page: &mut usize) -> Range<usize> {
    let last = total.saturating_sub(1) / PAGE_SIZE;
    *page = (*page).min(last);
    let start = *page * PAGE_SIZE;
    start..(start + PAGE_SIZE).min(total)
}

fn counts(file: &FileSummary) -> RichText {
    let tag = if file.created { " (new)" } else { "" };
    RichText::new(format!(
        "{}{tag}  +{} -{}",
        file.path, file.added, file.removed
    ))
    .small()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::FileChange;

    #[test]
    fn pages_hold_twenty_files_and_stay_in_range() {
        let mut page = 0;
        assert_eq!(page_range(5, &mut page), 0..5);
        assert_eq!(page_range(0, &mut page), 0..0);
        page = 1;
        assert_eq!(page_range(45, &mut page), 20..40);
        page = 2;
        assert_eq!(page_range(45, &mut page), 40..45);
        assert_eq!(page_range(30, &mut page), 20..30, "back to the last page");
        assert_eq!(page, 1);
    }

    #[test]
    fn open_diffs_with_long_lines_do_not_widen_the_sidebar() {
        let long =
            "let value = some_function_with_a_long_name(argument_one, argument_two);".repeat(3);
        let mut log = ChangeLog::new(std::env::temp_dir());
        log.record(FileChange {
            path: "src/a_rather_long_folder_name/another_long_file_name.rs".into(),
            before: Some("old\n".into()),
            after: format!("{long}\n"),
        });
        let mut panel = ChangesPanel::default();
        panel.toggle(
            &log,
            "src/a_rather_long_folder_name/another_long_file_name.rs",
            false,
        );
        let widths = crate::ui::sidebar::tests::panel_widths(5, |ui| {
            panel.show(ui, &mut log, true);
        });
        assert!(widths[4] <= 330.0, "panel grew: {widths:?}");
    }
}
