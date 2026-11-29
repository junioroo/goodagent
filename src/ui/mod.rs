mod approval_card;
mod changes_panel;
mod chat_page;
mod chat_store;
mod chat_tree;
mod chat_turns;
mod chat_view;
mod checks_view;
mod close_guard;
mod code_page;
mod code_plan;
mod commands_menu;
mod composer;
mod context_preview;
mod context_view;
mod copy_text;
mod details_panel;
mod diff_view;
mod edit_menu;
mod file_manager;
mod file_tree;
mod goal_view;
mod history_page;
mod icons;
mod keys;
mod latex;
mod learnings_view;
mod markdown;
mod math;
mod memory_page;
mod message_queue;
mod plan_panel;
mod project_tab;
mod questions_card;
mod recent_chats;
mod run;
mod run_controls;
mod run_log;
mod scroll;
mod settings_page;
mod sidebar;
mod step_chat;
mod sticky;
mod tab_bar;
mod transcript;

use std::path::PathBuf;

use eframe::egui::{self, Key, Margin, RichText};

use crate::code::Approvals;
use crate::config::{ProjectEntry, Settings};
use crate::thinking::Thinking;
use crate::{autocompact, memory, theme};
use close_guard::CloseGuard;
use details_panel::DetailsPanel;
use history_page::HistoryPage;
use icons::Icon;
use memory_page::MemoryPage;
use project_tab::ProjectTab;
use settings_page::SettingsPage;
use sidebar::Mode;
use tab_bar::{TabAction, TabBar, TabInfo};

#[derive(PartialEq, Eq, Clone, Copy)]
enum Page {
    /// The chat, agent or code mode picked in the sidebar.
    Work,
    History,
    Memory,
    Settings,
}

