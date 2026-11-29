//! Shared controls of the app's look: sidebar rows, pills, switches and setting rows.

use std::sync::OnceLock;

use eframe::egui::{
    self, Align, Color32, Layout, Response, RichText, Rounding, Sense, Stroke, TextStyle,
    TextWrapMode, TextureHandle, WidgetText,
};

use super::icons::{self, Icon};
use crate::theme;

const ROW_HEIGHT: f32 = 30.0;
const PILL: Rounding = Rounding::same(999.0);

/// The logo and the app name, at the top of the sidebar.
pub fn brand(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        let size = egui::vec2(20.0, 20.0);
        let logo = egui::load::SizedTexture::new(logo(ui.ctx()).id(), size);
        ui.add(egui::Image::from_texture(logo));
        ui.label(
            RichText::new("GoodAgent")
                .color(theme::text())
                .strong()
                .size(15.0),
        );
    });
}

fn logo(ctx: &egui::Context) -> &'static TextureHandle {
    static LOGO: OnceLock<TextureHandle> = OnceLock::new();
    LOGO.get_or_init(|| {
        let png = include_bytes!(concat!(env!("OUT_DIR"), "/logo-256.png"));
        let data = eframe::icon_data::from_png_bytes(png).expect("bundled logo is a valid PNG");
        let size = [data.width as usize, data.height as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &data.rgba);
        ctx.load_texture("logo", image, egui::TextureOptions::LINEAR)
    })
}

/// A full-width sidebar row: an optional icon and a label cut to fit; filled while selected
/// or hovered.
pub fn nav_item(ui: &mut egui::Ui, icon: Option<Icon>, label: &str, selected: bool) -> Response {
    let size = egui::vec2(ui.available_width(), ROW_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let fill = match (selected, response.hovered()) {
        (true, _) => theme::hover(),
        (false, true) => theme::hover().gamma_multiply(0.6),
        _ => Color32::TRANSPARENT,
    };
    ui.painter().rect_filled(rect, 6.0, fill);
    let mut left = rect.left() + 8.0;
    if let Some(icon) = icon {
        let color = if selected {
            theme::text()
        } else {
            theme::muted_color()
        };
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(left + icons::SIZE / 2.0, rect.center().y),
            egui::vec2(icons::SIZE, icons::SIZE),
        );
        icons::image(ui.ctx(), icon, icons::SIZE, color).paint_at(ui, icon_rect);
        left += icons::SIZE + 8.0;
    }
    let color = if selected {
        theme::text()
    } else {
        theme::text().gamma_multiply(0.8)
    };
    let galley = WidgetText::from(RichText::new(label).color(color)).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        rect.right() - left - 6.0,
        TextStyle::Body,
    );
    let pos = egui::pos2(left, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(pos, galley, color);
    response.on_hover_text(label)
}

/// A rounded pill that opens a menu, e.g. "Thinking: auto".
pub fn pill_menu<R>(
    ui: &mut egui::Ui,
    icon: Option<Icon>,
    text: RichText,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let button = pill(ui.ctx(), icon, text, false);
    egui::menu::menu_custom_button(ui, button, add_contents)
}

/// A pill that turns on and off; tinted while on.
pub fn pill_toggle(ui: &mut egui::Ui, icon: Option<Icon>, label: &str, on: &mut bool) -> Response {
    let mut response = ui.add(pill(ui.ctx(), icon, RichText::new(label), *on));
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response
}

/// A small read-only pill, e.g. the model name.
pub fn chip(ui: &mut egui::Ui, text: impl Into<String>) -> Response {
    let frame = egui::Frame::none()
        .stroke(theme::hairline(theme::border()))
        .rounding(PILL)
        .inner_margin(egui::Margin::symmetric(9.0, 3.0));
    frame
        .show(ui, |ui| ui.label(theme::muted(text).small()))
        .response
}

