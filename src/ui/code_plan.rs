use eframe::egui;
use serde::{Deserialize, Serialize};

use super::edit_menu;
use super::icons::{self, Icon};
use super::plan_panel::status_style;
use crate::code::plan::{Pinned, Proposal};
use crate::code::PlanReview;
use crate::plan::StepStatus;
use crate::theme;

/// The plan the model proposed in code mode; editable until approved.
#[derive(Clone, Serialize, Deserialize)]
pub struct CodePlan {
    #[serde(default)]
    pub title: String,
    /// The approach and the instructions that apply to every step.
    #[serde(default)]
    pub description: String,
    pub steps: Vec<String>,
    pub done: Vec<bool>,
    pub awaiting: bool,
    /// Where the card shows in the chat: the turn and the index of its entry list.
    #[serde(default)]
    pub anchor: Option<(usize, usize)>,
    /// The user's note per step; `None` while the step has no note field open.
    #[serde(default)]
    pub notes: Vec<Option<String>>,
}

pub enum PlanAnswer {
    Approve(PlanReview),
    /// A question or change request about the plan, sent from the message box.
    Discuss(PlanReview),
    Reject,
}

impl CodePlan {
    pub fn proposed(plan: Proposal) -> Self {
        Self {
            title: plan.title,
            description: plan.description,
            done: vec![false; plan.steps.len()],
            notes: vec![None; plan.steps.len()],
            steps: plan.steps,
            awaiting: true,
            anchor: None,
        }
    }

    /// A plan approved without asking (vibe mode); it only shows progress.
    pub fn approved(plan: Proposal) -> Self {
        Self {
            awaiting: false,
            ..Self::proposed(plan)
        }
    }

    /// The plan for the model once it was approved.
    pub fn pinned(&self) -> Option<Pinned> {
        (!self.awaiting).then(|| Pinned {
            title: self.title.clone(),
            description: self.description.clone(),
            steps: self.steps.clone(),
            done: self.done.clone(),
        })
    }

    pub fn mark_done(&mut self, index: usize) {
        if let Some(done) = self.done.get_mut(index) {
            *done = true;
        }
    }

    /// Approved steps, edited by the user; blank ones are dropped.
    fn approve(&mut self) -> PlanAnswer {
        let review = self.review(String::new());
        self.done = vec![false; self.steps.len()];
        self.awaiting = false;
        PlanAnswer::Approve(review)
    }

    pub fn discuss(&mut self, message: String) -> PlanAnswer {
        PlanAnswer::Discuss(self.review(message))
    }

    /// Drops blank steps (and their notes) and collects what the user left on the plan.
    fn review(&mut self, message: String) -> PlanReview {
        self.notes.resize(self.steps.len(), None);
        let kept: Vec<(String, Option<String>)> = self
            .steps
            .drain(..)
            .zip(self.notes.drain(..))
            .filter(|(step, _)| !step.trim().is_empty())
            .collect();
        (self.steps, self.notes) = kept.into_iter().unzip();
        PlanReview {
            title: self.title.trim().to_string(),
            description: self.description.trim().to_string(),
            steps: self.steps.clone(),
            notes: self
                .notes
                .iter()
                .map(|n| n.clone().unwrap_or_default())
                .collect(),
            message,
        }
    }

    /// Draws the plan card; returns the user's answer while it awaits approval.
    pub fn show(&mut self, ui: &mut egui::Ui) -> Option<PlanAnswer> {
        let mut answer = None;
        theme::section(ui, "plan", |ui| {
            if self.awaiting {
                answer = self.edit_view(ui);
            } else {
                self.progress_view(ui);
            }
        });
        answer
    }

    /// Status-only view for the sidebar, styled like an agent run's plan.
    pub fn show_status(&self, ui: &mut egui::Ui) {
        theme::section(ui, "plan", |ui| {
            let total = self.steps.len().max(1);
            let finished = self.done.iter().filter(|d| **d).count();
            let progress = if self.awaiting {
                "waiting for approval".to_string()
            } else {
                format!("{finished} of {} steps finished", self.steps.len())
            };
            self.header(ui);
            ui.label(theme::muted(progress).small());
            let bar = egui::ProgressBar::new(finished as f32 / total as f32)
                .desired_height(4.0)
                .fill(theme::accent_text());
            ui.add(bar);
            ui.add_space(6.0);
            for index in 0..self.steps.len() {
                self.status_row(ui, index);
            }
        });
    }

