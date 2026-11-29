use eframe::egui::collapsing_header::CollapsingState;
use eframe::egui::{self, Color32, Label, Margin, RichText, Rounding, Sense};

use super::copy_text;
use super::edit_menu;
use super::icons::{self, Icon};
use super::markdown;
use super::plan_panel::status_style;
use super::run::{Entry, Phase, Run};
use super::scroll;
use super::sticky;
use crate::plan::{Plan, PlanOption};
use crate::subagent;
use crate::theme;

const MAX_ARGS_PREVIEW: usize = 160;
const MAX_OUTPUT_PREVIEW: usize = 90;
const MAX_OUTPUT: usize = 6000;
const ENTRY_SPACING: f32 = 12.0;

pub enum OptionsAction {
    Choose(usize),
    More,
    /// Start over with the edited goal.
    EditGoal(String),
}

/// `goal_edit` holds the goal being edited.
pub fn show(ui: &mut egui::Ui, run: &Run, goal_edit: &mut Option<String>) -> Option<OptionsAction> {
    scroll::transcript(ui, |ui| {
        if run.transcript.is_empty() {
            welcome(ui);
        } else {
            // One row tall: a bare right-to-left layout would take all the remaining height.
            let row = egui::vec2(ui.available_width(), 20.0);
            let layout = egui::Layout::right_to_left(egui::Align::Center);
            ui.allocate_ui_with_layout(row, layout, |ui| {
                copy_text::all_button(ui, &run.transcript);
            });
        }
        let edited = goal_view(ui, run, goal_edit);
        entries_by_step(ui, &run.transcript, &run.plan);
        edited.or(footer(ui, run))
    })
}

/// The goal with an `edit` button; editing it starts a new run.
fn goal_view(
    ui: &mut egui::Ui,
    run: &Run,
    goal_edit: &mut Option<String>,
) -> Option<OptionsAction> {
    let Some(Entry::User { goal, input }) = run.transcript.first() else {
        return None;
    };
    if let Some(text) = goal_edit {
        let (action, closed) = goal_edit_box(ui, text);
        if closed {
            *goal_edit = None;
        }
        return action;
    }
    user_view(ui, goal, input);
    if !run.is_busy() && ui.small_button("edit").clicked() {
        *goal_edit = Some(goal.clone());
    }
    ui.add_space(ENTRY_SPACING);
    None
}

/// Returns the action and whether the box closed.
fn goal_edit_box(ui: &mut egui::Ui, text: &mut String) -> (Option<OptionsAction>, bool) {
    let edit = ui.add(
        egui::TextEdit::multiline(text)
            .desired_rows(2)
            .desired_width(f32::INFINITY),
    );
    edit_menu::attach(&edit, text);
    let (rerun, cancel) = ui
        .horizontal(|ui| {
            let ready = !text.trim().is_empty();
            let rerun = ui.add_enabled(ready, theme::primary_button("plan again"));
            (rerun.clicked(), ui.button("cancel").clicked())
        })
        .inner;
    let action = rerun.then(|| OptionsAction::EditGoal(text.trim().to_string()));
    ui.add_space(ENTRY_SPACING);
    (action, rerun || cancel)
}

/// Entries before the first step are always shown (except the goal, drawn by `goal_view`);
/// each step's entries form a group that is collapsed by default except for the latest one.
fn entries_by_step(ui: &mut egui::Ui, entries: &[Entry], plan: &Plan) {
    let starts: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, Entry::Step { .. }))
        .map(|(i, _)| i)
        .collect();
    let first = starts.first().copied().unwrap_or(entries.len());
    let goal = usize::from(matches!(entries.first(), Some(Entry::User { .. })));
    entry_list(ui, &entries[goal.min(first)..first], goal);
    for (n, &start) in starts.iter().enumerate() {
        let end = starts.get(n + 1).copied().unwrap_or(entries.len());
        let glyph = group_glyph(entries, &starts[n + 1..], start, plan);
        step_group(
            ui,
            &entries[start..end],
            start,
            n + 1 == starts.len(),
            glyph,
        );
    }
}

