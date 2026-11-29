//! Colours, fonts and widget styles. There are a dark and a light palette; the colour
//! functions return the one for the theme on screen, which `sync` updates every frame so
//! "follow the system" switches along with Windows.

use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, Margin, RichText, Rounding,
    Stroke, TextStyle, Theme, ThemePreference,
};
use serde::{Deserialize, Serialize};

/// The theme picked in settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    Dark,
    Light,
    /// Dark or light, following the operating system.
    System,
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 3] = [Self::Dark, Self::Light, Self::System];

    pub fn name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::System => "follow the system",
        }
    }

    fn preference(self) -> ThemePreference {
        match self {
            Self::Dark => ThemePreference::Dark,
            Self::Light => ThemePreference::Light,
            Self::System => ThemePreference::System,
        }
    }
}

/// The font picked in settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontChoice {
    /// The operating system's UI font; code stays monospace.
    #[default]
    System,
    /// A monospace font for all text.
    Monospace,
}

impl FontChoice {
    pub const ALL: [FontChoice; 2] = [Self::System, Self::Monospace];

    pub fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Monospace => "monospace everywhere",
        }
    }
}

struct Palette {
    bg: Color32,
    panel: Color32,
    surface: Color32,
    hover: Color32,
    /// Raised buttons on panels, e.g. "New chat": a step lighter than the panel.
    raised: Color32,
    border: Color32,
    /// Borders of hovered and focused controls.
    border_strong: Color32,
    /// Behind selected items and selected text, under `text`.
    selection: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
    /// Text drawn on `accent`, e.g. primary buttons and selections.
    on_accent: Color32,
    /// A tint of `accent` readable as text on `bg`.
    accent_text: Color32,
    green: Color32,
    yellow: Color32,
    /// Running chats in the sidebar.
    orange: Color32,
    red: Color32,
    /// Background of error callouts and removed diff lines.
    error_fill: Color32,
    added_fill: Color32,
    added_gutter: Color32,
    removed_gutter: Color32,
    hunk_fill: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

const DARK: Palette = Palette {
    bg: rgb(0x1d, 0x1c, 0x1a),
    panel: rgb(0x17, 0x16, 0x15),
    surface: rgb(0x26, 0x25, 0x23),
    hover: rgb(0x2f, 0x2d, 0x2a),
    raised: rgb(0x38, 0x36, 0x32),
    border: rgb(0x35, 0x33, 0x30),
    border_strong: rgb(0x4a, 0x47, 0x43),
    selection: rgb(0x5a, 0x3a, 0x28),
    text: rgb(0xec, 0xe8, 0xe1),
    muted: rgb(0x9b, 0x96, 0x8d),
    accent: rgb(0xd4, 0x83, 0x5a),
    on_accent: rgb(0x1d, 0x1c, 0x1a),
    accent_text: rgb(0xe0, 0x9a, 0x74),
    green: rgb(0x8f, 0xb5, 0x73),
    yellow: rgb(0xe5, 0xc0, 0x7b),
    orange: rgb(0xf0, 0x96, 0x3c),
    red: rgb(0xe0, 0x6c, 0x6c),
    error_fill: rgb(0x2e, 0x1f, 0x1d),
    added_fill: rgb(0x1f, 0x2a, 0x1c),
    added_gutter: rgb(0x2a, 0x3a, 0x24),
    removed_gutter: rgb(0x3d, 0x26, 0x24),
    hunk_fill: rgb(0x2a, 0x23, 0x1e),
};

const LIGHT: Palette = Palette {
    bg: rgb(0xfa, 0xf9, 0xf6),
    panel: rgb(0xf2, 0xf0, 0xeb),
    surface: rgb(0xff, 0xff, 0xff),
    hover: rgb(0xeb, 0xe8, 0xe2),
    raised: rgb(0xff, 0xff, 0xff),
    border: rgb(0xde, 0xda, 0xd2),
    border_strong: rgb(0xc9, 0xc4, 0xba),
    selection: rgb(0xf3, 0xd9, 0xc9),
    text: rgb(0x1f, 0x1e, 0x1c),
    muted: rgb(0x6b, 0x67, 0x5f),
    accent: rgb(0xc2, 0x64, 0x3b),
    on_accent: rgb(0xff, 0xff, 0xff),
    accent_text: rgb(0xa8, 0x53, 0x2f),
    green: rgb(0x3d, 0x7a, 0x2a),
    yellow: rgb(0x8a, 0x5a, 0x00),
    orange: rgb(0xc2, 0x5e, 0x00),
    red: rgb(0xc0, 0x39, 0x2b),
    error_fill: rgb(0xfb, 0xe9, 0xe6),
    added_fill: rgb(0xe8, 0xf3, 0xe2),
    added_gutter: rgb(0xd0, 0xe7, 0xc6),
    removed_gutter: rgb(0xf3, 0xd0, 0xcb),
    hunk_fill: rgb(0xf4, 0xea, 0xe2),
};

static LIGHT_ON_SCREEN: AtomicBool = AtomicBool::new(false);

fn palette() -> &'static Palette {
    if LIGHT_ON_SCREEN.load(Ordering::Relaxed) {
        &LIGHT
    } else {
        &DARK
    }
}

