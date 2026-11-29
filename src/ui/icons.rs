//! Lucide icons (see `assets/icons/LICENSE`) rendered by `build.rs` to white images and drawn
//! tinted, so they follow the theme and don't depend on what glyphs a font has.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use eframe::egui::{self, load::SizedTexture, Color32, ColorImage, TextureHandle, TextureOptions};

use crate::theme;

/// Pixels per side, as `build.rs` renders them.
const PIXELS: usize = 48;
/// Size of an icon next to body text, in points.
pub const SIZE: f32 = 15.0;
pub const SMALL: f32 = 12.0;

macro_rules! pixels {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/icons/", $name, ".rgba"))
    };
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Icon {
    ArrowDown,
    ArrowLeft,
    ArrowUp,
    /// A closed book; hand-made in the Lucide style.
    Book,
    Check,
    ChevronDown,
    ChevronRight,
    Circle,
    CircleDashed,
    /// A clock; hand-made in the Lucide style.
    Clock,
    Code,
    /// Two sheets; hand-made in the Lucide style.
    Copy,
    Diamond,
    /// A filled dot; not part of Lucide.
    Dot,
    /// A folder; hand-made in the Lucide style.
    Folder,
    MessageSquare,
    /// A microphone; hand-made in the Lucide style.
    Mic,
    Minus,
    PanelLeftClose,
    PanelLeftOpen,
    PanelRightClose,
    PanelRightOpen,
    Pencil,
    /// Two bars; hand-made in the Lucide style.
    Pause,
    Play,
    /// A plus; hand-made in the Lucide style.
    Plus,
    RotateCw,
    Settings,
    /// A rounded square, for stop; hand-made in the Lucide style.
    Square,
    /// A cross; hand-made in the Lucide style.
    X,
    Zap,
}

impl Icon {
    fn pixels(self) -> &'static [u8] {
        match self {
            Self::ArrowDown => pixels!("arrow-down"),
            Self::ArrowLeft => pixels!("arrow-left"),
            Self::ArrowUp => pixels!("arrow-up"),
            Self::Book => pixels!("book"),
            Self::Check => pixels!("check"),
            Self::ChevronDown => pixels!("chevron-down"),
            Self::ChevronRight => pixels!("chevron-right"),
            Self::Circle => pixels!("circle"),
            Self::CircleDashed => pixels!("circle-dashed"),
            Self::Clock => pixels!("clock"),
            Self::Code => pixels!("code"),
            Self::Copy => pixels!("copy"),
            Self::Diamond => pixels!("diamond"),
            Self::Dot => pixels!("dot"),
            Self::Folder => pixels!("folder"),
            Self::MessageSquare => pixels!("message-square"),
            Self::Mic => pixels!("mic"),
            Self::Minus => pixels!("minus"),
            Self::PanelLeftClose => pixels!("panel-left-close"),
            Self::PanelLeftOpen => pixels!("panel-left-open"),
            Self::PanelRightClose => pixels!("panel-right-close"),
            Self::PanelRightOpen => pixels!("panel-right-open"),
            Self::Pencil => pixels!("pencil"),
            Self::Pause => pixels!("pause"),
            Self::Play => pixels!("play"),
            Self::Plus => pixels!("plus"),
            Self::RotateCw => pixels!("rotate-cw"),
            Self::Settings => pixels!("settings"),
            Self::Square => pixels!("square"),
            Self::X => pixels!("x"),
            Self::Zap => pixels!("zap"),
        }
    }
}

/// Textures are uploaded on first use and kept for the life of the app.
fn texture(ctx: &egui::Context, icon: Icon) -> TextureHandle {
    static TEXTURES: OnceLock<Mutex<HashMap<Icon, TextureHandle>>> = OnceLock::new();
    let textures = TEXTURES.get_or_init(Mutex::default);
    let mut textures = textures.lock().unwrap_or_else(|p| p.into_inner());
    textures
        .entry(icon)
        .or_insert_with(|| {
            let image = ColorImage::from_rgba_premultiplied([PIXELS, PIXELS], icon.pixels());
            ctx.load_texture(format!("icon-{icon:?}"), image, TextureOptions::LINEAR)
        })
        .clone()
}