    fn status_row(&self, ui: &mut egui::Ui, index: usize) {
        let (icon, color, status) = status_style(self.status(index), false);
        ui.horizontal_top(|ui| {
            icons::show(ui, icon, icons::SMALL, color);
            ui.vertical(|ui| {
                ui.add(egui::Label::new(self.steps[index].as_str()).wrap());
                let label = format!("{}. {status}", index + 1);
                ui.label(egui::RichText::new(label).color(color).small());
            });
        });
        ui.add_space(4.0);
    }

    /// Done steps, then the first open one is next once the plan is approved.
    fn status(&self, index: usize) -> StepStatus {
        if self.done.get(index) == Some(&true) {
            return StepStatus::Done;
        }
        let next = self.done.iter().position(|done| !done);
        if !self.awaiting && next == Some(index) {
            StepStatus::InProgress
        } else {
            StepStatus::Pending
        }
    }

    /// The title and description as written; blank ones are left out.
    fn header(&self, ui: &mut egui::Ui) {
        if !self.title.trim().is_empty() {
            let title = egui::RichText::new(self.title.trim())
                .color(theme::text())
                .strong();
            ui.add(egui::Label::new(title).wrap());
        }
        if !self.description.trim().is_empty() {
            ui.add(egui::Label::new(theme::muted(self.description.trim())).wrap());
        }
        ui.add_space(4.0);
    }

    /// The title and description, editable before approval.
    fn edit_header(&mut self, ui: &mut egui::Ui) {
        let title = ui.add(
            egui::TextEdit::singleline(&mut self.title)
                .hint_text("title")
                .desired_width(f32::INFINITY),
        );
        edit_menu::attach(&title, &mut self.title);
        let description = ui.add(
            egui::TextEdit::multiline(&mut self.description)
                .hint_text("description: approach and instructions for every step")
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        );
        edit_menu::attach(&description, &mut self.description);
        ui.add_space(4.0);
    }

    fn progress_view(&self, ui: &mut egui::Ui) {
        self.header(ui);
        let finished = self.done.iter().filter(|d| **d).count();
        ui.label(theme::muted(format!("{finished} of {} steps done", self.steps.len())).small());
        for (index, step) in self.steps.iter().enumerate() {
            let (icon, color) = if self.done[index] {
                (Icon::Check, theme::green())
            } else {
                (Icon::Circle, theme::muted_color())
            };
            ui.horizontal_top(|ui| {
                icons::show(ui, icon, icons::SMALL, color);
                ui.add(egui::Label::new(format!("{}. {step}", index + 1)).wrap());
            });
        }
    }

    fn edit_view(&mut self, ui: &mut egui::Ui) -> Option<PlanAnswer> {
        ui.label(
            theme::muted(
                "Edit the steps or add notes, then approve. Ask about the plan or request \
                 changes in the message box.",
            )
            .small(),
        );
        self.edit_header(ui);
        self.notes.resize(self.steps.len(), None);
        let mut removed = None;
        for index in 0..self.steps.len() {
            if self.step_row(ui, index) {
                removed = Some(index);
            }
        }
        if let Some(index) = removed {
            self.steps.remove(index);
            self.notes.remove(index);
        }
        if ui.small_button("+ add step").clicked() {
            self.steps.push(String::new());
            self.notes.push(None);
        }
        ui.add_space(6.0);
        self.answer_buttons(ui)
    }

