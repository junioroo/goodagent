use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use eframe::egui;
use serde_json::Value;

use crate::autocompact::{self, Gauge};
use crate::code::{self, todo, Answer, Approvals, CodeFlags, FileChange, Request, Risk, Workspace};
use crate::compact;
use crate::config::Settings;
use crate::done_check;
use crate::goal::{self, Goal};
use crate::history;
use crate::learn;
use crate::llm::{self, LlmClient, Message, ServerError, StreamDelta, ToolCall};
use crate::memory;
use crate::pause::Pause;
use crate::pinned;
use crate::prompts;
use crate::recovery::{self, Recovery};
use crate::review;
use crate::subagent::{self, Worker};
use crate::tool_choice::ToolMode;
use crate::tools::{self, Toolbox};
use crate::unfinished;
use crate::usage::{CheckKind, Meter, Usage};

const APPROVAL_POLL: Duration = Duration::from_millis(100);
/// How long "starting step N" shows before the next plan step starts, so it can be stopped.
const NEXT_STEP_DELAY: Duration = Duration::from_secs(10);

pub enum ChatEvent {
    Info(String),
    /// A reply a sub-agent wrote between its tool calls.
    SubAgentReply(String),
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
    /// The worker waits for `ChatSession::answer` before running this tool call.
    Approval {
        name: String,
        arguments: String,
        risk: Option<Risk>,
        preview: Option<FileChange>,
    },
    FileChanged(FileChange),
    /// The reply stopped at the tool turn limit and can be continued.
    LimitReached,
    /// A proposed code plan; the worker waits for `ChatSession::answer`.
    Plan(code::plan::Proposal),
    /// A plan approved without asking (vibe mode).
    PlanApproved(code::plan::Proposal),
    /// The code-mode todo list as the model last wrote it.
    Todos(Vec<code::todo::Todo>),
    /// Old tool results with these call ids were replaced by `autocompact::CLEARED`.
    ResultsCleared(Vec<String>),
    /// Older messages were replaced by `summary`; the last `kept` messages follow it.
    Compacted {
        summary: String,
        kept: usize,
    },
    Error(String),
    /// The finish check started (true) or ended (false).
    Checking(bool),
    /// A message sent with "send now" was added to the reply in progress.
    Injected(String),
    /// The goal was set or rewritten.
    Goal(Goal),
    /// A message this turn added (the user message, a reply or a tool result), sent as it
    /// happens so a reply cut off by closing the app can be resumed.
    Message(Message),
    TurnFinished,
}

const RETRY_DELAY: Duration = Duration::from_secs(2);

/// Server-error recovery during one reply.
#[derive(Default)]
struct Recovering {
    attempts: usize,
    compactions: usize,
}

/// The result given to a tool call that never ran because the reply was cut off.
pub const INTERRUPTED_CALL: &str =
    "Interrupted: the reply was cut off before this tool ran. Run it again if it is still needed.";

/// The conversation before a turn, as the UI keeps it; the worker keeps no history between
/// turns.
pub struct History {
    /// The messages sent, with the latest summary standing in for the older ones.
    pub messages: Vec<Message>,
    /// Leading messages that autocompact keeps (the seed).
    pub fixed: usize,
    /// The messages earlier summaries replaced, oldest first, for the history tools.
    pub archive: Vec<Message>,
}

/// A user message and the conversation before it.
struct UserTurn {
    history: History,
    /// None continues the reply that stopped at the tool turn limit.
    text: Option<String>,
}

/// A free-form conversation with the model. MCP servers start on the first message.
/// History without a system message gets the default system prompt.
/// With a `workspace`, the code tools for that folder are added.
pub struct ChatSession {
    messages: Sender<UserTurn>,
    events: Receiver<ChatEvent>,
    approvals: Sender<Answer>,
    /// Messages to slip into the reply in progress ("send now").
    injects: Sender<String>,
    cancel: Arc<AtomicBool>,
    flags: CodeFlags,
    pause: Pause,
    meter: Meter,
    goal: goal::Shared,
}

