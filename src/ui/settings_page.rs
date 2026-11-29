use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use eframe::egui;

use super::dictation;
use super::edit_menu;
use super::icons::Icon;
use super::mcp_import_view::{transport_name, McpImport};
use super::tools_tab::ToolsTab;
use super::widgets;
use crate::config::{
    EnvVar, McpServerConfig, McpTransport, ProviderSettings, Settings, SpeechSettings,
};
use crate::theme::{FontChoice, ThemeChoice};
use crate::{llm, mcp, theme};

const MAX_WIDTH: f32 = 720.0;
const FIELD_WIDTH: f32 = 280.0;

/// Results of background checks started from this page.
enum Probe {
    /// A provider's model list, by its index.
    Models(usize, Result<Vec<String>, String>),
    Mcp(usize, Result<Vec<String>, String>),
}

enum CardAction {
    /// Make this provider the active one.
    Use,
    Remove,
}

enum ServerAction {
    None,
    Test,
    Remove,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Section {
    #[default]
    Model,
    Appearance,
    Agent,
    Tools,
    Context,
    Speech,
    Mcp,
}

impl Section {
    const ALL: [Section; 7] = [
        Section::Model,
        Section::Appearance,
        Section::Agent,
        Section::Tools,
        Section::Context,
        Section::Speech,
        Section::Mcp,
    ];

    fn label(self) -> &'static str {
        match self {
            Section::Model => "Providers",
            Section::Appearance => "Appearance",
            Section::Agent => "Agent",
            Section::Tools => "Tools",
            Section::Context => "Context",
            Section::Speech => "Speech",
            Section::Mcp => "MCP servers",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Section::Model => {
                "Any OpenAI-compatible server: vLLM, llama.cpp, Ollama and others. Open chats \
                 switch on their next message."
            }
            Section::Appearance => "Theme and font. Changes show right away.",
            Section::Agent => "How plans and steps run, and what every request starts with.",
            Section::Tools => {
                "The tools each mode may use. Open chats switch on their next message; turning \
                 off propose_plan also turns off plan before changes in code mode."
            }
            Section::Context => "When older messages are summarized to keep within the context.",
            Section::Speech => {
                "Speech to text for the mic button and Ctrl+Space, with NVIDIA's Nemotron ASR \
                 running on this machine through NeMo-Speech.cpp."
            }
            Section::Mcp => {
                "Local programs over stdio or remote servers over HTTP. Import the ones set up in \
                 other apps, and test one to list its tools."
            }
        }
    }
}

pub struct SettingsPage {
    section: Section,
    /// The search box; while it has text, matching settings from every section show.
    query: String,
    /// Fetched model lists, by provider index.
    models: HashMap<usize, Vec<String>>,
    status: String,
    mcp_status: HashMap<usize, String>,
    tx: Sender<Probe>,
    rx: Receiver<Probe>,
    tools: ToolsTab,
    import: McpImport,
}