/// Status glyph of a step group: the step's current status for its latest attempt,
/// a retry mark for earlier attempts.
fn group_glyph(entries: &[Entry], later: &[usize], start: usize, plan: &Plan) -> (Icon, Color32) {
    let Entry::Step { text, .. } = &entries[start] else {
        return (Icon::Dot, theme::muted_color());
    };
    let same_step = |i: &usize| matches!(&entries[*i], Entry::Step { text: t, .. } if t == text);
    if later.iter().any(same_step) {
        return (Icon::RotateCw, theme::muted_color());
    }
    match plan.steps.iter().find(|s| &s.text == text) {
        Some(step) => {
            let (icon, color, _) = status_style(step.status, false);
            (icon, color)
        }
        None => (Icon::Dot, theme::muted_color()),
    }
}

/// Draws entries, showing a tool call and the result right after it as one card.
pub(super) fn entry_list(ui: &mut egui::Ui, entries: &[Entry], offset: usize) {
    let mut i = 0;
    while i < entries.len() {
        let used = ui
            .push_id(offset + i, |ui| match (&entries[i], entries.get(i + 1)) {
                (Entry::ToolCall { name, arguments }, Some(Entry::ToolResult { output, .. })) => {
                    tool_card(ui, name, arguments, Some(output));
                    2
                }
                (entry, _) => {
                    let rect = ui.scope(|ui| entry_view(ui, entry)).response.rect;
                    if let Some(text) = copy_text::of_entry(entry) {
                        copy_text::hover_button(ui, rect, &text);
                    }
                    1
                }
            })
            .inner;
        ui.add_space(ENTRY_SPACING);
        i += used;
    }
}

/// A clickable step header with a divider; the open state only changes when the user clicks.
fn step_group(
    ui: &mut egui::Ui,
    entries: &[Entry],
    offset: usize,
    latest: bool,
    (icon, color): (Icon, Color32),
) {
    let Some(Entry::Step { label, text }) = entries.first() else {
        return;
    };
    let id = ui.id().with(("step_group", offset));
    let open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(latest);
    let arrow = if open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let hidden = match (open, entries.len() - 1) {
        (false, n) if n > 0 => format!("  ({n} items)"),
        _ => String::new(),
    };
    ui.add_space(10.0);
    let clicked = ui
        .horizontal_top(|ui| {
            icons::show(ui, arrow, icons::SMALL, theme::muted_color());
            icons::show(ui, icon, icons::SIZE, color);
            let title = RichText::new(format!("step {label} · {text}{hidden}"))
                .color(theme::accent_text())
                .strong();
            ui.add(Label::new(title).wrap().sense(Sense::click()))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
        })
        .inner;
    if clicked {
        ui.data_mut(|d| d.insert_temp(id, !open));
    }
    ui.add(egui::Separator::default().spacing(8.0));
    ui.add_space(4.0);
    if open {
        entry_list(ui, &entries[1..], offset + 1);
    }
}

fn footer(ui: &mut egui::Ui, run: &Run) -> Option<OptionsAction> {
    match run.phase {
        Phase::Editing => approval_hint(ui),
        Phase::Running if run.checking => checking(ui),
        Phase::Choosing => return options_view(ui, &run.options),
        _ => {}
    }
    if let Some(text) = spinner(run) {
        working(ui, text);
    }
    None
}

/// The spinner text while the run works; none while paused.
fn spinner(run: &Run) -> Option<&'static str> {
    if run.is_paused() {
        return None;
    }
    match run.phase {
        Phase::Planning => Some("drafting plan options..."),
        Phase::Running if !run.checking => Some("working..."),
        Phase::Checking => Some("checking whether the goal was reached..."),
        _ => None,
    }
}

