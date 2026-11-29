//! One tab of the app: a project folder (or the general tab, which has none) with its own
//! chat, agent and code state. Tabs keep working while another one is shown.

use std::path::PathBuf;

use eframe::egui;

use super::approval_card;
use super::chat_page::ChatPage;
use super::code_page::CodePage;
use super::composer::Composer;
use super::details_panel::{Details, SideTab};
use super::icons;
use super::plan_panel::{self, PlanAction};
use super::questions_card::{self, QuestionsAnswer};
use super::run::{Phase, Run};
use super::run_controls::{self, Control};
use super::run_log::SavedRun;
use super::sidebar::Mode;
use super::step_chat::{StepChat, StepChatAction};
use super::transcript::{self, OptionsAction};
use crate::agent::Task;
use crate::code::Approvals;
use crate::config::Settings;
use crate::memory;
use crate::theme;

pub struct ProjectTab {
    /// The project folder; None for the general tab.
    pub folder: Option<PathBuf>,
    /// The user's name for the tab; empty shows the folder name.
    pub name: String,
    pub mode: Mode,
    run: Run,
    chat: ChatPage,
    code: CodePage,
    composer: Composer,
    /// Side chat about one step, shown in place of the plan panel.
    step_chat: Option<StepChat>,
    /// The agent goal being edited in the transcript.
    goal_edit: Option<String>,
}

impl ProjectTab {
    pub fn new(folder: Option<PathBuf>, name: String, approvals: Approvals) -> Self {
        let project = folder.as_deref().map(memory::project_key);
        let run = Run::in_project(folder.clone());
        Self {
            mode: if folder.is_some() {
                Mode::Code
            } else {
                Mode::Agent
            },
            chat: ChatPage::new(project),
            code: CodePage::new(folder.clone(), approvals),
            run,
            composer: Composer::default(),
            step_chat: None,
            goal_edit: None,
            folder,
            name,
        }
    }