impl SettingsPage {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            section: Section::default(),
            query: String::new(),
            models: HashMap::new(),
            status: String::new(),
            mcp_status: HashMap::new(),
            tx,
            rx,
            tools: ToolsTab::default(),
            import: McpImport::default(),
        }
    }

    pub fn poll(&mut self, settings: &mut Settings) {
        while let Ok(probe) = self.rx.try_recv() {
            match probe {
                Probe::Models(index, result) => self.apply_models(index, result, settings),
                Probe::Mcp(index, result) => {
                    self.mcp_status.insert(index, describe_tools(result));
                }
            }
        }
    }

    /// Back, the search box and the sections on the left; returns whether "back" was clicked.
    pub fn show_nav(&mut self, ui: &mut egui::Ui) -> bool {
        let back = widgets::nav_item(ui, Some(Icon::ArrowLeft), "Back to app", false).clicked();
        ui.add_space(12.0);
        let search = egui::TextEdit::singleline(&mut self.query)
            .hint_text("Search settings")
            .desired_width(f32::INFINITY);
        let edit = ui.add(search);
        edit_menu::attach(&edit, &mut self.query);
        ui.add_space(12.0);
        ui.label(theme::caption("Settings").strong());
        ui.add_space(4.0);
        let searching = self.searching();
        for section in Section::ALL {
            let selected = !searching && self.section == section;
            if widgets::nav_item(ui, None, section.label(), selected).clicked() {
                self.section = section;
                self.query.clear();
            }
        }
        back
    }

    /// Shows the providers section next time the page opens.
    pub fn open_providers(&mut self) {
        self.section = Section::Model;
        self.query.clear();
    }

    pub fn open_speech(&mut self) {
        self.section = Section::Speech;
        self.query.clear();
    }

    fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    pub fn show(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        egui::ScrollArea::vertical()
            .drag_to_scroll(false)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(MAX_WIDTH);
                if self.searching() {
                    self.show_results(ui, settings);
                } else {
                    widgets::page_title(ui, self.section.label(), self.section.about());
                    match self.section {
                        Section::Mcp => self.show_mcp(ui, settings),
                        Section::Tools => self.tools.show(ui, settings),
                        section => self.show_section(ui, section, settings),
                    }
                }
                widgets::divider(ui);
                ui.add_space(14.0);
                self.show_save(ui, settings);
            });
    }

    fn show_section(&mut self, ui: &mut egui::Ui, section: Section, settings: &mut Settings) {
        match section {
            Section::Model => self.show_providers(ui, settings),
            Section::Appearance => show_appearance(ui, settings),
            Section::Agent => show_agent_options(ui, settings),
            Section::Context => show_context(ui, settings),
            Section::Speech => show_speech(ui, &mut settings.speech),
            Section::Tools => self.tools_link(ui),
            Section::Mcp => self.mcp_link(ui),
        }
    }

    /// In search results, the tool grid shows as one row that opens its section.
    fn tools_link(&mut self, ui: &mut egui::Ui) {
        let hint = "Turn tools on or off for Chat, Code and Agent, MCP tools included";
        let open = row(ui, "Tools", hint, |ui| ui.button("Open").clicked());
        if open == Some(true) {
            self.section = Section::Tools;
            self.query.clear();
        }
    }

    /// Every setting whose name or hint matches the search, under its section's name.
    fn show_results(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        widgets::page_title(ui, "Search results", "");
        let query = self.query.trim().to_lowercase();
        ui.data_mut(|d| d.insert_temp(filter_id(), Filter { query, shown: 0 }));
        for section in Section::ALL {
            ui.data_mut(|d| d.insert_temp(heading_id(), section.label().to_string()));
            self.show_section(ui, section, settings);
        }
        let filter = ui.data_mut(|d| {
            d.remove::<String>(heading_id());
            let filter = d.get_temp::<Filter>(filter_id());
            d.remove::<Filter>(filter_id());
            filter
        });
        if filter.is_some_and(|f| f.shown == 0) {
            ui.label(theme::muted("No settings match. Try another word."));
            ui.add_space(14.0);
        }
    }

    /// In search results, MCP servers show as one row that opens their section.
    fn mcp_link(&mut self, ui: &mut egui::Ui) {
        let hint = "Tool servers started over stdio: command, arguments, environment";
        let open = row(ui, "MCP servers", hint, |ui| ui.button("Open").clicked());
        if open == Some(true) {
            self.section = Section::Mcp;
            self.query.clear();
        }
    }

    fn apply_models(
        &mut self,
        index: usize,
        result: Result<Vec<String>, String>,
        settings: &mut Settings,
    ) {
        match result {
            Ok(models) => {
                self.status = format!("Found {} models", models.len());
                if let Some(provider) = settings.providers.get_mut(index) {
                    if provider.model.is_empty() {
                        provider.model = models.first().cloned().unwrap_or_default();
                    }
                }
                self.models.insert(index, models);
            }
            Err(err) => self.status = format!("Couldn't fetch models: {err}"),
        }
    }

    /// The models fetched for a provider, empty until "Fetch" was used.
    pub fn models_for(&self, index: usize) -> &[String] {
        self.models.get(&index).map_or(&[], Vec::as_slice)
    }

    /// The active provider picker, a card per provider and "add".
    fn show_providers(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        row(ui, "Active provider", "Where every request goes", |ui| {
            active_picker(ui, settings);
        });
        if self.searching() {
            // Search shows the active provider's rows; the cards need the section itself.
            let index = settings.active_provider;
            if let Some(provider) = settings.providers.get_mut(index) {
                self.show_provider(ui, index, provider);
            }
            return;
        }
        ui.add_space(8.0);
        let mut removed = None;
        let count = settings.providers.len();
        for index in 0..count {
            let active = index == settings.active_provider;
            let provider = &mut settings.providers[index];
            let action = ui
                .push_id(index, |ui| {
                    self.provider_card(ui, index, provider, active, count > 1)
                })
                .inner;
            match action {
                Some(CardAction::Use) => settings.active_provider = index,
                Some(CardAction::Remove) => removed = Some(index),
                None => {}
            }
            ui.add_space(10.0);
        }
        if let Some(index) = removed {
            settings.remove_provider(index);
            self.models.clear();
        }
        if ui.button("+ Add provider").clicked() {
            settings.providers.push(ProviderSettings::default());
        }
        ui.add_space(14.0);
    }

    fn provider_card(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        provider: &mut ProviderSettings,
        active: bool,
        removable: bool,
    ) -> Option<CardAction> {
        theme::card_frame()
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let action = card_header(ui, provider, active, removable);
                self.show_provider(ui, index, provider);
                action
            })
            .inner
    }

    fn show_provider(&mut self, ui: &mut egui::Ui, index: usize, provider: &mut ProviderSettings) {
        row(ui, "Server URL", "Base URL, usually ending in /v1", |ui| {
            text_field(ui, &mut provider.base_url, "http://localhost:8000/v1");
        });
        row(
            ui,
            "API key",
            "Leave empty if the server needs none",
            |ui| {
                let key = egui::TextEdit::singleline(&mut provider.api_key)
                    .password(true)
                    .desired_width(FIELD_WIDTH);
                let edit = ui.add(key);
                edit_menu::attach_secret(&edit, &mut provider.api_key);
            },
        );
        row(
            ui,
            "Model",
            "Type a name or fetch the server's list",
            |ui| {
                self.show_model_picker(ui, index, provider);
            },
        );
        row(ui, "Temperature", "Higher is more varied", |ui| {
            theme::slider(ui, &mut provider.temperature, 0.0..=2.0);
        });
    }

    /// Right to left: pick, fetch, then the name box.
    fn show_model_picker(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        provider: &mut ProviderSettings,
    ) {
        let models = self.models_for(index);
        if !models.is_empty() {
            ui.menu_button("Pick", |ui| {
                for model in models {
                    if ui.button(model).clicked() {
                        provider.model = model.clone();
                        ui.close_menu();
                    }
                }
            });
        }
        if ui.button("Fetch").clicked() {
            self.fetch_models(ui.ctx(), index, provider.clone());
        }
        let edit = ui.add(egui::TextEdit::singleline(&mut provider.model).desired_width(200.0));
        edit_menu::attach(&edit, &mut provider.model);
    }

    /// Import from other apps, then the servers.
    fn show_mcp(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        let projects: Vec<PathBuf> = settings
            .projects
            .iter()
            .map(|p| PathBuf::from(&p.folder))
            .collect();
        self.import.show(ui, &mut settings.mcp_servers, &projects);
        self.show_mcp_servers(ui, &mut settings.mcp_servers);
    }

    fn show_mcp_servers(&mut self, ui: &mut egui::Ui, servers: &mut Vec<McpServerConfig>) {
        let mut removed = None;
        for (index, server) in servers.iter_mut().enumerate() {
            let status = self.mcp_status.get(&index).map(String::as_str);
            let action = ui
                .push_id(index, |ui| show_server(ui, server, status))
                .inner;
            match action {
                ServerAction::Test => self.test_server(ui.ctx(), index, server.clone()),
                ServerAction::Remove => removed = Some(index),
                ServerAction::None => {}
            }
            ui.add_space(10.0);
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
        ui.add_space(14.0);
    }

    fn show_save(&mut self, ui: &mut egui::Ui, settings: &Settings) {
        ui.horizontal(|ui| {
            if ui.add(theme::primary_button("Save")).clicked() {
                self.status = match settings.save() {
                    Ok(path) => format!("Saved to {}", path.display()),
                    Err(err) => format!("Couldn't save: {err:#}"),
                };
            }
            ui.label(theme::muted(&self.status));
        });
    }

    fn fetch_models(&mut self, ctx: &egui::Context, index: usize, provider: ProviderSettings) {
        self.status = "Fetching models...".to_string();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = llm::list_models(&provider).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Probe::Models(index, result));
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

/// The search while results show, and how many rows matched it.
#[derive(Clone, Default)]
struct Filter {
    query: String,
    shown: usize,
}

fn filter_id() -> egui::Id {
    egui::Id::new("settings_filter")
}

/// The section name to draw before the next row that shows in search results.
fn heading_id() -> egui::Id {
    egui::Id::new("settings_pending_heading")
}

/// A settings row, hidden in search results when neither its name nor hint matches; `None`
/// when hidden. The first row shown of a section brings the section's name with it.
fn row<R>(
    ui: &mut egui::Ui,
    label: &str,
    hint: &str,
    control: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    if let Some(mut filter) = ui.data(|d| d.get_temp::<Filter>(filter_id())) {
        if !matches(&filter.query, label, hint) {
            return None;
        }
        filter.shown += 1;
        ui.data_mut(|d| d.insert_temp(filter_id(), filter));
        let heading = ui.data_mut(|d| {
            let heading = d.get_temp::<String>(heading_id());
            d.remove::<String>(heading_id());
            heading
        });
        if let Some(heading) = heading {
            ui.add_space(6.0);
            ui.label(theme::caption(&heading).strong());
            ui.add_space(2.0);
        }
    }
    Some(widgets::setting_row(ui, label, hint, control))
}

/// Every word of `query` (lowercase) appears in the name or the hint.
fn matches(query: &str, label: &str, hint: &str) -> bool {
    let text = format!("{label} {hint}").to_lowercase();
    query.split_whitespace().all(|word| text.contains(word))
}

/// A combo box of the saved providers.
fn active_picker(ui: &mut egui::Ui, settings: &mut Settings) {
    let selected = settings.provider().label().to_string();
    egui::ComboBox::from_id_salt("active_provider")
        .selected_text(selected)
        .width(FIELD_WIDTH - 20.0)
        .show_ui(ui, |ui| {
            for (index, provider) in settings.providers.iter().enumerate() {
                let label = provider.label().to_string();
                ui.selectable_value(&mut settings.active_provider, index, label);
            }
        });
}

/// The provider's name box, then "active" or "use", and "remove" on the right.
fn card_header(
    ui: &mut egui::Ui,
    provider: &mut ProviderSettings,
    active: bool,
    removable: bool,
) -> Option<CardAction> {
    ui.horizontal(|ui| {
        let edit = ui.add(
            egui::TextEdit::singleline(&mut provider.name)
                .hint_text("name, e.g. Local vLLM")
                .desired_width(200.0),
        );
        edit_menu::attach(&edit, &mut provider.name);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let remove = removable && ui.button("Remove").clicked();
            if remove {
                return Some(CardAction::Remove);
            }
            if active {
                widgets::chip(ui, "active");
                return None;
            }
            ui.button("Use").clicked().then_some(CardAction::Use)
        })
        .inner
    })
    .inner
}

