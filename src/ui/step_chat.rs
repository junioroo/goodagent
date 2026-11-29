use eframe::egui::{self, RichText};

use super::chat_view::ChatView;
use super::icons::{self, Icon};
use super::run::{Entry, Run};
use crate::config::Settings;
use crate::llm::Message;
use crate::memory;
use crate::plan::{Author, Comment};
use crate::theme;

const MAX_LOG: usize = 12_000;
const MAX_LOG_LINE: usize = 1500;

/// What the step chat asks the app to do with the run.
pub enum StepChatAction {
    Close,
}

/// Side chat about one step: answers questions from the step's work log; it never changes the run.
pub struct StepChat {
    /// Where the step was when the chat opened; steps can shift, so `text` is checked too.
    pub index: usize,
    pub text: String,
    label: String,
    view: ChatView,
}

impl StepChat {
    pub fn open(run: &Run, index: usize, settings: &Settings) -> Self {
        let step = &run.plan.steps[index];
        let label = run.plan.label(index);
        let log = work_log(&run.transcript, &label, &step.text);
        let system = system_prompt(settings, run, index, &log);
        let mut seed = vec![Message::system(&system)];
        seed.extend(step.comments.iter().map(to_message));
        let entries = step.comments.iter().map(to_entry).collect();
        Self {
            index,
            text: step.text.clone(),
            label,
            view: ChatView::new(seed, entries),
        }
    }

    pub fn is_busy(&self) -> bool {
        self.view.is_busy()
    }

    pub fn interrupt(&self) {
        self.view.interrupt();
    }

    /// New comments: the user's messages as they go out (queued ones too), and the model's
    /// reply once it finished.
    pub fn poll(&mut self) -> Vec<Comment> {
        let finished = self.view.poll();
        let mut comments: Vec<Comment> = self
            .view
            .take_sent()
            .into_iter()
            .map(|text| Comment {
                author: Author::You,
                text,
            })
            .collect();
        let reply = finished.then(|| self.view.last_reply()).flatten();
        comments.extend(reply.map(|text| Comment {
            author: Author::Model,
            text,
        }));
        comments
    }

    pub fn show(&mut self, ui: &mut egui::Ui, settings: &Settings) -> Option<StepChatAction> {
        let mut action = None;
        egui::TopBottomPanel::bottom("step_chat_input")
            .frame(egui::Frame::none().inner_margin(egui::Margin::symmetric(0.0, 6.0)))
            .show_inside(ui, |ui| {
                self.view.show_input(ui, "step_chat_input", settings);
            });
        if self.show_header(ui) {
            action = Some(StepChatAction::Close);
        }
        egui::ScrollArea::vertical().drag_to_scroll(false)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if self.view.is_empty() {
                    ui.label(theme::muted(
                        "Ask about this step. Answers use its work log and tools; the run is not changed.",
                    ));
                }
                self.view.show_entries(ui, settings);
            });
        action
    }

    /// Returns whether the back button was clicked.
    fn show_header(&self, ui: &mut egui::Ui) -> bool {
        let back = ui
            .horizontal(|ui| {
                let back_button = icons::labeled(ui.ctx(), Icon::ArrowLeft, "plan", theme::text());
                let back = ui.add(back_button).clicked();
                let title = format!("STEP {} CHAT", self.label);
                ui.label(RichText::new(title).color(theme::accent_text()).strong());
                back
            })
            .inner;
        ui.label(theme::muted(&self.text).small());
        ui.separator();
        back
    }
}

fn system_prompt(settings: &Settings, run: &Run, index: usize, log: &str) -> String {
    let step = &run.plan.steps[index];
    let note = match step.note.as_str() {
        "" => String::new(),
        note => format!(" ({note})"),
    };
    format!(
        "{base}\n\nYou are answering the user's questions about one step of an agent run. Use the \
context below and tools if needed. You cannot change the plan or run steps from here.\n\nGoal: \
{goal}\n\nPlan:\n{overview}\n\nStep {label}: {text}\nStatus: {status}{note}\n\nWork log of this \
step:\n{log}",
        base = memory::with_learnings(&settings.system_prompt, None),
        goal = run.goal(),
        overview = run.plan_overview(),
        label = run.plan.label(index),
        text = step.text,
        status = step.status.label(),
    )
}

/// The latest transcript group for the step as plain text, keeping the end if it is too long.
fn work_log(entries: &[Entry], label: &str, text: &str) -> String {
    let is_header =
        |e: &Entry| matches!(e, Entry::Step { label: l, text: t } if l == label && t == text);
    let Some(start) = entries.iter().rposition(is_header) else {
        return "(the step has not run yet)".into();
    };
    let rest = &entries[start + 1..];
    let end = rest
        .iter()
        .position(|e| matches!(e, Entry::Step { .. }))
        .unwrap_or(rest.len());
    let lines: Vec<String> = rest[..end].iter().filter_map(log_line).collect();
    keep_end(&lines.join("\n"), MAX_LOG)
}

fn log_line(entry: &Entry) -> Option<String> {
    let line = match entry {
        Entry::Assistant(text) => format!("assistant: {text}"),
        Entry::ToolCall { name, arguments } => format!("tool call: {name}({arguments})"),
        Entry::ToolResult { output, .. } => format!("tool result: {output}"),
        Entry::Info(text) => format!("note: {text}"),
        Entry::Error(text) => format!("error: {text}"),
        _ => return None,
    };
    Some(line.chars().take(MAX_LOG_LINE).collect())
}

fn keep_end(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    if count <= limit {
        return text.to_string();
    }
    let tail: String = text.chars().skip(count - limit).collect();
    format!("(earlier work cut)\n{tail}")
}

fn to_message(comment: &Comment) -> Message {
    match comment.author {
        Author::You => Message::user(&comment.text),
        Author::Model => Message::assistant(&comment.text),
    }
}

fn to_entry(comment: &Comment) -> Entry {
    match comment.author {
        Author::You => Entry::User {
            goal: comment.text.clone(),
            input: String::new(),
        },
        Author::Model => Entry::Assistant(comment.text.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(label: &str, text: &str) -> Entry {
        Entry::Step {
            label: label.into(),
            text: text.into(),
        }
    }

    #[test]
    fn work_log_uses_the_latest_run_of_the_step() {
        let entries = vec![
            header("1", "fetch"),
            Entry::Assistant("first try".into()),
            header("1", "fetch"),
            Entry::ToolCall {
                name: "web".into(),
                arguments: "{}".into(),
            },
            Entry::Assistant("got it".into()),
            header("2", "next"),
            Entry::Assistant("other step".into()),
        ];
        let log = work_log(&entries, "1", "fetch");
        assert_eq!(log, "tool call: web({})\nassistant: got it");
    }

    #[test]
    fn work_log_of_a_step_that_never_ran() {
        assert_eq!(work_log(&[], "1", "fetch"), "(the step has not run yet)");
    }

    #[test]
    fn long_logs_keep_the_end() {
        let log = keep_end(&"x".repeat(20), 5);
        assert_eq!(log, "(earlier work cut)\nxxxxx");
    }
}
