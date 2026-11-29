use eframe::egui::{self, Color32, Label, Margin, RichText, Rounding};

use super::edit_menu;
use super::file_manager;
use super::icons::{self, Icon};
use super::run::{Phase, Run};
use super::widgets;
use crate::plan::{Plan, Step, StepStatus};
use crate::theme;

pub enum PlanAction {
    Approve,
    BackToOptions,
    /// Ask the planner for a fresh set of options.
    NewOptions,
    Retry,
    /// Let the step that stopped at the turn limit keep going.
    Continue,
    Skip,
    Stop,
    Reset,
    /// Continue a loaded or finished run from its next pending step.
    Resume,
    /// Run one finished step again.
    RetryStep(usize),
    /// Redo only the final reply of the step that ran last.
    RetryReply(usize),
    /// Open the side chat about a step.
    OpenChat(usize),
}

const SUBSTEP_INDENT: f32 = 16.0;

enum EditOp {
    MoveUp(usize),
    MoveDown(usize),
    Delete(usize),
    Retry(usize),
    RetryReply(usize),
    Chat(usize),
}

pub fn show(ui: &mut egui::Ui, run: &mut Run) -> Option<PlanAction> {
    egui::TopBottomPanel::bottom("plan_footer")
        .frame(egui::Frame::none().inner_margin(egui::Margin::symmetric(0.0, 6.0)))
        .show_inside(ui, |ui| {
            ui.separator();
            log_footer(ui, run);
        });
    ui.horizontal(|ui| {
        ui.label(RichText::new("Plan").color(theme::text()).strong());
        ui.label(theme::muted(phase_label(run.phase)).small());
    });
    ui.add_space(4.0);
    if run.plan.steps.is_empty() {
        ui.label(theme::muted(empty_hint(run.phase)));
        return None;
    }
    let open = summary(ui, run);
    ui.add_space(10.0);
    let action = controls(ui, run.phase, run.can_resume(), run.can_continue());
    let editable = matches!(run.phase, Phase::Editing | Phase::Running | Phase::Waiting);
    if editable || run.phase == Phase::Checking {
        ui.add_space(4.0);
        ui.checkbox(&mut run.auto_retry, theme::muted("auto retry failed steps"));
    }
    if !open {
        return action;
    }
    ui.add_space(8.0);
    description(ui, run);
    ui.add_space(8.0);
    let modes = Modes {
        editable,
        reviewing: run.phase == Phase::Editing,
        retryable: run.can_retry_steps(),
        last_step: run.last_step,
        show_next: matches!(run.phase, Phase::Running | Phase::Waiting),
    };
    let step_action = egui::ScrollArea::vertical()
        .drag_to_scroll(false)
        .auto_shrink([false, false])
        .show(ui, |ui| steps(ui, &mut run.plan, &modes))
        .inner;
    step_action.or(action)
}

/// The title (editable while the plan waits for approval) and how many steps are finished;
/// returns whether the description and steps show. They always do during review.
fn summary(ui: &mut egui::Ui, run: &mut Run) -> bool {
    let open = if run.phase == Phase::Editing {
        edit_heading(ui, run);
        true
    } else {
        let title = match run.plan_title.trim() {
            "" => "Plan steps",
            title => title,
        };
        widgets::disclosure(ui, ui.id().with("plan_details"), title)
    };
    let total = run.plan.steps.len();
    let done = run
        .plan
        .steps
        .iter()
        .filter(|s| matches!(s.status, StepStatus::Done | StepStatus::Skipped))
        .count();
    ui.label(theme::muted(format!("{done} of {total} steps finished")).small());
    open
}

/// The description in small, faded text, under the title once expanded.
fn description(ui: &mut egui::Ui, run: &Run) {
    if run.phase != Phase::Editing && !run.plan_description.trim().is_empty() {
        let text = theme::muted(run.plan_description.trim()).small();
        ui.add(Label::new(text).wrap());
    }
}

/// The title and description, editable until the plan is approved.
fn edit_heading(ui: &mut egui::Ui, run: &mut Run) {
    let title = ui.add(
        egui::TextEdit::singleline(&mut run.plan_title)
            .hint_text("title")
            .desired_width(f32::INFINITY),
    );
    edit_menu::attach(&title, &mut run.plan_title);
    let description = ui.add(
        egui::TextEdit::multiline(&mut run.plan_description)
            .hint_text("description: approach and instructions for every step")
            .desired_rows(2)
            .desired_width(f32::INFINITY),
    );
    edit_menu::attach(&description, &mut run.plan_description);
    ui.add_space(4.0);
}

