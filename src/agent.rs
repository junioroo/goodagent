use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use eframe::egui;
use serde_json::Value;

use crate::agent_code::{AgentCode, ChangeRequest};
use crate::autocompact::{self, Gauge};
use crate::code::{self, Approvals, CodeFlags};
use crate::compact;
use crate::config::Settings;
use crate::done_check;
use crate::goal_check::{self, GoalVerdict};
use crate::history;
use crate::learn;
use crate::llm::{self, LlmClient, Message, ServerError, StreamDelta, ToolCall};
use crate::memory::{self, Source};
use crate::pause::Pause;
use crate::pinned;
use crate::plan::{self, PlanOption, PlannerReply};
use crate::prompts;
use crate::questions::{self, ASK_USER};
use crate::recovery::{self, Decision, Recovery};
use crate::review;
use crate::subagent;
use crate::tool_choice::ToolMode;
use crate::tools::Toolbox;
use crate::unfinished;
use crate::usage::{CheckKind, Meter, Usage};

pub enum AgentEvent {
    Info(String),
    /// A reply a sub-agent wrote between its tool calls.
    SubAgentReply(String),
    /// A streamed piece of a step's reply.
    Text(String),
    Thinking(String),
    ToolCall {
        name: String,
        arguments: String,
    },
    ToolResult {
        name: String,
        output: String,
    },
    Error(String),
    /// The finish check started (true) or ended (false).
    Checking(bool),
    Options(Vec<PlanOption>),
    StepFinished {
        index: usize,
        outcome: StepOutcome,
    },
    GoalChecked(GoalVerdict),
    /// The planner's answer about the plan under review; `steps` is empty when it stays.
    PlanDiscussed {
        reply: String,
        steps: Vec<String>,
    },
    /// A file change or command to approve; the worker waits for `Session::approve`.
    Approval(ChangeRequest),
    /// The planner or a step asks the user; the worker waits for `Session::answer`.
    Questions(Vec<String>),
    /// The model conversation so far, sent after each step so it can be saved and resumed.
    Conversation(Vec<Message>),
}

pub enum StepOutcome {
    Done(String),
    Failed(String),
    /// The step stopped at the tool turn limit; it can be continued where it stopped.
    Limited(String),
    /// The reviewer wants the step broken into smaller sub-steps.
    Split {
        reason: String,
        substeps: Vec<String>,
    },
}

impl StepOutcome {
    /// Whether the step counts as done, and a short description, for the checks list.
    pub fn summary(&self) -> (bool, String) {
        match self {
            Self::Done(reason) => (true, format!("done: {reason}")),
            Self::Failed(reason) => (false, format!("failed: {reason}")),
            Self::Limited(reason) => (false, reason.clone()),
            Self::Split { reason, substeps } => (
                false,
                format!("split into {} sub-steps: {reason}", substeps.len()),
            ),
        }
    }
}

pub struct StepRequest {
    pub index: usize,
    /// Display number such as `3` or `3.1`.
    pub label: String,
    pub text: String,
    pub overview: String,
    pub allow_substeps: bool,
}

pub struct Task {
    pub goal: String,
    pub input: String,
}

enum Command {
    Propose,
    RunStep(StepRequest),
    /// Check the whole goal against this plan overview (with step results).
    CheckGoal(String),
    /// Redo the last step's final reply, keeping its tool calls.
    RetryReply(StepRequest),
    /// Let the step that stopped at the turn limit keep going.
    ContinueStep(StepRequest),
    /// A question or change request about the plan under review.
    Discuss {
        plan: String,
        message: String,
    },
}

/// A background worker for one goal: it keeps the MCP servers and the conversation alive while
/// the UI decides what to run next. Dropping the session stops the worker.
pub struct Session {
    commands: Sender<Command>,
    /// The user's answers to the latest questions; `None` means skipped.
    answers: Sender<Option<Vec<String>>>,
    /// The user's answer to the latest change request: true approves.
    verdicts: Sender<bool>,
    /// The approvals setting, shared with the worker so a change applies right away.
    flags: CodeFlags,
    events: Receiver<AgentEvent>,
    cancel: Arc<AtomicBool>,
    pause: Pause,
    meter: Meter,
}