pub struct App {
    page: Page,
    settings: Settings,
    /// The general tab first, then one per project folder.
    tabs: Vec<ProjectTab>,
    active: usize,
    tab_bar: TabBar,
    history: HistoryPage,
    memory: MemoryPage,
    /// Page shown last frame, to reload history when its tab is opened.
    last_page: Page,
    settings_page: SettingsPage,
    /// The right sidebar: context usage, files and learnings.
    details_panel: DetailsPanel,
    /// Saving settings failed.
    header_error: Option<String>,
    close_guard: CloseGuard,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        let mut settings = Settings::load();
        theme::apply(&cc.egui_ctx, settings.theme, settings.font);
        settings.thinking.make_current();
        if move_code_folder_to_projects(&mut settings) {
            let _ = settings.save();
        }
        let tabs = open_tabs(&settings);
        let active = settings.active_tab.min(tabs.len() - 1);
        Self {
            page: Page::Work,
            settings,
            tabs,
            active,
            tab_bar: TabBar::default(),
            history: HistoryPage::default(),
            memory: MemoryPage::default(),
            last_page: Page::Work,
            settings_page: SettingsPage::new(),
            details_panel: DetailsPanel::default(),
            header_error: None,
            close_guard: CloseGuard::default(),
        }
    }

    fn tab(&self) -> &ProjectTab {
        &self.tabs[self.active]
    }

    fn tab_mut(&mut self) -> &mut ProjectTab {
        &mut self.tabs[self.active]
    }

    fn show_header(&mut self, ctx: &egui::Context) {
        let frame =
            theme::panel_frame(theme::panel(), 0.0).inner_margin(Margin::symmetric(14.0, 8.0));
        egui::TopBottomPanel::top("header")
            .frame(frame)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let work = self.page == Page::Work;
                    if work && sidebar_toggle(ui, &mut self.settings.show_left_sidebar, true) {
                        self.save_settings();
                    }
                    if !work {
                        let label = format!("back to {}", self.tab().mode.name());
                        let back = icons::labeled(ui.ctx(), Icon::ArrowLeft, label, theme::text());
                        if ui.add(back).clicked() {
                            self.page = Page::Work;
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let right = &mut self.settings.show_right_sidebar;
                        if work && sidebar_toggle(ui, right, false) {
                            self.save_settings();
                        }
                        self.settings_menu(ui);
                        commands_menu::show(ui);
                        self.autocompact_toggle(ui);
                        self.context_meter(ui);
                        self.checking_label(ui);
                        self.thinking_picker(ui);
                        if self.tab().mode != Mode::Chat {
                            self.approvals_picker(ui);
                        }
                        if let Some(error) = &self.header_error {
                            ui.label(RichText::new(error).color(theme::red()).small());
                        }
                        ui.add(egui::Label::new(theme::muted(self.header_info())).truncate());
                    });
                });
            });
    }

    /// The project tabs, under the top bar.
    fn show_tabs(&mut self, ctx: &egui::Context) {
        let frame =
            theme::panel_frame(theme::panel(), 0.0).inner_margin(Margin::symmetric(14.0, 6.0));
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
        let action = egui::TopBottomPanel::top("tabs")
            .frame(frame)
            .show(ctx, |ui| {
                // Many tabs scroll sideways instead of widening the window.
                egui::ScrollArea::horizontal()
                    .show(ui, |ui| self.tab_bar.show(ui, &infos, self.active))
                    .inner
            })
            .inner;
        if let Some(action) = action {
            self.apply_tab_action(action);
        }
    }

    fn apply_tab_action(&mut self, action: TabAction) {
        match action {
            TabAction::Select(index) => self.active = index,
            TabAction::Close(index) => self.close_tab(index),
            TabAction::Rename(index, name) => self.tabs[index].name = name,
            TabAction::Add => {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    self.open_project(folder);
                }
            }
        }
        self.save_tabs();
    }

    /// Switches to the folder's tab, opening one when there is none.
    fn open_project(&mut self, folder: PathBuf) {
        if let Some(index) = self
            .tabs
            .iter()
            .position(|t| t.folder.as_ref() == Some(&folder))
        {
            self.active = index;
            return;
        }
        let approvals = self.settings.code_approvals();
        self.tabs
            .push(ProjectTab::new(Some(folder), String::new(), approvals));
        self.active = self.tabs.len() - 1;
    }

    /// Closing stops the tab's work; its chats and runs stay in history.
    fn close_tab(&mut self, index: usize) {
        if index == 0 || index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        if self.active >= index {
            self.active = self.active.saturating_sub(1);
        }
    }

    fn save_tabs(&mut self) {
        self.settings.projects = self
            .tabs
            .iter()
            .filter_map(|tab| {
                let folder = tab.folder.as_ref()?;
                Some(ProjectEntry {
                    folder: folder.display().to_string(),
                    name: tab.name.clone(),
                })
            })
            .collect();
        self.settings.active_tab = self.active;
        self.save_settings();
    }

    /// The gear at the top right: history, memory and settings.
    fn settings_menu(&mut self, ui: &mut egui::Ui) {
        let gear = icons::square(ui.ctx(), Icon::Settings, 16.0, theme::text());
        let pages = [
            (Page::History, "history"),
            (Page::Memory, "memory"),
            (Page::Settings, "settings"),
        ];
        let menu = egui::menu::menu_custom_button(ui, gear, |ui| {
            for (page, label) in pages {
                if ui.selectable_label(self.page == page, label).clicked() {
                    self.page = page;
                    ui.close_menu();
                }
            }
        });
        menu.response.on_hover_text("history, memory, settings");
    }

    /// Thinking level next to the model; the next request uses it, even mid-run.
    fn thinking_picker(&mut self, ui: &mut egui::Ui) {
        let before = self.settings.thinking;
        egui::ComboBox::from_id_salt("thinking")
            .selected_text(format!("thinking: {}", before.name()))
            .width(120.0)
            .show_ui(ui, |ui| {
                for level in Thinking::ALL {
                    ui.selectable_value(&mut self.settings.thinking, level, level.name());
                }
            })
            .response
            .on_hover_text("auto lets the server decide");
        if self.settings.thinking != before {
            self.settings.thinking.make_current();
            self.save_settings();
        }
    }

    fn compact_sizes(&self) -> autocompact::Sizes {
        autocompact::Sizes {
            context: self.settings.context_tokens,
            every: self.settings.compact_every,
            summary: self.settings.summary_tokens,
        }
    }

    fn autocompact_toggle(&mut self, ui: &mut egui::Ui) {
        let hint = format!(
            "summarize older messages at {} tokens (sizes in settings)",
            self.compact_sizes().trigger()
        );
        let toggle = ui.checkbox(&mut self.settings.autocompact, "autocompact");
        if toggle.on_hover_text(hint).changed() {
            self.save_settings();
        }
    }

    /// Green while the finish check runs for the conversation on screen.
    fn checking_label(&self, ui: &mut egui::Ui) {
        if self.tab().is_checking() {
            let text = RichText::new("checking").color(theme::green()).small();
            ui.label(text)
                .on_hover_text("checking whether the reply or step really finished");
            icons::show(ui, Icon::Dot, icons::SMALL, theme::green());
        }
    }

    /// How full the context of the conversation on screen is, e.g. `ctx 23k / 64k`.
    fn context_meter(&self, ui: &mut egui::Ui) {
        let tokens = self.tab().context_tokens();
        let size = autocompact::context_size();
        if tokens == 0 || size == 0 {
            return;
        }
        let text = format!(
            "ctx {} / {}",
            context_view::thousands(tokens),
            context_view::thousands(size)
        );
        let color = if context_view::near_limit(tokens, size) {
            theme::yellow()
        } else {
            theme::muted_color()
        };
        ui.label(RichText::new(text).color(color).small())
            .on_hover_text("context used at the latest request; autocompact starts at the mark in the context section");
    }

    /// Manual / auto / vibe for code mode and agent steps in every tab (one setting, also in
    /// code mode's project section).
    fn approvals_picker(&mut self, ui: &mut egui::Ui) {
        let before = self.settings.code_approvals();
        let label = format!("approvals: {}", before.name());
        let text = match before {
            Approvals::Vibe => RichText::new(label).color(theme::red()),
            _ => RichText::new(label),
        };
        let mut chosen = before;
        egui::ComboBox::from_id_salt("approvals")
            .selected_text(text)
            .width(130.0)
            .show_ui(ui, |ui| {
                for approvals in Approvals::ALL {
                    ui.selectable_value(&mut chosen, approvals, approvals.name());
                }
            })
            .response
            .on_hover_text("manual asks for every change · auto skips safe ones · vibe never asks");
        if chosen != before {
            self.settings.set_code_approvals(chosen);
            for tab in &mut self.tabs {
                tab.set_approvals(chosen);
            }
            self.save_settings();
        }
    }

    fn save_settings(&mut self) {
        self.header_error = self
            .settings
            .save()
            .err()
            .map(|err| format!("Could not save settings: {err:#}"));
    }

    fn header_info(&self) -> String {
        let model = match self.settings.provider.model.as_str() {
            "" => "no model selected",
            model => model,
        };
        let servers = self
            .settings
            .mcp_servers
            .iter()
            .filter(|s| s.enabled)
            .count();
        format!("{model} · {servers} mcp servers")
    }

    fn show_sidebar(&mut self, ctx: &egui::Context) {
        let Self {
            tabs,
            active,
            settings,
            ..
        } = self;
        let tab = &mut tabs[*active];
        egui::SidePanel::left("sidebar")
            .resizable(true)
            .default_width(320.0)
            .frame(theme::panel_frame(theme::panel(), 14.0))
            .show_animated(ctx, settings.show_left_sidebar, |ui| {
                tab.show_sidebar(ui, ctx, settings);
            });
    }

    fn show_history(&mut self, ctx: &egui::Context) {
        if self.last_page != Page::History {
            self.history.refresh();
        }
        let can_open = self.tab().can_open_run();
        let chosen = egui::CentralPanel::default()
            .frame(theme::panel_frame(theme::bg(), 18.0))
            .show(ctx, |ui| self.history.show(ui, can_open))
            .inner;
        if let Some(path) = chosen {
            self.open_run(path);
        }
    }

    fn show_memory(&mut self, ctx: &egui::Context) {
        if self.last_page != Page::Memory {
            let project = self.tab().folder.as_deref().map(memory::project_key);
            self.memory.refresh(project);
        }
        egui::CentralPanel::default()
            .frame(theme::panel_frame(theme::bg(), 18.0))
            .show(ctx, |ui| self.memory.show(ui));
    }

    /// Opens a saved run in the tab on screen.
    fn open_run(&mut self, path: PathBuf) {
        match run_log::load(&path) {
            Ok(saved) => {
                self.tab_mut().open_run(saved, path);
                self.page = Page::Work;
            }
            Err(err) => self.history.error = Some(format!("Could not open run: {err:#}")),
        }
    }

    /// Every tab keeps working in the background; folders picked in the general tab's code
    /// mode open as new tabs.
    fn poll_tabs(&mut self) {
        for tab in &mut self.tabs {
            tab.poll();
        }
        let opened: Vec<PathBuf> = self
            .tabs
            .iter_mut()
            .filter_map(ProjectTab::take_opened_folder)
            .collect();
        for folder in opened {
            self.open_project(folder);
            self.save_tabs();
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        autocompact::configure(self.settings.autocompact, self.compact_sizes());
        crate::done_check::configure(self.settings.check_done);
        crate::prefill::configure(self.settings.prefill, &self.settings.prefill_text);
        theme::sync(ctx);
        self.poll_tabs();
        self.settings_page.poll(&mut self.settings);
        let escape = ctx.input(|i| i.key_pressed(Key::Escape));
        if escape && self.page == Page::Work && !self.tab_bar.is_renaming() {
            self.tab_mut().stop_current();
        }
        // The sidebar goes first so it spans the full window height, beside the top bar.
        if self.page == Page::Work {
            self.show_sidebar(ctx);
        }
        self.show_header(ctx);
        if self.page == Page::Work {
            self.show_tabs(ctx);
            let details = self.tab().details();
            let open = self.settings.show_right_sidebar;
            if let Some(goal) = self.details_panel.show(ctx, details, open) {
                self.tabs[self.active].set_goal(goal);
            }
        }
        match self.page {
            Page::Work => {
                let Self {
                    tabs,
                    active,
                    settings,
                    ..
                } = self;
                tabs[*active].show_work(ctx, settings);
            }
            Page::History => self.show_history(ctx),
            Page::Memory => self.show_memory(ctx),
            Page::Settings => {
                egui::CentralPanel::default()
                    .frame(theme::panel_frame(theme::bg(), 18.0))
                    .show(ctx, |ui| self.settings_page.show(ui, &mut self.settings));
            }
        }
        self.last_page = self.page;
        let working = self.tabs.iter().any(ProjectTab::is_working);
        self.close_guard.show(ctx, working);
        theme::pointer_on_clickable(ctx);
    }

    /// Background commands would outlive the window otherwise.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        crate::code::jobs::stop_all();
    }
}

