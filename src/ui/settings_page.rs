use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use eframe::egui::{self, RichText};

use super::edit_menu;
use crate::config::{EnvVar, McpServerConfig, ProviderSettings, Settings};
use crate::theme::{FontChoice, ThemeChoice};
use crate::{llm, mcp, theme};

const MAX_WIDTH: f32 = 860.0;

/// Results of background checks started from this page.
enum Probe {
    Models(Result<Vec<String>, String>),
    Mcp(usize, Result<Vec<String>, String>),
}

enum ServerAction {
    None,
    Test,
    Remove,
}

pub struct SettingsPage {
    models: Vec<String>,
    status: String,
    mcp_status: HashMap<usize, String>,
    tx: Sender<Probe>,
    rx: Receiver<Probe>,
}

impl SettingsPage {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            models: Vec::new(),
            status: String::new(),
            mcp_status: HashMap::new(),
            tx,
            rx,
        }
    }

    pub fn poll(&mut self, settings: &mut Settings) {
        while let Ok(probe) = self.rx.try_recv() {
            match probe {
                Probe::Models(result) => self.apply_models(result, settings),
                Probe::Mcp(index, result) => {
                    self.mcp_status.insert(index, describe_tools(result));
                }
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        egui::ScrollArea::vertical()
            .drag_to_scroll(false)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(MAX_WIDTH);
                ui.label(RichText::new("settings").heading().color(theme::text()));
                ui.add_space(12.0);
                theme::section(ui, "LLM provider", |ui| {
                    self.show_provider(ui, &mut settings.provider)
                });
                theme::section(ui, "Appearance", |ui| show_appearance(ui, settings));
                theme::section(ui, "Agent", |ui| show_agent_options(ui, settings));
                theme::section(ui, "MCP servers (stdio)", |ui| {
                    self.show_mcp_servers(ui, &mut settings.mcp_servers)
                });
                self.show_save(ui, settings);
            });
    }

    fn apply_models(&mut self, result: Result<Vec<String>, String>, settings: &mut Settings) {
        match result {
            Ok(models) => {
                self.status = format!("Found {} models", models.len());
                if settings.provider.model.is_empty() {
                    settings.provider.model = models.first().cloned().unwrap_or_default();
                }
                self.models = models;
            }
            Err(err) => self.status = format!("Could not fetch models: {err}"),
        }
    }

    fn show_provider(&mut self, ui: &mut egui::Ui, provider: &mut ProviderSettings) {
        ui.label(theme::muted(
            "Any OpenAI-compatible server (Unsloth via vLLM / llama.cpp, Ollama, ...)",
        ));
        egui::Grid::new("provider_grid")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label("Base URL");
                let edit = ui.text_edit_singleline(&mut provider.base_url);
                edit_menu::attach(&edit, &mut provider.base_url);
                ui.end_row();
                ui.label("API key");
                let key = egui::TextEdit::singleline(&mut provider.api_key).password(true);
                let edit = ui.add(key);
                edit_menu::attach_secret(&edit, &mut provider.api_key);
                ui.end_row();
                ui.label("Model");
                ui.horizontal(|ui| self.show_model_picker(ui, provider));
                ui.end_row();
                ui.label("Temperature");
                ui.add(egui::Slider::new(&mut provider.temperature, 0.0..=2.0));
                ui.end_row();
            });
    }

    fn show_model_picker(&mut self, ui: &mut egui::Ui, provider: &mut ProviderSettings) {
        let edit = ui.text_edit_singleline(&mut provider.model);
        edit_menu::attach(&edit, &mut provider.model);
        if ui.button("Fetch models").clicked() {
            self.fetch_models(ui.ctx(), provider.clone());
        }
        if self.models.is_empty() {
            return;
        }
        ui.menu_button("Pick", |ui| {
            for model in &self.models {
                if ui.button(model).clicked() {
                    provider.model = model.clone();
                    ui.close_menu();
                }
            }
        });
    }

    fn show_mcp_servers(&mut self, ui: &mut egui::Ui, servers: &mut Vec<McpServerConfig>) {
        let mut removed = None;
        for (index, server) in servers.iter_mut().enumerate() {
            let action = ui.push_id(index, |ui| show_server(ui, server)).inner;
            match action {
                ServerAction::Test => self.test_server(ui.ctx(), index, server.clone()),
                ServerAction::Remove => removed = Some(index),
                ServerAction::None => {}
            }
            if let Some(status) = self.mcp_status.get(&index) {
                ui.label(theme::muted(status).small());
            }
            ui.add_space(8.0);
        }
        if let Some(index) = removed {
            servers.remove(index);
            self.mcp_status.clear();
        }
        if ui.button("+ Add server").clicked() {
            servers.push(McpServerConfig {
                enabled: true,
                ..Default::default()
            });
        }
    }

    fn show_save(&mut self, ui: &mut egui::Ui, settings: &Settings) {
        ui.horizontal(|ui| {
            if ui.add(theme::primary_button("save")).clicked() {
                self.status = match settings.save() {
                    Ok(path) => format!("Saved to {}", path.display()),
                    Err(err) => format!("Save failed: {err:#}"),
                };
            }
            ui.label(theme::muted(&self.status));
        });
    }

    fn fetch_models(&mut self, ctx: &egui::Context, provider: ProviderSettings) {
        self.status = "Fetching models...".to_string();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = llm::list_models(&provider).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Probe::Models(result));
            ctx.request_repaint();
        });
    }

    fn test_server(&mut self, ctx: &egui::Context, index: usize, server: McpServerConfig) {
        self.mcp_status.insert(index, "Connecting...".to_string());
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = mcp::probe(&server).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Probe::Mcp(index, result));
            ctx.request_repaint();
        });
    }
}

