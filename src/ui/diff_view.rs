use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense};

use crate::diff::{self, Hunk, Kind, Line};
use crate::theme;

const CONTEXT: usize = 3;
/// Digits shown per line-number column.
const NUMBER_DIGITS: f32 = 5.0;

/// Hunks of the change from `before` (None for a new file) to `after`.
pub fn hunks(before: Option<&str>, after: &str) -> Vec<Hunk> {
    diff::hunks(&diff::lines(before.unwrap_or(""), after), CONTEXT)
}

/// A unified diff in a scroll area that never widens its panel.
pub fn show(ui: &mut egui::Ui, id: impl std::hash::Hash, hunks: &[Hunk], max_height: f32) {
    if hunks.is_empty() {
        ui.label(theme::muted("no changes").small());
        return;
    }
    egui::ScrollArea::both()
        .drag_to_scroll(false)
        .id_salt(id)
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| unified(ui, hunks));
}

/// Rows like a code review tool: old and new line numbers, a +/- gutter and full-width fills.
fn unified(ui: &mut egui::Ui, hunks: &[Hunk]) {
    let font = FontId::monospace(12.5);
    let char_width = ui.fonts(|f| f.glyph_width(&font, '0'));
    let row_height = ui.fonts(|f| f.row_height(&font)) + 3.0;
    let longest = hunks
        .iter()
        .flat_map(|h| &h.lines)
        .map(|l| l.text.chars().count())
        .max()
        .unwrap_or(0);
    let gutter = char_width * (NUMBER_DIGITS * 2.0 + 4.0);
    let width = ui
        .available_width()
        .max(gutter + char_width * (longest as f32 + 2.0));
    ui.spacing_mut().item_spacing.y = 0.0;
    let style = RowStyle {
        font,
        char_width,
        row_height,
        width,
    };
    for hunk in hunks {
        header_row(ui, hunk, &style);
        for (line, numbers) in hunk.lines.iter().zip(hunk.numbers()) {
            line_row(ui, line, numbers, &style);
        }
    }
}

struct RowStyle {
    font: FontId,
    char_width: f32,
    row_height: f32,
    width: f32,
}

impl RowStyle {
    fn column(&self, chars: f32) -> f32 {
        self.char_width * chars
    }
}

fn allocate_row(ui: &mut egui::Ui, style: &RowStyle) -> Rect {
    let size = egui::vec2(style.width, style.row_height);
    ui.allocate_exact_size(size, Sense::hover()).0
}

fn header_row(ui: &mut egui::Ui, hunk: &Hunk, style: &RowStyle) {
    let rect = allocate_row(ui, style);
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, theme::hunk_fill());
    let text = format!(
        "@@ -{},{} +{},{} @@",
        hunk.old_start,
        hunk.lines.iter().filter(|l| l.kind != Kind::Added).count(),
        hunk.new_start,
        hunk.lines
            .iter()
            .filter(|l| l.kind != Kind::Removed)
            .count(),
    );
    let pos = rect.left_center() + egui::vec2(style.column(NUMBER_DIGITS * 2.0 + 2.0), 0.0);
    painter.text(
        pos,
        Align2::LEFT_CENTER,
        text,
        style.font.clone(),
        theme::accent_text(),
    );
}

fn line_row(
    ui: &mut egui::Ui,
    line: &Line,
    (old, new): (Option<usize>, Option<usize>),
    style: &RowStyle,
) {
    let rect = allocate_row(ui, style);
    let (mark, text_color, fill, gutter_fill) = match line.kind {
        Kind::Same => (' ', theme::text(), Color32::TRANSPARENT, theme::panel()),
        Kind::Added => (
            '+',
            theme::green(),
            theme::added_fill(),
            theme::added_gutter(),
        ),
        Kind::Removed => (
            '-',
            theme::red(),
            theme::error_fill(),
            theme::removed_gutter(),
        ),
    };
    let painter = ui.painter();
    let numbers_width = style.column(NUMBER_DIGITS * 2.0 + 1.0);
    let (gutter, body) = rect.split_left_right_at_x(rect.left() + numbers_width);
    painter.rect_filled(gutter, 0.0, gutter_fill);
    painter.rect_filled(body, 0.0, fill);
    let number = |n: Option<usize>| n.map_or_else(String::new, |n| n.to_string());
    let old_right = rect.left() + style.column(NUMBER_DIGITS);
    let new_right = old_right + style.column(NUMBER_DIGITS + 0.5);
    for (right, value) in [(old_right, number(old)), (new_right, number(new))] {
        let pos = egui::pos2(right, rect.center().y);
        painter.text(
            pos,
            Align2::RIGHT_CENTER,
            value,
            style.font.clone(),
            theme::muted_color(),
        );
    }
    let text_left = body.left() + style.column(0.5);
    let content = format!("{mark} {}", line.text.replace('\t', "    "));
    let pos = egui::pos2(text_left, rect.center().y);
    painter.text(
        pos,
        Align2::LEFT_CENTER,
        content,
        style.font.clone(),
        text_color,
    );
}
