use eframe::egui;
use serde::{Deserialize, Serialize};

use super::chat_view::Approval;
use super::run_log::{RunLog, SavedRun};
use super::status::{Flags, Signal, Tracker};
use super::status_view;
use crate::agent::{AgentEvent, Place, Session, StepOutcome, StepRequest, Task};
use crate::code::Approvals;
use crate::config::Settings;
use crate::goal_check::GoalVerdict;
use crate::llm::Message;
use crate::plan::{Comment, Plan, PlanOption, StepStatus};
use crate::questions;

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Idle,
    Planning,
    Choosing,
    Editing,
    Running,
    Waiting,
    /// All steps finished; the model is checking whether the goal was reached.
    Checking,
    /// The planner or a step asked questions; the run waits for the answers.
    Asking,
    Finished,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Entry {
    User { goal: String, input: String },
    Info(String),
    Assistant(String),
    Thinking(String),
    ToolCall { name: String, arguments: String },
    ToolResult { name: String, output: String },
    Step { label: String, text: String },
    Error(String),
}

/// State of the current goal: plan, transcript and the background session driving it.
#[derive(Default)]
pub struct Run {
    pub phase: Phase,
    pub plan: Plan,
    pub options: Vec<PlanOption>,
    pub transcript: Vec<Entry>,
    pub plan_title: String,
    /// The approach and the instructions that apply to every step.
    pub plan_description: String,
    /// Set when saving the run file fails, shown in the plan panel.
    pub log_error: Option<String>,
    /// Retry failed steps automatically before pausing (toggle in the plan panel).
    pub auto_retry: bool,
    /// Times follow-up steps from the goal check were added and run automatically.
    pub(super) followup_rounds: usize,
    /// Latest model conversation from the agent, saved so the run can be resumed.
    pub(super) conversation: Vec<Message>,
    /// Open questions from the model, with the user's answer drafts.
    pub questions: Vec<String>,
    pub answers: Vec<String>,
    /// The phase to return to once the questions are answered.
    asked_during: Phase,
    /// The phase to return to once the planner answers about the plan.
    discussed_during: Phase,
    /// A file change or command waiting for approval.
    pub pending: Option<Approval>,
    /// The step that ran last in this app session; its last reply can be retried.
    pub last_step: Option<usize>,
    /// What the last transcript entry is streaming: `Some(true)` thinking, `Some(false)` text.
    streaming: Option<bool>,
    /// The waiting step that stopped at the tool turn limit.
    limited: Option<usize>,
    /// The finish check is deciding whether the running step really finished.
    pub checking: bool,
    /// The worker holds before its next request or tool call.
    paused: bool,
    log: Option<RunLog>,
    session: Option<Session>,
    /// The project folder of the tab the run belongs to; None outside a project.
    pub project: Option<std::path::PathBuf>,
    /// What the agent is doing, for the Status tab.
    tracker: Tracker,
}

/// Follow-up rounds that run on their own before the run pauses for the user.
const MAX_FOLLOWUP_ROUNDS: usize = 2;
/// Automatic retries per failed step before the run pauses.
const MAX_AUTO_RETRIES: usize = 2;

impl Run {
    pub fn is_busy(&self) -> bool {
        matches!(
            self.phase,
            Phase::Planning | Phase::Running | Phase::Checking | Phase::Asking
        )
    }

    pub fn accepts_goal(&self) -> bool {
        !self.is_busy() && self.phase != Phase::Waiting
    }

    pub fn start(&mut self, settings: &Settings, task: Task, ctx: &egui::Context) {
        self.reset();
        self.transcript.push(Entry::User {
            goal: task.goal.clone(),
            input: task.input.clone(),
        });
        self.auto_retry = true;
        self.log = Some(RunLog::new(&task.goal, &task.input));
        let place = self.place();
        self.session = Some(Session::start(settings.clone(), task, place, ctx.clone()));
        self.phase = Phase::Planning;
        self.save();
    }

    /// Rebuilds a run from its file. Nothing is running afterwards; unfinished steps can be
    /// resumed and finished ones retried.
    pub fn from_saved(saved: SavedRun, path: std::path::PathBuf) -> Self {
        let log = RunLog::existing(path, &saved);
        let mut run = Self {
            phase: Phase::Finished,
            plan: Plan {
                steps: saved.steps.into_iter().map(|s| s.into_step()).collect(),
            },
            transcript: saved.transcript,
            plan_title: saved.plan_title,
            plan_description: saved.plan_description,
            auto_retry: saved.auto_retry,
            followup_rounds: saved.followup_rounds,
            conversation: saved.conversation,
            log: Some(log),
            project: saved.project,
            ..Self::default()
        };
        run.plan.settle();
        run
    }

