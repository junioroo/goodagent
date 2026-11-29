//! The frame around the pages: the left sidebar (modes, the mode's lists, history, memory and
//! settings) and the top bar (project tabs, model, context and the right sidebar toggle).

use eframe::egui::{self, Frame, Margin, RichText};

use super::icons::{self, Icon};
use super::input_toolbar::{self, Picks};
use super::sidebar::{self, Mode};
use super::tab_bar::TabInfo;
use super::{commands_menu, context_view, sidebar_toggle, widgets, App, Page};
use crate::{autocompact, theme};

/// What was picked in the model chip's menu.
enum ProviderPick {
    Provider(usize),
    Model(String),
    /// Open the providers section of the settings.
    Manage,
}

impl App {
    pub(super) fn show_sidebar(&mut self, ctx: &egui::Context) {
        let open = self.settings.show_left_sidebar && self.page != Page::Settings;
        let frame =
            theme::panel_frame(theme::panel(), 0.0).inner_margin(Margin::symmetric(10.0, 12.0));
        egui::SidePanel::left("sidebar")
            .resizable(true)
            .default_width(260.0)
            .width_range(200.0..=440.0)
            .frame(frame)
            .show_animated(ctx, open, |ui| {
                self.sidebar_top(ui);
                self.sidebar_bottom(ui);
                egui::CentralPanel::default()
                    .frame(Frame::none().inner_margin(Margin::symmetric(0.0, 10.0)))
                    .show_inside(ui, |ui| self.sidebar_contents(ui, ctx));
            });
    }

