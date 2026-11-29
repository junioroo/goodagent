//! Settings › MCP servers › "Import from other apps": the servers found in other apps'
//! configs (or pasted) with checkboxes, and a button that adds the picked ones.

use std::path::PathBuf;

use eframe::egui::{self, RichText};

use super::edit_menu;
use crate::config::{EnvVar, McpServerConfig, McpTransport};
use crate::mcp_import::{self, Found, Problem};
use crate::theme;

struct Row {
    app: String,
    file: Option<PathBuf>,
    server: McpServerConfig,
    picked: bool,
}

#[derive(Default)]
pub struct McpImport {
    open: bool,
    rows: Vec<Row>,
    problems: Vec<Problem>,
    pasted: String,
    paste_error: Option<String>,
    note: Option<String>,
}

impl McpImport {
    /// The import button, and while open the found servers; picked ones go into `servers`.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        servers: &mut Vec<McpServerConfig>,
        projects: &[PathBuf],
    ) {
        ui.horizontal(|ui| {
            let label = if self.open {
                "Close import"
            } else {
                "Import from other apps"
            };
            if ui.button(label).clicked() {
                self.open = !self.open;
                if self.open {
                    self.scan(servers, projects);
                }
            }
            if let Some(note) = &self.note {
                ui.label(theme::muted(note).small());
            }
        });
        ui.add_space(8.0);
        if self.open {
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.contents(ui, servers, projects);
            });
            ui.add_space(12.0);
        }
    }

    fn scan(&mut self, existing: &[McpServerConfig], projects: &[PathBuf]) {
        let (found, problems) = mcp_import::scan(projects);
        self.rows = found.into_iter().map(|f| row(f, existing)).collect();
        self.problems = problems;
        self.note = None;
    }

    fn contents(
        &mut self,
        ui: &mut egui::Ui,
        servers: &mut Vec<McpServerConfig>,
        projects: &[PathBuf],
    ) {
        ui.horizontal(|ui| {
            let found = format!("{} servers found", self.rows.len());
            ui.label(RichText::new(found).color(theme::text()).strong());
            if ui.small_button("Scan again").clicked() {
                self.scan(servers, projects);
            }
        });
        ui.label(theme::muted(SOURCES).small());
        ui.add_space(6.0);
        self.list(ui, servers);
        self.problems_list(ui);
        ui.add_space(8.0);
        self.paste_box(ui, servers);
        ui.add_space(8.0);
        self.import_button(ui, servers);
    }

    fn list(&mut self, ui: &mut egui::Ui, servers: &[McpServerConfig]) {
        if self.rows.is_empty() {
            ui.label(theme::muted("No MCP servers found in other apps.").small());
        }
        let mut last_app = String::new();
        for (index, row) in self.rows.iter_mut().enumerate() {
            if row.app != last_app {
                ui.add_space(4.0);
                ui.label(theme::caption(&row.app));
                last_app = row.app.clone();
            }
            let known = mcp_import::already_added(&row.server, servers);
            ui.push_id(index, |ui| row_view(ui, row, known));
        }
    }

    fn problems_list(&self, ui: &mut egui::Ui) {
        for problem in &self.problems {
            let text = format!(
                "{} ({}): {}",
                problem.app,
                problem.file.display(),
                problem.error
            );
            ui.add(egui::Label::new(RichText::new(text).color(theme::red()).small()).wrap());
        }
    }

    fn paste_box(&mut self, ui: &mut egui::Ui, existing: &[McpServerConfig]) {
        ui.label(theme::caption(
            "Or paste a config from any app (JSON, YAML or TOML)",
        ));
        let edit = ui.add(
            egui::TextEdit::multiline(&mut self.pasted)
                .hint_text(
                    "{ \"mcpServers\": { \"name\": { \"command\": \"npx\", \"args\": [...] } } }",
                )
                .desired_rows(3)
                .code_editor()
                .desired_width(f32::INFINITY),
        );
        edit_menu::attach(&edit, &mut self.pasted);
        ui.horizontal(|ui| {
            let ready = !self.pasted.trim().is_empty();
            if ui
                .add_enabled(ready, egui::Button::new("Read pasted"))
                .clicked()
            {
                self.read_pasted(existing);
            }
            if let Some(error) = &self.paste_error {
                ui.label(RichText::new(error).color(theme::red()).small());
            }
        });
    }

    fn read_pasted(&mut self, existing: &[McpServerConfig]) {
        match mcp_import::parse_pasted(&self.pasted) {
            Ok(found) => {
                self.paste_error = None;
                self.pasted.clear();
                let rows = found.into_iter().map(|server| Found {
                    app: "Pasted".into(),
                    file: PathBuf::new(),
                    server,
                });
                self.rows.extend(rows.map(|f| row(f, existing)));
            }
            Err(err) => self.paste_error = Some(format!("{err:#}")),
        }
    }

    fn import_button(&mut self, ui: &mut egui::Ui, servers: &mut Vec<McpServerConfig>) {
        let picked: Vec<&McpServerConfig> = self
            .rows
            .iter()
            .filter(|r| r.picked && !mcp_import::already_added(&r.server, servers))
            .map(|r| &r.server)
            .collect();
        let label = format!("Import selected ({})", picked.len());
        let button = ui.add_enabled(!picked.is_empty(), theme::primary_button(&label));
        if button.clicked() {
            let added = mcp_import::new_servers(picked, servers);
            self.note = Some(format!(
                "Added {} servers. Click Save to keep them.",
                added.len()
            ));
            servers.extend(added);
            self.open = false;
        }
    }
}

