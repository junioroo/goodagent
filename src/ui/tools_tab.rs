//! Settings › Tools: a row per tool with a checkbox for each mode that has it. Built-in tools
//! come from `tool_choice::BUILT_IN`; MCP tools are read from the enabled servers when the tab
//! first opens.

use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use eframe::egui::{self, RichText};

use crate::config::{McpServerConfig, Settings};
use crate::tool_choice::{ToolInfo, ToolMode, ToolSettings, BUILT_IN};
use crate::{mcp, theme, tools};

const GROUPS: [&str; 4] = ["General", "Web", "Files & commands", "Planning"];
const NAME_WIDTH: f32 = 330.0;
const CORE_WARNING: &str = "The mode may not work well without this tool.";

/// One MCP server's tool names, or why they couldn't be read.
struct ServerTools {
    server: String,
    tools: Result<Vec<String>, String>,
}

/// One row of the grid: its tool name and the modes that have it.
struct Row<'a> {
    name: &'a str,
    about: &'a str,
    modes: &'a [ToolMode],
    core: bool,
}

#[derive(Default)]
enum McpState {
    #[default]
    NotLoaded,
    Loading(Receiver<Vec<ServerTools>>),
    Loaded(Vec<ServerTools>),
}

#[derive(Default)]
pub struct ToolsTab {
    mcp: McpState,
}

impl ToolsTab {
    pub fn show(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        self.poll(ui.ctx(), &settings.mcp_servers);
        for group in GROUPS {
            let rows: Vec<Row> = BUILT_IN
                .iter()
                .filter(|t| t.group == group)
                .map(built_in_row)
                .collect();
            tool_grid(ui, group, &rows, &mut settings.tools);
        }
        self.show_mcp(ui, &mut settings.tools);
    }

    /// Starts reading the MCP tools once, and takes the result when it is ready.
    fn poll(&mut self, ctx: &egui::Context, servers: &[McpServerConfig]) {
        if matches!(self.mcp, McpState::NotLoaded) {
            self.mcp = McpState::Loading(load_mcp_tools(servers, ctx.clone()));
        }
        if let McpState::Loading(rx) = &self.mcp {
            match rx.try_recv() {
                Ok(loaded) => self.mcp = McpState::Loaded(loaded),
                Err(_) => ctx.request_repaint_after(Duration::from_millis(250)),
            }
        }
    }

    fn show_mcp(&mut self, ui: &mut egui::Ui, choice: &mut ToolSettings) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("MCP servers").color(theme::text()).strong());
            if ui.small_button("Reload").clicked() {
                self.mcp = McpState::NotLoaded;
            }
        });
        match &self.mcp {
            McpState::NotLoaded | McpState::Loading(_) => {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(12.0));
                    ui.label(theme::muted("Reading tools from the enabled servers…").small());
                });
            }
            McpState::Loaded(servers) => mcp_servers(ui, servers, choice),
        }
        ui.add_space(12.0);
    }
}

fn built_in_row(info: &ToolInfo) -> Row<'_> {
    Row {
        name: info.name,
        about: info.about,
        modes: info.modes,
        core: info.core,
    }
}

/// Reads every enabled server's tools in the background, like the MCP tab's Test button.
fn load_mcp_tools(servers: &[McpServerConfig], ctx: egui::Context) -> Receiver<Vec<ServerTools>> {
    let servers: Vec<McpServerConfig> = servers.iter().filter(|s| s.enabled).cloned().collect();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let loaded = servers
            .iter()
            .map(|server| ServerTools {
                server: server.name.clone(),
                tools: mcp::probe(server).map_err(|e| format!("{e:#}")),
            })
            .collect();
        let _ = tx.send(loaded);
        ctx.request_repaint();
    });
    rx
}