pub fn bg() -> Color32 {
    palette().bg
}
pub fn panel() -> Color32 {
    palette().panel
}
pub fn surface() -> Color32 {
    palette().surface
}
pub fn border() -> Color32 {
    palette().border
}
pub fn border_strong() -> Color32 {
    palette().border_strong
}
pub fn raised() -> Color32 {
    palette().raised
}

pub fn hover() -> Color32 {
    palette().hover
}
pub fn selection() -> Color32 {
    palette().selection
}
pub fn text() -> Color32 {
    palette().text
}
pub fn muted_color() -> Color32 {
    palette().muted
}
pub fn accent() -> Color32 {
    palette().accent
}
pub fn on_accent() -> Color32 {
    palette().on_accent
}
pub fn accent_text() -> Color32 {
    palette().accent_text
}
pub fn green() -> Color32 {
    palette().green
}
pub fn yellow() -> Color32 {
    palette().yellow
}
pub fn orange() -> Color32 {
    palette().orange
}
pub fn red() -> Color32 {
    palette().red
}
pub fn error_fill() -> Color32 {
    palette().error_fill
}
pub fn added_fill() -> Color32 {
    palette().added_fill
}
pub fn added_gutter() -> Color32 {
    palette().added_gutter
}
pub fn removed_gutter() -> Color32 {
    palette().removed_gutter
}
pub fn hunk_fill() -> Color32 {
    palette().hunk_fill
}

const FONT_SIZE: f32 = 14.0;
const SYSTEM_MONO_FONTS: [&str; 4] = [
    "C:\\Windows\\Fonts\\CascadiaMono.ttf",
    "C:\\Windows\\Fonts\\consola.ttf",
    "/System/Library/Fonts/Menlo.ttc",
    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
];
const SYSTEM_UI_FONTS: [&str; 4] = [
    "C:\\Windows\\Fonts\\segoeui.ttf",
    "/System/Library/Fonts/SFNS.ttf",
    "/System/Library/Fonts/Helvetica.ttc",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];

/// Tried after the other fonts for characters they lack (math symbols, arrows, sub- and
/// superscripts, double-struck letters): the path and the face index in a font collection.
const SYMBOL_FONTS: [(&str, u32); 4] = [
    ("C:\\Windows\\Fonts\\seguisym.ttf", 0),
    // Cambria Math is the second face of the Cambria collection.
    ("C:\\Windows\\Fonts\\cambria.ttc", 1),
    ("/System/Library/Fonts/Apple Symbols.ttf", 0),
    ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 0),
];