    pub fn can_resume(&self) -> bool {
        self.phase == Phase::Finished && self.log.is_some() && self.plan.next_pending().is_some()
    }

    /// Steps can be retried individually while nothing is running.
    pub fn can_retry_steps(&self) -> bool {
        matches!(self.phase, Phase::Finished | Phase::Waiting) && self.log.is_some()
    }

    pub fn resume(&mut self, settings: &Settings, ctx: &egui::Context) {
        if !self.can_resume() {
            return;
        }
        self.ensure_session(settings, ctx);
        self.transcript.push(Entry::Info("Resumed".into()));
        self.run_next();
        self.save();
    }

    pub fn retry_step(&mut self, index: usize, settings: &Settings, ctx: &egui::Context) {
        if !self.can_retry_steps() || index >= self.plan.steps.len() {
            return;
        }
        self.plan.reset_step(index);
        self.ensure_session(settings, ctx);
        self.start_step(index);
        self.save();
    }

    /// Starts a worker that continues from the saved conversation when none is running.
    fn ensure_session(&mut self, settings: &Settings, ctx: &egui::Context) {
        if self.session.is_some() {
            return;
        }
        let Some(log) = &self.log else {
            return;
        };
        let (task, conversation) = (log.task(), self.conversation.clone());
        let place = self.place();
        let session = Session::resume(settings.clone(), task, conversation, place, ctx.clone());
        session.set_paused(self.paused);
        self.session = Some(session);
    }

    /// The input text from the first transcript entry.
    pub fn input(&self) -> &str {
        match self.transcript.first() {
            Some(Entry::User { input, .. }) => input,
            _ => "",
        }
    }

    /// The goal text from the first transcript entry.
    pub fn goal(&self) -> &str {
        match self.transcript.first() {
            Some(Entry::User { goal, .. }) => goal,
            _ => "",
        }
    }

    /// Stores a side-chat message on the step and saves the run.
    pub fn add_comment(&mut self, hint: usize, step_text: &str, comment: Comment) {
        if let Some(index) = self.plan.find(hint, step_text) {
            self.plan.steps[index].comments.push(comment);
            self.save();
        }
    }

    pub fn log_path(&self) -> Option<&std::path::Path> {
        self.log.as_ref().map(RunLog::path)
    }

    pub fn in_project(project: Option<std::path::PathBuf>) -> Self {
        Self {
            project,
            ..Self::default()
        }
    }

    /// Clears the run; it stays in its project.
    pub fn reset(&mut self) {
        let project = self.project.take();
        *self = Self {
            project,
            ..Self::default()
        };
    }

    pub fn request_options(&mut self) {
        if let Some(session) = &self.session {
            session.propose();
            self.phase = Phase::Planning;
        }
    }

    pub fn choose(&mut self, index: usize) {
        let Some(option) = self.options.get(index) else {
            return;
        };
        self.plan = Plan::from_option(option);
        self.plan_title = option.title.clone();
        self.plan_description = option.description.clone();
        self.transcript
            .push(Entry::Info(format!("Selected plan: {}", option.title)));
        self.phase = Phase::Editing;
        self.save();
    }

    pub fn back_to_options(&mut self) {
        self.phase = Phase::Choosing;
    }

    /// Answers the pending change request.
    pub fn approve_change(&mut self, approved: bool) {
        if let (Some(session), Some(_)) = (&self.session, self.pending.take()) {
            session.approve(approved);
        }
    }

    /// The step conversation's size at its latest request; 0 before the first one.
    pub fn context_tokens(&self) -> usize {
        self.session.as_ref().map_or(0, Session::context_tokens)
    }

    pub fn usage(&self) -> crate::usage::Usage {
        self.session
            .as_ref()
            .map(Session::usage)
            .unwrap_or_default()
    }

    /// Where the run's code tools work; None before a run starts.
    /// Where the code tools work: the project folder, or the run's own temp folder.
    pub fn folder(&self) -> Option<std::path::PathBuf> {
        self.project
            .clone()
            .or_else(|| self.log.as_ref().map(RunLog::folder))
    }

