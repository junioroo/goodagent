use eframe::egui;

use super::edit_menu;
use crate::theme;

pub enum QuestionsAnswer {
    Send,
    Skip,
}

/// The model's questions with an answer box each, shown while the run waits for them.
pub fn show(
    ui: &mut egui::Ui,
    questions: &[String],
    answers: &mut [String],
) -> Option<QuestionsAnswer> {
    let mut action = None;
    theme::section(ui, "the model has questions", |ui| {
        for (index, (question, answer)) in questions.iter().zip(answers.iter_mut()).enumerate() {
            ui.add(egui::Label::new(format!("{}. {question}", index + 1)).wrap());
            let edit = ui.add(
                egui::TextEdit::multiline(answer)
                    .id(egui::Id::new(("question_answer", index)))
                    .desired_rows(1)
                    .desired_width(f32::INFINITY),
            );
            edit_menu::attach(&edit, answer);
            ui.add_space(4.0);
        }
        action = buttons(ui);
    });
    action
}

fn buttons(ui: &mut egui::Ui) -> Option<QuestionsAnswer> {
    ui.horizontal(|ui| {
        if ui.add(theme::primary_button("send answers")).clicked() {
            return Some(QuestionsAnswer::Send);
        }
        let skip = ui
            .button("skip")
            .on_hover_text("let the model make its own assumptions");
        skip.clicked().then_some(QuestionsAnswer::Skip)
    })
    .inner
}