const SOURCES: &str = "Looks in Claude Code, Claude Desktop, Cursor, VS Code, Cline, Roo Code, \
Windsurf, Gemini CLI, Oh My Pi, Pi, opencode, Zed, Kiro, Amazon Q, LM Studio, Codex, Hermes and \
Continue, plus the project folders of your tabs.";

/// New servers start picked; ones GoodAgent already has can't be picked.
fn row(found: Found, existing: &[McpServerConfig]) -> Row {
    let picked = !mcp_import::already_added(&found.server, existing);
    let file = (!found.file.as_os_str().is_empty()).then_some(found.file);
    Row {
        app: found.app,
        file,
        server: found.server,
        picked,
    }
}

fn row_view(ui: &mut egui::Ui, row: &mut Row, known: bool) {
    ui.horizontal(|ui| {
        ui.add_enabled_ui(!known, |ui| ui.checkbox(&mut row.picked, ""));
        let name = RichText::new(&row.server.name)
            .color(theme::text())
            .strong();
        let label = ui.label(name);
        if let Some(file) = &row.file {
            label.on_hover_text(file.display().to_string());
        }
        ui.label(theme::muted(transport_name(row.server.transport)).small());
        if known {
            ui.label(theme::muted("already added").small());
        }
    });
    let summary = theme::muted(summary(&row.server)).small().monospace();
    ui.add(egui::Label::new(summary).truncate());
}

pub fn transport_name(transport: McpTransport) -> &'static str {
    match transport {
        McpTransport::Stdio => "local program",
        McpTransport::Http => "HTTP",
        McpTransport::Sse => "SSE",
    }
}

/// The command line or URL, with variable names but no secret values.
fn summary(server: &McpServerConfig) -> String {
    let target = match server.transport {
        McpTransport::Stdio => std::iter::once(server.command.as_str())
            .chain(server.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" "),
        _ => server.url.clone(),
    };
    let secrets = masked(&server.env).chain(masked(&server.headers));
    let secrets: Vec<String> = secrets.collect();
    match secrets.is_empty() {
        true => target,
        false => format!("{target}  ·  {}", secrets.join(" ")),
    }
}

fn masked(vars: &[EnvVar]) -> impl Iterator<Item = String> + '_ {
    vars.iter().map(|v| format!("{}=•••", v.key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_show_the_command_or_url_but_never_secret_values() {
        let server = McpServerConfig {
            command: "npx".into(),
            args: vec!["-y".into(), "pkg".into()],
            env: vec![EnvVar {
                key: "API_KEY".into(),
                value: "secret-value".into(),
            }],
            ..Default::default()
        };
        let text = summary(&server);
        assert!(text.starts_with("npx -y pkg"), "{text}");
        assert!(text.contains("API_KEY=•••"), "{text}");
        assert!(!text.contains("secret-value"), "{text}");
    }

    #[test]
    fn pasted_servers_join_the_list_picked_unless_already_there() {
        let mut import = McpImport {
            pasted: r#"{ "mcpServers": { "a": { "command": "x" }, "b": { "command": "y" } } }"#
                .into(),
            ..Default::default()
        };
        let existing = [McpServerConfig {
            name: "b".into(),
            command: "y".into(),
            ..Default::default()
        }];
        import.read_pasted(&existing);
        let picked: Vec<bool> = import.rows.iter().map(|r| r.picked).collect();
        assert_eq!(picked, [true, false]);
        assert!(import.pasted.is_empty());
    }
}