    fn place(&self) -> Place {
        Place {
            folder: self.folder().unwrap_or_else(std::env::temp_dir),
            project: self.project.as_deref().map(crate::memory::project_key),
        }
    }

    /// Takes effect right away, also for the step in progress.
    pub fn set_approvals(&self, approvals: Approvals) {
        if let Some(session) = &self.session {
            session.set_approvals(approvals);
        }
    }

    /// While choosing or editing a plan, the goal box asks the planner about it instead.
    pub fn can_discuss(&self) -> bool {
        self.session.is_some() && matches!(self.phase, Phase::Choosing | Phase::Editing)
    }

    pub fn discuss(&mut self, message: String) {
        let (Some(session), true) = (&self.session, self.can_discuss()) else {
            return;
        };
        let plan = match self.phase {
            Phase::Editing => format!("{}{}", self.heading(), self.plan.review_text()),
            _ => crate::plan::options_text(&self.options),
        };
        session.discuss(plan, message.clone());
        self.transcript.push(Entry::User {
            goal: message,
            input: String::new(),
        });
        self.discussed_during = self.phase;
        self.phase = Phase::Planning;
    }

    /// The plan's title and description lines.
    fn heading(&self) -> String {
        crate::plan::heading(&self.plan_title, &self.plan_description)
    }

    /// The plan the model gets with every step: title, description, then the steps.
    pub fn plan_overview(&self) -> String {
        format!("{}{}", self.heading(), self.plan.overview())
    }

    /// Shows the planner's reply; a revised plan replaces the one being edited.
    fn on_plan_discussed(&mut self, reply: String, steps: Vec<String>) {
        if !reply.trim().is_empty() {
            self.transcript.push(Entry::Assistant(reply));
        }
        if steps.is_empty() {
            self.phase = self.discussed_during;
            return;
        }
        self.plan = Plan::from_option(&PlanOption {
            steps,
            ..Default::default()
        });
        // A revision keeps the title and description the user may have edited.
        if self.plan_title.trim().is_empty() {
            self.plan_title = "Revised plan".into();
        }
        self.transcript
            .push(Entry::Info("The plan in the sidebar was revised".into()));
        self.phase = Phase::Editing;
        self.save();
    }

    pub fn approve(&mut self) {
        self.plan.apply_user_notes();
        self.plan.steps.retain(|s| !s.text.trim().is_empty());
        if !self.plan.steps.is_empty() {
            self.run_next();
            self.save();
        }
    }

    pub fn retry(&mut self) {
        self.limited = None;
        if let Some(index) = self.plan.position(StepStatus::Waiting) {
            self.start_step(index);
            self.save();
        }
    }

    /// Whether the waiting step stopped at the turn limit and can go on where it stopped.
    pub fn can_continue(&self) -> bool {
        self.phase == Phase::Waiting
            && self.limited.is_some()
            && self.limited == self.plan.position(StepStatus::Waiting)
    }

    pub fn continue_step(&mut self) {
        if !self.can_continue() {
            return;
        }
        let Some(index) = self.limited.take() else {
            return;
        };
        let Some(request) = self.begin_step(index) else {
            return;
        };
        self.transcript
            .push(Entry::Info(format!("Continuing step {}", request.label)));
        if let Some(session) = &self.session {
            session.continue_step(request);
        }
        self.save();
    }

