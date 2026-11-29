use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::code::Approvals;
use crate::theme::{FontChoice, ThemeChoice};
use crate::thinking::Thinking;

const DEFAULT_SYSTEM_PROMPT: &str = "You are a focused autonomous agent. You carry out a plan one \
step at a time, calling the available tools whenever they help. Be concise. Whenever links (URLs) \
are provided or included in your results, check that each one works (fetch it and confirm it \
loads) before relying on it or presenting it; drop or replace links that fail.";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub provider: ProviderSettings,
    pub mcp_servers: Vec<McpServerConfig>,
    /// Tool turns per reply or agent step; 0 means no limit.
    #[serde(alias = "max_steps")]
    pub max_turns_per_step: usize,
    pub plan_options: usize,
    /// Constrain planner replies to the plan JSON schema via `response_format`.
    pub force_json_plans: bool,
    pub system_prompt: String,
    /// Code mode's folder before project tabs; moved into `projects` on first start.
    pub code_folder: String,
    /// The project tabs, in order (the general tab comes first and is not listed).
    pub projects: Vec<ProjectEntry>,
    /// The tab shown: 0 is the general tab, n is `projects[n - 1]`.
    pub active_tab: usize,
    /// Code mode runs file changes and risk-none commands without asking.
    pub code_auto: bool,
    /// Code mode runs everything and approves plans without asking; wins over `code_auto`.
    pub code_vibe: bool,
    /// Set from the header; applies to every request.
    pub thinking: Thinking,
    /// Summarize older messages once a conversation nears `context_tokens`.
    pub autocompact: bool,
    pub context_tokens: usize,
    /// Summarize once a conversation reaches this many tokens, if before `context_tokens` does.
    pub compact_every: usize,
    /// How long the summary may be, in tokens.
    pub summary_tokens: usize,
    /// SearXNG address for the `web_search` tool; empty turns search off.
    pub searxng_url: String,
    /// When a reply or step ends, check it finished the request and send it back if not.
    pub check_done: bool,
    /// Start every streamed reply with `prefill_text`.
    pub prefill: bool,
    pub prefill_text: String,
    /// Whether the left (mode, plan, chats) and right (context, files, learnings) sidebars show.
    pub show_left_sidebar: bool,
    pub show_right_sidebar: bool,
    pub theme: ThemeChoice,
    pub font: FontChoice,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            provider: ProviderSettings::default(),
            mcp_servers: Vec::new(),
            max_turns_per_step: 0,
            plan_options: 3,
            force_json_plans: true,
            system_prompt: DEFAULT_SYSTEM_PROMPT.to_string(),
            code_folder: String::new(),
            projects: Vec::new(),
            active_tab: 0,
            code_auto: false,
            code_vibe: true,
            thinking: Thinking::default(),
            autocompact: true,
            context_tokens: 64_000,
            compact_every: 30_000,
            summary_tokens: 5_000,
            searxng_url: String::new(),
            check_done: true,
            prefill: false,
            prefill_text: crate::prefill::DEFAULT_TEXT.to_string(),
            show_left_sidebar: true,
            show_right_sidebar: true,
            theme: ThemeChoice::default(),
            font: FontChoice::default(),
        }
    }
}

/// Any OpenAI-compatible `/chat/completions` endpoint (Unsloth via vLLM / llama.cpp, Ollama, ...).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderSettings {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub temperature: f32,
}

impl Default for ProviderSettings {
    fn default() -> Self {
        Self {
            base_url: "http://localhost:8000/v1".to_string(),
            api_key: String::new(),
            model: String::new(),
            temperature: 0.2,
        }
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServerConfig {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<EnvVar>,
    pub enabled: bool,
}

/// A project tab: its folder and the name the user gave it (empty shows the folder name).
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectEntry {
    pub folder: String,
    pub name: String,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvVar {
    pub key: String,
    pub value: String,
}

impl Settings {
    /// Whether a chat worker started with `self` would act as one started with `other`;
    /// tabs, sidebars, looks and approvals (set on the worker live) don't count.
    pub fn same_for_worker(&self, other: &Self) -> bool {
        self.worker_part() == other.worker_part()
    }

    fn worker_part(&self) -> Self {
        let defaults = Self::default();
        Self {
            code_folder: defaults.code_folder,
            projects: defaults.projects,
            active_tab: defaults.active_tab,
            code_auto: defaults.code_auto,
            code_vibe: defaults.code_vibe,
            show_left_sidebar: defaults.show_left_sidebar,
            show_right_sidebar: defaults.show_right_sidebar,
            theme: defaults.theme,
            font: defaults.font,
            ..self.clone()
        }
    }

    /// Whether another tool turn may start after `turns` of them.
    pub fn allows_turn(&self, turns: usize) -> bool {
        self.max_turns_per_step == 0 || turns < self.max_turns_per_step
    }

    pub fn code_approvals(&self) -> Approvals {
        match (self.code_vibe, self.code_auto) {
            (true, _) => Approvals::Vibe,
            (false, true) => Approvals::Auto,
            (false, false) => Approvals::Manual,
        }
    }

    pub fn set_code_approvals(&mut self, approvals: Approvals) {
        self.code_auto = approvals == Approvals::Auto;
        self.code_vibe = approvals == Approvals::Vibe;
    }

    pub fn load() -> Self {
        fs::read_to_string(settings_path())
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<PathBuf> {
        let path = settings_path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).context("creating config directory")?;
        }
        fs::write(&path, serde_json::to_string_pretty(self)?).context("writing settings")?;
        Ok(path)
    }
}

/// Where GoodAgent keeps its settings and run files.
pub fn data_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("goodagent")
}

fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_tool_turns_means_no_limit() {
        let mut settings = Settings::default();
        assert_eq!(settings.max_turns_per_step, 0, "unlimited by default");
        assert!(settings.allows_turn(10_000));
        settings.max_turns_per_step = 2;
        assert!(settings.allows_turn(1));
        assert!(!settings.allows_turn(2));
    }
}