/// Theme and font pickers; a change shows right away and is kept with `save`.
fn show_appearance(ui: &mut egui::Ui, settings: &mut Settings) {
    let before = (settings.theme, settings.font);
    ui.horizontal(|ui| {
        ui.label("Theme");
        egui::ComboBox::from_id_salt("theme")
            .selected_text(settings.theme.name())
            .show_ui(ui, |ui| {
                for choice in ThemeChoice::ALL {
                    ui.selectable_value(&mut settings.theme, choice, choice.name());
                }
            });
        ui.add_space(16.0);
        ui.label("Font");
        egui::ComboBox::from_id_salt("font")
            .selected_text(settings.font.name())
            .show_ui(ui, |ui| {
                for choice in FontChoice::ALL {
                    ui.selectable_value(&mut settings.font, choice, choice.name());
                }
            });
    });
    ui.label(theme::muted("system uses your OS UI font; code always stays monospace.").small());
    if (settings.theme, settings.font) != before {
        theme::apply(ui.ctx(), settings.theme, settings.font);
    }
}

/// The prefill switch and the text every reply starts with.
fn prefill_options(ui: &mut egui::Ui, settings: &mut Settings) {
    ui.checkbox(
        &mut settings.prefill,
        "Prefill: start every reply and agent step with this text",
    )
    .on_hover_text(
        "The request ends with the text as the start of the reply, which the server continues \
(vLLM gets continue_final_message). Checks, summaries and goal updates never get it. It may \
keep some models from calling tools. Blank text sends no prefill.",
    );
    ui.add_enabled_ui(settings.prefill, |ui| {
        let edit = ui.add(
            egui::TextEdit::multiline(&mut settings.prefill_text)
                .desired_rows(3)
                .desired_width(f32::INFINITY)
                .code_editor(),
        );
        edit_menu::attach(&edit, &mut settings.prefill_text);
        let is_default = settings.prefill_text == crate::prefill::DEFAULT_TEXT;
        if ui
            .add_enabled(!is_default, egui::Button::new("default").small())
            .on_hover_text("Sure! Here are the steps: (blank line) 1.")
            .clicked()
        {
            settings.prefill_text = crate::prefill::DEFAULT_TEXT.to_string();
        }
    });
}