/// Sets fonts and both styles; call again when the theme or font setting changes.
pub fn apply(ctx: &egui::Context, theme: ThemeChoice, font: FontChoice) {
    install_fonts(ctx, font);
    for (mode, palette) in [(Theme::Dark, &DARK), (Theme::Light, &LIGHT)] {
        ctx.style_mut_of(mode, |style| {
            style.visuals = visuals(mode, palette);
            style.text_styles = text_styles(font);
            style.spacing.item_spacing = egui::vec2(8.0, 6.0);
            style.spacing.button_padding = egui::vec2(10.0, 5.0);
            style.spacing.interact_size.y = 26.0;
            style.spacing.menu_margin = Margin::same(6.0);
            style.spacing.window_margin = Margin::same(16.0);
            // Text in labels and replies can be selected, across several at once, and copied.
            style.interaction.selectable_labels = true;
            style.interaction.multi_widget_text_select = true;
        });
    }
    ctx.set_theme(theme.preference());
    sync(ctx);
}

/// Shows a pointer over whatever is under it and can be clicked; call after drawing a frame.
/// Widgets that set their own cursor, like text boxes, keep it.
pub fn pointer_on_clickable(ctx: &egui::Context) {
    if ctx.output(|o| o.cursor_icon) != egui::CursorIcon::Default {
        return;
    }
    let hovered: Vec<egui::Id> = ctx.interaction_snapshot(|s| s.hovered.iter().copied().collect());
    let clickable = hovered
        .into_iter()
        .filter_map(|id| ctx.read_response(id))
        .any(|response| response.enabled && response.sense.click);
    if clickable {
        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

/// Points the colour functions at the theme on screen.
pub fn sync(ctx: &egui::Context) {
    LIGHT_ON_SCREEN.store(ctx.theme() == Theme::Light, Ordering::Relaxed);
}

pub fn muted(text: impl Into<String>) -> RichText {
    RichText::new(text).color(muted_color())
}

/// A slider that shows on cards too. egui paints the track with the inactive fill, which is the
/// card colour, so the track, its filled part and the handle get their own colours here.
pub fn slider<Num: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    value: &mut Num,
    range: std::ops::RangeInclusive<Num>,
) -> egui::Response {
    ui.scope(|ui| {
        slider_visuals(ui.visuals_mut(), palette());
        ui.add(egui::Slider::new(value, range))
    })
    .inner
}

fn slider_visuals(visuals: &mut egui::Visuals, p: &Palette) {
    visuals.widgets.inactive.bg_fill = p.border_strong;
    visuals.widgets.hovered.bg_fill = p.accent;
    visuals.widgets.active.bg_fill = p.accent;
    visuals.selection.bg_fill = p.accent;
    visuals.slider_trailing_fill = true;
}

/// The main action of a view: text-coloured fill, background-coloured text.
pub fn primary_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(bg()).strong())
        .fill(text_fill())
        .stroke(Stroke::NONE)
}

/// The fill of primary buttons: the text colour, a touch softer.
fn text_fill() -> Color32 {
    text().gamma_multiply(0.92)
}

pub fn panel_frame(fill: Color32, margin: f32) -> egui::Frame {
    egui::Frame::none()
        .fill(fill)
        .inner_margin(Margin::same(margin))
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(surface())
        .stroke(hairline(border()))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::same(12.0))
}

/// A small muted heading over a group, e.g. "Recents".
pub fn caption(text: &str) -> RichText {
    RichText::new(text).color(muted_color()).small()
}

/// A titled group: a caption and its contents, without a box.
pub fn section(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    ui.vertical(|ui| {
        ui.set_width(ui.available_width());
        ui.label(caption(&sentence_case(title)).strong());
        ui.add_space(4.0);
        add_contents(ui);
    });
    ui.add_space(14.0);
}