fn log_footer(ui: &mut egui::Ui, run: &Run) {
    if let Some(error) = &run.log_error {
        ui.label(
            RichText::new(format!("not saved: {error}"))
                .color(theme::red())
                .small(),
        );
    }
    let Some(path) = run.log_path() else {
        return;
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    ui.label(theme::muted(format!("saved to {name}")).small())
        .on_hover_text(path.display().to_string());
    if ui.small_button("open folder").clicked() {
        file_manager::reveal(path);
    }
}

fn controls(
    ui: &mut egui::Ui,
    phase: Phase,
    can_resume: bool,
    can_continue: bool,
) -> Option<PlanAction> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| match phase {
        Phase::Editing => {
            if ui.add(theme::primary_button("approve & run")).clicked() {
                action = Some(PlanAction::Approve);
            }
            if ui.button("other options").clicked() {
                action = Some(PlanAction::BackToOptions);
            }
            let new_options =
                icons::labeled(ui.ctx(), Icon::RotateCw, "new options", theme::text());
            if ui.add(new_options).clicked() {
                action = Some(PlanAction::NewOptions);
            }
        }
        Phase::Running | Phase::Checking | Phase::Asking => {
            if ui.button("stop").clicked() {
                action = Some(PlanAction::Stop);
            }
        }
        Phase::Waiting => {
            let label = RichText::new("continue").color(theme::on_accent()).strong();
            let continue_button =
                icons::labeled(ui.ctx(), Icon::ChevronRight, label, theme::on_accent())
                    .fill(theme::accent());
            if can_continue && ui.add(continue_button).clicked() {
                action = Some(PlanAction::Continue);
            }
            let retry = if can_continue {
                egui::Button::new("retry")
            } else {
                theme::primary_button("retry")
            };
            if ui.add(retry).clicked() {
                action = Some(PlanAction::Retry);
            }
            if ui.button("skip").clicked() {
                action = Some(PlanAction::Skip);
            }
            if ui.button("stop").clicked() {
                action = Some(PlanAction::Stop);
            }
        }
        Phase::Finished => {
            if can_resume && ui.add(theme::primary_button("resume")).clicked() {
                action = Some(PlanAction::Resume);
            }
            if ui.button("new goal").clicked() {
                action = Some(PlanAction::Reset);
            }
        }
        Phase::Idle | Phase::Planning | Phase::Choosing => {}
    });
    action
}

struct Modes {
    editable: bool,
    /// The plan waits for approval; steps can get notes.
    reviewing: bool,
    retryable: bool,
    last_step: Option<usize>,
    show_next: bool,
}

/// Draws the step list; edits apply directly, retry and chat clicks are returned.
fn steps(ui: &mut egui::Ui, plan: &mut Plan, modes: &Modes) -> Option<PlanAction> {
    let next = plan.next_pending().filter(|_| modes.show_next);
    let count = plan.steps.len();
    let labels: Vec<String> = (0..count).map(|i| plan.label(i)).collect();
    let mut op = None;
    for (index, step) in plan.steps.iter_mut().enumerate() {
        let row = Row {
            index,
            count,
            label: &labels[index],
            editable: modes.editable,
            reviewing: modes.reviewing,
            retryable: modes.retryable,
            ran_last: modes.last_step == Some(index),
            is_next: next == Some(index),
        };
        op = op.or(ui.push_id(index, |ui| step_row(ui, &row, step)).inner);
        ui.add_space(8.0);
    }
    if modes.editable && ui.button("+ add step").clicked() {
        plan.steps.push(Step::new(String::new(), false));
    }
    match op {
        Some(EditOp::Retry(index)) => Some(PlanAction::RetryStep(index)),
        Some(EditOp::RetryReply(index)) => Some(PlanAction::RetryReply(index)),
        Some(EditOp::Chat(index)) => Some(PlanAction::OpenChat(index)),
        Some(op) => {
            apply(plan, op);
            None
        }
        None => None,
    }
}

struct Row<'a> {
    index: usize,
    count: usize,
    label: &'a str,
    editable: bool,
    reviewing: bool,
    retryable: bool,
    ran_last: bool,
    is_next: bool,
}

fn step_row(ui: &mut egui::Ui, row: &Row, step: &mut Step) -> Option<EditOp> {
    let style = status_style(step.status, row.is_next);
    let rect_id = ui.id().with("row_rect");
    let hovered = ui
        .data(|d| d.get_temp::<egui::Rect>(rect_id))
        .is_some_and(|rect| ui.rect_contains_pointer(rect));
    let active = row.is_next || matches!(step.status, StepStatus::InProgress | StepStatus::Waiting);
    let drawn = ui.horizontal_top(|ui| {
        if step.substep {
            ui.add_space(SUBSTEP_INDENT);
        }
        step_frame(active, style.1)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // The frame sits in a horizontal row (for the sub-step indent); stack its lines.
                ui.vertical(|ui| step_card(ui, row, step, style, hovered))
                    .inner
            })
            .inner
    });
    ui.data_mut(|d| d.insert_temp(rect_id, drawn.response.rect));
    drawn.inner
}