/// A single-line text box of the settings width.
fn text_field(ui: &mut egui::Ui, text: &mut String, hint: &str) {
    let edit = ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .desired_width(FIELD_WIDTH),
    );
    edit_menu::attach(&edit, text);
}

/// A full-width text box under a row, for prompts.
fn text_area(ui: &mut egui::Ui, text: &mut String, rows: usize, code: bool) {
    let mut edit = egui::TextEdit::multiline(text)
        .desired_rows(rows)
        .desired_width(f32::INFINITY);
    if code {
        edit = edit.code_editor();
    }
    let edit = ui.add(edit);
    edit_menu::attach(&edit, text);
    ui.add_space(10.0);
}

fn combo<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut T,
    options: &[T],
    name: fn(T) -> &'static str,
) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(name(*value))
        .width(180.0)
        .show_ui(ui, |ui| {
            for option in options {
                ui.selectable_value(value, *option, name(*option));
            }
        });
}

/// Theme and font pickers; a change shows right away and is kept with `save`.
fn show_appearance(ui: &mut egui::Ui, settings: &mut Settings) {
    let before = (settings.theme, settings.font);
    row(ui, "Theme", "Dark, light or the system's", |ui| {
        combo(
            ui,
            "theme",
            &mut settings.theme,
            &ThemeChoice::ALL,
            ThemeChoice::name,
        );
    });
    row(ui, "Font", "Code always stays monospace", |ui| {
        combo(
            ui,
            "font",
            &mut settings.font,
            &FontChoice::ALL,
            FontChoice::name,
        );
    });
    if (settings.theme, settings.font) != before {
        theme::apply(ui.ctx(), settings.theme, settings.font);
    }
}