/// Where a run works: the folder its code tools use, and the project whose memory it uses.
pub struct Place {
    pub folder: PathBuf,
    /// The project folder as memory names it; None outside a project.
    pub project: Option<String>,
}

impl Session {
    pub fn start(settings: Settings, task: Task, place: Place, ctx: egui::Context) -> Self {
        Self::spawn(settings, task, None, place, ctx)
    }

    /// Continues a saved run with its earlier conversation instead of planning again.
    pub fn resume(
        settings: Settings,
        task: Task,
        conversation: Vec<Message>,
        place: Place,
        ctx: egui::Context,
    ) -> Self {
        Self::spawn(settings, task, Some(conversation), place, ctx)
    }

    fn spawn(
        settings: Settings,
        task: Task,
        history: Option<Vec<Message>>,
        place: Place,
        ctx: egui::Context,
    ) -> Self {
        let (command_tx, command_rx) = mpsc::channel();
        let (answer_tx, answer_rx) = mpsc::channel();
        let (verdict_tx, verdict_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flags = CodeFlags::default();
        flags.set_approvals(settings.code_approvals());
        let meter = Meter::default();
        let pause = Pause::default();
        let inbox = Inbox {
            commands: command_rx,
            answers: answer_rx,
            cancel: cancel.clone(),
            pause: pause.clone(),
            code: AgentCode::new(place.folder, flags.clone(), verdict_rx),
            project: place.project,
            meter: meter.clone(),
        };
        let out = Emitter { tx: event_tx, ctx };
        thread::spawn(move || worker(settings, task, history, inbox, out));
        Self {
            commands: command_tx,
            answers: answer_tx,
            verdicts: verdict_tx,
            flags,
            events: event_rx,
            cancel,
            pause,
            meter,
        }
    }

    /// The size of the step conversation at its latest request, in tokens.
    pub fn context_tokens(&self) -> usize {
        self.meter.tokens()
    }

    /// Context size, breakdown and compactions at the latest request.
    pub fn usage(&self) -> Usage {
        self.meter.usage()
    }

    /// Answers the pending `AgentEvent::Approval`.
    pub fn approve(&self, approved: bool) {
        let _ = self.verdicts.send(approved);
    }

    pub fn set_approvals(&self, approvals: Approvals) {
        self.flags.set_approvals(approvals);
    }

    pub fn propose(&self) {
        let _ = self.commands.send(Command::Propose);
    }

    pub fn run_step(&self, request: StepRequest) {
        let _ = self.commands.send(Command::RunStep(request));
    }

    pub fn retry_reply(&self, request: StepRequest) {
        let _ = self.commands.send(Command::RetryReply(request));
    }

    pub fn continue_step(&self, request: StepRequest) {
        let _ = self.commands.send(Command::ContinueStep(request));
    }

    pub fn check_goal(&self, overview: String) {
        let _ = self.commands.send(Command::CheckGoal(overview));
    }

    pub fn answer(&self, answers: Option<Vec<String>>) {
        let _ = self.answers.send(answers);
    }

    /// Asks the planner about `plan` (the options or the plan being edited).
    pub fn discuss(&self, plan: String, message: String) {
        let _ = self.commands.send(Command::Discuss { plan, message });
    }

    /// Holds the run before its next request or tool call until resumed.
    pub fn set_paused(&self, paused: bool) {
        self.pause.set(paused);
    }

    /// Returns the pending events and whether the worker is still alive.
    pub fn drain(&self) -> (Vec<AgentEvent>, bool) {
        let mut events = Vec::new();
        loop {
            match self.events.try_recv() {
                Ok(event) => events.push(event),
                Err(TryRecvError::Empty) => return (events, true),
                Err(TryRecvError::Disconnected) => return (events, false),
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Sends events to the UI and wakes it up to redraw.
struct Emitter {
    tx: Sender<AgentEvent>,
    ctx: egui::Context,
}

impl Emitter {
    fn emit(&self, event: AgentEvent) {
        let _ = self.tx.send(event);
        self.ctx.request_repaint();
    }
}

/// What the worker receives from the session.
struct Inbox {
    commands: Receiver<Command>,
    answers: Receiver<Option<Vec<String>>>,
    cancel: Arc<AtomicBool>,
    pause: Pause,
    code: AgentCode,
    meter: Meter,
    /// The project whose memory the run uses.
    project: Option<String>,
}

fn worker(
    settings: Settings,
    task: Task,
    history: Option<Vec<Message>>,
    inbox: Inbox,
    out: Emitter,
) {
    let Inbox {
        commands,
        answers,
        cancel,
        pause,
        code,
        meter,
        project,
    } = inbox;
    let llm = match LlmClient::new(settings.provider()) {
        Ok(llm) => llm,
        Err(err) => return out.emit(AgentEvent::Error(format!("{err:#}"))),
    };
    let mut toolbox = Toolbox::connect(&settings, |e| out.emit(AgentEvent::Error(e)));
    toolbox.set_project(project.clone());
    out.emit(AgentEvent::Info(format!(
        "{} tools available",
        toolbox.count()
    )));
    let resuming = history.is_some();
    let system_prompt = format!(
        "{}\n\n{}\n\n{}",
        settings.system_prompt,
        prompts::USE_PYTHON,
        code.note()
    );
    let system = Message::system(&memory::with_learnings(&system_prompt, project.as_deref()));
    let mut messages = history
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| vec![system.clone(), prompts::task_message(&task)]);
    if messages[0].role == "system" {
        messages[0] = system;
    }
    let mut agent = Agent {
        settings,
        task,
        llm,
        toolbox,
        messages,
        cancel,
        pause,
        answers,
        code,
        asked_planner: false,
        plan: None,
        archive: Vec::new(),
        project,
        gauge: Gauge::default(),
        meter,
        out,
    };
    if !resuming {
        agent.propose();
    }
    for command in commands.iter() {
        if agent.cancelled() {
            break;
        }
        match command {
            Command::Propose => agent.propose(),
            Command::RunStep(request) => agent.run_step(&request),
            Command::RetryReply(request) => agent.retry_reply(&request),
            Command::ContinueStep(request) => agent.continue_step(&request),
            Command::CheckGoal(overview) => agent.check_goal(&overview),
            Command::Discuss { plan, message } => agent.discuss(&plan, &message),
        }
    }
}

/// Messages at the start of every conversation (system prompt and task) that compaction keeps.
const BASE_MESSAGES: usize = 2;
const RETRY_DELAY: Duration = Duration::from_secs(2);

/// What autocompact summarizes: the earlier steps' messages, or else the older part of the
/// current step (its request stays). `start` is the current step's first message.
fn compact_range(messages: &[Message], start: usize) -> Option<(usize, usize)> {
    if start > BASE_MESSAGES + 1 {
        return Some((BASE_MESSAGES, start));
    }
    autocompact::cut(messages, start + 1).map(|cut| (start + 1, cut))
}

/// Bookkeeping for one step while working through server errors.
struct StepState {
    /// Index of the step's first message in the conversation.
    start: usize,
    attempts: usize,
    compactions: usize,
    /// Autocompact failed during this step; it is not tried again.
    compact_failed: bool,
}

struct Agent {
    settings: Settings,
    task: Task,
    llm: LlmClient,
    toolbox: Toolbox,
    messages: Vec<Message>,
    cancel: Arc<AtomicBool>,
    pause: Pause,
    answers: Receiver<Option<Vec<String>>>,
    /// File and command tools in the run's folder.
    code: AgentCode,
    /// The planner may ask questions once per goal.
    asked_planner: bool,
    /// The project whose memory the run uses; reviewer learnings stay global.
    project: Option<String>,
    /// The plan overview of the step being worked on, sent in every request.
    plan: Option<String>,
    /// Messages summaries replaced, for the history tools.
    archive: Vec<Message>,
    gauge: Gauge,
    meter: Meter,
    out: Emitter,
}

const ANSWER_POLL: Duration = Duration::from_millis(200);

impl Agent {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Drafts plan options; the first time, the planner may ask questions first.
    fn propose(&mut self) {
        let allow_questions = !self.asked_planner;
        let reply = match self.plan_reply(allow_questions) {
            Ok(PlannerReply::Questions(questions)) => {
                self.asked_planner = true;
                let Some(answer) = self.ask(&questions) else {
                    return;
                };
                self.add_to_task(&answer);
                self.plan_reply(false)
            }
            other => other,
        };
        let options = match reply {
            Ok(PlannerReply::Options(options)) => options,
            Ok(PlannerReply::Questions(_)) => Vec::new(),
            Err(err) => {
                self.out
                    .emit(AgentEvent::Error(format!("Planning failed: {err:#}")));
                Vec::new()
            }
        };
        self.out.emit(AgentEvent::Options(options));
    }

    /// The MCP tools plus the built-in code tools, for the planner.
    fn tools_description(&self) -> String {
        format!("{}\n{}", self.toolbox.describe(), self.code.note())
            .trim()
            .to_string()
    }

    fn plan_reply(&self, allow_questions: bool) -> Result<PlannerReply> {
        let messages = prompts::planner_messages(
            &self.task,
            &self.tools_description(),
            &memory::load().prompt_section(self.project.as_deref()),
            self.settings.plan_options,
            allow_questions,
        );
        let schema = plan::options_schema(allow_questions);
        self.structured(&messages, "plan_options", &schema)
            .and_then(|reply| plan::parse_reply(&reply.content, allow_questions))
    }

    /// Answers the user about the plan under review; a failure keeps the plan as it is.
    fn discuss(&self, plan: &str, message: &str) {
        let messages =
            prompts::discussion_messages(&self.task, &self.tools_description(), plan, message);
        let schema = plan::discussion_schema();
        let event = match self
            .structured(&messages, "plan_discussion", &schema)
            .and_then(|reply| plan::parse_discussion(&reply.content))
        {
            Ok(discussion) => AgentEvent::PlanDiscussed {
                reply: discussion.reply,
                steps: discussion.steps,
            },
            Err(err) => {
                self.out
                    .emit(AgentEvent::Error(format!("The planner failed: {err:#}")));
                AgentEvent::PlanDiscussed {
                    reply: String::new(),
                    steps: Vec::new(),
                }
            }
        };
        self.out.emit(event);
    }

    /// Adds the user's answers to the task, for the planner and the conversation.
    fn add_to_task(&mut self, answer: &str) {
        self.task.input = format!("{}\n\n{answer}", self.task.input)
            .trim()
            .to_string();
        if self.messages.get(1).is_some_and(|m| m.role == "user") {
            self.messages[1] = prompts::task_message(&self.task);
        }
    }

    /// Shows questions to the user and waits; `None` when the run was stopped meanwhile.
    fn ask(&self, questions: &[String]) -> Option<String> {
        self.out.emit(AgentEvent::Questions(questions.to_vec()));
        loop {
            match self.answers.recv_timeout(ANSWER_POLL) {
                Ok(answers) => return Some(questions::reply(questions, answers.as_deref())),
                Err(RecvTimeoutError::Timeout) if !self.cancelled() => {}
                Err(_) => return None,
            }
        }
    }

    /// Runs a file or command tool; changes the approvals setting doesn't cover ask first.
    fn code_tool(&mut self, name: &str, raw: &str) -> String {
        let Self {
            code, cancel, out, ..
        } = self;
        code.call(name, raw, cancel, |request| {
            out.emit(AgentEvent::Approval(request))
        })
    }

    /// Runs an `ask_user` call from a step.
    fn ask_tool(&self, raw: &str) -> String {
        let asked = crate::tools::parse_arguments(raw).and_then(|args| questions::parse(&args));
        match asked {
            Ok(questions) => self
                .ask(&questions)
                .unwrap_or_else(|| "Stopped by the user.".into()),
            Err(err) => format!("Error: {err:#}"),
        }
    }

    /// A JSON reply constrained to `schema` when forced JSON is on, a plain one otherwise.
    fn structured(&self, messages: &[Message], name: &str, schema: &Value) -> Result<Message> {
        if self.settings.force_json_plans {
            self.llm.chat_structured(messages, name, schema)
        } else {
            self.llm.chat(messages, &[])
        }
    }

    fn run_step(&mut self, request: &StepRequest) {
        let start = self.messages.len();
        let prompt = prompts::step_request(&request.overview, &request.label, &request.text);
        self.messages.push(Message::user(&prompt));
        self.finish_step(request, start);
    }

    /// Lets the model keep working on the step from where it stopped.
    fn continue_step(&mut self, request: &StepRequest) {
        match prompts::last_step_request(&self.messages) {
            Some(start) => self.finish_step(request, start),
            None => self.run_step(request),
        }
    }

    /// Redoes only the last step's final reply; its tool calls and results are kept.
    fn retry_reply(&mut self, request: &StepRequest) {
        let found = prompts::last_step_request(&self.messages)
            .zip(prompts::last_reply_start(&self.messages));
        let Some((start, cut)) = found else {
            return self.run_step(request);
        };
        self.messages.truncate(cut);
        self.finish_step(request, start);
    }

    /// Works on the step from `start` on, reviews it and reports the outcome.
    fn finish_step(&mut self, request: &StepRequest, start: usize) {
        self.plan = Some(request.overview.clone());
        let mut state = StepState {
            start,
            attempts: 0,
            compactions: 0,
            compact_failed: false,
        };
        let outcome = match self.work_on_step(request, &mut state) {
            Ok(None) => self.review(request, state.start),
            Ok(Some(outcome)) => outcome,
            Err(err) => StepOutcome::Failed(format!("{err:#}")),
        };
        if !self.cancelled() {
            self.share_conversation();
            let index = request.index;
            self.out.emit(AgentEvent::StepFinished { index, outcome });
        }
    }

    fn share_conversation(&self) {
        self.out
            .emit(AgentEvent::Conversation(self.messages.clone()));
    }

    /// Asks whether the whole goal was reached, given the step results and the last reply.
    fn check_goal(&self, overview: &str) {
        self.out.emit(AgentEvent::Info(
            "Checking whether the goal was reached".into(),
        ));
        let last_reply = self
            .messages
            .iter()
            .rev()
            .find(|m| m.role == "assistant" && !m.content.trim().is_empty())
            .map_or("", |m| m.content.as_str());
        let messages = goal_check::messages(&self.task, overview, last_reply);
        self.meter.check_started(CheckKind::GoalCheck);
        let verdict = self
            .structured(&messages, "goal_check", &goal_check::schema())
            .and_then(|reply| goal_check::parse(&reply.content))
            .unwrap_or_else(|err| GoalVerdict {
                reached: false,
                reason: format!("goal check failed: {err:#}"),
                followups: Vec::new(),
            });
        let reached = verdict.reached;
        self.meter
            .check_finished(CheckKind::GoalCheck, reached, verdict.reason.clone());
        if !self.cancelled() {
            self.share_conversation();
            self.out.emit(AgentEvent::GoalChecked(verdict));
        }
    }

    /// Asks a separate reviewer call whether the step's work achieved it.
    fn review(&self, request: &StepRequest, start: usize) -> StepOutcome {
        self.out.emit(AgentEvent::Info(format!(
            "Reviewing step {}",
            request.label
        )));
        let transcript = review::transcript(&self.messages[start..]);
        let messages = review::messages(
            &self.task,
            request,
            &transcript,
            &learn::known(self.project.as_deref()),
        );
        self.meter.check_started(CheckKind::StepReview);
        let result = self
            .structured(&messages, "step_review", &review::schema())
            .and_then(|reply| review::parse(&reply.content, request.allow_substeps));
        let outcome = match result {
            Ok(result) => {
                self.save_learnings(&result.learnings);
                result.outcome
            }
            Err(err) => StepOutcome::Failed(format!("review failed: {err:#}")),
        };
        let (passed, detail) = outcome.summary();
        let detail = format!("step {}: {detail}", request.label);
        self.meter
            .check_finished(CheckKind::StepReview, passed, detail);
        outcome
    }

    fn save_learnings(&self, learnings: &[String]) {
        for text in learnings {
            match memory::remember(text, Source::Review, None) {
                Ok(true) => self.out.emit(AgentEvent::Info(format!("Learned: {text}"))),
                Ok(false) => {}
                Err(err) => self.out.emit(AgentEvent::Error(format!(
                    "Saving a learning failed: {err:#}"
                ))),
            }
        }
    }

    /// Runs the tool loop. `Some(outcome)` means error recovery already decided the step.
    fn work_on_step(
        &mut self,
        request: &StepRequest,
        state: &mut StepState,
    ) -> Result<Option<StepOutcome>> {
        let mut specs = self.toolbox.specs.clone();
        specs.push(questions::spec());
        specs.extend(code::tool_specs());
        specs.extend(history::specs());
        specs.push(subagent::spec());
        let specs = self.settings.tools.apply(ToolMode::Agent, specs);
        self.meter.set_tools(specs.len());
        let mut turns = 0;
        let mut nudges = 0;
        let mut rounds = 0;
        while self.settings.allows_turn(turns) {
            self.pause.wait(&self.cancel);
            if self.cancelled() {
                bail!("stopped");
            }
            self.autocompact(state);
            self.update_meter();
            let mut reply = match self.stream(&specs) {
                Ok(reply) => reply,
                Err(err) => match self.recover(err, request, state)? {
                    Some(outcome) => return Ok(Some(outcome)),
                    None => continue,
                },
            };
            turns += 1;
            llm::ensure_call_ids(&mut reply.tool_calls, self.messages.len());
            self.gauge
                .record(self.llm.last_tokens(), self.messages.len() + 1);
            let calls = reply.tool_calls.clone();
            let stopped_early = calls.is_empty() && unfinished::stopped_early(&reply.content);
            let check = done_check::needs_check(&reply.content);
            self.messages.push(reply);
            self.update_meter();
            if self.cancelled() {
                bail!("stopped");
            }
            if stopped_early && nudges < unfinished::MAX_NUDGES {
                nudges += 1;
                self.out.emit(AgentEvent::Info(unfinished::NOTICE.into()));
                self.messages.push(Message::user(unfinished::NUDGE));
                continue;
            }
            if calls.is_empty() {
                if check && self.send_back(request, state.start, &mut rounds) {
                    continue;
                }
                return Ok(None);
            }
            for call in &calls {
                self.pause.wait(&self.cancel);
                let result = self.execute(call);
                self.messages.push(result);
            }
        }
        Ok(Some(StepOutcome::Limited(format!(
            "stopped at the limit of {} tool turns",
            self.settings.max_turns_per_step
        ))))
    }

    /// When the step isn't finished yet, tells the model what is missing; returns whether it
    /// was sent back to work. `start` is the step's first message.
    fn send_back(&mut self, request: &StepRequest, start: usize, rounds: &mut usize) -> bool {
        if *rounds >= done_check::MAX_ROUNDS || self.cancelled() {
            return false;
        }
        let step = format!("Step {} of a plan: {}", request.label, request.text);
        let work = self.messages.get(start..).unwrap_or_default();
        let transcript = review::transcript(work);
        let force_json = self.settings.force_json_plans;
        self.out.emit(AgentEvent::Checking(true));
        self.meter.check_started(CheckKind::Finish);
        let verdict = done_check::check(&self.llm, force_json, &step, &transcript);
        self.out.emit(AgentEvent::Checking(false));
        let summary = format!("step {}: {}", request.label, done_check::summary(&verdict));
        self.meter
            .check_finished(CheckKind::Finish, done_check::passed(&verdict), summary);
        match verdict {
            Ok(verdict) if !verdict.done => {
                *rounds += 1;
                let notice = done_check::notice(&verdict.missing, *rounds);
                self.out.emit(AgentEvent::Info(notice));
                let nudge = done_check::nudge(&verdict.missing);
                self.messages.push(Message::user(&nudge));
                true
            }
            Ok(_) => false,
            Err(err) => {
                let error = format!("Checking whether the step finished failed: {err:#}");
                self.out.emit(AgentEvent::Error(error));
                false
            }
        }
    }

    fn update_meter(&self) {
        let tokens = self.gauge.estimate(&self.messages);
        self.meter.set(tokens, &self.request());
    }

    /// The conversation as sent: with the run's plan and step status in the system prompt.
    fn request(&self) -> Vec<Message> {
        let plan = self.plan.as_ref().map(|overview| {
            format!(
                "The run's plan and where it stands:
{overview}"
            )
        });
        pinned::apply(&self.messages, &Vec::from_iter(plan))
    }

    /// Streams the next reply to the UI; stopping the run keeps what came so far.
    fn stream(&self, specs: &[Value]) -> Result<Message> {
        self.meter.request_sent();
        self.llm.chat_stream(&self.request(), specs, |delta| {
            self.out.emit(match delta {
                StreamDelta::Text(text) => AgentEvent::Text(text),
                StreamDelta::Thinking(text) => AgentEvent::Thinking(text),
            });
            !self.cancelled()
        })
    }

    /// Summarizes older messages when the conversation nears the context size.
    fn autocompact(&mut self, state: &mut StepState) {
        let Some(limit) = autocompact::limit().filter(|_| !state.compact_failed) else {
            return;
        };
        let tokens = self.gauge.estimate(&self.messages);
        let Some((from, to)) =
            compact_range(&self.messages, state.start).filter(|_| tokens >= limit)
        else {
            return;
        };
        let keep = (Some(self.code.folder()), &mut self.archive);
        let note = match autocompact::compact(&self.llm, &mut self.messages, from..to, keep) {
            Ok(_) => {
                if to <= state.start {
                    state.start = from + 1;
                }
                self.meter.compacted(tokens);
                self.gauge = Gauge::default();
                autocompact::notice(tokens)
            }
            Err(err) => {
                state.compact_failed = true;
                format!("Autocompact failed: {err:#}")
            }
        };
        self.out.emit(AgentEvent::Info(note));
    }

    /// Lets the model choose how to handle an LLM server error.
    /// `Ok(None)` means the request should be sent again.
    fn recover(
        &mut self,
        err: anyhow::Error,
        request: &StepRequest,
        state: &mut StepState,
    ) -> Result<Option<StepOutcome>> {
        let Some(error) = err.downcast_ref::<ServerError>() else {
            return Err(err);
        };
        if state.attempts >= recovery::MAX_ATTEMPTS {
            bail!(
                "{error} (gave up after {} recovery attempts)",
                state.attempts
            );
        }
        state.attempts += 1;
        let decision = self
            .decide(error, request, state)
            .with_context(|| format!("{error}; choosing a recovery failed"))?;
        self.out.emit(AgentEvent::Info(format!(
            "Server error {}: AI chose {} ({})",
            error.status,
            decision.recovery.name(),
            decision.reason
        )));
        Ok(self.apply_recovery(decision, error.status, state))
    }

    fn apply_recovery(
        &mut self,
        decision: Decision,
        status: u16,
        state: &mut StepState,
    ) -> Option<StepOutcome> {
        match decision.recovery {
            Recovery::Retry => {
                thread::sleep(RETRY_DELAY * state.attempts as u32);
                None
            }
            Recovery::Compact => {
                state.compactions += 1;
                self.gauge = Gauge::default();
                state.start = compact::compact(
                    &mut self.messages,
                    BASE_MESSAGES,
                    state.start,
                    state.compactions,
                );
                None
            }
            Recovery::Split(substeps) => Some(StepOutcome::Split {
                reason: decision.reason,
                substeps,
            }),
            Recovery::Fail => Some(StepOutcome::Failed(format!(
                "server error {status}: {}",
                decision.reason
            ))),
        }
    }

    fn decide(
        &self,
        error: &ServerError,
        request: &StepRequest,
        state: &StepState,
    ) -> Result<Decision> {
        let situation = recovery::Situation {
            error,
            work: format!("Step {}: {}", request.label, request.text),
            allow_split: request.allow_substeps,
            messages: self.messages.len(),
            characters: compact::size(&self.messages),
            compactions: state.compactions,
            attempt: state.attempts,
        };
        recovery::decide(&self.llm, self.settings.force_json_plans, &situation)
    }

    fn execute(&mut self, call: &ToolCall) -> Message {
        self.execute_as(call, "")
    }

    /// Runs a call; `prefix` marks a sub-agent's calls in the transcript.
    fn execute_as(&mut self, call: &ToolCall, prefix: &str) -> Message {
        let name = call.function.name.clone();
        let arguments = &call.function.arguments;
        self.out.emit(AgentEvent::ToolCall {
            name: format!("{prefix}{name}"),
            arguments: arguments.clone(),
        });
        let output = match name.as_str() {
            ASK_USER => self.ask_tool(arguments),
            subagent::TASK => self.delegate(arguments),
            _ if code::is_tool(&name) => self.code_tool(&name, arguments),
            _ if history::handles(&name) => history::call(&self.archive, &name, arguments)
                .unwrap_or_else(|err| format!("Error: {err:#}")),
            _ => self
                .toolbox
                .call(&name, arguments)
                .unwrap_or_else(|err| format!("Error: {err:#}")),
        };
        self.out.emit(AgentEvent::ToolResult {
            name: format!("{prefix}{name}"),
            output: output.clone(),
        });
        Message::tool(&call.id, output)
    }

    /// Runs a `task` call in a sub-agent with the step's system prompt and tools.
    fn delegate(&mut self, raw: &str) -> String {
        let prompt = crate::tools::parse_arguments(raw)
            .map(|args| args["prompt"].as_str().unwrap_or_default().to_string());
        let prompt = match prompt {
            Ok(prompt) => prompt,
            Err(err) => return format!("Error: {err:#}"),
        };
        let system = self.messages[0].content.clone();
        let mut specs = self.toolbox.specs.clone();
        specs.extend(code::tool_specs());
        specs.extend(history::specs());
        let specs = self.settings.tools.apply(ToolMode::Agent, specs);
        subagent::run(self, &system, &prompt, &subagent::tools_for(&specs))
            .unwrap_or_else(|err| format!("Error: {err:#}"))
    }
}

impl subagent::Worker for Agent {
    fn ask(&mut self, messages: &[Message], specs: &[Value]) -> Result<Message> {
        self.llm.chat(messages, specs)
    }

    fn run_tool(&mut self, call: &ToolCall) -> Message {
        self.execute_as(call, subagent::CALL_PREFIX)
    }

    fn keep_going(&self, turns: usize) -> bool {
        self.pause.wait(&self.cancel);
        !self.cancelled() && self.settings.allows_turn(turns)
    }

    fn fit(&mut self, messages: &mut Vec<Message>, archive: &mut Vec<Message>) -> Result<()> {
        let keep = (Some(self.code.folder()), archive);
        autocompact::shrink(&self.llm, messages, subagent::FIXED, keep)
    }

    fn warn(&mut self, text: String) {
        self.out.emit(AgentEvent::Error(text));
    }

    fn replied(&mut self, text: &str) {
        self.out.emit(AgentEvent::SubAgentReply(text.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation(len: usize) -> Vec<Message> {
        (0..len).map(|i| Message::user(&i.to_string())).collect()
    }

    #[test]
    fn autocompact_summarizes_earlier_steps_first() {
        assert_eq!(
            compact_range(&conversation(20), 8),
            Some((BASE_MESSAGES, 8))
        );
    }

    #[test]
    fn autocompact_keeps_the_current_step_request() {
        assert_eq!(compact_range(&conversation(20), 3), Some((4, 14)));
        assert_eq!(
            compact_range(&conversation(8), 3),
            None,
            "too little to summarize"
        );
    }
}
