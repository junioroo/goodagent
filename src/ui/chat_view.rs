use std::path::PathBuf;

use eframe::egui::{self, Id};

use super::chat_tree::ChatTree;
use super::chat_turns::{self, Inline, TurnAction};
use super::code_plan::{CodePlan, PlanAnswer};
use super::copy_text;
use super::dictation;
use super::diff_view;
use super::edit_menu;
use super::keys;
use super::message_queue::{MessageQueue, QueueAction};
use super::run::Entry;
use super::run_controls::{self, Control};
use super::status::{Flags, Signal, Tracker};
use super::status_view;
use super::transcript;
use super::widgets;
use crate::chat::{ChatEvent, ChatSession, History};
use crate::code::todo::Todo;
use crate::code::{Answer, Approvals, FileChange, Risk};
use crate::config::Settings;
use crate::diff::Hunk;
use crate::goal::Goal;
use crate::llm::Message;
use crate::tool_choice::ToolMode;
use crate::usage::Usage;

/// A streaming conversation where every message can be edited or retried as a new branch.
/// Shared by the chat page, code mode and the step side chat.
#[derive(Default)]
pub struct ChatView {
    tree: ChatTree,
    /// Earlier messages shown above the tree, already included in `seed`.
    prelude: Vec<Entry>,
    /// The turn receiving the reply in progress.
    live: Option<usize>,
    /// The turn whose message is being edited, and the draft text.
    editing: Option<(usize, String)>,
    draft: String,
    session: Option<ChatSession>,
    /// The settings `session` was started with.
    session_settings: Option<Settings>,
    busy: bool,
    /// True while text deltas should extend the last entry.
    streaming: bool,
    /// The finish check is running.
    checking: bool,
    /// Set when the tree changed in a way worth saving.
    changed: bool,
    /// Messages the conversation starts from; empty means the default system prompt.
    seed: Vec<Message>,
    /// Project folder for code mode.
    workspace: Option<PathBuf>,
    /// The project tab the chat belongs to, for its memory; code mode uses `workspace`.
    project: Option<String>,
    /// A tool call waiting for the user to approve it.
    pub pending: Option<Approval>,
    /// The code plan of the current turn.
    pub plan: Option<CodePlan>,
    /// Code mode: the model's todo list.
    pub todos: Vec<Todo>,
    /// Code mode: propose a plan before changing anything.
    pub plan_first: bool,
    /// Code mode: what runs without asking.
    approvals: Approvals,
    /// Files written since the owner last took them.
    file_changes: Vec<FileChange>,
    /// Told to the model with the next message, e.g. about rolled back files.
    notes: Vec<String>,
    /// Messages typed while a reply runs.
    queue: MessageQueue,
    /// The reply holds before its next request or tool call, and the queue holds too.
    paused: bool,
    /// The user's messages that went out since the owner last took them (step chat keeps them).
    sent: Vec<String>,
    /// What the last message was sent with, to send queued ones from `poll`.
    last_send: Option<(Settings, egui::Context)>,
    /// How many of the latest turns the transcript draws; grows as the user scrolls up.
    shown_turns: usize,
    /// What the agent is doing, for the Status tab.
    tracker: Tracker,
}

pub struct Approval {
    pub name: String,
    pub arguments: String,
    pub risk: Option<Risk>,
    /// The changed file's path and diff, for writes and edits.
    pub diff: Option<(String, Vec<Hunk>)>,
}

impl Approval {
    pub fn new(
        name: String,
        arguments: String,
        risk: Option<Risk>,
        preview: Option<FileChange>,
    ) -> Self {
        let diff = preview.map(|change| {
            let hunks = diff_view::hunks(change.before.as_deref(), &change.after);
            (change.path, hunks)
        });
        Self {
            name,
            arguments,
            risk,
            diff,
        }
    }
}

impl ChatView {
    pub fn new(seed: Vec<Message>, prelude: Vec<Entry>) -> Self {
        Self {
            seed,
            prelude,
            ..Self::default()
        }
    }

    /// A code conversation in `workspace`.
    pub fn for_code(seed: Vec<Message>, workspace: PathBuf) -> Self {
        Self {
            seed,
            workspace: Some(workspace),
            ..Self::default()
        }
    }

    /// A saved chat; messages it had queued wait, paused, until play.
    pub fn with_tree(mut self, tree: ChatTree) -> Self {
        self.queue = MessageQueue::restore(tree.queued());
        self.paused = !self.queue.is_empty();
        self.tree = tree;
        self
    }

    pub fn with_project(mut self, project: Option<String>) -> Self {
        self.project = project;
        self
    }

    pub fn tree(&self) -> &ChatTree {
        &self.tree
    }