fn show_agent_options(ui: &mut egui::Ui, settings: &mut Settings) {
    row(
        ui,
        "Plan options",
        "How many plans the planner offers",
        |ui| {
            ui.add(egui::DragValue::new(&mut settings.plan_options).range(1..=5));
        },
    );
    row(ui, "Tool turns per step", "0 means no limit", |ui| {
        ui.add(egui::DragValue::new(&mut settings.max_turns_per_step).range(0..=100));
    });
    row(
        ui,
        "Check finished work",
        "Send a reply or step back to work when it didn't finish the request",
        |ui| widgets::switch(ui, &mut settings.check_done),
    );
    row(
        ui,
        "Force JSON plans",
        "Constrain plans and step reviews to a schema; turn off if the server rejects it",
        |ui| widgets::switch(ui, &mut settings.force_json_plans),
    );
    row(
        ui,
        "SearXNG URL",
        "For web_search; empty turns it off",
        |ui| {
            text_field(ui, &mut settings.searxng_url, "http://localhost:8888");
        },
    );
    prefill_options(ui, settings);
    if row(
        ui,
        "System prompt",
        "Sent first in every chat and run",
        |_| {},
    )
    .is_some()
    {
        text_area(ui, &mut settings.system_prompt, 4, false);
    }
}

/// The prefill switch and the text every reply starts with.
fn prefill_options(ui: &mut egui::Ui, settings: &mut Settings) {
    let hint = "Start every reply and agent step with this text. It may keep some models from \
                calling tools.";
    let shown = row(ui, "Prefill", hint, |ui| {
        widgets::switch(ui, &mut settings.prefill);
    });
    if shown.is_none() || !settings.prefill {
        return;
    }
    text_area(ui, &mut settings.prefill_text, 3, true);
    let is_default = settings.prefill_text == crate::prefill::DEFAULT_TEXT;
    if ui
        .add_enabled(!is_default, egui::Button::new("Reset to default").small())
        .clicked()
    {
        settings.prefill_text = crate::prefill::DEFAULT_TEXT.to_string();
    }
    ui.add_space(10.0);
}