/// Title line, status line with the step's buttons, then the note.
fn step_card(
    ui: &mut egui::Ui,
    row: &Row,
    step: &mut Step,
    (icon, color, status): (Icon, Color32, &str),
    hovered: bool,
) -> Option<EditOp> {
    let open = matches!(step.status, StepStatus::Pending | StepStatus::Waiting);
    let can_edit = (row.editable && open) || step.editing;
    ui.horizontal_top(|ui| {
        icons::show(ui, icon, icons::SIZE, color);
        if can_edit {
            let edit = ui.add(
                egui::TextEdit::multiline(&mut step.text)
                    .desired_rows(1)
                    .desired_width(f32::INFINITY),
            );
            edit_menu::attach(&edit, &mut step.text);
        } else {
            ui.add(Label::new(step_text(step)).wrap());
        }
    });
    let op = ui
        .horizontal_wrapped(|ui| {
            let text = format!("{}. {status}", row.label);
            ui.label(RichText::new(text).color(color).small());
            step_buttons(ui, row, step, hovered)
        })
        .inner;
    note(ui, step);
    if row.reviewing {
        user_note(ui, step);
    }
    op
}

/// The user's note for the planner and the executor, opened with the `note` chip.
fn user_note(ui: &mut egui::Ui, step: &mut Step) {
    if let Some(note) = &mut step.user_note {
        let edit = ui.add(
            egui::TextEdit::singleline(note)
                .hint_text("note for this step")
                .desired_width(f32::INFINITY),
        );
        edit_menu::attach(&edit, note);
    }
}

fn step_buttons(ui: &mut egui::Ui, row: &Row, step: &mut Step, hovered: bool) -> Option<EditOp> {
    let mut op = None;
    if row.reviewing && step.user_note.is_none() && small(ui, "note") {
        step.user_note = Some(String::new());
    }
    if row.editable && step.status == StepStatus::Pending {
        op = edit_buttons(ui, row.index, row.count);
    }
    let finished = matches!(
        step.status,
        StepStatus::Done | StepStatus::Failed | StepStatus::Skipped
    );
    if row.retryable && finished && chip(ui, Some(Icon::RotateCw), "retry") {
        op = Some(EditOp::Retry(row.index));
    }
    if row.retryable && finished && row.ran_last && chip(ui, Some(Icon::RotateCw), "retry reply") {
        op = Some(EditOp::RetryReply(row.index));
    }
    if row.retryable && finished && !step.editing && chip(ui, Some(Icon::Pencil), "edit") {
        step.editing = true;
    }
    let show_chat = hovered || !step.comments.is_empty();
    if hover_chip(ui, show_chat, None, &chat_label(step)) {
        op = Some(EditOp::Chat(row.index));
    }
    op
}

/// Running, waiting and next steps stand out with a filled card in their status color.
fn step_frame(active: bool, color: Color32) -> egui::Frame {
    let (fill, stroke) = if active {
        (theme::surface(), color)
    } else {
        (Color32::TRANSPARENT, theme::border())
    };
    egui::Frame::none()
        .fill(fill)
        .stroke(theme::hairline(stroke))
        .rounding(Rounding::same(4.0))
        .inner_margin(Margin::symmetric(8.0, 6.0))
}

/// Result or failure reason; failures are shown in red so they are easy to spot.
fn note(ui: &mut egui::Ui, step: &Step) {
    if step.note.is_empty() {
        return;
    }
    let failed = matches!(step.status, StepStatus::Failed | StepStatus::Waiting);
    let color = if failed {
        theme::red()
    } else {
        theme::muted_color()
    };
    ui.add(Label::new(RichText::new(&step.note).color(color).small()).wrap());
}

fn chat_label(step: &Step) -> String {
    match step.comments.len() {
        0 => "chat".into(),
        n => format!("chat ({n})"),
    }
}

fn edit_buttons(ui: &mut egui::Ui, index: usize, count: usize) -> Option<EditOp> {
    let mut op = None;
    if index > 0 && small_icon(ui, Icon::ArrowUp, "move up") {
        op = Some(EditOp::MoveUp(index));
    }
    if index + 1 < count && small_icon(ui, Icon::ArrowDown, "move down") {
        op = Some(EditOp::MoveDown(index));
    }
    if small_icon(ui, Icon::X, "delete") {
        op = Some(EditOp::Delete(index));
    }
    op
}

fn small(ui: &mut egui::Ui, text: &str) -> bool {
    ui.add(egui::Button::new(theme::muted(text).small()).frame(false))
        .clicked()
}

fn small_icon(ui: &mut egui::Ui, icon: Icon, hover: &str) -> bool {
    icons::button(ui, icon, icons::SMALL, theme::muted_color())
        .on_hover_text(hover)
        .clicked()
}