fn approval_hint(ui: &mut egui::Ui) {
    egui::Frame::none()
        .stroke(theme::hairline(theme::accent_text()))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::symmetric(12.0, 8.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let title = RichText::new("Plan ready for approval")
                .color(theme::accent_text())
                .strong();
            icons::titled(ui, Icon::Diamond, title, theme::accent_text());
            ui.label(theme::muted(
                "Review and edit the steps in the plan sidebar, then click \"approve & run\".",
            ));
        });
}

fn welcome(ui: &mut egui::Ui) {
    ui.add_space(24.0);
    let title = RichText::new("goodagent")
        .color(theme::accent_text())
        .heading();
    icons::titled(ui, Icon::Diamond, title, theme::accent_text());
    ui.label(theme::muted(
        "Describe a goal below. The agent drafts plan options, you pick and edit one, \
then it runs step by step.",
    ));
}

pub(super) fn working(ui: &mut egui::Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.add(egui::Spinner::new().color(theme::accent_text()));
        ui.label(theme::muted(text));
    });
}

/// Shown while the finish check decides whether the reply or step really finished.
pub(super) fn checking(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.add(egui::Spinner::new().color(theme::green()));
        ui.label(RichText::new("checking whether it's done...").color(theme::green()));
    });
}

fn entry_view(ui: &mut egui::Ui, entry: &Entry) {
    match entry {
        Entry::User { goal, input } => user_view(ui, goal, input),
        Entry::Info(text) => info_view(ui, text),
        Entry::Assistant(text) => assistant_view(ui, text),
        Entry::Thinking(text) => thinking_view(ui, text),
        Entry::ToolCall { name, arguments } => tool_card(ui, name, arguments, None),
        Entry::ToolResult { name, output } => tool_result_view(ui, name, output),
        Entry::Step { label, text } => {
            let title = format!("step {label} · {text}");
            ui.add(Label::new(RichText::new(title).color(theme::accent_text()).strong()).wrap());
        }
        Entry::Error(text) => error_view(ui, text),
    }
}

fn info_view(ui: &mut egui::Ui, text: &str) {
    ui.horizontal_top(|ui| {
        ui.add_space(14.0);
        ui.add(Label::new(theme::muted(text).small()).wrap());
    });
}

fn assistant_view(ui: &mut egui::Ui, text: &str) {
    ui.horizontal_top(|ui| {
        icons::show(ui, Icon::Dot, icons::SIZE, theme::text());
        ui.vertical(|ui| markdown::show(ui, text));
    });
}

fn error_view(ui: &mut egui::Ui, text: &str) {
    egui::Frame::none()
        .fill(theme::error_fill())
        .stroke(theme::hairline(theme::red()))
        .rounding(Rounding::same(4.0))
        .inner_margin(Margin::symmetric(10.0, 6.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.label(RichText::new("x").color(theme::red()).strong());
                ui.add(Label::new(RichText::new(text).color(theme::text())).wrap());
            });
        });
}

fn user_view(ui: &mut egui::Ui, goal: &str, input: &str) {
    egui::Frame::none()
        .fill(theme::surface())
        .rounding(Rounding::same(4.0))
        .inner_margin(Margin::symmetric(10.0, 6.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(format!("> {goal}")).color(theme::text()));
            if !input.trim().is_empty() {
                ui.label(theme::muted(preview(input, MAX_OUTPUT_PREVIEW * 3)).small());
            }
        });
}

/// Collapsed by default, showing the latest words so streaming thoughts stay visible.
fn thinking_view(ui: &mut egui::Ui, text: &str) {
    let id = ui.make_persistent_id("thinking");
    let state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
    let open = state.is_open();
    let header = |ui: &mut egui::Ui| {
        ui.label(theme::muted("thinking").italics());
        if !open {
            ui.label(theme::muted(tail(text, MAX_OUTPUT_PREVIEW)).small());
        }
    };
    sticky::collapsing(ui, id, (false, theme::bg()), header, |ui| {
        ui.label(theme::muted(text).italics());
    });
}