/// Code mode's single folder from before project tabs becomes the first project tab.
/// Returns whether the settings changed.
fn move_code_folder_to_projects(settings: &mut Settings) -> bool {
    let folder = std::mem::take(&mut settings.code_folder);
    if folder.trim().is_empty() {
        return false;
    }
    if settings.projects.is_empty() {
        settings.projects.push(ProjectEntry {
            folder,
            name: String::new(),
        });
    }
    true
}

/// The general tab, then the saved projects whose folders still exist.
fn open_tabs(settings: &Settings) -> Vec<ProjectTab> {
    let approvals = settings.code_approvals();
    let projects = settings
        .projects
        .iter()
        .map(|p| (PathBuf::from(&p.folder), p.name.clone()))
        .filter(|(folder, _)| folder.is_dir())
        .map(|(folder, name)| ProjectTab::new(Some(folder), name, approvals));
    std::iter::once(ProjectTab::new(None, String::new(), approvals))
        .chain(projects)
        .collect()
}

/// Hides or shows a sidebar. Returns whether it was clicked.
fn sidebar_toggle(ui: &mut egui::Ui, open: &mut bool, left: bool) -> bool {
    let icon = match (left, *open) {
        (true, true) => Icon::PanelLeftClose,
        (true, false) => Icon::PanelLeftOpen,
        (false, true) => Icon::PanelRightClose,
        (false, false) => Icon::PanelRightOpen,
    };
    let side = if left { "left" } else { "right" };
    let action = if *open { "hide" } else { "show" };
    let clicked = icons::button(ui, icon, 16.0, theme::text())
        .on_hover_text(format!("{action} the {side} sidebar"))
        .clicked();
    if clicked {
        *open = !*open;
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use composer::Composer;
    use eframe::egui::{Context, Pos2, RawInput, Rect};

    #[test]
    fn new_goal_button_keeps_the_composer_one_row_tall() {
        let ctx = Context::default();
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1200.0, 800.0))),
            ..RawInput::default()
        };
        let mut height = 0.0;
        let mut composer = Composer::default();
        for _ in 0..20 {
            let _ = ctx.run(raw.clone(), |ctx| {
                height = egui::TopBottomPanel::bottom("composer")
                    .frame(theme::panel_frame(theme::bg(), 14.0))
                    .show(ctx, |ui| {
                        project_tab::new_goal_button(ui);
                        composer.show(ui, true, "hint");
                    })
                    .response
                    .rect
                    .height();
            });
        }
        assert!(height < 200.0, "composer grew to {height}");
    }

    #[test]
    fn the_old_code_folder_becomes_a_project_once() {
        let mut settings = Settings {
            code_folder: "C:\\repo".into(),
            ..Settings::default()
        };
        let projects = |s: &Settings| {
            s.projects
                .iter()
                .map(|p| p.folder.clone())
                .collect::<Vec<_>>()
        };
        settings.projects.push(ProjectEntry {
            folder: "C:\\other".into(),
            name: String::new(),
        });
        assert!(move_code_folder_to_projects(&mut settings));
        assert_eq!(projects(&settings), ["C:\\other"], "existing tabs win");
        assert!(settings.code_folder.is_empty());
        assert!(!move_code_folder_to_projects(&mut settings), "only once");
        let mut fresh = Settings {
            code_folder: "C:\\repo".into(),
            ..Settings::default()
        };
        move_code_folder_to_projects(&mut fresh);
        assert_eq!(projects(&fresh), ["C:\\repo"]);
    }
}
