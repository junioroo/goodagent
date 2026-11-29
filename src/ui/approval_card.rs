use eframe::egui::{self, Margin, RichText, Rounding};
use serde_json::Value;

use super::chat_view::Approval;
use super::diff_view;
use crate::code::Risk;
use crate::theme;

const MAX_VALUE: usize = 4000;
const MAX_HEIGHT: f32 = 240.0;

/// Shows a tool call waiting for approval; returns the user's answer once given.
pub fn show(ui: &mut egui::Ui, approval: &Approval) -> Option<bool> {
    egui::Frame::none()
        .fill(theme::surface())
        .stroke(theme::hairline(theme::border_strong()))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::same(12.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let title = format!("Allow {}?", action(&approval.name));
                ui.label(RichText::new(title).color(theme::text()).strong());
                if let Some(risk) = approval.risk {
                    risk_badge(ui, risk);
                }
            });
            match &approval.diff {
                Some((path, hunks)) => {
                    ui.label(RichText::new(path).monospace().small());
                    diff_view::show(ui, "approval_diff", hunks, MAX_HEIGHT);
                }
                None => arguments(ui, &approval.arguments),
            }
            ui.add_space(6.0);
            buttons(ui)
        })
        .inner
}

fn arguments(ui: &mut egui::Ui, raw: &str) {
    egui::ScrollArea::vertical()
        .id_salt("approval_arguments")
        .drag_to_scroll(false)
        .max_height(MAX_HEIGHT)
        .show(ui, |ui| {
            for (key, value) in details(raw) {
                ui.label(theme::muted(key).small());
                ui.add(egui::Label::new(RichText::new(value).monospace()).wrap());
            }
        });
}

/// Approve and deny on the right.
fn buttons(ui: &mut egui::Ui) -> Option<bool> {
    let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(row, layout, |ui| {
        if ui.add(theme::primary_button("Approve")).clicked() {
            return Some(true);
        }
        ui.button("Deny").clicked().then_some(false)
    })
    .inner
}

fn risk_badge(ui: &mut egui::Ui, risk: Risk) {
    let color = match risk {
        Risk::None => theme::green(),
        Risk::Low => theme::muted_color(),
        Risk::Medium => theme::yellow(),
        Risk::High => theme::red(),
    };
    let text = RichText::new(format!("risk: {}", risk.name()))
        .color(color)
        .small()
        .strong();
    egui::Frame::none()
        .stroke(theme::hairline(color))
        .rounding(Rounding::same(999.0))
        .inner_margin(Margin::symmetric(8.0, 1.0))
        .show(ui, |ui| ui.label(text));
}

fn action(tool: &str) -> String {
    match tool {
        "run_command" => "running this command".into(),
        "write_file" => "writing this file".into(),
        "edit_file" => "this edit".into(),
        other => format!("`{other}`"),
    }
}

/// Each argument as (name, text), long values cut short.
fn details(arguments: &str) -> Vec<(String, String)> {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(arguments) else {
        return vec![("arguments".into(), shorten(arguments))];
    };
    map.into_iter()
        .map(|(key, value)| {
            let text = value
                .as_str()
                .map_or_else(|| value.to_string(), String::from);
            (key, shorten(&text))
        })
        .collect()
}

fn shorten(text: &str) -> String {
    match text.char_indices().nth(MAX_VALUE) {
        Some((cut, _)) => format!("{}\n[... {} more bytes]", &text[..cut], text.len() - cut),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_lists_each_argument_as_text() {
        let found = details(r#"{"path":"a.rs","count":2}"#);
        assert_eq!(found.len(), 2);
        assert!(found.contains(&("path".into(), "a.rs".into())));
        assert!(found.contains(&("count".into(), "2".into())));
        assert_eq!(details("oops"), vec![("arguments".into(), "oops".into())]);
    }

    #[test]
    fn long_values_are_cut() {
        let text = "x".repeat(MAX_VALUE + 10);
        assert!(shorten(&text).ends_with("[... 10 more bytes]"));
    }

    /// The todo list above the card made egui paint "Second use of ScrollArea ID".
    #[test]
    fn the_card_under_the_todo_list_has_no_id_clash() {
        use crate::code::todo::{Status, Todo};
        let todos = [Todo {
            content: "run the tests".into(),
            status: Status::InProgress,
        }];
        let approval = Approval::new(
            "run_command".into(),
            r#"{"command":"cargo test","risk":"low"}"#.into(),
            None,
            None,
        );
        let painted = crate::ui::sidebar::tests::painted_text(|ui| {
            crate::ui::todo_list::show(ui, &todos);
            show(ui, &approval);
        });
        assert!(!painted.contains("Second use"), "{painted}");
    }
}