    /// One editable step with its note; returns whether its x was clicked.
    fn step_row(&mut self, ui: &mut egui::Ui, index: usize) -> bool {
        let mut removed = false;
        ui.horizontal_top(|ui| {
            ui.label(theme::muted(format!("{}.", index + 1)));
            // Right to left: the buttons take their width first, the text box fills the rest.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                removed = ui.small_button("x").clicked();
                let note = &mut self.notes[index];
                if note.is_none() && ui.small_button("note").clicked() {
                    *note = Some(String::new());
                }
                let edit = ui.add(
                    egui::TextEdit::multiline(&mut self.steps[index])
                        .desired_rows(1)
                        .desired_width(ui.available_width()),
                );
                edit_menu::attach(&edit, &mut self.steps[index]);
            });
        });
        if let Some(note) = &mut self.notes[index] {
            let edit = ui.add(
                egui::TextEdit::singleline(note)
                    .hint_text("note for this step")
                    .desired_width(f32::INFINITY),
            );
            edit_menu::attach(&edit, note);
        }
        removed
    }

    fn answer_buttons(&mut self, ui: &mut egui::Ui) -> Option<PlanAnswer> {
        ui.horizontal(|ui| {
            let can_approve = self.steps.iter().any(|s| !s.trim().is_empty());
            let approve = ui.add_enabled(can_approve, theme::primary_button("approve plan"));
            if approve.clicked() {
                return Some(self.approve());
            }
            ui.button("reject").clicked().then_some(PlanAnswer::Reject)
        })
        .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(steps: &[&str]) -> CodePlan {
        CodePlan::proposed(Proposal {
            steps: steps.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        })
    }

    #[test]
    fn long_steps_and_paths_do_not_widen_the_sidebar() {
        let long =
            "edit_the_file_src/some/really/long/path/without_spaces_at_all_here.rs".repeat(2);
        let mut plan = plan(&[&long, "short"]);
        plan.description = long.clone();
        plan.notes[0] = Some(long.clone());
        let widths = crate::ui::sidebar::tests::panel_widths(5, |ui| {
            plan.show(ui);
            ui.add(egui::Label::new(long.as_str()).wrap());
        });
        assert!(widths[4] <= 330.0, "panel grew: {widths:?}");
        plan.awaiting = false;
        let widths = crate::ui::sidebar::tests::panel_widths(5, |ui| {
            plan.show(ui);
        });
        assert!(widths[4] <= 330.0, "panel grew: {widths:?}");
    }

    #[test]
    fn approve_drops_blank_steps_and_resets_progress() {
        let mut plan = plan(&["a", " ", "b"]);
        plan.notes[1] = Some("dropped".into());
        plan.notes[2] = Some("keep".into());
        plan.mark_done(0);
        match plan.approve() {
            PlanAnswer::Approve(review) => {
                assert_eq!(review.steps, vec!["a", "b"]);
                assert_eq!(review.notes, vec!["", "keep"]);
            }
            _ => panic!("expected approval"),
        }
        assert_eq!(plan.done, vec![false, false]);
        plan.mark_done(1);
        plan.mark_done(9);
        assert_eq!(plan.done, vec![false, true]);
    }

    #[test]
    fn sidebar_status_marks_done_and_the_step_in_progress() {
        let mut plan = plan(&["a", "b", "c"]);
        assert!(
            plan.status(0) == StepStatus::Pending,
            "nothing runs before approval"
        );
        plan.awaiting = false;
        plan.mark_done(0);
        assert!(plan.status(0) == StepStatus::Done);
        assert!(plan.status(1) == StepStatus::InProgress);
        assert!(plan.status(2) == StepStatus::Pending);
        let long = "src/some/really/long/path/without_spaces_at_all_here.rs".repeat(3);
        plan.steps[2] = long;
        let widths = crate::ui::sidebar::tests::panel_widths(5, |ui| plan.show_status(ui));
        assert!(widths[4] <= 330.0, "panel grew: {widths:?}");
    }

    #[test]
    fn discuss_keeps_the_plan_waiting() {
        let mut plan = plan(&["a"]);
        plan.title = " Locking ".into();
        plan.description = "Keep the API.".into();
        match plan.discuss("why a?".into()) {
            PlanAnswer::Discuss(review) => {
                assert_eq!(review.message, "why a?");
                assert_eq!(review.title, "Locking");
                assert_eq!(review.description, "Keep the API.");
            }
            _ => panic!("expected discussion"),
        }
        assert!(plan.awaiting);
    }
}