/// "LLM provider" stays, "changed files" becomes "Changed files".
fn sentence_case(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The first of `paths` that exists, as egui font data.
fn system_font(paths: &[&str]) -> Option<FontData> {
    paths
        .iter()
        .find_map(|path| fs::read(path).ok())
        .map(FontData::from_owned)
}

/// Code uses a system monospace font; other text the system UI font, or monospace too.
/// Missing system fonts fall back to egui's built-in ones.
fn install_fonts(ctx: &egui::Context, font: FontChoice) {
    let mut fonts = FontDefinitions::default();
    let mono = system_font(&SYSTEM_MONO_FONTS);
    let ui = (font == FontChoice::System)
        .then(|| system_font(&SYSTEM_UI_FONTS))
        .flatten();
    if let Some(data) = mono {
        fonts.font_data.insert("system-mono".into(), data);
        prefer(&mut fonts, FontFamily::Monospace, "system-mono");
        if font == FontChoice::Monospace {
            prefer(&mut fonts, FontFamily::Proportional, "system-mono");
        }
    }
    if let Some(data) = ui {
        fonts.font_data.insert("system-ui".into(), data);
        prefer(&mut fonts, FontFamily::Proportional, "system-ui");
    }
    add_symbol_fonts(&mut fonts);
    ctx.set_fonts(fonts);
}

/// Adds the symbol fonts that exist at the end of both families, as fallbacks.
fn add_symbol_fonts(fonts: &mut FontDefinitions) {
    for (path, index) in SYMBOL_FONTS {
        let Ok(bytes) = fs::read(path) else {
            continue;
        };
        let name = format!("symbols-{path}");
        let mut data = FontData::from_owned(bytes);
        data.index = index;
        fonts.font_data.insert(name.clone(), data);
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(name.clone());
        }
    }
}

fn prefer(fonts: &mut FontDefinitions, family: FontFamily, name: &str) {
    fonts
        .families
        .entry(family)
        .or_default()
        .insert(0, name.into());
}

fn text_styles(font: FontChoice) -> std::collections::BTreeMap<TextStyle, FontId> {
    let text = |size: f32| match font {
        FontChoice::System => FontId::proportional(size),
        FontChoice::Monospace => FontId::monospace(size),
    };
    [
        (TextStyle::Small, text(FONT_SIZE - 2.0)),
        (TextStyle::Body, text(FONT_SIZE)),
        (TextStyle::Button, text(FONT_SIZE)),
        (TextStyle::Monospace, FontId::monospace(FONT_SIZE)),
        (TextStyle::Heading, text(FONT_SIZE + 3.0)),
    ]
    .into_iter()
    .collect()
}

fn visuals(mode: Theme, p: &Palette) -> egui::Visuals {
    let mut visuals = match mode {
        Theme::Dark => egui::Visuals::dark(),
        Theme::Light => egui::Visuals::light(),
    };
    visuals.panel_fill = p.bg;
    visuals.window_fill = p.panel;
    visuals.extreme_bg_color = p.surface;
    visuals.faint_bg_color = p.panel;
    visuals.hyperlink_color = p.accent_text;
    visuals.selection.bg_fill = p.selection;
    visuals.selection.stroke = hairline(p.text);
    visuals.window_rounding = Rounding::same(10.0);
    visuals.menu_rounding = Rounding::same(8.0);
    visuals.window_stroke = hairline(p.border);
    visuals.window_shadow = soft_shadow(mode);
    visuals.popup_shadow = soft_shadow(mode);
    visuals.text_cursor.stroke = egui::Stroke::new(2.0_f32, p.accent);
    visuals.striped = false;

    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_stroke = hairline(p.border);
    widgets.noninteractive.fg_stroke = hairline(p.text);
    widgets.noninteractive.rounding = Rounding::same(6.0);
    for (state, fill, stroke) in [
        (&mut widgets.inactive, p.surface, p.border),
        (&mut widgets.hovered, p.hover, p.border_strong),
        (&mut widgets.active, p.hover, p.border_strong),
        (&mut widgets.open, p.hover, p.border_strong),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = hairline(stroke);
        state.fg_stroke = hairline(p.text);
        state.rounding = Rounding::same(6.0);
        state.expansion = 0.0;
    }
    visuals
}

fn soft_shadow(mode: Theme) -> egui::Shadow {
    let alpha = if mode == Theme::Dark { 90 } else { 28 };
    egui::Shadow {
        offset: egui::vec2(0.0, 4.0),
        blur: 16.0,
        spread: 0.0,
        color: Color32::from_black_alpha(alpha),
    }
}

