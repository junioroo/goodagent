//! Collapsible sections whose header stays pinned at the top of the scroll view while the open
//! body runs past it, so collapsing a long section doesn't need scrolling back up first.

use eframe::egui::{self, collapsing_header, Color32, Id, Rect, Sense};

use crate::theme;

/// A collapsible section drawn with `header` (called again for the pinned copy) and `body`.
/// `fill` is the background behind the section, which the pinned header covers content with.
pub fn collapsing(
    ui: &mut egui::Ui,
    id: Id,
    (default_open, fill): (bool, Color32),
    header: impl Fn(&mut egui::Ui),
    body: impl FnOnce(&mut egui::Ui),
) {
    let state = load(ui, id, default_open);
    let mut clicked = false;
    let (_, head, shown) = state
        .show_header(ui, |ui| clicked = clickable_header(ui, id, &header))
        .body(|ui| body(ui));
    if clicked {
        let mut state = load(ui, id, default_open);
        state.toggle(ui);
        state.store(ui.ctx());
    }
    let Some(shown) = shown else {
        return;
    };
    let head = head.response.rect;
    let Some(rect) = pinned_rect(head, shown.response.rect, ui.clip_rect()) else {
        return;
    };
    if pinned_header(ui, id, rect, fill, &header) {
        let mut state = load(ui, id, true);
        state.set_open(false);
        state.store(ui.ctx());
        ui.scroll_to_rect(head, Some(egui::Align::TOP));
    }
}

fn load(ui: &egui::Ui, id: Id, default_open: bool) -> collapsing_header::CollapsingState {
    collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, default_open)
}

/// The header row toggles the section like a `CollapsingHeader`; buttons in it are added after
/// the row is made clickable, so they still get their own clicks.
fn clickable_header(ui: &mut egui::Ui, id: Id, header: &impl Fn(&mut egui::Ui)) -> bool {
    let row = ui.available_rect_before_wrap();
    let clicked = ui
        .interact(row, id.with("header"), Sense::click())
        .clicked();
    ui.style_mut().interaction.selectable_labels = false;
    header(ui);
    clicked
}

/// Draws the header copy over the content at `rect`; returns whether it was clicked.
fn pinned_header(
    ui: &mut egui::Ui,
    id: Id,
    rect: Rect,
    fill: Color32,
    header: &impl Fn(&mut egui::Ui),
) -> bool {
    ui.painter().rect_filled(rect, 0.0, fill);
    ui.painter().hline(
        rect.x_range(),
        rect.bottom(),
        theme::hairline(theme::border()),
    );
    // Registered after the content underneath so it wins there, but before the header so
    // buttons in it keep their clicks.
    let response = ui.interact(rect, id.with("pinned"), Sense::click());
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
    row.style_mut().interaction.selectable_labels = false;
    let side = row.spacing().icon_width;
    let (icon_rect, _) = row.allocate_exact_size(egui::vec2(side, side), Sense::hover());
    header(&mut row);
    let icon_response = response.clone().with_new_rect(icon_rect);
    collapsing_header::paint_default_icon(ui, 1.0, &icon_response);
    response.on_hover_text("collapse").clicked()
}

/// Where the pinned header goes: at the top of `clip` once `head` scrolled above it, pushed up
/// by the end of `body` so it leaves with its section; None while the header is in view.
fn pinned_rect(head: Rect, body: Rect, clip: Rect) -> Option<Rect> {
    let height = head.height();
    if head.top() >= clip.top() || body.bottom() <= clip.top() {
        return None;
    }
    let top = clip.top().min(body.bottom() - height);
    let min = egui::pos2(head.left(), top);
    Some(Rect::from_min_size(min, egui::vec2(head.width(), height)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(top: f32, bottom: f32) -> Rect {
        Rect::from_x_y_ranges(0.0..=100.0, top..=bottom)
    }

    const CLIP: (f32, f32) = (0.0, 500.0);

    fn pinned(head_top: f32, body_bottom: f32) -> Option<Rect> {
        let head = rect(head_top, head_top + 20.0);
        let body = rect(head_top + 20.0, body_bottom);
        pinned_rect(head, body, rect(CLIP.0, CLIP.1))
    }

    fn frame(ctx: &egui::Context, events: Vec<egui::Event>) -> Rect {
        let raw = egui::RawInput {
            screen_rect: Some(rect(0.0, 400.0)),
            events,
            ..egui::RawInput::default()
        };
        let label = std::cell::Cell::new(Rect::NOTHING);
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let header = |ui: &mut egui::Ui| label.set(ui.label("section").rect);
                collapsing(ui, Id::new("s"), (true, Color32::BLACK), header, |ui| {
                    ui.label("body");
                });
            });
        });
        label.get()
    }

    #[test]
    fn clicking_the_header_text_collapses_the_section() {
        let ctx = egui::Context::default();
        let at = frame(&ctx, Vec::new()).center();
        assert!(load_open(&ctx), "open at first");
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, vec![egui::Event::PointerMoved(at), button(true)]);
        frame(&ctx, vec![button(false)]);
        frame(&ctx, Vec::new());
        assert!(!load_open(&ctx));
    }

    fn load_open(ctx: &egui::Context) -> bool {
        collapsing_header::CollapsingState::load(ctx, Id::new("s"))
            .expect("state stored")
            .is_open()
    }

    #[test]
    fn a_header_in_view_is_not_pinned() {
        assert_eq!(pinned(10.0, 2000.0), None);
    }

    #[test]
    fn a_header_scrolled_above_pins_to_the_top_while_its_body_shows() {
        assert_eq!(pinned(-300.0, 2000.0), Some(rect(0.0, 20.0)));
    }

    #[test]
    fn the_pinned_header_leaves_with_the_end_of_its_section() {
        assert_eq!(pinned(-300.0, 10.0), Some(rect(-10.0, 10.0)));
        assert_eq!(pinned(-300.0, -5.0), None);
    }
}