/// The icon as an image `size` points square, in `color`.
pub fn image(ctx: &egui::Context, icon: Icon, size: f32, color: Color32) -> egui::Image<'static> {
    let texture = SizedTexture::new(texture(ctx, icon).id(), egui::vec2(size, size));
    egui::Image::from_texture(texture).tint(color)
}

pub fn show(ui: &mut egui::Ui, icon: Icon, size: f32, color: Color32) -> egui::Response {
    ui.add(image(ui.ctx(), icon, size, color))
}

/// A button with the icon before its text; the icon takes `color`.
pub fn labeled(
    ctx: &egui::Context,
    icon: Icon,
    text: impl Into<egui::WidgetText>,
    color: Color32,
) -> egui::Button<'static> {
    egui::Button::image_and_text(image(ctx, icon, SIZE, color), text)
}

/// The icon followed by a label in one row, e.g. a heading.
pub fn titled(ui: &mut egui::Ui, icon: Icon, text: egui::RichText, color: Color32) {
    ui.horizontal(|ui| {
        show(ui, icon, SIZE, color);
        ui.label(text);
    });
}

/// Room around the icon inside its square, in points.
pub const PADDING: f32 = 4.0;
const ROUNDING: f32 = 4.0;

/// An icon-only button drawn as a rounded square.
pub fn square(ctx: &egui::Context, icon: Icon, size: f32, color: Color32) -> egui::Button<'static> {
    let side = size + 2.0 * PADDING;
    egui::Button::image(image(ctx, icon, size, color))
        .fill(theme::surface())
        .stroke(theme::hairline(theme::border()))
        .rounding(egui::Rounding::same(ROUNDING))
        .min_size(egui::vec2(side, side))
}

/// Adds `contents` visible or not, keeping its space either way so showing it on hover doesn't
/// move anything.
pub fn keep_space<R>(
    ui: &mut egui::Ui,
    shown: bool,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let builder = if shown {
        egui::UiBuilder::new()
    } else {
        egui::UiBuilder::new().invisible()
    };
    ui.scope_builder(builder, contents).inner
}

/// Draws `widget` at `rect` on top of what is there, without taking space in `ui`'s layout,
/// so a button that shows on hover doesn't move anything.
pub fn overlay(ui: &mut egui::Ui, rect: egui::Rect, widget: impl egui::Widget) -> egui::Response {
    let mut layer = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    layer.put(rect, widget)
}

/// An icon-only button without a box until hovered.
pub fn button(ui: &mut egui::Ui, icon: Icon, size: f32, color: Color32) -> egui::Response {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        for state in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ] {
            state.bg_stroke = egui::Stroke::NONE;
        }
        let side = size + 2.0 * PADDING;
        let button = egui::Button::image(image(ui.ctx(), icon, size, color))
            .rounding(egui::Rounding::same(6.0))
            .min_size(egui::vec2(side, side));
        ui.add(button)
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_a_full_image() {
        use Icon::*;
        let all = [
            ArrowDown,
            ArrowLeft,
            ArrowUp,
            Book,
            Check,
            ChevronDown,
            ChevronRight,
            Circle,
            CircleDashed,
            Clock,
            Code,
            Copy,
            Diamond,
            Dot,
            Folder,
            MessageSquare,
            Mic,
            Minus,
            PanelLeftClose,
            PanelLeftOpen,
            PanelRightClose,
            PanelRightOpen,
            Pencil,
            Pause,
            Play,
            Plus,
            RotateCw,
            Settings,
            Square,
            X,
            Zap,
        ];
        for icon in all {
            let pixels = icon.pixels();
            assert_eq!(pixels.len(), PIXELS * PIXELS * 4, "{icon:?}");
            assert!(pixels.iter().any(|&p| p > 0), "{icon:?} is blank");
        }
    }
}