fn show_agent_options(ui: &mut egui::Ui, settings: &mut Settings) {
    ui.horizontal(|ui| {
        ui.label("Plan options");
        ui.add(egui::DragValue::new(&mut settings.plan_options).range(1..=5));
        ui.add_space(16.0);
        ui.label("Max tool turns per step");
        ui.add(egui::DragValue::new(&mut settings.max_turns_per_step).range(0..=100));
        ui.label(theme::muted("0 = no limit").small());
    });
    ui.horizontal(|ui| {
        ui.checkbox(&mut settings.autocompact, "Autocompact at 80% of");
        ui.add(
            egui::DragValue::new(&mut settings.context_tokens)
                .range(1_000..=1_000_000)
                .speed(500),
        );
        ui.label("tokens (context size)");
    });
    ui.horizontal(|ui| {
        ui.label("Summarize every");
        ui.add(
            egui::DragValue::new(&mut settings.compact_every)
                .range(0..=1_000_000)
                .speed(500),
        );
        ui.label("tokens, into about");
        ui.add(
            egui::DragValue::new(&mut settings.summary_tokens)
                .range(500..=50_000)
                .speed(100),
        );
        ui.label("tokens");
        ui.label(theme::muted("0 = only at 80%").small());
    });
    ui.checkbox(
        &mut settings.check_done,
        "Check that each reply and agent step finished the request, and send it back to work if not",
    );
    prefill_options(ui, settings);
    ui.horizontal(|ui| {
        ui.label("SearXNG URL");
        let edit = ui.add(
            egui::TextEdit::singleline(&mut settings.searxng_url)
                .hint_text("http://localhost:8888")
                .desired_width(260.0),
        );
        edit_menu::attach(&edit, &mut settings.searxng_url);
        ui.label(theme::muted("for web_search; empty = off").small());
    });
    ui.checkbox(
        &mut settings.force_json_plans,
        "Force JSON for plans and step reviews (json_schema)",
    );
    ui.label(theme::muted("Turn off if your server rejects response_format.").small());
    ui.label("System prompt");
    let edit = ui.add(
        egui::TextEdit::multiline(&mut settings.system_prompt)
            .desired_rows(4)
            .desired_width(f32::INFINITY),
    );
    edit_menu::attach(&edit, &mut settings.system_prompt);
}

fn show_server(ui: &mut egui::Ui, server: &mut McpServerConfig) -> ServerAction {
    let mut action = ServerAction::None;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.checkbox(&mut server.enabled, "Enabled");
            ui.label("Name");
            let edit = ui.text_edit_singleline(&mut server.name);
            edit_menu::attach(&edit, &mut server.name);
            if ui.button("Test").clicked() {
                action = ServerAction::Test;
            }
            if ui.button("Remove").clicked() {
                action = ServerAction::Remove;
            }
        });
        ui.horizontal(|ui| {
            ui.label("Command");
            let edit = ui.add(
                egui::TextEdit::singleline(&mut server.command)
                    .hint_text("npx, uvx, python, path/to/server.exe ..."),
            );
            edit_menu::attach(&edit, &mut server.command);
        });
        ui.label("Arguments");
        edit_args(ui, &mut server.args);
        ui.label("Environment");
        edit_env(ui, &mut server.env);
    });
    action
}

fn edit_args(ui: &mut egui::Ui, args: &mut Vec<String>) {
    let mut removed = None;
    for (index, arg) in args.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let edit = ui.text_edit_singleline(arg);
            edit_menu::attach(&edit, arg);
            if ui.small_button("x").clicked() {
                removed = Some(index);
            }
        });
    }
    if let Some(index) = removed {
        args.remove(index);
    }
    if ui.small_button("+ argument").clicked() {
        args.push(String::new());
    }
}

fn edit_env(ui: &mut egui::Ui, env: &mut Vec<EnvVar>) {
    let mut removed = None;
    for (index, var) in env.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut var.key)
                    .hint_text("KEY")
                    .desired_width(160.0),
            );
            edit_menu::attach(&edit, &mut var.key);
            ui.label("=");
            let edit = ui.add(egui::TextEdit::singleline(&mut var.value).hint_text("value"));
            edit_menu::attach(&edit, &mut var.value);
            if ui.small_button("x").clicked() {
                removed = Some(index);
            }
        });
    }
    if let Some(index) = removed {
        env.remove(index);
    }
    if ui.small_button("+ variable").clicked() {
        env.push(EnvVar::default());
    }
}

fn describe_tools(result: Result<Vec<String>, String>) -> String {
    match result {
        Ok(tools) => format!("OK - {} tools: {}", tools.len(), tools.join(", ")),
        Err(err) => format!("Failed: {err}"),
    }
}
