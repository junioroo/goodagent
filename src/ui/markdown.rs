use std::sync::{Arc, Mutex};

use eframe::egui;
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};

use super::math;

type SharedCache = Arc<Mutex<CommonMarkCache>>;

/// Renders markdown: headings, lists, tables, links, and code blocks with syntax colours
/// and a copy button. LaTeX math is shown as Unicode text.
pub fn show(ui: &mut egui::Ui, text: &str) {
    let cache = shared_cache(ui.ctx());
    let mut cache = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    CommonMarkViewer::new().show(ui, &mut cache, &math::render(text));
}

/// One cache for the whole app, since loading the syntax definitions is slow.
fn shared_cache(ctx: &egui::Context) -> SharedCache {
    let id = egui::Id::new("markdown_cache");
    ctx.data_mut(|d| d.get_temp_mut_or_default::<SharedCache>(id).clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::sidebar::tests::panel_widths;

    #[test]
    fn long_markdown_does_not_widen_the_sidebar() {
        let text = format!(
            "**{}**\n- item `x = y - z`\n\n```rust\nlet a = {};\n```",
            "bold words ".repeat(20),
            "1 + ".repeat(40)
        );
        let widths = panel_widths(5, |ui| show(ui, &text));
        assert!(widths[4] <= 330.0, "panel grew: {widths:?}");
    }
}