/// A tool call and, once it arrived, its collapsible result in one bordered card.
fn tool_card(ui: &mut egui::Ui, name: &str, arguments: &str, output: Option<&str>) {
    tool_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_top(|ui| {
            icons::show(ui, Icon::Dot, icons::SIZE, theme::accent_text());
            tool_name(ui, name);
            let args = format!("({})", preview(arguments, MAX_ARGS_PREVIEW));
            ui.add(Label::new(theme::muted(args).small()).wrap());
        });
        match output {
            Some(output) => result_body(ui, output),
            None => {
                ui.label(theme::muted("running...").small());
            }
        }
    });
}

/// A sub-agent's call shows as `task`, an arrow, then the tool name. Older chats saved the
/// prefix as `task › `.
fn tool_name(ui: &mut egui::Ui, name: &str) {
    let tool = name
        .strip_prefix(subagent::CALL_PREFIX)
        .or_else(|| name.strip_prefix("task › "));
    if tool.is_some() {
        ui.label(theme::muted("task"));
        icons::show(ui, Icon::ChevronRight, icons::SMALL, theme::muted_color());
    }
    ui.label(RichText::new(tool.unwrap_or(name)).strong());
}

fn tool_result_view(ui: &mut egui::Ui, name: &str, output: &str) {
    tool_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(theme::muted(format!("{name} output")).small());
        result_body(ui, output);
    });
}

fn tool_frame() -> egui::Frame {
    egui::Frame::none()
        .stroke(theme::hairline(theme::border()))
        .rounding(Rounding::same(4.0))
        .inner_margin(Margin::symmetric(10.0, 6.0))
}

fn result_body(ui: &mut egui::Ui, output: &str) {
    let lines = output.lines().count();
    let first = output.lines().next().unwrap_or("(empty)");
    let summary = format!("{} ({lines} lines)", preview(first, MAX_OUTPUT_PREVIEW));
    let id = ui.make_persistent_id("tool_result");
    let header = |ui: &mut egui::Ui| {
        ui.label(theme::muted(summary.as_str()).small());
    };
    sticky::collapsing(ui, id, (false, theme::bg()), header, |ui| {
        let text = RichText::new(preview(output, MAX_OUTPUT)).color(theme::text());
        ui.add(Label::new(text).wrap());
    });
}

fn options_view(ui: &mut egui::Ui, options: &[PlanOption]) -> Option<OptionsAction> {
    let mut action = None;
    if options.is_empty() {
        ui.label(theme::muted("No plan options yet."));
    }
    for (index, option) in options.iter().enumerate() {
        ui.push_id(index, |ui| {
            if option_card(ui, index, option) {
                action = Some(OptionsAction::Choose(index));
            }
        });
        ui.add_space(8.0);
    }
    let more = icons::labeled(ui.ctx(), Icon::RotateCw, "new options", theme::text());
    if ui.add(more).clicked() {
        action = Some(OptionsAction::More);
    }
    action
}

fn option_card(ui: &mut egui::Ui, index: usize, option: &PlanOption) -> bool {
    theme::card_frame()
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("option {}", index + 1)).color(theme::accent_text()),
                );
                ui.label(RichText::new(&option.title).strong());
            });
            if !option.description.trim().is_empty() {
                ui.add(egui::Label::new(option.description.trim()).wrap());
            }
            for (n, step) in option.steps.iter().enumerate() {
                ui.label(theme::muted(format!("  {}. {step}", n + 1)));
            }
            ui.add_space(4.0);
            ui.add(theme::primary_button("use this plan")).clicked()
        })
        .inner
}

fn preview(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let head: String = text.chars().take(limit).collect();
    format!("{head}…")
}

/// The last `limit` characters on one line, for a live preview of streaming text.
fn tail(text: &str, limit: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let count = flat.chars().count();
    if count <= limit {
        return flat;
    }
    let rest: String = flat.chars().skip(count - limit).collect();
    format!("…{rest}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paused_run_shows_no_working_spinner() {
        let mut run = Run::default();
        run.phase = Phase::Running;
        assert_eq!(spinner(&run), Some("working..."));
        run.toggle_pause();
        assert_eq!(spinner(&run), None);
    }
}
