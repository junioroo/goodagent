//! The Status tab's agents: the main agent and each sub-agent with its state, and when
//! expanded what it was told and what it did, live.

use std::time::Instant;

use eframe::egui::{self, RichText};

use super::status::{Feed, FeedKind, Flags, SubAgent, Tracker};
use super::widgets;
use crate::theme;
use crate::usage::Usage;

/// Feed items shown per sub-agent, newest last.
const SHOWN_FEED: usize = 40;
const TEXT_HEIGHT: f32 = 140.0;

pub fn show(ui: &mut egui::Ui, tracker: &Tracker, flags: &Flags, usage: &Usage) {
    main_agent(ui, tracker, flags, usage);
    for (index, agent) in tracker.subagents.iter().enumerate().rev() {
        ui.add_space(6.0);
        ui.push_id(("subagent", index), |ui| subagent(ui, index + 1, agent));
    }
}

fn main_agent(ui: &mut egui::Ui, tracker: &Tracker, flags: &Flags, usage: &Usage) {
    let open = widgets::disclosure(ui, ui.id().with("main_agent"), "Main agent");
    let (activity, since) = tracker.activity(flags);
    let color = if flags.busy {
        theme::green()
    } else {
        theme::muted_color()
    };
    state_line(ui, &activity, since, color);
    if !open {
        return;
    }
    let calls = format!(
        "{} model requests · {} tool calls",
        usage.requests, tracker.tool_calls
    );
    ui.label(theme::muted(calls).small());
    if let Some(call) = &tracker.last_call {
        ui.label(theme::muted("latest tool call").small());
        ui.add(egui::Label::new(RichText::new(call).monospace().small()).wrap());
    }
}

fn subagent(ui: &mut egui::Ui, number: usize, agent: &SubAgent) {
    let open = widgets::disclosure(ui, ui.id().with("open"), &format!("Sub-agent {number}"));
    let prompt = match agent.prompt.as_str() {
        "" => "(no prompt)",
        prompt => prompt,
    };
    ui.add(egui::Label::new(RichText::new(prompt).small()).wrap());
    let (state, color) = match agent.ended {
        None => ("running", theme::green()),
        Some(_) => ("done", theme::muted_color()),
    };
    let detail = format!("{state} · {} tool calls", agent.calls);
    let end = agent.ended.unwrap_or_else(Instant::now);
    ui.horizontal(|ui| {
        ui.label(RichText::new(detail).color(color).small());
        ui.label(theme::muted(super::status_view::seconds(end - agent.started)).small());
    });
    if open {
        details(ui, agent);
    }
}

fn details(ui: &mut egui::Ui, agent: &SubAgent) {
    ui.add_space(4.0);
    ui.label(theme::muted("prompt").small());
    folded_text(ui, "prompt", &agent.full_prompt);
    ui.label(theme::muted("activity").small());
    if agent.feed.is_empty() {
        ui.label(theme::muted("Nothing yet.").small());
    }
    let skip = agent.feed.len().saturating_sub(SHOWN_FEED);
    if skip > 0 {
        ui.label(theme::muted(format!("… {skip} earlier")).small());
    }
    agent
        .feed
        .iter()
        .skip(skip)
        .for_each(|item| feed_row(ui, item));
    if let Some(report) = &agent.report {
        ui.label(theme::muted("report").small());
        folded_text(ui, "report", report);
    }
}

fn feed_row(ui: &mut egui::Ui, item: &Feed) {
    let (mark, text) = match item.kind {
        FeedKind::Reply => ("·", RichText::new(&item.text).italics()),
        FeedKind::Call => ("→", RichText::new(&item.text).monospace()),
        FeedKind::Result { ok: true } => ("←", RichText::new(&item.text).monospace()),
        FeedKind::Result { ok: false } => ("←", RichText::new(&item.text).color(theme::red())),
    };
    ui.horizontal_top(|ui| {
        ui.label(theme::muted(mark).small());
        ui.add(egui::Label::new(text.small()).wrap());
    });
}

/// Long text in a short scroll box, so one agent doesn't push the rest away.
fn folded_text(ui: &mut egui::Ui, id: &str, text: &str) {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(TEXT_HEIGHT)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text).small()).wrap());
        });
}

fn state_line(ui: &mut egui::Ui, text: &str, since: Option<Instant>, color: egui::Color32) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(text).color(color).small());
        if let Some(since) = since {
            ui.label(theme::muted(super::status_view::seconds(since.elapsed())).small());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::status::Signal;

    fn tracker() -> Tracker {
        let mut tracker = Tracker::default();
        tracker.observe(Signal::ToolCall {
            name: "task",
            arguments: r#"{"prompt":"find the login code"}"#,
        });
        tracker.observe(Signal::ToolCall {
            name: "task/grep",
            arguments: r#"{"pattern":"login"}"#,
        });
        tracker
    }

    fn paint(tracker: &Tracker) -> String {
        let busy = Flags {
            busy: true,
            ..Flags::default()
        };
        crate::ui::sidebar::tests::painted_text(|ui| show(ui, tracker, &busy, &Usage::default()))
    }

    #[test]
    fn agents_show_their_state_and_expand_to_their_feed() {
        let tracker = tracker();
        let closed = paint(&tracker);
        assert!(closed.contains("Main agent"), "{closed}");
        assert!(closed.contains("Sub-agent running grep"), "{closed}");
        assert!(closed.contains("Sub-agent 1"), "{closed}");
        assert!(closed.contains("find the login code"), "{closed}");
        assert!(
            !closed.contains("pattern"),
            "the feed stays folded: {closed}"
        );
        let agent = &tracker.subagents[0];
        let open = crate::ui::sidebar::tests::painted_text(|ui| details(ui, agent));
        assert!(open.contains(r#"grep({"pattern":"login"})"#), "{open}");
    }
}