/// A chip shown only while `shown`; its space is kept while hidden so the layout doesn't move.
pub(super) fn hover_chip(ui: &mut egui::Ui, shown: bool, icon: Option<Icon>, text: &str) -> bool {
    let clicked = icons::keep_space(ui, shown, |ui| chip(ui, icon, text));
    shown && clicked
}

/// A small bordered button for step actions, with a hand cursor on hover.
pub(super) fn chip(ui: &mut egui::Ui, icon: Option<Icon>, text: &str) -> bool {
    let color = theme::accent_text();
    let label = RichText::new(text).color(color).small();
    let button = match icon {
        Some(icon) => {
            let image = icons::image(ui.ctx(), icon, icons::SMALL, color);
            egui::Button::image_and_text(image, label)
        }
        None => egui::Button::new(label),
    };
    let button = button
        .fill(theme::surface())
        .stroke(theme::hairline(theme::border()))
        .rounding(Rounding::same(4.0));
    ui.add(button)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// Only pending steps move, and only by swapping with a pending step at the same level,
/// so finished steps stay ahead of the ones still to run and sub-steps stay with their parent.
fn apply(plan: &mut Plan, op: EditOp) {
    let pending = |plan: &Plan, i: usize| plan.steps[i].status == StepStatus::Pending;
    let swappable = |plan: &Plan, a: usize, b: usize| {
        pending(plan, a) && pending(plan, b) && plan.steps[a].substep == plan.steps[b].substep
    };
    match op {
        EditOp::MoveUp(i) if swappable(plan, i, i - 1) => plan.steps.swap(i, i - 1),
        EditOp::MoveDown(i) if swappable(plan, i, i + 1) => plan.steps.swap(i, i + 1),
        EditOp::Delete(i) => {
            plan.steps.remove(i);
        }
        _ => {}
    }
}

/// Small and faded, except steps that need attention: running, waiting or failed.
fn step_text(step: &Step) -> RichText {
    let text = RichText::new(&step.text).small();
    match step.status {
        StepStatus::InProgress | StepStatus::Waiting | StepStatus::Failed => {
            text.color(theme::text())
        }
        StepStatus::Skipped => text.color(theme::muted_color()).strikethrough(),
        StepStatus::Pending | StepStatus::Done => text.color(theme::muted_color()),
    }
}

pub(super) fn status_style(status: StepStatus, is_next: bool) -> (Icon, Color32, &'static str) {
    match status {
        StepStatus::Pending if is_next => (Icon::ChevronRight, theme::text(), "next"),
        StepStatus::Pending => (Icon::Circle, theme::muted_color(), "pending"),
        StepStatus::InProgress => (Icon::CircleDashed, theme::accent_text(), "in progress"),
        StepStatus::Waiting => (Icon::Diamond, theme::yellow(), "waiting"),
        StepStatus::Failed => (Icon::X, theme::red(), "failed"),
        StepStatus::Done => (Icon::Check, theme::green(), "done"),
        StepStatus::Skipped => (Icon::Minus, theme::muted_color(), "skipped"),
    }
}

fn phase_label(phase: Phase) -> &'static str {
    match phase {
        Phase::Idle => "",
        Phase::Planning => "drafting...",
        Phase::Choosing => "pick an option",
        Phase::Editing => "edit, then approve",
        Phase::Running => "running",
        Phase::Checking => "checking goal",
        Phase::Waiting => "paused",
        Phase::Asking => "has questions",
        Phase::Finished => "finished",
    }
}

fn empty_hint(phase: Phase) -> &'static str {
    match phase {
        Phase::Planning => "Drafting plan options...",
        Phase::Choosing => "Pick one of the options to edit it here.",
        _ => "No plan yet. Describe a goal below.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::PlanOption;

    /// The sidebar showed the description and every step, which was too much at a glance.
    #[test]
    fn a_running_plan_shows_its_title_and_progress_until_expanded() {
        let option = PlanOption {
            title: "Plan A".into(),
            description: String::new(),
            steps: vec!["search the docs".into(), "write the answer".into()],
        };
        let mut run = Run::default();
        run.plan = Plan::from_option(&option);
        run.plan_title = "Plan A".into();
        run.plan_description = "Search first.".into();
        run.plan.steps[0].status = StepStatus::Done;
        run.phase = Phase::Running;
        let painted = crate::ui::sidebar::tests::painted_text(|ui| {
            show(ui, &mut run);
        });
        assert!(painted.contains("Plan A"), "{painted}");
        assert!(painted.contains("1 of 2 steps finished"), "{painted}");
        assert!(!painted.contains("search the docs"), "{painted}");
        assert!(!painted.contains("Search first."), "{painted}");
    }
}