/// Nemotron ASR run on this machine by NeMo-Speech.cpp: where the program is, its port, the
/// language, and a button that installs what is missing and starts the server.
fn show_speech(ui: &mut egui::Ui, speech: &mut SpeechSettings) {
    row(
        ui,
        "NeMo-Speech program",
        "Empty looks on PATH and in %LOCALAPPDATA%\\Programs\\NeMoSpeech\\bin",
        |ui| text_field(ui, &mut speech.engine_path, "nemo-speech.exe"),
    );
    row(ui, "Speech port", "Local port for its server", |ui| {
        ui.add(egui::DragValue::new(&mut speech.engine_port).range(1024..=65535));
    });
    row(
        ui,
        "Speech language",
        "Language code such as en; empty lets the model detect it",
        |ui| text_field(ui, &mut speech.language, "en"),
    );
    row(
        ui,
        "Nemotron model",
        "Installs NeMo-Speech.cpp (NVIDIA's script) and the model (about 750 MB) if missing, \
         then starts the server",
        |ui| {
            if ui.button("Install & start").clicked() {
                dictation::request_engine_start(ui.ctx());
            }
        },
    );
    if let Some(status) = dictation::engine_status(ui.ctx()) {
        ui.add(egui::Label::new(theme::muted(status).small()).wrap());
        ui.add_space(8.0);
    }
    row(
        ui,
        "Test dictation",
        "Click Test, speak, then Stop; the server must be ready",
        dictation::test_button,
    );
    dictation::test_result(ui);
}

fn show_context(ui: &mut egui::Ui, settings: &mut Settings) {
    row(
        ui,
        "Autocompact",
        "Summarize older messages at 80% of the context",
        |ui| widgets::switch(ui, &mut settings.autocompact),
    );
    row(ui, "Context size", "Tokens the model can take", |ui| {
        let value = egui::DragValue::new(&mut settings.context_tokens)
            .range(1_000..=1_000_000)
            .speed(500);
        ui.add(value);
    });
    row(ui, "Summarize every", "Tokens; 0 means only at 80%", |ui| {
        let value = egui::DragValue::new(&mut settings.compact_every)
            .range(0..=1_000_000)
            .speed(500);
        ui.add(value);
    });
    row(
        ui,
        "Summary size",
        "About how many tokens a summary takes",
        |ui| {
            let value = egui::DragValue::new(&mut settings.summary_tokens)
                .range(500..=50_000)
                .speed(100);
            ui.add(value);
        },
    );
}