fn mcp_servers(ui: &mut egui::Ui, servers: &[ServerTools], choice: &mut ToolSettings) {
    if servers.is_empty() {
        ui.label(
            theme::muted("No enabled MCP servers. Add them in Settings › MCP servers.").small(),
        );
    }
    for server in servers {
        match &server.tools {
            Ok(names) => {
                let functions: Vec<(String, &String)> = names
                    .iter()
                    .map(|tool| (tools::function_name(&server.server, tool), tool))
                    .collect();
                let rows: Vec<Row> = functions
                    .iter()
                    .map(|(function, tool)| mcp_row(function, tool))
                    .collect();
                tool_grid(ui, &server.server, &rows, choice);
            }
            Err(err) => {
                ui.label(RichText::new(&server.server).strong());
                let text = format!("Couldn't read its tools: {err}");
                ui.add(egui::Label::new(RichText::new(text).color(theme::red()).small()).wrap());
                ui.add_space(8.0);
            }
        }
    }
}

const ALL_MODES: &[ToolMode] = &ToolMode::ALL;

fn mcp_row<'a>(function: &'a str, tool: &'a str) -> Row<'a> {
    Row {
        name: function,
        about: tool,
        modes: ALL_MODES,
        core: false,
    }
}

/// A titled grid: the tool and its description, then a checkbox per mode.
fn tool_grid(ui: &mut egui::Ui, title: &str, rows: &[Row], choice: &mut ToolSettings) {
    ui.label(RichText::new(title).color(theme::text()).strong());
    egui::Grid::new(("tools_grid", title))
        .num_columns(1 + ToolMode::ALL.len())
        .striped(true)
        .spacing([16.0, 6.0])
        .show(ui, |ui| {
            header(ui);
            for row in rows {
                tool_row(ui, row, choice);
            }
        });
    ui.add_space(12.0);
}

fn header(ui: &mut egui::Ui) {
    ui.label(theme::muted("Tool").small());
    for mode in ToolMode::ALL {
        ui.label(theme::muted(mode.label()).small());
    }
    ui.end_row();
}

fn tool_row(ui: &mut egui::Ui, row: &Row, choice: &mut ToolSettings) {
    ui.vertical(|ui| {
        ui.set_max_width(NAME_WIDTH);
        ui.label(RichText::new(row.name).monospace());
        ui.add(egui::Label::new(theme::muted(row.about).small()).wrap());
        if row.core && row.modes.iter().any(|&m| !choice.is_on(m, row.name)) {
            ui.label(RichText::new(CORE_WARNING).color(theme::yellow()).small());
        }
    });
    for mode in ToolMode::ALL {
        if row.modes.contains(&mode) {
            let mut on = choice.is_on(mode, row.name);
            if ui.checkbox(&mut on, "").changed() {
                choice.set(mode, row.name, on);
            }
        } else {
            ui.label("");
        }
    }
    ui.end_row();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::sidebar::tests::painted_text;

    fn paint(choice: &mut ToolSettings) -> String {
        let rows: Vec<Row> = BUILT_IN.iter().map(built_in_row).collect();
        painted_text(|ui| tool_grid(ui, "All", &rows, choice))
    }

    #[test]
    fn the_grid_lists_every_built_in_tool_by_mode() {
        let painted = paint(&mut ToolSettings::default());
        for info in BUILT_IN {
            assert!(painted.contains(info.name), "{} missing", info.name);
        }
        for mode in ToolMode::ALL {
            assert!(painted.contains(mode.label()), "{painted}");
        }
        assert!(!painted.contains(CORE_WARNING), "everything starts on");
    }

    #[test]
    fn turning_off_a_core_tool_warns() {
        let mut choice = ToolSettings::default();
        choice.set(ToolMode::Code, "read_file", false);
        assert!(paint(&mut choice).contains(CORE_WARNING));
    }

    #[test]
    fn mcp_tools_get_their_function_names() {
        let servers = [ServerTools {
            server: "files".into(),
            tools: Ok(vec!["read".into()]),
        }];
        let painted = painted_text(|ui| mcp_servers(ui, &servers, &mut ToolSettings::default()));
        assert!(painted.contains("files__read"), "{painted}");
    }
}