pub fn hairline(color: Color32) -> Stroke {
    Stroke::new(1.0_f32, color)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cursor after hovering the middle of what `add` draws first.
    fn cursor_over(mut add: impl FnMut(&mut egui::Ui) -> egui::Response) -> egui::CursorIcon {
        let ctx = egui::Context::default();
        let mut target = egui::Pos2::ZERO;
        let mut cursor = egui::CursorIcon::Default;
        for _ in 0..3 {
            let raw = egui::RawInput {
                events: vec![egui::Event::PointerMoved(target)],
                ..Default::default()
            };
            let output = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| target = add(ui).rect.center());
                pointer_on_clickable(ctx);
            });
            cursor = output.platform_output.cursor_icon;
        }
        cursor
    }

    #[test]
    fn clickable_widgets_show_a_pointer_and_text_boxes_keep_theirs() {
        let mut on = false;
        let checkbox = cursor_over(|ui| ui.checkbox(&mut on, "toggle"));
        assert_eq!(checkbox, egui::CursorIcon::PointingHand);
        let mut text = String::new();
        let text_box = cursor_over(|ui| ui.text_edit_singleline(&mut text));
        assert_eq!(text_box, egui::CursorIcon::Text);
        let label = cursor_over(|ui| ui.add(egui::Label::new("plain").selectable(false)));
        assert_eq!(label, egui::CursorIcon::Default);
        let selectable = cursor_over(|ui| ui.add(egui::Label::new("copy me").selectable(true)));
        assert_ne!(selectable, egui::CursorIcon::PointingHand);
    }

    #[test]
    fn math_symbols_have_glyphs_with_the_system_font() {
        if !std::path::Path::new(SYSTEM_UI_FONTS[0]).exists() {
            return;
        }
        let ctx = egui::Context::default();
        install_fonts(&ctx, FontChoice::System);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let font = FontId::proportional(FONT_SIZE);
        for c in ['∈', '↦', 'ₚ', '≡', '𝔽', '√'] {
            assert!(ctx.fonts(|f| f.has_glyph(&font, c)), "no glyph for {c}");
        }
    }

    fn luminance(c: Color32) -> f32 {
        let channel = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.039_28 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let (hi, lo) = (
            luminance(a).max(luminance(b)),
            luminance(a).min(luminance(b)),
        );
        (hi + 0.05) / (lo + 0.05)
    }

    /// Selected tabs and labels draw `selection.stroke` text on `selection.bg_fill`.
    #[test]
    fn selected_text_is_readable_in_both_themes() {
        for (mode, palette) in [(Theme::Dark, &DARK), (Theme::Light, &LIGHT)] {
            let v = visuals(mode, palette);
            assert!(contrast(v.selection.stroke.color, v.selection.bg_fill) >= 4.5);
        }
    }

    /// The track was drawn in the card colour and could not be seen.
    #[test]
    fn slider_track_and_fill_show_on_cards_and_panels_in_both_themes() {
        for (mode, palette) in [(Theme::Dark, &DARK), (Theme::Light, &LIGHT)] {
            let mut v = visuals(mode, palette);
            slider_visuals(&mut v, palette);
            for behind in [palette.surface, palette.bg, palette.panel] {
                let track = v.widgets.inactive.bg_fill;
                assert!(
                    contrast(track, behind) >= 1.3,
                    "{mode:?} track on {behind:?}"
                );
                assert!(
                    contrast(v.selection.bg_fill, behind) >= 2.5,
                    "{mode:?} fill"
                );
            }
            assert!(v.slider_trailing_fill);
        }
    }

    #[test]
    fn text_colours_are_readable_on_the_background_in_both_themes() {
        for palette in [&DARK, &LIGHT] {
            for color in [
                palette.text,
                palette.accent_text,
                palette.red,
                palette.green,
            ] {
                assert!(contrast(color, palette.bg) >= 3.0, "{color:?}");
            }
        }
    }
}