    pub fn skip(&mut self) {
        self.limited = None;
        if let Some(index) = self.plan.position(StepStatus::Waiting) {
            self.plan.steps[index].status = StepStatus::Skipped;
            self.run_next();
            self.save();
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Pauses or resumes the worker; a step in progress finishes its current request first.
    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        if let Some(session) = &self.session {
            session.set_paused(self.paused);
        }
    }

    pub fn stop(&mut self) {
        self.transcript.push(Entry::Info("Stopped".into()));
        self.finish();
    }

    pub fn poll(&mut self) {
        let Some(session) = &self.session else {
            return;
        };
        let (events, alive) = session.drain();
        let milestone = events.iter().any(|e| {
            matches!(
                e,
                AgentEvent::StepFinished { .. }
                    | AgentEvent::Options(_)
                    | AgentEvent::GoalChecked(_)
                    | AgentEvent::Questions(_)
            )
        });
        for event in events {
            self.handle(event);
        }
        if !alive {
            self.on_disconnect();
        } else if milestone {
            self.save();
        }
    }

    /// Writes the run file; failures are shown in the UI instead of interrupting the run.
    fn save(&mut self) {
        let Some(log) = &self.log else {
            return;
        };
        self.log_error = log.save(self).err().map(|e| format!("{e:#}"));
    }

    fn track(&mut self, event: &AgentEvent) {
        let signal = match event {
            AgentEvent::Text(_) => Signal::Text,
            AgentEvent::Thinking(_) => Signal::Thinking,
            AgentEvent::ToolCall { name, arguments } => Signal::ToolCall { name, arguments },
            AgentEvent::ToolResult { name, output } => Signal::ToolResult { name, output },
            AgentEvent::SubAgentReply(text) => Signal::SubAgentReply(text),
            AgentEvent::Error(text) => Signal::Error(text),
            AgentEvent::StepFinished { index, outcome } => {
                self.tracker.finished();
                let (done, _) = outcome.summary();
                let state = if done { "done" } else { "not done" };
                Signal::Note(format!("step {} {state}", index + 1))
            }
            AgentEvent::GoalChecked(verdict) => {
                self.tracker.finished();
                let state = if verdict.reached {
                    "reached"
                } else {
                    "not reached"
                };
                Signal::Note(format!("goal {state}"))
            }
            AgentEvent::Options(options) => {
                self.tracker.finished();
                Signal::Note(format!("{} plan options proposed", options.len()))
            }
            _ => return,
        };
        self.tracker.observe(signal);
    }

    /// The Status tab for this run.
    pub fn show_status(&mut self, ui: &mut egui::Ui) {
        let flags = self.status_flags();
        let usage = self.usage();
        status_view::show(ui, &mut self.tracker, &flags, &usage);
    }

    /// The Status tab's dot: working, and whether an error came since it was last open.
    pub fn status_badge(&self) -> (bool, bool) {
        (self.is_busy(), self.tracker.unseen_error)
    }

    fn status_flags(&self) -> Flags {
        let waiting = match self.phase {
            _ if self.pending.is_some() => Some("your approval"),
            Phase::Asking => Some("your answers"),
            Phase::Choosing => Some("you to pick a plan"),
            Phase::Editing => Some("you to approve the plan"),
            _ => None,
        };
        Flags {
            busy: self.is_busy(),
            paused: self.paused,
            waiting,
            checking: self.checking || self.phase == Phase::Checking,
        }
    }

    fn handle(&mut self, event: AgentEvent) {
        self.track(&event);
        let entry = match event {
            AgentEvent::SubAgentReply(_) => return,
            AgentEvent::Options(options) => {
                self.options = options;
                self.phase = Phase::Choosing;
                return;
            }
            AgentEvent::StepFinished { index, outcome } => return self.finish_step(index, outcome),
            AgentEvent::GoalChecked(verdict) => return self.on_goal_checked(verdict),
            AgentEvent::Questions(questions) => return self.on_questions(questions),
            AgentEvent::Approval(request) => {
                let (name, arguments) = (request.name, request.arguments);
                self.pending = Some(Approval::new(
                    name,
                    arguments,
                    request.risk,
                    request.preview,
                ));
                return;
            }
            AgentEvent::PlanDiscussed { reply, steps } => {
                return self.on_plan_discussed(reply, steps)
            }
            AgentEvent::Conversation(messages) => {
                self.conversation = messages;
                return;
            }
            AgentEvent::Checking(on) => {
                self.checking = on;
                return;
            }
            AgentEvent::Text(text) => return self.append_streamed(text, false),
            AgentEvent::Thinking(text) => return self.append_streamed(text, true),
            AgentEvent::Info(text) => Entry::Info(text),
            AgentEvent::ToolCall { name, arguments } => Entry::ToolCall { name, arguments },
            AgentEvent::ToolResult { name, output } => Entry::ToolResult { name, output },
            AgentEvent::Error(text) => Entry::Error(text),
        };
        self.streaming = None;
        self.transcript.push(entry);
    }

    /// Adds a streamed piece to the reply or thinking being streamed, or starts a new one.
    fn append_streamed(&mut self, text: String, thinking: bool) {
        let continues = self.streaming == Some(thinking);
        match self.transcript.last_mut() {
            Some(Entry::Thinking(current)) if continues && thinking => current.push_str(&text),
            Some(Entry::Assistant(current)) if continues && !thinking => current.push_str(&text),
            _ if thinking => self.transcript.push(Entry::Thinking(text)),
            _ => self.transcript.push(Entry::Assistant(text)),
        }
        self.streaming = Some(thinking);
    }

    fn on_questions(&mut self, questions: Vec<String>) {
        let list: Vec<String> = questions.iter().map(|q| format!("- {q}")).collect();
        self.transcript.push(Entry::Assistant(format!(
            "**Questions before I continue:**\n{}",
            list.join("\n")
        )));
        self.answers = vec![String::new(); questions.len()];
        self.questions = questions;
        if self.phase != Phase::Asking {
            self.asked_during = self.phase;
        }
        self.phase = Phase::Asking;
    }

    /// Sends the answers (or skips the questions) and lets the run go on.
    pub fn answer(&mut self, skip: bool) {
        if self.phase != Phase::Asking {
            return;
        }
        let answers = (!skip).then(|| self.answers.clone());
        let shown = match &answers {
            Some(_) => questions::reply(&self.questions, answers.as_deref()),
            None => "(skipped the questions)".to_string(),
        };
        self.transcript.push(Entry::User {
            goal: shown,
            input: String::new(),
        });
        if let Some(session) = &self.session {
            session.answer(answers);
        }
        self.phase = self.asked_during;
        self.questions.clear();
        self.answers.clear();
        self.save();
    }

    fn finish_step(&mut self, index: usize, outcome: StepOutcome) {
        self.checking = false;
        if index >= self.plan.steps.len() {
            return;
        }
        let label = self.plan.label(index);
        let step = &mut self.plan.steps[index];
        match outcome {
            StepOutcome::Done(summary) => {
                step.status = StepStatus::Done;
                step.note = summary;
                self.run_next();
            }
            StepOutcome::Limited(reason) => {
                self.transcript.push(Entry::Info(format!(
                    "Step {label} {reason}; continue, retry or skip it"
                )));
                step.status = StepStatus::Waiting;
                step.note = reason;
                self.limited = Some(index);
                self.phase = Phase::Waiting;
            }
            StepOutcome::Failed(reason) => {
                self.transcript
                    .push(Entry::Error(format!("Step {label} failed: {reason}")));
                self.on_step_failed(index, reason);
            }
            StepOutcome::Split { reason, substeps } => {
                step.note = reason;
                let count = substeps.len();
                self.plan.insert_substeps(index, substeps);
                self.transcript.push(Entry::Info(format!(
                    "Step {label} split into {count} sub-steps"
                )));
                self.run_next();
            }
        }
    }

    /// Retries automatically while allowed, otherwise pauses on the step.
    fn on_step_failed(&mut self, index: usize, reason: String) {
        let step = &mut self.plan.steps[index];
        if self.auto_retry && step.retries < MAX_AUTO_RETRIES {
            step.retries += 1;
            let attempt = step.retries;
            self.transcript.push(Entry::Info(format!(
                "Retrying automatically ({attempt}/{MAX_AUTO_RETRIES})"
            )));
            return self.start_step(index);
        }
        step.status = StepStatus::Waiting;
        step.note = reason;
        self.phase = Phase::Waiting;
    }

    fn run_next(&mut self) {
        self.plan.close_finished_parents();
        match self.plan.next_pending() {
            Some(index) => self.start_step(index),
            None => self.check_goal(),
        }
    }

    fn check_goal(&mut self) {
        let Some(session) = &self.session else {
            return self.finish();
        };
        session.check_goal(self.plan_overview());
        self.phase = Phase::Checking;
    }

    fn on_goal_checked(&mut self, verdict: GoalVerdict) {
        if verdict.reached {
            self.transcript
                .push(Entry::Info(format!("Goal reached: {}", verdict.reason)));
            return self.finish();
        }
        self.transcript.push(Entry::Error(format!(
            "Goal not reached: {}",
            verdict.reason
        )));
        if verdict.followups.is_empty() {
            return self.finish();
        }
        let count = verdict.followups.len();
        self.plan.add_steps(verdict.followups);
        if self.followup_rounds >= MAX_FOLLOWUP_ROUNDS {
            self.transcript.push(Entry::Info(format!(
                "Added {count} follow-up steps. Review them, then approve to continue"
            )));
            self.phase = Phase::Editing;
            return;
        }
        self.followup_rounds += 1;
        self.transcript
            .push(Entry::Info(format!("Added {count} follow-up steps")));
        self.run_next();
    }

    fn start_step(&mut self, index: usize) {
        let Some(request) = self.begin_step(index) else {
            return self.finish();
        };
        self.transcript.push(Entry::Step {
            label: request.label.clone(),
            text: request.text.clone(),
        });
        if let Some(session) = &self.session {
            session.run_step(request);
        }
    }

    /// Redoes the last step's final reply, keeping its tool calls (only the step that ran
    /// last, while this app session knows which one that was).
    pub fn retry_reply(&mut self, index: usize, settings: &Settings, ctx: &egui::Context) {
        if !self.can_retry_steps() || self.last_step != Some(index) {
            return;
        }
        self.ensure_session(settings, ctx);
        let Some(request) = self.begin_step(index) else {
            return;
        };
        self.transcript
            .push(Entry::Info("Retrying the step's last reply".into()));
        if let Some(session) = &self.session {
            session.retry_reply(request);
        }
        self.save();
    }

    /// Marks the step in progress and builds its request; `None` without a session.
    fn begin_step(&mut self, index: usize) -> Option<StepRequest> {
        self.session.as_ref()?;
        let step = &mut self.plan.steps[index];
        step.status = StepStatus::InProgress;
        step.note.clear();
        step.editing = false;
        let step = &self.plan.steps[index];
        let request = StepRequest {
            index,
            label: self.plan.label(index),
            text: step.text.clone(),
            overview: self.plan_overview(),
            allow_substeps: !step.substep,
        };
        self.last_step = Some(index);
        self.phase = Phase::Running;
        Some(request)
    }

    fn on_disconnect(&mut self) {
        if self.is_busy() {
            self.transcript
                .push(Entry::Error("The agent stopped unexpectedly".into()));
        }
        self.finish();
    }

    fn finish(&mut self) {
        self.plan.settle();
        self.checking = false;
        self.paused = false;
        self.session = None;
        self.pending = None;
        self.phase = Phase::Finished;
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::PlanOption;

    #[test]
    fn questions_pause_the_run_until_answered() {
        let mut run = Run {
            phase: Phase::Running,
            ..Run::default()
        };
        run.handle(AgentEvent::Questions(vec!["Which site?".into()]));
        assert!(run.phase == Phase::Asking);
        assert!(run.is_busy() && !run.accepts_goal());
        run.answers[0] = "example.com".into();
        run.answer(false);
        assert!(run.phase == Phase::Running);
        assert!(run.questions.is_empty());
        let Some(Entry::User { goal, .. }) = run.transcript.last() else {
            panic!("expected the answers in the transcript");
        };
        assert!(goal.contains("A: example.com"));
    }

    #[test]
    fn a_step_at_the_turn_limit_waits_and_can_continue() {
        let mut run = Run {
            phase: Phase::Running,
            auto_retry: true,
            plan: Plan::from_option(&PlanOption {
                title: "t".into(),
                description: String::new(),
                steps: vec!["one".into()],
            }),
            ..Run::default()
        };
        run.plan.steps[0].status = StepStatus::InProgress;
        run.finish_step(0, StepOutcome::Limited("stopped at the limit".into()));
        assert!(run.phase == Phase::Waiting, "no automatic retry");
        assert!(run.plan.steps[0].status == StepStatus::Waiting);
        assert!(run.can_continue());
        run.skip();
        assert!(!run.can_continue());
    }

    #[test]
    fn streamed_pieces_join_until_another_event() {
        let mut run = Run::default();
        run.handle(AgentEvent::Thinking("hm".into()));
        run.handle(AgentEvent::Text("Hel".into()));
        run.handle(AgentEvent::Text("lo".into()));
        run.handle(AgentEvent::Info("note".into()));
        run.handle(AgentEvent::Text("again".into()));
        let texts: Vec<&str> = run
            .transcript
            .iter()
            .map(|entry| match entry {
                Entry::Thinking(t) | Entry::Assistant(t) | Entry::Info(t) => t.as_str(),
                _ => "",
            })
            .collect();
        assert_eq!(texts, ["hm", "Hello", "note", "again"]);
    }

    #[test]
    fn a_plan_discussion_answers_or_replaces_the_plan() {
        let option = PlanOption {
            title: "t".into(),
            description: String::new(),
            steps: vec!["one".into()],
        };
        let mut run = Run {
            plan: Plan::from_option(&option),
            phase: Phase::Planning,
            discussed_during: Phase::Editing,
            ..Run::default()
        };
        run.handle(AgentEvent::PlanDiscussed {
            reply: "Step 1 covers it.".into(),
            steps: Vec::new(),
        });
        assert!(run.phase == Phase::Editing);
        assert_eq!(run.plan.steps[0].text, "one");
        run.discussed_during = Phase::Choosing;
        run.handle(AgentEvent::PlanDiscussed {
            reply: "Revised.".into(),
            steps: vec!["a".into(), "b".into()],
        });
        assert!(run.phase == Phase::Editing);
        assert_eq!(run.plan.steps.len(), 2);
        assert!(matches!(&run.transcript[0], Entry::Assistant(t) if t == "Step 1 covers it."));
    }

    #[test]
    fn the_title_and_description_go_with_every_step_and_survive_a_revision() {
        let option = PlanOption {
            title: "Scrape".into(),
            description: "Use the API, not HTML.".into(),
            steps: vec!["fetch".into()],
        };
        let mut run = Run {
            options: vec![option],
            ..Run::default()
        };
        run.choose(0);
        run.plan_title = "Scrape v2".into();
        let overview = run.plan_overview();
        assert!(overview.starts_with("Title: Scrape v2\nDescription: Use the API, not HTML.\n1. "));
        run.discussed_during = Phase::Editing;
        run.handle(AgentEvent::PlanDiscussed {
            reply: String::new(),
            steps: vec!["fetch all".into()],
        });
        assert_eq!(run.plan_title, "Scrape v2");
        assert_eq!(run.plan_description, "Use the API, not HTML.");
    }

    fn paused_run() -> Run {
        let option = PlanOption {
            title: "t".into(),
            description: String::new(),
            steps: vec!["one".into(), "two".into()],
        };
        let mut run = Run {
            plan: Plan::from_option(&option),
            phase: Phase::Waiting,
            ..Default::default()
        };
        run.plan.steps[0].status = StepStatus::Waiting;
        run
    }

    fn verdict(reached: bool, followups: &[&str]) -> GoalVerdict {
        GoalVerdict {
            reached,
            reason: "r".into(),
            followups: followups.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn reached_goal_finishes_the_run() {
        let mut run = paused_run();
        run.on_goal_checked(verdict(true, &[]));
        assert!(run.phase == Phase::Finished);
    }

    #[test]
    fn followups_pause_for_approval_after_the_round_limit() {
        let mut run = paused_run();
        run.followup_rounds = MAX_FOLLOWUP_ROUNDS;
        run.on_goal_checked(verdict(false, &["more"]));
        assert!(run.phase == Phase::Editing);
        let last = run.plan.steps.last().unwrap();
        assert!(last.text == "more" && last.status == StepStatus::Pending && !last.substep);
    }

    fn running_run(auto_retry: bool) -> Run {
        let mut run = paused_run();
        run.auto_retry = auto_retry;
        run.phase = Phase::Running;
        run.plan.steps[0].status = StepStatus::InProgress;
        run
    }

    #[test]
    fn auto_retry_pauses_after_the_retry_limit() {
        let mut run = running_run(true);
        run.plan.steps[0].retries = MAX_AUTO_RETRIES;
        run.finish_step(0, StepOutcome::Failed("boom".into()));
        assert!(run.plan.steps[0].status == StepStatus::Waiting);
        assert!(run.phase == Phase::Waiting);
    }

    #[test]
    fn auto_retry_counts_attempts_while_under_the_limit() {
        let mut run = running_run(true);
        run.finish_step(0, StepOutcome::Failed("boom".into()));
        assert_eq!(run.plan.steps[0].retries, 1);
        assert!(run.plan.steps[0].status != StepStatus::Waiting);
    }

    #[test]
    fn without_auto_retry_a_failure_pauses_immediately() {
        let mut run = running_run(false);
        run.finish_step(0, StepOutcome::Failed("boom".into()));
        assert!(run.phase == Phase::Waiting);
        assert_eq!(run.plan.steps[0].retries, 0);
    }

    #[test]
    fn stopping_a_paused_run_no_longer_shows_the_step_as_waiting() {
        let mut run = paused_run();
        run.stop();
        assert!(run.plan.steps[0].status == StepStatus::Failed);
        assert!(run.phase == Phase::Finished);
    }
}