    /// The app name, "new chat" and the modes.
    fn sidebar_top(&mut self, ui: &mut egui::Ui) {
        egui::TopBottomPanel::top("sidebar_top")
            .frame(Frame::none())
            .show_separator_line(false)
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    widgets::brand(ui);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if sidebar_toggle(ui, &mut self.settings.show_left_sidebar, true) {
                            self.save_settings();
                        }
                    });
                });
                ui.add_space(12.0);
                self.new_button(ui);
                ui.add_space(8.0);
                let mut mode = self.tab().mode;
                if sidebar::mode_nav(ui, &mut mode, self.page == Page::Work) {
                    self.tab_mut().mode = mode;
                    self.page = Page::Work;
                }
            });
    }

    fn new_button(&mut self, ui: &mut egui::Ui) {
        let label = match self.tab().mode {
            Mode::Agent => "New run",
            Mode::Chat | Mode::Code => "New chat",
        };
        let button = icons::labeled(ui.ctx(), Icon::Plus, label, theme::text())
            .rounding(egui::Rounding::same(8.0))
            .min_size(egui::vec2(ui.available_width(), 32.0));
        let enabled = self.tab().can_start_new();
        let response = ui
            .scope(|ui| {
                // Lighter than the panel, and lighter still on hover.
                let widgets = &mut ui.visuals_mut().widgets;
                widgets.inactive.weak_bg_fill = theme::raised();
                widgets.inactive.bg_stroke = theme::hairline(theme::border_strong());
                widgets.hovered.weak_bg_fill = theme::border_strong();
                ui.add_enabled(enabled, button)
            })
            .inner
            .on_disabled_hover_text("wait for the current work to finish or stop it");
        if response.clicked() {
            self.tab_mut().start_new();
            self.page = Page::Work;
        }
    }

    /// Background commands, history, memory and settings.
    fn sidebar_bottom(&mut self, ui: &mut egui::Ui) {
        egui::TopBottomPanel::bottom("sidebar_bottom")
            .frame(Frame::none().inner_margin(Margin {
                top: 8.0,
                ..Margin::ZERO
            }))
            .show_inside(ui, |ui| {
                ui.horizontal(commands_menu::show);
                let pages = [
                    (Page::History, Icon::Clock, "History"),
                    (Page::Memory, Icon::Book, "Memory"),
                    (Page::Settings, Icon::Settings, "Settings"),
                ];
                for (page, icon, label) in pages {
                    if widgets::nav_item(ui, Some(icon), label, self.page == page).clicked() {
                        self.page = page;
                    }
                }
            });
    }

    fn sidebar_contents(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let Self {
            tabs,
            active,
            settings,
            ..
        } = self;
        tabs[*active].show_sidebar(ui, ctx, settings);
    }

    /// The project tabs on the left; model, context and the right sidebar toggle on the right.
    pub(super) fn show_top_bar(&mut self, ctx: &egui::Context) {
        let frame = theme::panel_frame(theme::bg(), 0.0).inner_margin(Margin {
            left: 12.0,
            right: 12.0,
            top: 8.0,
            bottom: 0.0,
        });
        let action = egui::TopBottomPanel::top("top_bar")
            .frame(frame)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if !self.settings.show_left_sidebar
                        && sidebar_toggle(ui, &mut self.settings.show_left_sidebar, true)
                    {
                        self.save_settings();
                    }
                    let layout = egui::Layout::right_to_left(egui::Align::Center);
                    ui.with_layout(layout, |ui| {
                        self.top_bar_right(ui);
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Max), |ui| {
                            self.tab_row(ui)
                        })
                        .inner
                    })
                    .inner
                })
                .inner
            })
            .inner;
        if let Some(action) = action {
            self.apply_tab_action(action);
            self.page = Page::Work;
        }
    }

    fn tab_row(&mut self, ui: &mut egui::Ui) -> Option<super::tab_bar::TabAction> {
        let infos: Vec<TabInfo> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| TabInfo {
                title: tab.title(),
                working: tab.is_working(),
                closable: index > 0,
            })
            .collect();
        let active = (self.page == Page::Work).then_some(self.active);
        // Many tabs scroll sideways instead of widening the window.
        egui::ScrollArea::horizontal()
            .show(ui, |ui| self.tab_bar.show(ui, &infos, active))
            .inner
    }

    /// Right to left: the right sidebar toggle, the model, the context meter, errors.
    fn top_bar_right(&mut self, ui: &mut egui::Ui) {
        if self.page == Page::Work {
            let right = &mut self.settings.show_right_sidebar;
            if sidebar_toggle(ui, right, false) {
                self.save_settings();
            }
        }
        self.model_chip(ui);
        self.context_meter(ui);
        self.checking_label(ui);
        if let Some(error) = &self.header_error {
            ui.label(RichText::new(error).color(theme::red()).small());
        }
    }

    /// The model in use; its menu switches the provider or, once fetched, the model.
    fn model_chip(&mut self, ui: &mut egui::Ui) {
        let model = match self.settings.provider().model.as_str() {
            "" => "no model selected",
            model => model,
        };
        let servers = self
            .settings
            .mcp_servers
            .iter()
            .filter(|s| s.enabled)
            .count();
        let text = RichText::new(short_model(model));
        let menu = widgets::pill_menu(ui, Some(Icon::ChevronDown), text, |ui| {
            self.provider_menu(ui)
        });
        menu.response.on_hover_text(format!(
            "{model}\n{} · {servers} MCP servers enabled",
            self.settings.provider().label()
        ));
        match menu.inner.flatten() {
            Some(ProviderPick::Provider(index)) => self.settings.active_provider = index,
            Some(ProviderPick::Model(model)) => {
                let index = self.settings.active_provider;
                if let Some(provider) = self.settings.providers.get_mut(index) {
                    provider.model = model;
                }
            }
            Some(ProviderPick::Manage) => {
                self.settings_page.open_providers();
                self.page = Page::Settings;
                return;
            }
            None => return,
        }
        self.save_settings();
    }

    fn provider_menu(&self, ui: &mut egui::Ui) -> Option<ProviderPick> {
        let mut pick = None;
        ui.label(theme::caption("Providers"));
        for (index, provider) in self.settings.providers.iter().enumerate() {
            let active = index == self.settings.active_provider;
            let label = format!("{} · {}", provider.label(), provider.model);
            if ui.selectable_label(active, label).clicked() {
                pick = Some(ProviderPick::Provider(index));
            }
        }
        let models = self.settings_page.models_for(self.settings.active_provider);
        if !models.is_empty() {
            ui.separator();
            ui.label(theme::caption("Models"));
            let current = &self.settings.provider().model;
            for model in models {
                if ui.selectable_label(model == current, model).clicked() {
                    pick = Some(ProviderPick::Model(model.clone()));
                }
            }
        }
        ui.separator();
        if ui.button("Manage providers…").clicked() {
            pick = Some(ProviderPick::Manage);
        }
        if pick.is_some() {
            ui.close_menu();
        }
        pick
    }

    /// Shown while the finish check runs for the conversation on screen.
    fn checking_label(&self, ui: &mut egui::Ui) {
        if self.tab().is_checking() {
            ui.label(RichText::new("checking").color(theme::green()).small())
                .on_hover_text("checking whether the reply or step really finished");
            icons::show(ui, Icon::Dot, icons::SMALL, theme::green());
        }
    }

    /// How full the context of the conversation on screen is, as text and a small bar.
    fn context_meter(&self, ui: &mut egui::Ui) {
        let tokens = self.tab().context_tokens();
        let size = autocompact::context_size();
        if tokens == 0 || size == 0 {
            return;
        }
        let near = context_view::near_limit(tokens, size);
        let color = if near {
            theme::yellow()
        } else {
            theme::muted_color()
        };
        let bar = egui::ProgressBar::new((tokens as f32 / size as f32).min(1.0))
            .desired_width(40.0)
            .desired_height(4.0)
            .fill(color);
        ui.add(bar);
        let text = format!(
            "{} / {}",
            context_view::thousands(tokens),
            context_view::thousands(size)
        );
        ui.label(RichText::new(text).color(color).small())
            .on_hover_text("context used at the latest request; autocompact starts at the mark in the context section");
    }

    /// The settings sections on the left in place of the sidebar, the section on the right.
    pub(super) fn show_settings(&mut self, ctx: &egui::Context) {
        let frame =
            theme::panel_frame(theme::panel(), 0.0).inner_margin(Margin::symmetric(10.0, 12.0));
        let back = egui::SidePanel::left("settings_nav")
            .resizable(false)
            .exact_width(220.0)
            .frame(frame)
            .show(ctx, |ui| self.settings_page.show_nav(ui))
            .inner;
        if back {
            self.page = Page::Work;
        }
        egui::CentralPanel::default()
            .frame(theme::panel_frame(theme::bg(), 0.0).inner_margin(Margin::symmetric(40.0, 28.0)))
            .show(ctx, |ui| self.settings_page.show(ui, &mut self.settings));
    }

    /// Hands the input boxes the current thinking, approvals and autocompact values.
    pub(super) fn offer_picks(&self, ctx: &egui::Context) {
        input_toolbar::offer(ctx, self.picks());
    }

    fn picks(&self) -> Picks {
        Picks {
            thinking: self.settings.thinking,
            approvals: self.settings.code_approvals(),
            autocompact: self.settings.autocompact,
            show_approvals: self.tab().mode != Mode::Chat,
        }
    }

    /// Saves what the user changed in an input box toolbar this frame.
    pub(super) fn apply_picks(&mut self, ctx: &egui::Context) {
        let Some(picks) = input_toolbar::take(ctx) else {
            return;
        };
        let before = self.picks();
        if picks == before {
            return;
        }
        if picks.thinking != before.thinking {
            self.settings.thinking = picks.thinking;
            self.settings.thinking.make_current();
        }
        if picks.approvals != before.approvals {
            self.settings.set_code_approvals(picks.approvals);
            for tab in &mut self.tabs {
                tab.set_approvals(picks.approvals);
            }
        }
        self.settings.autocompact = picks.autocompact;
        self.save_settings();
    }
}