fn show_server(
    ui: &mut egui::Ui,
    server: &mut McpServerConfig,
    status: Option<&str>,
) -> ServerAction {
    let mut action = ServerAction::None;
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            widgets::switch(ui, &mut server.enabled).on_hover_text("enabled");
            let edit = ui.add(
                egui::TextEdit::singleline(&mut server.name)
                    .hint_text("name")
                    .desired_width(180.0),
            );
            edit_menu::attach(&edit, &mut server.name);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Remove").clicked() {
                    action = ServerAction::Remove;
                }
                if ui.button("Test").clicked() {
                    action = ServerAction::Test;
                }
            });
        });
        if let Some(status) = status {
            ui.label(theme::muted(status).small());
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(theme::caption("Connection"));
            let transports = [McpTransport::Stdio, McpTransport::Http, McpTransport::Sse];
            combo(
                ui,
                "transport",
                &mut server.transport,
                &transports,
                transport_name,
            );
        });
        ui.add_space(6.0);
        match server.transport {
            McpTransport::Stdio => local_fields(ui, server),
            McpTransport::Http | McpTransport::Sse => remote_fields(ui, server),
        }
    });
    action
}

/// A local server: its program, arguments and environment.
fn local_fields(ui: &mut egui::Ui, server: &mut McpServerConfig) {
    ui.label(theme::caption("Command"));
    let edit = ui.add(
        egui::TextEdit::singleline(&mut server.command)
            .hint_text("npx, uvx, python, path/to/server.exe")
            .desired_width(f32::INFINITY),
    );
    edit_menu::attach(&edit, &mut server.command);
    ui.add_space(6.0);
    ui.label(theme::caption("Arguments"));
    edit_args(ui, &mut server.args);
    ui.add_space(6.0);
    ui.label(theme::caption("Environment"));
    edit_env(ui, &mut server.env, "KEY", "+ variable");
}

/// A remote server: its URL and headers; `${NAME}` in either is filled from the environment.
fn remote_fields(ui: &mut egui::Ui, server: &mut McpServerConfig) {
    ui.label(theme::caption("URL"));
    let edit = ui.add(
        egui::TextEdit::singleline(&mut server.url)
            .hint_text("https://example.com/mcp")
            .desired_width(f32::INFINITY),
    );
    edit_menu::attach(&edit, &mut server.url);
    ui.add_space(6.0);
    ui.label(theme::caption("Headers"));
    edit_env(ui, &mut server.headers, "Header-Name", "+ header");
    ui.label(theme::muted("${NAME} in the URL or a value is filled from the environment.").small());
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

/// Name = value rows, e.g. environment variables or headers.
fn edit_env(ui: &mut egui::Ui, env: &mut Vec<EnvVar>, key_hint: &str, add_label: &str) {
    let mut removed = None;
    for (index, var) in env.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut var.key)
                    .hint_text(key_hint)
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
    if ui.small_button(add_label).clicked() {
        env.push(EnvVar::default());
    }
}

fn describe_tools(result: Result<Vec<String>, String>) -> String {
    match result {
        Ok(tools) => format!("OK - {} tools: {}", tools.len(), tools.join(", ")),
        Err(err) => format!("Failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows the search shows for `query`, by name.
    fn results(query: &str) -> usize {
        let ctx = egui::Context::default();
        let mut page = SettingsPage::new();
        page.query = query.into();
        let mut settings = Settings::default();
        let mut shown = 0;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let query = page.query.trim().to_lowercase();
                ui.data_mut(|d| d.insert_temp(filter_id(), Filter { query, shown: 0 }));
                for section in Section::ALL {
                    page.show_section(ui, section, &mut settings);
                }
                shown = ui
                    .data(|d| d.get_temp::<Filter>(filter_id()))
                    .map_or(0, |f| f.shown);
            });
        });
        shown
    }

    #[test]
    fn search_finds_settings_across_sections_by_name_or_hint() {
        assert_eq!(results("theme"), 1);
        assert_eq!(
            results("tokens"),
            3,
            "context rows mention tokens in their hints"
        );
        assert_eq!(results("mcp"), 2, "the MCP servers and Tools rows");
        assert_eq!(results("nothing like this"), 0);
    }
}