impl ChatSession {
    /// `project` is the project folder as memory names it; code mode passes its folder.
    pub fn start(
        settings: Settings,
        workspace: Option<PathBuf>,
        project: Option<String>,
        ctx: egui::Context,
    ) -> Self {
        let (message_tx, message_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let (approval_tx, approval_rx) = mpsc::channel();
        let (inject_tx, inject_rx) = mpsc::channel();
        let pause = Pause::default();
        let goal = goal::Shared::default();
        let cancel = Arc::new(AtomicBool::new(false));
        let channels = WorkerChannels {
            inbox: message_rx,
            approvals: approval_rx,
            injects: inject_rx,
            pause: pause.clone(),
            goal: goal.clone(),
            out: Emitter { tx: event_tx, ctx },
        };
        let flags = CodeFlags::default();
        let project = project.or_else(|| workspace.as_deref().map(memory::project_key));
        let workspace = workspace.map(|root| Workspace::new(root, flags.clone()));
        let worker_cancel = cancel.clone();
        let meter = Meter::default();
        let worker_meter = meter.clone();
        let place = (workspace, project);
        thread::spawn(move || worker(settings, place, worker_cancel, channels, worker_meter));
        Self {
            messages: message_tx,
            events: event_rx,
            approvals: approval_tx,
            pause,
            injects: inject_tx,
            cancel,
            flags,
            meter,
            goal,
        }
    }

    /// The size of the conversation at its latest request, in tokens.
    pub fn context_tokens(&self) -> usize {
        self.meter.tokens()
    }

    /// Context size, breakdown and compactions at the latest request.
    pub fn usage(&self) -> Usage {
        self.meter.usage()
    }

    /// Answers the pending `ChatEvent::Approval` or `ChatEvent::Plan`.
    pub fn answer(&self, answer: Answer) {
        let _ = self.approvals.send(answer);
    }

    /// In code mode, makes the next turns propose a plan before changing anything.
    pub fn set_plan_first(&self, on: bool) {
        self.flags.plan_first.store(on, Ordering::Relaxed);
    }

    /// In code mode, sets what runs without asking; applies to the reply in progress too.
    pub fn set_approvals(&self, approvals: Approvals) {
        self.flags.set_approvals(approvals);
    }

    /// The latest approved plan, e.g. from a reopened chat; every request carries it.
    pub fn set_plan(&self, plan: Option<code::plan::Pinned>) {
        self.flags.set_plan(plan);
    }

    /// The todo list, e.g. from a reopened chat; every request carries it.
    pub fn set_todos(&self, todos: Vec<code::todo::Todo>) {
        self.flags.set_todos(todos);
    }

    /// Sends `text` as the next message after `history`.
    pub fn send(&self, history: History, text: String) {
        self.cancel.store(false, Ordering::Relaxed);
        let _ = self.messages.send(UserTurn {
            history,
            text: Some(text),
        });
    }

    /// Lets the model keep going after `history`, which ends where it stopped at the limit.
    pub fn continue_reply(&self, history: History) {
        self.cancel.store(false, Ordering::Relaxed);
        let _ = self.messages.send(UserTurn {
            history,
            text: None,
        });
    }

    /// Adds `text` to the reply in progress after its current tool call; the worker answers
    /// with `ChatEvent::Injected` once it did.
    pub fn inject(&self, text: String) {
        let _ = self.injects.send(text);
    }

    /// Sets the goal, e.g. after the user edited it or a saved chat was opened; the next
    /// request uses it.
    pub fn set_goal(&self, goal: Option<Goal>) {
        goal::write(&self.goal, goal);
    }

    /// Holds the reply before its next request or tool call until resumed.
    pub fn set_paused(&self, paused: bool) {
        self.pause.set(paused);
    }

    /// Stops the reply in progress; the conversation is kept.
    pub fn interrupt(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Returns the pending events and whether the worker is still alive.
    pub fn drain(&self) -> (Vec<ChatEvent>, bool) {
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

impl Drop for ChatSession {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

struct Emitter {
    tx: Sender<ChatEvent>,
    ctx: egui::Context,
}

impl Emitter {
    fn emit(&self, event: ChatEvent) {
        let _ = self.tx.send(event);
        self.ctx.request_repaint();
    }
}

struct WorkerChannels {
    inbox: Receiver<UserTurn>,
    approvals: Receiver<Answer>,
    injects: Receiver<String>,
    pause: Pause,
    goal: goal::Shared,
    out: Emitter,
}

/// `place` is the code-mode workspace, if any, and the memory project.
fn worker(
    settings: Settings,
    (workspace, project): (Option<Workspace>, Option<String>),
    cancel: Arc<AtomicBool>,
    channels: WorkerChannels,
    meter: Meter,
) {
    let WorkerChannels {
        inbox,
        approvals,
        injects,
        pause,
        goal,
        out,
    } = channels;
    let llm = match LlmClient::new(settings.provider()) {
        Ok(llm) => llm,
        Err(err) => return out.emit(ChatEvent::Error(format!("{err:#}"))),
    };
    let mut chat = Chat {
        messages: Vec::new(),
        injects,
        pause,
        toolbox: None,
        goal,
        archive: Vec::new(),
        workspace,
        specs: Vec::new(),
        approvals,
        settings,
        llm,
        cancel,
        out,
        gauge: Gauge::default(),
        meter,
        fixed: 0,
        compact_failed: false,
        turn_start: 0,
        project,
    };
    for turn in inbox.iter() {
        chat.run_turn(turn);
        chat.out.emit(ChatEvent::TurnFinished);
        chat.update_goal();
        chat.learn();
    }
}

/// Gives every tool call without a result an interrupted one, as the API needs a result
/// for each call before the next message.
fn close_tool_calls(history: Vec<Message>) -> Vec<Message> {
    let mut closed = Vec::with_capacity(history.len());
    let mut open: Vec<String> = Vec::new();
    for message in history {
        if message.role == "tool" {
            open.retain(|id| message.tool_call_id.as_ref() != Some(id));
        } else {
            close_open(&mut closed, &mut open);
            open = message.tool_calls.iter().map(|c| c.id.clone()).collect();
        }
        closed.push(message);
    }
    close_open(&mut closed, &mut open);
    closed
}

fn close_open(messages: &mut Vec<Message>, open: &mut Vec<String>) {
    for id in open.drain(..) {
        messages.push(Message::tool(&id, INTERRUPTED_CALL.to_string()));
    }
}

fn with_system_prompt(
    mut history: Vec<Message>,
    settings: &Settings,
    project: Option<&str>,
) -> Vec<Message> {
    if history.first().is_some_and(|m| m.role == "system") {
        return history;
    }
    let prompt = format!(
        "{}\n\n{}\n\n{}",
        settings.system_prompt,
        prompts::ASK_WHEN_UNCLEAR,
        prompts::USE_PYTHON
    );
    let prompt = memory::with_learnings(&prompt, project);
    history.insert(0, Message::system(&prompt));
    history
}

struct Chat {
    settings: Settings,
    llm: LlmClient,
    toolbox: Option<Toolbox>,
    workspace: Option<Workspace>,
    /// MCP and built-in tools, plus the code tools in code mode.
    specs: Vec<Value>,
    approvals: Receiver<Answer>,
    /// "Send now" messages from the UI, added after the current tool call.
    pause: Pause,
    injects: Receiver<String>,
    messages: Vec<Message>,
    /// Shared with the UI; added to every request.
    goal: goal::Shared,
    /// Messages summaries replaced, for the history tools.
    archive: Vec<Message>,
    cancel: Arc<AtomicBool>,
    out: Emitter,
    gauge: Gauge,
    meter: Meter,
    /// Leading messages autocompact keeps: the system prompt and the seed.
    fixed: usize,
    /// Autocompact failed this turn; it is not tried again until the next one.
    compact_failed: bool,
    /// Where the latest turn's messages start, for the learnings check.
    turn_start: usize,
    /// The project folder as memory names it: code mode's folder or the chat's project tab.
    project: Option<String>,
}

impl Chat {
    /// Answers one user message, or continues the reply when there is no text.
    fn run_turn(&mut self, turn: UserTurn) {
        // Left over from a reply that ended first; the UI queues those again itself.
        while self.injects.try_recv().is_ok() {}
        self.archive = turn.history.archive;
        let history = close_tool_calls(turn.history.messages);
        self.messages = with_system_prompt(history, &self.settings, self.project.as_deref());
        let systems = self
            .messages
            .iter()
            .take_while(|m| m.role == "system")
            .count();
        self.fixed = turn.history.fixed.max(systems);
        self.gauge = Gauge::default();
        self.compact_failed = false;
        self.turn_start = self.messages.len();
        if let Some(text) = turn.text {
            self.set_first_goal(&text);
            if let Some(workspace) = self.workspace.as_mut() {
                workspace.start_turn();
            }
            self.add(Message::user(&text));
        }
        if let Err(err) = self.reply() {
            self.out.emit(ChatEvent::Error(format!("{err:#}")));
        }
    }

    /// Adds the "send now" messages that arrived; returns whether there were any.
    fn take_injected(&mut self) -> bool {
        let texts: Vec<String> = self.injects.try_iter().collect();
        for text in &texts {
            self.out.emit(ChatEvent::Injected(text.clone()));
            self.add(Message::user(text));
        }
        !texts.is_empty()
    }

    /// After a short wait, sends the model on to the next open step of the approved plan;
    /// returns false when there is none or the user stopped meanwhile.
    fn start_next_step(&mut self) -> bool {
        let next = self.workspace.as_mut().and_then(Workspace::next_step);
        let Some((index, step)) = next else {
            return false;
        };
        let notice = code::plan::starting_notice(index, NEXT_STEP_DELAY);
        self.out.emit(ChatEvent::Info(notice));
        if !self.wait_or_stop(NEXT_STEP_DELAY) {
            return false;
        }
        self.add(Message::user(&code::plan::continue_note(index, &step)));
        true
    }

    /// Waits `delay`; false when the user stopped meanwhile.
    fn wait_or_stop(&self, delay: Duration) -> bool {
        let started = std::time::Instant::now();
        while started.elapsed() < delay {
            if self.cancelled() {
                return false;
            }
            thread::sleep(APPROVAL_POLL);
        }
        !self.cancelled()
    }

    /// Adds a message to the conversation and hands it to the UI to save.
    fn add(&mut self, message: Message) {
        self.out.emit(ChatEvent::Message(message.clone()));
        self.messages.push(message);
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Streams replies and runs tool calls until the model answers without tools.
    fn reply(&mut self) -> Result<()> {
        self.connect_tools();
        let mut nudges = 0;
        let mut turns = 0;
        let mut recovering = Recovering::default();
        let mut rounds = 0;
        while self.settings.allows_turn(turns) {
            self.pause.wait(&self.cancel);
            self.autocompact();
            self.update_meter();
            let mut reply = match self.stream() {
                Ok(reply) => reply,
                Err(err) => {
                    self.recover(err, &mut recovering)?;
                    continue;
                }
            };
            turns += 1;
            llm::ensure_call_ids(&mut reply.tool_calls, self.messages.len());
            let calls = reply.tool_calls.clone();
            let stopped_early = calls.is_empty() && unfinished::stopped_early(&reply.content);
            let check = done_check::needs_check(&reply.content);
            self.add(reply);
            self.gauge
                .record(self.llm.last_tokens(), self.messages.len());
            self.update_meter();
            if self.cancelled() {
                return Ok(());
            }
            if stopped_early && nudges < unfinished::MAX_NUDGES {
                nudges += 1;
                self.out.emit(ChatEvent::Info(unfinished::NOTICE.into()));
                self.add(Message::user(unfinished::NUDGE));
                continue;
            }
            if calls.is_empty() {
                if self.take_injected() || self.start_next_step() {
                    continue;
                }
                if check && self.send_back(&mut rounds) {
                    continue;
                }
                return Ok(());
            }
            for call in &calls {
                self.pause.wait(&self.cancel);
                let result = self.execute(call);
                self.add(result);
            }
            self.take_injected();
        }
        self.out.emit(ChatEvent::LimitReached);
        Ok(())
    }

    /// Streams the next reply to the UI; an interrupt keeps what came so far.
    fn stream(&self) -> Result<Message> {
        let messages = self.request();
        self.meter.request_sent();
        self.llm.chat_stream(&messages, &self.specs, |delta| {
            self.out.emit(match delta {
                StreamDelta::Text(text) => ChatEvent::Text(text),
                StreamDelta::Thinking(text) => ChatEvent::Thinking(text),
            });
            !self.cancelled()
        })
    }

    /// Lets the model choose how to handle an LLM server error; `Ok` means send again.
    fn recover(&mut self, err: anyhow::Error, state: &mut Recovering) -> Result<()> {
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
        let situation = recovery::Situation {
            error,
            work: "Replying to the user's latest message in a chat".into(),
            allow_split: false,
            messages: self.messages.len(),
            characters: compact::size(&self.messages),
            compactions: state.compactions,
            attempt: state.attempts,
        };
        let decision = recovery::decide(&self.llm, self.settings.force_json_plans, &situation)
            .with_context(|| format!("{error}; choosing a recovery failed"))?;
        self.out.emit(ChatEvent::Info(format!(
            "Server error {}: AI chose {} ({})",
            error.status,
            decision.recovery.name(),
            decision.reason
        )));
        match decision.recovery {
            Recovery::Retry => {
                thread::sleep(RETRY_DELAY * state.attempts as u32);
                Ok(())
            }
            Recovery::Compact => {
                state.compactions += 1;
                let cut = autocompact::cut(&self.messages, self.fixed)
                    .context("nothing is old enough to summarize")?;
                self.compact_at(cut)
            }
            Recovery::Split(_) | Recovery::Fail => {
                bail!("server error {}: {}", error.status, decision.reason)
            }
        }
    }

    /// When the request isn't finished yet, tells the model what is missing; returns whether
    /// it was sent back to work.
    fn send_back(&mut self, rounds: &mut usize) -> bool {
        if *rounds >= done_check::MAX_ROUNDS || self.cancelled() {
            return false;
        }
        let Some(request) = self.latest_request() else {
            return false;
        };
        let transcript = review::transcript(self.turn_messages());
        let force_json = self.settings.force_json_plans;
        self.out.emit(ChatEvent::Checking(true));
        self.meter.check_started(CheckKind::Finish);
        let verdict = done_check::check(&self.llm, force_json, &request, &transcript);
        self.out.emit(ChatEvent::Checking(false));
        self.meter.check_finished(
            CheckKind::Finish,
            done_check::passed(&verdict),
            done_check::summary(&verdict),
        );
        match verdict {
            Ok(verdict) if !verdict.done => {
                *rounds += 1;
                let notice = done_check::notice(&verdict.missing, *rounds);
                self.out.emit(ChatEvent::Info(notice));
                self.add(Message::user(&done_check::nudge(&verdict.missing)));
                true
            }
            Ok(_) => false,
            Err(err) => {
                let error = format!("Checking whether the reply finished failed: {err:#}");
                self.out.emit(ChatEvent::Error(error));
                false
            }
        }
    }

    /// The user's latest own message, skipping the app's nudges.
    fn latest_request(&self) -> Option<String> {
        self.messages
            .iter()
            .rev()
            .filter(|m| m.role == "user")
            .map(|m| m.content.as_str())
            .find(|text| !is_app_nudge(text))
            .map(str::to_string)
    }

    /// The messages of the latest turn; after a compaction moved its start, the kept part.
    fn turn_messages(&self) -> &[Message] {
        self.messages
            .get(self.turn_start..)
            .unwrap_or(&self.messages[self.fixed..])
    }

    /// Saves what the latest turn taught that memory doesn't hold yet.
    fn learn(&mut self) {
        if self.cancelled() {
            return;
        }
        let transcript = review::transcript(self.turn_messages());
        if transcript.is_empty() {
            return;
        }
        let force_json = self.settings.force_json_plans;
        let project = self.project();
        self.meter.check_started(CheckKind::Learnings);
        let found = learn::extract(&self.llm, force_json, &transcript, project.as_deref());
        self.meter
            .check_finished(CheckKind::Learnings, found.is_ok(), learn::summary(&found));
        match found {
            Ok(learnings) => self.save_learnings(&learnings, project.as_deref()),
            Err(err) => self.out.emit(ChatEvent::Error(format!(
                "Checking for learnings failed: {err:#}"
            ))),
        }
    }

    fn save_learnings(&self, learnings: &[learn::Learning], project: Option<&str>) {
        for learning in learnings {
            let scope = project.filter(|_| learning.project);
            let label = if scope.is_some() { " (project)" } else { "" };
            let text = &learning.text;
            match memory::remember(text, memory::Source::Review, scope) {
                Ok(true) => self
                    .out
                    .emit(ChatEvent::Info(format!("Learned{label}: {text}"))),
                Ok(false) => {}
                Err(err) => self.out.emit(ChatEvent::Error(format!(
                    "Saving a learning failed: {err:#}"
                ))),
            }
        }
    }

    /// The code-mode project folder as memory names it; None in chat mode.
    fn project(&self) -> Option<String> {
        self.project.clone()
    }

    fn update_meter(&self) {
        let tokens = self.gauge.estimate(&self.messages);
        self.meter.set(tokens, &self.request());
    }

    /// The conversation as sent: the goal, plan, todo list and plan-first note go on the latest
    /// user message.
    fn request(&self) -> Vec<Message> {
        let plan = self.workspace.as_ref().and_then(Workspace::plan_note);
        let turn = self.workspace.as_ref().and_then(Workspace::turn_note);
        let notes: Vec<String> = self
            .goal_note()
            .into_iter()
            .chain(plan)
            .chain(turn.map(String::from))
            .collect();
        pinned::apply(&self.messages, &notes)
    }

    /// The goal, unless it only repeats the conversation's first message.
    fn goal_note(&self) -> Option<String> {
        let goal = goal::read(&self.goal)?;
        let first = self.messages.iter().find(|m| m.role == "user");
        let repeats = first.is_some_and(|m| goal::repeats_message(&goal, &m.content));
        (!repeats).then(|| goal::note(&goal))
    }

    /// The conversation's first message sets the goal.
    fn set_first_goal(&self, text: &str) {
        if goal::read(&self.goal).is_none() {
            let first = Goal::first(text);
            goal::write(&self.goal, Some(first.clone()));
            self.out.emit(ChatEvent::Goal(first));
        }
    }

    /// Rewrites the goal and its status from the turn that just ended.
    fn update_goal(&mut self) {
        let Some(current) = goal::read(&self.goal).filter(|_| !self.cancelled()) else {
            return;
        };
        let (Some(request), Some(reply)) = (self.latest_request(), self.last_reply()) else {
            return;
        };
        let force_json = self.settings.force_json_plans;
        self.meter.check_started(CheckKind::GoalUpdate);
        let updated = goal::update(&self.llm, force_json, &current, (&request, &reply));
        let detail = match &updated {
            Ok(goal) => goal.status.clone(),
            Err(err) => format!("{err:#}"),
        };
        self.meter
            .check_finished(CheckKind::GoalUpdate, updated.is_ok(), detail);
        match updated {
            Ok(goal) => {
                goal::write(&self.goal, Some(goal.clone()));
                self.out.emit(ChatEvent::Goal(goal));
            }
            Err(err) => self.out.emit(ChatEvent::Error(format!(
                "Updating the goal failed: {err:#}"
            ))),
        }
    }

    /// The text of the latest reply in this turn.
    fn last_reply(&self) -> Option<String> {
        self.turn_messages()
            .iter()
            .rev()
            .find(|m| m.role == "assistant" && !m.content.trim().is_empty())
            .map(|m| m.content.clone())
    }

    /// Summarizes the older messages when the conversation nears the context size.
    fn autocompact(&mut self) {
        let Some(limit) = autocompact::limit().filter(|_| !self.compact_failed) else {
            return;
        };
        let tokens = self.gauge.estimate(&self.messages);
        let Some(cut) = autocompact::cut(&self.messages, self.fixed).filter(|_| tokens >= limit)
        else {
            return;
        };
        if self.clear_old_results(cut) < limit {
            return;
        }
        if let Err(err) = self.compact_at(cut) {
            self.compact_failed = true;
            let error = format!("Autocompact failed: {err:#}");
            self.out.emit(ChatEvent::Error(error));
        }
    }

    /// Clears long tool results before `cut`, the cheaper step before a summary; returns the
    /// estimated size after it.
    fn clear_old_results(&mut self, cut: usize) -> usize {
        let cleared = autocompact::clear_old_results(&mut self.messages, self.fixed..cut);
        if !cleared.is_empty() {
            self.gauge = Gauge::default();
            let notice = format!("Cleared {} old tool results to save context", cleared.len());
            self.out.emit(ChatEvent::Info(notice));
            self.out.emit(ChatEvent::ResultsCleared(cleared));
        }
        self.gauge.estimate(&self.messages)
    }

    /// Replaces the messages before `cut` (after the fixed ones) with a summary.
    fn compact_at(&mut self, cut: usize) -> Result<()> {
        let tokens = self.gauge.estimate(&self.messages);
        let root = self.workspace.as_ref().map(Workspace::root);
        let keep = (root, &mut self.archive);
        let summary = autocompact::compact(&self.llm, &mut self.messages, self.fixed..cut, keep)?;
        self.meter.compacted(tokens);
        self.gauge = Gauge::default();
        let kept = self.messages.len() - self.fixed - 1;
        self.out.emit(ChatEvent::Info(autocompact::notice(tokens)));
        self.out.emit(ChatEvent::Compacted { summary, kept });
        Ok(())
    }

    fn connect_tools(&mut self) {
        if self.toolbox.is_some() {
            return;
        }
        let out = &self.out;
        let mut toolbox = Toolbox::connect(&self.settings, |e| out.emit(ChatEvent::Error(e)));
        toolbox.set_project(self.project());
        self.specs = toolbox.specs.clone();
        if self.workspace.is_some() {
            self.specs = tools::without_html_tool(std::mem::take(&mut self.specs));
            self.specs.extend(code::specs());
        }
        self.specs.extend(history::specs());
        self.specs.push(match self.workspace {
            Some(_) => subagent::spec_with_todo(),
            None => subagent::spec(),
        });
        let mode = match self.workspace {
            Some(_) => ToolMode::Code,
            None => ToolMode::Chat,
        };
        self.specs = self
            .settings
            .tools
            .apply(mode, std::mem::take(&mut self.specs));
        self.meter.set_tools(self.specs.len());
        if !self.specs.is_empty() {
            out.emit(ChatEvent::Info(format!(
                "{} tools available",
                self.specs.len()
            )));
        }
        self.toolbox = Some(toolbox);
    }

    fn execute(&mut self, call: &ToolCall) -> Message {
        self.execute_as(call, "")
    }

    /// Runs a call; `prefix` marks a sub-agent's calls in the transcript.
    fn execute_as(&mut self, call: &ToolCall, prefix: &str) -> Message {
        let name = call.function.name.clone();
        self.out.emit(ChatEvent::ToolCall {
            name: format!("{prefix}{name}"),
            arguments: call.function.arguments.clone(),
        });
        let output = self
            .run_tool(&name, &call.function.arguments)
            .unwrap_or_else(|err| format!("Error: {err:#}"));
        self.out.emit(ChatEvent::ToolResult {
            name: format!("{prefix}{name}"),
            output: output.clone(),
        });
        Message::tool(&call.id, output)
    }

    /// Runs a `task` call in a sub-agent with this conversation's system prompt and tools.
    fn delegate(&mut self, raw: &str) -> Result<String> {
        let arguments = tools::parse_arguments(raw)?;
        let prompt = arguments["prompt"].as_str().unwrap_or_default().to_string();
        let system = self
            .messages
            .first()
            .filter(|m| m.role == "system")
            .map(|m| m.content.clone())
            .unwrap_or_default();
        let specs = subagent::tools_for(&self.specs);
        let item = arguments["todo"].as_str().unwrap_or("").trim().to_string();
        if item.is_empty() {
            return subagent::run(self, &system, &prompt, &specs);
        }
        let found = self.mark_todo(&item, todo::Status::InProgress);
        let report = subagent::run(self, &system, &prompt, &specs)?;
        let done = found && subagent::finished(&report);
        if done {
            self.mark_todo(&item, todo::Status::Completed);
        }
        Ok(format!("{report}\n\n{}", todo_note(&item, found, done)))
    }

    /// Sets a todo item's status right away, so the list follows the sub-agents.
    fn mark_todo(&mut self, item: &str, status: todo::Status) -> bool {
        let Self {
            workspace,
            out,
            approvals,
            cancel,
            ..
        } = self;
        let ask = |request| wait_answer(out, approvals, cancel, request);
        workspace
            .as_mut()
            .is_some_and(|w| w.mark_todo(item, status, ask))
    }

    fn run_tool(&mut self, name: &str, arguments: &str) -> Result<String> {
        if name == subagent::TASK {
            return self.delegate(arguments);
        }
        if history::handles(name) {
            return history::call(&self.archive, name, arguments);
        }
        let Self {
            workspace,
            toolbox,
            out,
            approvals,
            cancel,
            ..
        } = self;
        if let Some(workspace) = workspace.as_mut().filter(|_| Workspace::handles(name)) {
            let ask = |request| wait_answer(out, approvals, cancel, request);
            return workspace.call(name, arguments, ask);
        }
        match toolbox.as_mut() {
            Some(toolbox) => toolbox.call(name, arguments),
            None => Err(anyhow::anyhow!("no tools connected")),
        }
    }
}

impl Worker for Chat {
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
        let root = self.workspace.as_ref().map(Workspace::root);
        autocompact::shrink(&self.llm, messages, subagent::FIXED, (root, archive))
    }

    fn warn(&mut self, text: String) {
        self.out.emit(ChatEvent::Error(text));
    }

    fn replied(&mut self, text: &str) {
        self.out.emit(ChatEvent::SubAgentReply(text.to_string()));
    }
}

/// A message the app sent to keep the model working, not one the user wrote.
/// What the model is told about the todo item a task was tied to.
fn todo_note(item: &str, found: bool, done: bool) -> String {
    match (found, done) {
        (false, _) => format!(
            "[No todo item is named \"{item}\"; the list wasn't changed. Use the item's exact text.]"
        ),
        (true, true) => format!("[Todo \"{item}\" was marked completed.]"),
        (true, false) => format!(
            "[Todo \"{item}\" stays in progress: the sub-agent stopped before finishing.]"
        ),
    }
}

fn is_app_nudge(text: &str) -> bool {
    text == unfinished::NUDGE || done_check::is_nudge(text) || code::plan::is_continue_note(text)
}

/// Shows a request to the user and waits for the answer; an interrupt counts as a denial.
fn wait_answer(
    out: &Emitter,
    approvals: &Receiver<Answer>,
    cancel: &AtomicBool,
    request: Request,
) -> Answer {
    while approvals.try_recv().is_ok() {}
    out.emit(match request {
        Request::Change {
            name,
            arguments,
            risk,
            preview,
        } => ChatEvent::Approval {
            name,
            arguments,
            risk,
            preview,
        },
        Request::Changed(change) => return notify(out, ChatEvent::FileChanged(change)),
        Request::Plan(plan) => ChatEvent::Plan(plan),
        Request::PlanApproved(plan) => return notify(out, ChatEvent::PlanApproved(plan)),
        Request::Todos(todos) => return notify(out, ChatEvent::Todos(todos)),
    });
    while !cancel.load(Ordering::Relaxed) {
        match approvals.recv_timeout(APPROVAL_POLL) {
            Ok(answer) => return answer,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    Answer::Deny
}

/// Shows something that needs no answer.
fn notify(out: &Emitter, event: ChatEvent) -> Answer {
    out.emit(event);
    Answer::Approve
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::FunctionCall;

    #[test]
    fn the_model_hears_what_happened_to_the_tasks_todo() {
        assert!(todo_note("Add tests", true, true).contains("marked completed"));
        assert!(todo_note("Add tests", true, false).contains("stays in progress"));
        assert!(todo_note("Nope", false, false).contains("exact text"));
    }

    fn calling(ids: &[&str]) -> Message {
        let mut message = Message::assistant("");
        message.tool_calls = ids
            .iter()
            .map(|id| ToolCall {
                id: id.to_string(),
                kind: "function".into(),
                function: FunctionCall {
                    name: "read_file".into(),
                    arguments: "{}".into(),
                },
            })
            .collect();
        message
    }

    fn roles_and_ids(messages: &[Message]) -> Vec<(String, Option<String>)> {
        messages
            .iter()
            .map(|m| (m.role.clone(), m.tool_call_id.clone()))
            .collect()
    }

    #[test]
    fn tool_calls_cut_off_get_an_interrupted_result() {
        let history = vec![
            Message::user("go"),
            calling(&["a", "b"]),
            Message::tool("a", "done".into()),
            Message::user("next"),
            calling(&["c"]),
        ];
        let closed = close_tool_calls(history);
        let tool = |id: &str| ("tool".to_string(), Some(id.to_string()));
        let plain = |role: &str| (role.to_string(), None);
        assert_eq!(
            roles_and_ids(&closed),
            vec![
                plain("user"),
                plain("assistant"),
                tool("a"),
                tool("b"),
                plain("user"),
                plain("assistant"),
                tool("c"),
            ]
        );
        assert_eq!(closed[3].content, INTERRUPTED_CALL);
        assert_eq!(closed[2].content, "done");
    }
}