/// A model path or file name without its folders and file extension, e.g.
/// `/models/Qwen/Qwen3-32B-Q4_K_M.gguf` becomes `Qwen3-32B-Q4_K_M`.
fn short_model(model: &str) -> &str {
    let name = model
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(model);
    match name.rsplit_once('.') {
        Some((stem, extension)) if is_file_extension(extension) && !stem.is_empty() => stem,
        _ => name,
    }
}

/// Model files end in an extension like `gguf`; version dots such as `qwen2.5` are kept.
fn is_file_extension(extension: &str) -> bool {
    ["gguf", "bin", "safetensors", "ggml", "pt", "onnx"]
        .contains(&extension.to_ascii_lowercase().as_str())
}

#[cfg(test)]
mod tests {
    use super::short_model;

    #[test]
    fn the_chip_shows_the_model_without_folders_or_file_extension() {
        assert_eq!(
            short_model("/models/Qwen/Qwen3-32B-Q4_K_M.gguf"),
            "Qwen3-32B-Q4_K_M"
        );
        assert_eq!(short_model(r"C:\models\llama-3.bin"), "llama-3");
        assert_eq!(
            short_model("Qwen/Qwen2.5-Coder-32B-Instruct"),
            "Qwen2.5-Coder-32B-Instruct"
        );
        assert_eq!(short_model("qwen2.5"), "qwen2.5");
        assert_eq!(short_model("gpt-4o"), "gpt-4o");
        assert_eq!(short_model("/models/mistral/"), "mistral");
    }
}