    pub fn is_empty(&self) -> bool {
        self.prelude.is_empty() && self.tree.is_empty()
    }

    /// True once after a message was sent, the reply grew or finished, or the branch changed.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    pub fn answer(&mut self, approved: bool) {
        if let (Some(session), Some(_)) = (&self.session, self.pending.take()) {
            session.answer(if approved {
                Answer::Approve
            } else {
                Answer::Deny
            });
        }
    }

    pub fn answer_plan(&mut self, answer: PlanAnswer) {
        self.changed = true;
        let answer = match answer {
            PlanAnswer::Approve(review) => Answer::Plan(review),
            PlanAnswer::Discuss(review) => {
                // The model replies and proposes the plan again, so this card goes away.
                self.plan = None;
                self.live_entries().push(Entry::User {
                    goal: review.message.clone(),
                    input: String::new(),
                });
                Answer::Discuss(review)
            }
            PlanAnswer::Reject => {
                self.plan = None;
                Answer::Deny
            }
        };
        if let Some(session) = &self.session {
            session.answer(answer);
        }
    }

    pub fn take_file_changes(&mut self) -> Vec<FileChange> {
        std::mem::take(&mut self.file_changes)
    }

    /// Adds a note the model sees with the next message.
    pub fn add_note(&mut self, note: String) {
        self.notes.push(note);
    }

    pub fn approvals(&self) -> Approvals {
        self.approvals
    }

    /// Takes effect right away, also for the reply in progress.
    pub fn set_approvals(&mut self, approvals: Approvals) {
        self.approvals = approvals;
        if let Some(session) = &self.session {
            session.set_approvals(approvals);
        }
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    #[cfg(test)]
    pub fn set_busy_for_test(&mut self, busy: bool) {
        self.busy = busy;
    }

    /// The conversation's size at its latest request; 0 before the first one.
    pub fn context_tokens(&self) -> usize {
        self.session.as_ref().map_or(0, ChatSession::context_tokens)
    }

    /// "copy all" for the shown branch; nothing while the chat is empty.
    pub fn copy_all_button(&self, ui: &mut egui::Ui) {
        if self.is_empty() {
            return;
        }
        let turns = self.tree.path();
        let entries = turns
            .iter()
            .flat_map(|&id| self.tree.turn(id).entries.iter());
        copy_text::all_button(ui, self.prelude.iter().chain(entries));
    }

    pub fn usage(&self) -> Usage {
        self.session
            .as_ref()
            .map(ChatSession::usage)
            .unwrap_or_default()
    }

    /// The pending approval, if any, is cleared when the worker finishes the turn.
    pub fn interrupt(&self) {
        if let Some(session) = &self.session {
            session.interrupt();
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Pauses or resumes the reply in progress and the queue; resuming sends the next queued
    /// message if the reply already ended.
    pub fn toggle_pause(&mut self) {
        self.set_paused(!self.paused);
        self.send_queued();
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if let Some(session) = &self.session {
            session.set_paused(paused);
        }
    }

    /// Handles worker events; returns true when a reply just finished.
    pub fn poll(&mut self) -> bool {
        self.save_queue();
        let Some(session) = &self.session else {
            return false;
        };
        let (events, alive) = session.drain();
        let mut finished = false;
        for event in events {
            finished |= self.handle(event);
        }
        if !alive {
            self.session = None;
            self.pending = None;
            finished |= self.busy;
            self.finish_turn();
        }
        if finished {
            self.queue.reply_ended();
            self.send_queued();
        }
        finished
    }

    /// Copies the queue into the tree when it changed, so it is saved with the chat.
    fn save_queue(&mut self) {
        let queued = self.queue.saved();
        if queued != self.tree.queued() {
            self.tree.set_queued(queued);
            self.changed = true;
        }
    }

    /// The model's answer to the latest message: its text, or the error if it failed.
    pub fn last_reply(&self) -> Option<String> {
        let turn = &self.tree.turn(self.tree.last()).entries;
        let text = turn.iter().rev().find_map(|e| match e {
            Entry::Assistant(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
            _ => None,
        });
        text.or_else(|| {
            turn.iter().rev().find_map(|e| match e {
                Entry::Error(text) => Some(format!("Error: {text}")),
                _ => None,
            })
        })
    }

    fn track(&mut self, event: &ChatEvent) {
        let signal = match event {
            ChatEvent::Text(_) => Signal::Text,
            ChatEvent::Thinking(_) => Signal::Thinking,
            ChatEvent::ToolCall { name, arguments } => Signal::ToolCall { name, arguments },
            ChatEvent::ToolResult { name, output } => Signal::ToolResult { name, output },
            ChatEvent::SubAgentReply(text) => Signal::SubAgentReply(text),
            ChatEvent::Error(text) => Signal::Error(text),
            ChatEvent::Compacted { .. } => Signal::Compacted,
            ChatEvent::ResultsCleared(_) => Signal::Note("old tool results cleared".into()),
            ChatEvent::LimitReached => Signal::Note("stopped at the tool turn limit".into()),
            _ => return,
        };
        self.tracker.observe(signal);
    }

    /// The Status tab for this conversation.
    pub fn show_status(&mut self, ui: &mut egui::Ui) {
        let flags = self.status_flags();
        let usage = self.usage();
        status_view::show(ui, &mut self.tracker, &flags, &usage);
    }

    /// The Status tab's dot: working, and whether an error came since it was last open.
    pub fn status_badge(&self) -> (bool, bool) {
        (self.busy, self.tracker.unseen_error)
    }

    fn status_flags(&self) -> Flags {
        let waiting = if self.pending.is_some() {
            Some("your approval")
        } else if self.awaiting_plan() {
            Some("you to review the plan")
        } else {
            None
        };
        Flags {
            busy: self.busy,
            paused: self.paused,
            waiting,
            checking: self.checking,
        }
    }

    fn handle(&mut self, event: ChatEvent) -> bool {
        self.track(&event);
        let entry = match event {
            ChatEvent::SubAgentReply(_) => return false,
            ChatEvent::Text(text) => return self.append_text(&text),
            ChatEvent::Thinking(text) => return self.append_thinking(&text),
            ChatEvent::Approval {
                name,
                arguments,
                risk,
                preview,
            } => {
                self.pending = Some(Approval::new(name, arguments, risk, preview));
                return false;
            }
            ChatEvent::Plan(plan) => {
                self.show_plan(CodePlan::proposed(plan));
                return false;
            }
            ChatEvent::PlanApproved(plan) => {
                self.show_plan(CodePlan::approved(plan));
                return false;
            }
            ChatEvent::LimitReached => {
                if let Some(id) = self.live {
                    self.tree.turn_mut(id).stopped = true;
                    self.changed = true;
                }
                return false;
            }
            ChatEvent::FileChanged(change) => {
                self.file_changes.push(change);
                self.changed = true;
                return false;
            }
            ChatEvent::Todos(todos) => {
                self.todos = todos;
                self.changed = true;
                return false;
            }
            ChatEvent::Message(message) => {
                self.add_message(message);
                return false;
            }
            ChatEvent::ResultsCleared(ids) => {
                if let Some(id) = self.live {
                    self.tree
                        .clear_results(id, &ids, crate::autocompact::CLEARED);
                    self.changed = true;
                }
                return false;
            }
            ChatEvent::Compacted { summary, kept } => {
                if let Some(id) = self.live {
                    self.tree.record_summary(id, summary, kept);
                    self.changed = true;
                }
                return false;
            }
            ChatEvent::Injected(text) => {
                self.queue.taken_in(&text);
                self.streaming = false;
                self.live_entries().push(Entry::User {
                    goal: text.clone(),
                    input: String::new(),
                });
                self.sent.push(text);
                return false;
            }
            ChatEvent::Goal(goal) => {
                self.tree.set_goal(Some(goal));
                self.changed = true;
                return false;
            }
            ChatEvent::Checking(on) => {
                self.checking = on;
                return false;
            }
            ChatEvent::TurnFinished => {
                self.finish_turn();
                return true;
            }
            ChatEvent::Info(text) => Entry::Info(text),
            ChatEvent::ToolCall { name, arguments } => Entry::ToolCall { name, arguments },
            ChatEvent::ToolResult { name, output } => Entry::ToolResult { name, output },
            ChatEvent::Error(text) => Entry::Error(text),
        };
        self.streaming = false;
        self.live_entries().push(entry);
        false
    }

    /// Shows the plan card where the live reply has got to.
    fn show_plan(&mut self, mut plan: CodePlan) {
        self.changed = true;
        plan.anchor = self.live.map(|id| (id, self.tree.turn(id).entries.len()));
        self.plan = Some(plan);
    }

    fn add_message(&mut self, message: Message) {
        if let Some(id) = self.live {
            self.tree.turn_mut(id).messages.push(message);
            self.changed = true;
        }
    }

    fn finish_turn(&mut self) {
        if let Some(id) = self.live.take() {
            self.tree.turn_mut(id).unfinished = false;
            self.changed = true;
        }
        self.pending = None;
        self.plan = self.plan.take().filter(|plan| !plan.awaiting);
        self.tracker.finished();
        self.busy = false;
        self.streaming = false;
        self.checking = false;
    }

    /// The finish check is deciding whether the reply really finished.
    pub fn goal(&self) -> Option<&Goal> {
        self.tree.goal()
    }

    /// The goal the user edited; the next request uses it.
    pub fn set_goal(&mut self, goal: Option<Goal>) {
        if let Some(session) = &self.session {
            session.set_goal(goal.clone());
        }
        self.tree.set_goal(goal);
        self.changed = true;
    }

    pub fn is_checking(&self) -> bool {
        self.checking
    }

    fn live_entries(&mut self) -> &mut Vec<Entry> {
        self.changed = true;
        let id = self.live.unwrap_or_else(|| self.tree.last());
        &mut self.tree.turn_mut(id).entries
    }

    fn append_text(&mut self, text: &str) -> bool {
        let streaming = self.streaming;
        let entries = self.live_entries();
        match (streaming, entries.last_mut()) {
            (true, Some(Entry::Assistant(current))) => current.push_str(text),
            _ => entries.push(Entry::Assistant(text.to_string())),
        }
        self.streaming = true;
        false
    }

    fn append_thinking(&mut self, text: &str) -> bool {
        let streaming = self.streaming;
        let entries = self.live_entries();
        match (streaming, entries.last_mut()) {
            (true, Some(Entry::Thinking(current))) => current.push_str(text),
            _ => entries.push(Entry::Thinking(text.to_string())),
        }
        self.streaming = true;
        false
    }

    /// Sends `text` as a new turn under `parent`: the next message, an edit or a retry.
    fn send(&mut self, parent: usize, text: String, ctx: &egui::Context, settings: &Settings) {
        self.drop_finished_todos();
        let history = self.history(parent);
        let model_text = self.with_notes(&text);
        self.session(settings, ctx).send(history, model_text);
        let id = self.tree.add(parent, &text);
        self.start_live(id);
        self.editing = None;
        self.sent.push(text);
        self.last_send = Some((settings.clone(), ctx.clone()));
    }

    /// A list finished in an earlier message is dropped, so the next reply starts without it.
    fn drop_finished_todos(&mut self) {
        if self.todos.is_empty() || crate::code::todo::next_open(&self.todos).is_some() {
            return;
        }
        self.todos.clear();
        if let Some(session) = &self.session {
            session.set_todos(Vec::new());
        }
    }

    /// The session with this view's switches applied; a new one also gets the chat's goal.
    /// Changed settings start a new one, so a new model or server applies to open chats.
    fn session(&mut self, settings: &Settings, ctx: &egui::Context) -> &ChatSession {
        let place = (self.workspace.clone(), self.project.clone());
        let goal = self.tree.goal().cloned();
        let plan = self.plan.as_ref().and_then(CodePlan::pinned);
        let todos = self.todos.clone();
        if self
            .session_settings
            .as_ref()
            .is_some_and(|old| !old.same_for_worker(settings))
        {
            self.session = None;
        }
        let started = &mut self.session_settings;
        let session = self.session.get_or_insert_with(|| {
            *started = Some(settings.clone());
            let session = start(settings, place, ctx);
            session.set_goal(goal);
            session.set_plan(plan);
            session.set_todos(todos);
            session
        });
        session.set_plan_first(plan_first(self.plan_first, settings));
        session.set_approvals(self.approvals);
        session.set_paused(self.paused);
        session
    }

    #[cfg(test)]
    fn session_model(&self) -> Option<&str> {
        let settings = self.session_settings.as_ref()?;
        Some(settings.provider().model.as_str())
    }

    /// The conversation up to `parent` as the worker gets it.
    fn history(&self, parent: usize) -> History {
        let mut messages = self.seed.clone();
        messages.extend(self.tree.history(parent));
        History {
            messages,
            fixed: self.seed.len(),
            archive: self.tree.replaced(parent),
        }
    }

    /// Sends the next queued message once the reply ended, unless paused.
    fn send_queued(&mut self) {
        if !self.paused {
            self.send_next();
        }
    }

    /// Sends the next queued message if nothing waits on the user.
    fn send_next(&mut self) {
        if self.busy || self.awaiting_plan() || self.pending.is_some() {
            return;
        }
        let Some((settings, ctx)) = self.last_send.clone() else {
            return;
        };
        if let Some(text) = self.queue.next() {
            self.send(self.tree.last(), text, &ctx, &settings);
        }
    }

    /// The user's messages sent since the last call, queued ones included.
    pub fn take_sent(&mut self) -> Vec<String> {
        std::mem::take(&mut self.sent)
    }

    /// Resumes turn `id`, which stopped at the tool turn limit or was cut off; its reply keeps
    /// growing. A turn saved before its message reached the model sends the message again.
    fn continue_reply(&mut self, id: usize, ctx: &egui::Context, settings: &Settings) {
        let history = self.history(id);
        let unsent = self.tree.turn(id).messages.is_empty();
        let text = unsent.then(|| self.with_notes(&self.tree.turn(id).text.clone()));
        let session = self.session(settings, ctx);
        match text {
            Some(text) => session.send(history, text),
            None => session.continue_reply(history),
        }
        self.tree.turn_mut(id).stopped = false;
        self.start_live(id);
    }

    /// Turn `id` receives the reply from now on; it is saved right away, marked unfinished.
    fn start_live(&mut self, id: usize) {
        self.tree.turn_mut(id).unfinished = true;
        self.live = Some(id);
        self.changed = true;
        self.busy = true;
        self.streaming = false;
    }

    /// The text the model gets: the message plus any pending notes.
    fn with_notes(&mut self, text: &str) -> String {
        let notes = std::mem::take(&mut self.notes);
        if notes.is_empty() {
            return text.to_string();
        }
        format!("{text}\n\n[{}]", notes.join(" "))
    }

    /// The conversation plus a spinner while waiting for the first words of a reply.
    /// Returns the text of a message sent from it (an edit or a retry).
    pub fn show_entries(&mut self, ui: &mut egui::Ui, settings: &Settings) -> Option<String> {
        transcript::entry_list(ui, &self.prelude, 0);
        let mut plan_answer = None;
        let anchor = self.plan.as_ref().and_then(|plan| plan.anchor);
        let plan = &mut self.plan;
        let mut draw_plan = |ui: &mut egui::Ui| {
            plan_answer = plan.as_mut().and_then(|plan| plan.show(ui));
        };
        let inline = anchor.map(|(turn, index)| Inline {
            turn,
            index,
            draw: &mut draw_plan,
        });
        let action = chat_turns::show(
            ui,
            &self.tree,
            self.busy,
            &mut self.editing,
            inline,
            &mut self.shown_turns,
        );
        if self.checking {
            transcript::checking(ui);
        } else if let Some(text) = self.spinner() {
            transcript::working(ui, text);
        }
        if let Some(answer) = plan_answer {
            self.answer_plan(answer);
        }
        self.apply(action?, ui.ctx(), settings)
    }

    /// The spinner text while waiting for the first words of a reply; none while paused.
    fn spinner(&self) -> Option<&'static str> {
        (self.busy && !self.streaming && !self.paused).then_some("thinking...")
    }

    fn apply(
        &mut self,
        action: TurnAction,
        ctx: &egui::Context,
        settings: &Settings,
    ) -> Option<String> {
        let (parent, text) = match action {
            TurnAction::Switch(id, step) => {
                self.tree.switch(id, step);
                self.changed = true;
                return None;
            }
            TurnAction::Continue(id) => {
                self.continue_reply(id, ctx, settings);
                return None;
            }
            // The last turn retries its final reply in place; an earlier one branches, so the
            // turns after it keep the reply they were built on.
            TurnAction::Retry(id) if id == self.tree.last() => {
                self.tree.turn_mut(id).drop_last_reply();
                self.continue_reply(id, ctx, settings);
                return None;
            }
            TurnAction::Retry(id) => (self.tree.parent(id), self.tree.turn(id).text.clone()),
            TurnAction::Edit(id, text) => (self.tree.parent(id), text),
        };
        self.send(parent, text.clone(), ctx, settings);
        Some(text)
    }

    /// Draws the input box; returns the message when one was sent.
    pub fn show_input(
        &mut self,
        ui: &mut egui::Ui,
        id: &str,
        settings: &Settings,
    ) -> Option<String> {
        self.refresh_last_send(settings);
        self.show_queue(ui);
        let input_id = Id::new(id);
        let focused = ui.memory(|m| m.has_focus(input_id));
        let enter = focused && ui.input_mut(keys::take_submit);
        let discussing = self.awaiting_plan();
        let running = self.busy && !discussing;
        let queueing = running || (self.paused && !discussing);
        let controls = (running, self.paused);
        let clicked = match input_box(ui, input_id, &mut self.draft, controls) {
            InputAction::Send => true,
            InputAction::Control(Control::Stop) => {
                self.interrupt();
                false
            }
            InputAction::Control(Control::TogglePause) => {
                self.toggle_pause();
                false
            }
            InputAction::None => false,
        };
        if !(enter || clicked) || self.draft.trim().is_empty() {
            return None;
        }
        let text = std::mem::take(&mut self.draft).trim().to_string();
        if queueing {
            self.queue.push(text);
            return None;
        }
        if discussing {
            self.discuss_plan(text.clone());
        } else {
            self.send(self.tree.last(), text.clone(), ui.ctx(), settings);
        }
        Some(text)
    }

    /// Queued messages go out with the current settings, not those of the last send.
    fn refresh_last_send(&mut self, settings: &Settings) {
        if let Some((sent_with, _)) = &mut self.last_send {
            if !sent_with.same_for_worker(settings) {
                *sent_with = settings.clone();
            }
        }
    }

    /// Queued messages above the input, with "send now" and remove.
    fn show_queue(&mut self, ui: &mut egui::Ui) {
        if self.queue.is_empty() {
            return;
        }
        match self.queue.show(ui) {
            Some(QueueAction::SendNow(index)) => self.send_now(index),
            Some(QueueAction::Remove(index)) => self.queue.remove(index),
            None => {}
        }
    }

    /// Slips a queued message into the reply in progress, or sends it if the reply ended.
    fn send_now(&mut self, index: usize) {
        match (&self.session, self.busy) {
            (Some(session), true) => {
                if let Some(text) = self.queue.send_now(index) {
                    session.inject(text);
                }
            }
            _ => {
                if let Some(text) = self.queue.send_now(index) {
                    self.queue.taken_in(&text);
                    self.queue.push_front(text);
                }
                self.set_paused(false);
                self.send_next();
            }
        }
    }

    pub fn awaiting_plan(&self) -> bool {
        self.plan.as_ref().is_some_and(|plan| plan.awaiting)
    }

    /// Sends a question or change request about the waiting plan instead of a new message.
    fn discuss_plan(&mut self, text: String) {
        if let Some(answer) = self.plan.as_mut().map(|plan| plan.discuss(text)) {
            self.answer_plan(answer);
        }
    }
}

/// Plan before changes only holds while code mode may use `propose_plan`.
fn plan_first(wanted: bool, settings: &Settings) -> bool {
    wanted
        && settings
            .tools
            .is_on(ToolMode::Code, crate::code::plan::PROPOSE_PLAN)
}

/// Starts the worker; `place` is the code-mode folder and the memory project.
fn start(
    settings: &Settings,
    (workspace, project): (Option<PathBuf>, Option<String>),
    ctx: &egui::Context,
) -> ChatSession {
    ChatSession::start(settings.clone(), workspace, project, ctx.clone())
}

enum InputAction {
    Send,
    Control(Control),
    None,
}

/// While a reply runs (`busy`), the button queues the message and pause and stop show next to
/// it; pause stays while `paused` so the held queue can be resumed.
fn input_box(
    ui: &mut egui::Ui,
    id: Id,
    draft: &mut String,
    (busy, paused): (bool, bool),
) -> InputAction {
    widgets::input_frame()
        .show(ui, |ui| {
            let edit = ui.add(
                egui::TextEdit::multiline(draft)
                    .id(id)
                    .hint_text("Message the model…")
                    .frame(false)
                    .desired_rows(2)
                    .desired_width(ui.available_width()),
            );
            edit_menu::attach(&edit, draft);
            dictation::attach(ui.ctx(), id, &edit, draft);
            ui.add_space(4.0);
            let tip = if busy || paused {
                "queue (enter)"
            } else {
                "send (enter)"
            };
            let (send, control) = widgets::input_actions(ui, |ui| {
                let send = widgets::send_button(ui).on_hover_text(tip).clicked();
                dictation::mic_button(ui, id);
                (send, run_controls::show_right_to_left(ui, busy, paused))
            });
            match (send, control) {
                (true, _) => InputAction::Send,
                (false, Some(control)) => InputAction::Control(control),
                (false, None) => InputAction::None,
            }
        })
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_off_propose_plan_skips_plan_first() {
        let mut settings = Settings::default();
        assert!(plan_first(true, &settings));
        assert!(!plan_first(false, &settings));
        let plan_tool = crate::code::plan::PROPOSE_PLAN;
        settings.tools.set(ToolMode::Code, plan_tool, false);
        assert!(!plan_first(true, &settings));
    }

    /// A list finished in an earlier message showed again while the next reply ran.
    #[test]
    fn a_finished_todo_list_is_dropped_when_the_next_message_starts() {
        use crate::code::todo::{self, Status};
        let mut view = ChatView {
            todos: todo::from_steps(&["a".into(), "b".into()]),
            ..Default::default()
        };
        view.drop_finished_todos();
        assert_eq!(view.todos.len(), 2, "an open list stays");
        view.todos
            .iter_mut()
            .for_each(|t| t.status = Status::Completed);
        view.drop_finished_todos();
        assert!(view.todos.is_empty());
    }

    fn answered(tree: &mut ChatTree, parent: usize, text: &str, reply: Entry) -> usize {
        let id = tree.add(parent, text);
        tree.turn_mut(id).entries.push(reply);
        id
    }

    #[test]
    fn last_reply_is_the_answer_on_the_shown_branch() {
        let mut tree = ChatTree::default();
        let first = answered(&mut tree, 0, "one", Entry::Assistant("old".into()));
        let second = answered(&mut tree, first, "two", Entry::Assistant(" new ".into()));
        let view = ChatView::default().with_tree(tree.clone());
        assert_eq!(view.last_reply().as_deref(), Some("new"));
        tree.switch(second, 0);
        answered(
            &mut tree,
            first,
            "two again",
            Entry::Assistant("other".into()),
        );
        let view = ChatView::default().with_tree(tree);
        assert_eq!(view.last_reply().as_deref(), Some("other"));
    }

    #[test]
    fn a_message_while_the_plan_waits_discusses_it() {
        let mut tree = ChatTree::default();
        let id = tree.add(0, "fix it");
        let mut view = ChatView::default().with_tree(tree);
        view.start_live(id);
        view.handle(ChatEvent::Plan(crate::code::plan::Proposal {
            steps: vec!["edit".into()],
            ..Default::default()
        }));
        assert!(view.awaiting_plan());
        view.discuss_plan("why?".into());
        assert!(view.plan.is_none());
        let shown = view.tree().turn(id).entries.last();
        assert!(matches!(shown, Some(Entry::User { goal, .. }) if goal == "why?"));
        assert_eq!(view.tree().last(), id, "no new turn is started");
    }

    #[test]
    fn input_box_does_not_widen_the_sidebar() {
        let mut draft = "a long message ".repeat(20);
        let widths = crate::ui::sidebar::tests::panel_widths(5, |ui| {
            input_box(ui, Id::new("test_input"), &mut draft, (true, true));
        });
        assert!(widths[4] <= 330.0, "panel grew: {widths:?}");
    }

    #[test]
    fn the_stop_button_stays_inside_the_input_box() {
        let mut draft = String::new();
        crate::ui::sidebar::tests::assert_fits(|ui| {
            input_box(ui, Id::new("fit_input"), &mut draft, (true, false));
        });
    }

    #[test]
    fn a_message_sent_now_shows_in_the_reply_and_counts_as_sent() {
        let mut tree = ChatTree::default();
        let id = tree.add(0, "fix it");
        let mut view = ChatView::default().with_tree(tree);
        view.live = Some(id);
        view.queue.push("also the docs".into());
        let text = view.queue.send_now(0).unwrap();
        view.handle(ChatEvent::Injected(text));
        view.handle(ChatEvent::TurnFinished);
        view.queue.reply_ended();
        assert!(view.queue.is_empty(), "taken in, not queued again");
        let shown = matches!(
            view.tree().turn(id).entries.last(),
            Some(Entry::User { goal, .. }) if goal == "also the docs"
        );
        assert!(shown);
        assert_eq!(view.take_sent(), ["also the docs"]);
    }

    #[test]
    fn queued_messages_survive_closing_and_reopening_the_chat() {
        let mut view = ChatView::default();
        view.queue.push("later".into());
        view.poll();
        assert!(view.take_changed(), "the queue change is saved");
        let json = serde_json::to_string(view.tree()).unwrap();
        let mut reopened = ChatView::default().with_tree(serde_json::from_str(&json).unwrap());
        assert!(reopened.is_paused(), "waits for play");
        assert_eq!(reopened.queue.next().as_deref(), Some("later"));
    }

    #[test]
    fn a_paused_reply_shows_no_thinking_spinner() {
        let mut view = ChatView {
            busy: true,
            ..ChatView::default()
        };
        assert_eq!(view.spinner(), Some("thinking..."));
        view.paused = true;
        assert_eq!(view.spinner(), None);
    }

    #[test]
    fn a_new_model_in_settings_is_used_by_an_open_chat() {
        let mut settings = Settings::default();
        settings.providers[0].base_url = "http://127.0.0.1:9".into();
        settings.providers[0].model = "old".into();
        let ctx = egui::Context::default();
        let mut view = ChatView::default();
        view.session(&settings, &ctx);
        settings.providers[0].model = "new".into();
        view.session(&settings, &ctx);
        assert_eq!(view.session_model(), Some("new"));
    }

    #[test]
    fn a_paused_chat_holds_its_queue_after_the_reply() {
        let mut settings = Settings::default();
        // Nowhere, in case the queue sends after all.
        settings.providers[0].base_url = "http://127.0.0.1:9".into();
        let mut view = ChatView {
            last_send: Some((settings, egui::Context::default())),
            ..ChatView::default()
        };
        view.queue.push("next".into());
        view.toggle_pause();
        view.send_queued();
        assert!(view.is_paused());
        assert!(view.session.is_none() && !view.is_busy(), "nothing sent");
        assert_eq!(view.queue.next().as_deref(), Some("next"));
    }

    #[test]
    fn a_compacted_reply_sends_the_summary_from_then_on() {
        let mut tree = ChatTree::default();
        let id = tree.add(0, "fix it");
        let mut view = ChatView::default().with_tree(tree);
        view.live = Some(id);
        for text in ["fix it", "reading", "found it"] {
            view.handle(ChatEvent::Message(Message::user(text)));
        }
        view.handle(ChatEvent::Compacted {
            summary: "read the file".into(),
            kept: 1,
        });
        view.handle(ChatEvent::TurnFinished);
        let history = view.tree().history(id);
        assert_eq!(history.len(), 2);
        assert!(history[0].content.ends_with("read the file"));
        assert_eq!(history[1].content, "found it");
    }

    #[test]
    fn a_stopped_reply_is_marked_and_continued_in_the_same_turn() {
        let mut tree = ChatTree::default();
        let id = tree.add(0, "fix it");
        let mut view = ChatView::default().with_tree(tree);
        view.live = Some(id);
        view.handle(ChatEvent::Message(Message::user("fix it")));
        view.handle(ChatEvent::LimitReached);
        view.handle(ChatEvent::TurnFinished);
        assert!(view.tree().turn(id).stopped);
        view.live = Some(id);
        view.handle(ChatEvent::Text("done".into()));
        view.handle(ChatEvent::Message(Message::assistant("done")));
        view.handle(ChatEvent::TurnFinished);
        assert_eq!(view.tree().turn(id).messages.len(), 2);
        assert_eq!(view.last_reply().as_deref(), Some("done"));
    }

    #[test]
    fn a_reply_in_progress_is_saved_as_it_streams() {
        let mut tree = ChatTree::default();
        let id = tree.add(0, "hi");
        let mut view = ChatView::default().with_tree(tree);
        view.live = Some(id);
        view.handle(ChatEvent::Text("hel".into()));
        assert!(view.take_changed());
        view.handle(ChatEvent::ToolCall {
            name: "read_file".into(),
            arguments: "{}".into(),
        });
        assert!(view.take_changed());
        view.handle(ChatEvent::TurnFinished);
        assert!(!view.tree().turn(id).unfinished);
    }

    #[test]
    fn model_messages_are_kept_as_they_happen() {
        let mut tree = ChatTree::default();
        let id = tree.add(0, "hi");
        let mut view = ChatView::default().with_tree(tree);
        view.live = Some(id);
        view.handle(ChatEvent::Message(Message::user("hi")));
        assert_eq!(view.tree().turn(id).messages.len(), 1);
        assert!(view.take_changed());
        view.handle(ChatEvent::TurnFinished);
        assert_eq!(view.tree().turn(id).messages.len(), 1);
    }

    #[test]
    fn a_goal_from_the_worker_is_kept_with_the_chat_and_saved() {
        let mut view = ChatView::default();
        let goal = Goal::first("write tests");
        view.handle(ChatEvent::Goal(goal.clone()));
        assert_eq!(view.goal(), Some(&goal));
        assert!(view.take_changed());
        let saved: ChatTree =
            serde_json::from_str(&serde_json::to_string(view.tree()).unwrap()).unwrap();
        assert_eq!(saved.goal(), Some(&goal));
    }

    #[test]
    fn an_edited_goal_is_saved() {
        let mut view = ChatView::default();
        view.set_goal(Some(Goal::first("edited")));
        assert_eq!(view.goal().map(|g| g.text.as_str()), Some("edited"));
        assert!(view.take_changed());
    }

    #[test]
    fn starting_a_reply_marks_the_turn_unfinished_and_saves_it() {
        let mut tree = ChatTree::default();
        let id = tree.add(0, "hi");
        let mut view = ChatView::default().with_tree(tree);
        view.start_live(id);
        assert!(view.tree().turn(id).unfinished);
        assert!(view.take_changed());
    }

    #[test]
    fn last_reply_falls_back_to_the_error() {
        let mut tree = ChatTree::default();
        answered(&mut tree, 0, "q", Entry::Error("down".into()));
        let view = ChatView::default().with_tree(tree);
        assert_eq!(view.last_reply().as_deref(), Some("Error: down"));
        assert!(ChatView::default().last_reply().is_none());
    }
}