fn pill(
    ctx: &egui::Context,
    icon: Option<Icon>,
    text: RichText,
    on: bool,
) -> egui::Button<'static> {
    let (fill, color) = if on {
        (theme::selection(), theme::text())
    } else {
        (Color32::TRANSPARENT, theme::muted_color())
    };
    let image = icon.map(|icon| icons::image(ctx, icon, icons::SMALL, color));
    let text = text.small().color(color);
    egui::Button::opt_image_and_text(image, Some(text.into()))
        .fill(fill)
        .stroke(theme::hairline(theme::border()))
        .rounding(PILL)
}

/// A round icon button, e.g. send.
pub fn round_button(ui: &mut egui::Ui, icon: Icon, fill: Color32, color: Color32) -> Response {
    let image = icons::image(ui.ctx(), icon, icons::SIZE - 1.0, color);
    let button = egui::Button::image(image)
        .fill(fill)
        .stroke(Stroke::NONE)
        .rounding(PILL)
        .min_size(egui::vec2(28.0, 28.0));
    ui.add(button)
}

/// The rounded box around an input: the text on top, a toolbar under it.
pub fn input_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(theme::surface())
        .stroke(theme::hairline(theme::border_strong()))
        .rounding(Rounding::same(14.0))
        .inner_margin(egui::Margin::symmetric(12.0, 10.0))
}

/// The toolbar row of an input box: `right` draws its buttons right to left, the setting
/// pills fill the rest from the left, wrapping when narrow.
pub fn input_actions<R>(ui: &mut egui::Ui, right: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let inner = right(ui);
            let pills = Layout::left_to_right(Align::Center).with_main_wrap(true);
            ui.with_layout(pills, super::input_toolbar::show);
            inner
        })
        .inner
    })
    .inner
}

/// The round accent send button.
pub fn send_button(ui: &mut egui::Ui) -> Response {
    round_button(ui, Icon::ArrowUp, theme::accent(), theme::on_accent())
}

/// An on/off switch.
pub fn switch(ui: &mut egui::Ui, on: &mut bool) -> Response {
    let size = egui::vec2(32.0, 18.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let t = ui.ctx().animate_bool_responsive(response.id, *on);
    let track = if *on {
        theme::accent()
    } else {
        theme::border_strong()
    };
    ui.painter().rect_filled(rect, rect.height() / 2.0, track);
    let radius = rect.height() / 2.0 - 2.0;
    let x = egui::lerp(
        (rect.left() + radius + 2.0)..=(rect.right() - radius - 2.0),
        t,
    );
    let knob = if *on { theme::on_accent() } else { theme::bg() };
    ui.painter()
        .circle_filled(egui::pos2(x, rect.center().y), radius, knob);
    response
}

/// A settings row under a hairline: the name and a hint on the left, `control` on the right.
pub fn setting_row<R>(
    ui: &mut egui::Ui,
    label: &str,
    hint: &str,
    control: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    divider(ui);
    ui.add_space(8.0);
    let inner = ui
        .horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let inner = control(ui);
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.label(RichText::new(label).color(theme::text()));
                    if !hint.is_empty() {
                        ui.label(theme::caption(hint));
                    }
                });
                inner
            })
            .inner
        })
        .inner;
    ui.add_space(8.0);
    inner
}

/// A chevron and a title that open and close the details under them, closed at first;
/// returns whether they are open.
pub fn disclosure(ui: &mut egui::Ui, id: egui::Id, title: &str) -> bool {
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let icon = if open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let row = ui
        .horizontal_top(|ui| {
            icons::show(ui, icon, icons::SMALL, theme::muted_color());
            let title = RichText::new(title).color(theme::text()).strong();
            ui.add(egui::Label::new(title).wrap());
        })
        .response;
    let click = ui
        .interact(row.rect, id.with("toggle"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if click.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    open
}

/// A hairline across the available width.
pub fn divider(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        theme::hairline(theme::border()),
    );
}

/// A page title with a muted line under it.
pub fn page_title(ui: &mut egui::Ui, title: &str, about: &str) {
    ui.label(
        RichText::new(title)
            .color(theme::text())
            .size(19.0)
            .strong(),
    );
    if !about.is_empty() {
        ui.label(theme::muted(about));
    }
    ui.add_space(12.0);
}