    pub fn title(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.trim().to_string();
        }
        match &self.folder {
            Some(folder) => folder.file_name().map_or_else(
                || folder.display().to_string(),
                |n| n.to_string_lossy().into(),
            ),
            None => "general".into(),
        }
    }

    /// A reply, run, check or step chat is in progress.
    pub fn is_working(&self) -> bool {
        self.run.is_busy()
            || self.chat.is_working()
            || self.code.is_working()
            || self.step_chat.as_ref().is_some_and(StepChat::is_busy)
    }

    pub fn poll(&mut self) {
        self.run.poll();
        self.chat.poll();
        self.code.poll();
        if let Some(chat) = &mut self.step_chat {
            for comment in chat.poll() {
                self.run.add_comment(chat.index, &chat.text, comment);
            }
        }
    }

    /// A folder picked in the general tab's code mode, to open as a new tab.
    pub fn take_opened_folder(&mut self) -> Option<PathBuf> {
        self.code.take_opened()
    }

    pub fn set_approvals(&mut self, approvals: Approvals) {
        self.code.set_approvals(approvals);
        self.run.set_approvals(approvals);
    }

    /// What the right sidebar shows for the mode on screen.
    pub fn details(&self) -> Details {
        let project = self.folder.as_deref().map(memory::project_key);
        match self.mode {
            Mode::Chat => Details {
                usage: self.chat.usage(),
                goal: Some(self.chat.goal()),
                folder: self.folder.clone(),
                changed: Vec::new(),
                project,
                changes_tab: false,
                status: self.status_badge(),
            },
            Mode::Code => Details {
                usage: self.code.usage(),
                goal: Some(self.code.goal()),
                folder: self.code.folder(),
                changed: self.code.changed_paths(),
                project,
                changes_tab: true,
                status: self.status_badge(),
            },
            Mode::Agent => Details {
                usage: self.run.usage(),
                goal: None,
                folder: self.run.folder(),
                changed: Vec::new(),
                project,
                changes_tab: false,
                status: self.status_badge(),
            },
        }
    }

    /// The right sidebar's Status or Changes tab for the mode on screen.
    pub fn show_side_tab(&mut self, ui: &mut egui::Ui, tab: SideTab) {
        match (tab, self.mode) {
            (SideTab::Changes, Mode::Code) => self.code.show_changes(ui),
            (SideTab::Changes, _) => {}
            (SideTab::Status, Mode::Chat) => self.chat.view_mut().show_status(ui),
            (SideTab::Status, Mode::Code) => self.code.view_mut().show_status(ui),
            (SideTab::Status, Mode::Agent) => self.run.show_status(ui),
        }
    }

    /// The Status tab's dot: working, and whether an error came since it was last open.
    fn status_badge(&self) -> (bool, bool) {
        match self.mode {
            Mode::Chat => self.chat.view().status_badge(),
            Mode::Code => self.code.view().status_badge(),
            Mode::Agent => self.run.status_badge(),
        }
    }

    /// The goal the user edited in the sidebar, for the conversation on screen.
    pub fn set_goal(&mut self, goal: crate::goal::Goal) {
        match self.mode {
            Mode::Chat => self.chat.set_goal(Some(goal)),
            Mode::Code => self.code.set_goal(Some(goal)),
            Mode::Agent => {}
        }
    }

    pub fn is_checking(&self) -> bool {
        match self.mode {
            Mode::Chat => self.chat.is_checking(),
            Mode::Code => self.code.is_checking(),
            Mode::Agent => self.run.checking,
        }
    }

    pub fn context_tokens(&self) -> usize {
        match self.mode {
            Mode::Chat => self.chat.context_tokens(),
            Mode::Code => self.code.context_tokens(),
            Mode::Agent => self.run.context_tokens(),
        }
    }

    pub fn can_open_run(&self) -> bool {
        !self.run.is_busy()
    }

    pub fn open_run(&mut self, saved: SavedRun, path: PathBuf) {
        self.run = Run::from_saved(saved, path);
        self.step_chat = None;
        self.mode = Mode::Agent;
    }

    /// The mode's part of the left sidebar: recents, the plan, the project.
    pub fn show_sidebar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, settings: &Settings) {
        match self.mode {
            Mode::Agent => self.show_side_panel(ui, ctx, settings),
            Mode::Chat => self.chat.show_sidebar(ui),
            Mode::Code => self.code.show_sidebar(ui),
        }
    }

    /// A blank chat or run in the mode on screen. A replying chat keeps going in the
    /// background; a new agent run waits until the current one is over.
    pub fn can_start_new(&self) -> bool {
        match self.mode {
            Mode::Agent => !self.run.is_busy(),
            Mode::Chat | Mode::Code => true,
        }
    }

    pub fn start_new(&mut self) {
        if !self.can_start_new() {
            return;
        }
        match self.mode {
            Mode::Chat => self.chat.start_new(),
            Mode::Code => self.code.start_new(),
            Mode::Agent => {
                self.step_chat = None;
                self.run.reset();
            }
        }
    }

    pub fn show_work(&mut self, ctx: &egui::Context, settings: &Settings) {
        match self.mode {
            Mode::Agent => self.show_agent(ctx, settings),
            Mode::Chat => self.chat.show(ctx, settings),
            Mode::Code => self.code.show(ctx, settings),
        }
    }

    /// Esc: stops what the mode on screen is doing.
    pub fn stop_current(&mut self) {
        match self.mode {
            Mode::Agent => self.stop_agent(),
            Mode::Chat if self.chat.view().is_busy() => self.chat.interrupt(),
            Mode::Code if self.code.view().is_busy() => self.code.interrupt(),
            _ => {}
        }
    }

    /// A busy step chat is stopped before the run.
    fn stop_agent(&mut self) {
        match &self.step_chat {
            Some(chat) if chat.is_busy() => chat.interrupt(),
            _ if self.run.is_busy() => self.run.stop(),
            _ => {}
        }
    }

    fn show_agent(&mut self, ctx: &egui::Context, settings: &Settings) {
        egui::TopBottomPanel::bottom("composer")
            .frame(theme::panel_frame(theme::bg(), 14.0))
            .show(ctx, |ui| {
                self.show_questions(ui);
                self.show_approval(ui);
                self.show_new_goal(ui);
                self.show_run_controls(ui);
                let hint = composer_hint(self.run.phase);
                if let Some(task) = self.composer.show(ui, self.run.accepts_goal(), hint) {
                    self.submit_goal(task, settings, ctx);
                }
            });
        egui::CentralPanel::default()
            .frame(theme::panel_frame(theme::bg(), 18.0))
            .show(ctx, |ui| {
                match transcript::show(ui, &self.run, &mut self.goal_edit) {
                    Some(OptionsAction::Choose(index)) => self.run.choose(index),
                    Some(OptionsAction::More) => self.run.request_options(),
                    Some(OptionsAction::EditGoal(goal)) => self.restart_goal(goal, settings, ctx),
                    None => {}
                }
            });
    }

    /// The step chat has its own pause and stop in its input.
    fn show_run_controls(&mut self, ui: &mut egui::Ui) {
        let (busy, paused) = (self.run.is_busy(), self.run.is_paused());
        if !busy && !paused {
            return;
        }
        match run_controls_row(ui, busy, paused) {
            Some(Control::TogglePause) => self.run.toggle_pause(),
            Some(Control::Stop) => self.stop_agent(),
            None => {}
        }
    }

    /// Starts a new run with the edited goal and the same input text.
    fn restart_goal(&mut self, goal: String, settings: &Settings, ctx: &egui::Context) {
        let input = self.run.input().to_string();
        self.step_chat = None;
        self.run.start(settings, Task { goal, input }, ctx);
    }

    /// While a plan is under review the goal box discusses it; this starts over instead.
    fn show_new_goal(&mut self, ui: &mut egui::Ui) {
        if !self.run.can_discuss() {
            return;
        }
        if new_goal_button(ui) {
            self.step_chat = None;
            self.run.reset();
        }
    }

    fn submit_goal(&mut self, task: Task, settings: &Settings, ctx: &egui::Context) {
        if !self.run.can_discuss() {
            self.step_chat = None;
            return self.run.start(settings, task, ctx);
        }
        let message = match task.input.trim() {
            "" => task.goal,
            input => format!("{}\n\n{input}", task.goal),
        };
        self.run.discuss(message);
    }

    /// A step's file change or command waiting for approval (manual and auto approvals).
    fn show_approval(&mut self, ui: &mut egui::Ui) {
        let Some(approval) = &self.run.pending else {
            return;
        };
        if let Some(approved) = approval_card::show(ui, approval) {
            self.run.approve_change(approved);
        }
        ui.add_space(8.0);
    }

    fn show_questions(&mut self, ui: &mut egui::Ui) {
        if self.run.phase != Phase::Asking {
            return;
        }
        let run = &mut self.run;
        match questions_card::show(ui, &run.questions, &mut run.answers) {
            Some(QuestionsAnswer::Send) => run.answer(false),
            Some(QuestionsAnswer::Skip) => run.answer(true),
            None => {}
        }
    }

    fn show_side_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, settings: &Settings) {
        let Some(chat) = &mut self.step_chat else {
            if let Some(action) = plan_panel::show(ui, &mut self.run) {
                self.apply_plan_action(action, settings, ctx);
            }
            return;
        };
        match chat.show(ui, settings) {
            Some(StepChatAction::Close) => self.step_chat = None,
            None => {}
        }
    }

    fn open_step_chat(&mut self, index: usize, settings: &Settings) {
        if index < self.run.plan.steps.len() {
            self.step_chat = Some(StepChat::open(&self.run, index, settings));
        }
    }

    fn apply_plan_action(&mut self, action: PlanAction, settings: &Settings, ctx: &egui::Context) {
        match action {
            PlanAction::Approve => self.run.approve(),
            PlanAction::BackToOptions => self.run.back_to_options(),
            PlanAction::NewOptions => self.run.request_options(),
            PlanAction::Retry => self.run.retry(),
            PlanAction::Continue => self.run.continue_step(),
            PlanAction::Skip => self.run.skip(),
            PlanAction::Stop => self.run.stop(),
            PlanAction::Reset => {
                self.step_chat = None;
                self.run.reset();
            }
            PlanAction::Resume => self.run.resume(settings, ctx),
            PlanAction::RetryStep(index) => self.run.retry_step(index, settings, ctx),
            PlanAction::RetryReply(index) => self.run.retry_reply(index, settings, ctx),
            PlanAction::OpenChat(index) => self.open_step_chat(index, settings),
        }
    }
}

/// Pause and stop for the run, right-aligned in one row like `new_goal_button`.
fn run_controls_row(ui: &mut egui::Ui, busy: bool, paused: bool) -> Option<Control> {
    let side = icons::SIZE + 2.0 * icons::PADDING;
    let row = egui::vec2(ui.available_width().max(0.0), side);
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(row, layout, |ui| run_controls::show(ui, busy, paused))
        .inner
}

/// Right-aligned in a single row: a bare right-to-left layout would take all the height the
/// bottom panel offers and push the transcript off screen.
pub fn new_goal_button(ui: &mut egui::Ui) -> bool {
    let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(row, layout, |ui| ui.small_button("new goal").clicked())
        .inner
}

fn composer_hint(phase: Phase) -> &'static str {
    match phase {
        Phase::Planning | Phase::Running | Phase::Checking => "pause or esc to stop",
        Phase::Waiting => "step failed · retry, skip or stop in the plan panel",
        Phase::Asking => "answer the questions above · esc to stop",
        Phase::Choosing => "pick an option, or ask about them / request changes",
        Phase::Editing => "edit the plan and approve, or ask about it / request changes",
        Phase::Idle | Phase::Finished => "enter to plan · shift+enter for newline",
    }
}
