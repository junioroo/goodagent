use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use serde_json::Value;

use super::plan::{self, PROPOSE_PLAN, STEP_DONE};
use super::risk::{self, Risk};
use super::{CodeTools, FileChange, RUN_COMMAND};
use crate::tools;

/// Something the worker needs the user to see or answer.
pub enum Request {
    /// A file change or command; `risk` is set for commands.
    Change {
        name: String,
        arguments: String,
        risk: Option<Risk>,
        /// The file before and after, for writes and edits.
        preview: Option<FileChange>,
    },
    /// A file was written; recorded so the user can see the diff and roll it back.
    Changed(FileChange),
    Plan(plan::Proposal),
    /// A plan approved without asking (vibe mode); shown, no answer needed.
    PlanApproved(plan::Proposal),
    StepDone(usize),
}

pub enum Answer {
    Approve,
    Deny,
    /// The plan was approved, possibly with edited steps and notes.
    Plan(plan::Review),
    /// The user asked about the plan or wants changes; it stays unapproved.
    Discuss(plan::Review),
}

/// What runs without asking the user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Approvals {
    /// Every file change and command asks.
    #[default]
    Manual,
    /// File changes and risk-none commands run on their own.
    Auto,
    /// Everything runs on its own, and plans are approved as proposed.
    Vibe,
}

impl Approvals {
    pub const ALL: [Approvals; 3] = [Approvals::Manual, Approvals::Auto, Approvals::Vibe];

    pub fn name(self) -> &'static str {
        match self {
            Approvals::Manual => "manual",
            Approvals::Auto => "auto",
            Approvals::Vibe => "vibe",
        }
    }

    fn skips_asking(self, risk: Option<Risk>) -> bool {
        match self {
            Approvals::Manual => false,
            Approvals::Auto => risk.is_none_or(|r| r == Risk::None),
            Approvals::Vibe => true,
        }
    }
}

/// Switches the UI can flip while a turn runs.
#[derive(Clone, Default)]
pub struct CodeFlags {
    /// Propose a plan before changing anything.
    pub plan_first: Arc<AtomicBool>,
    /// An `Approvals` index.
    approvals: Arc<AtomicU8>,
    /// The latest approved plan; the UI sets it for a reopened chat.
    plan: Arc<Mutex<Option<plan::Pinned>>>,
}

impl CodeFlags {
    pub fn approvals(&self) -> Approvals {
        let index = self.approvals.load(Ordering::Relaxed) as usize;
        Approvals::ALL.get(index).copied().unwrap_or_default()
    }

    pub fn set_approvals(&self, approvals: Approvals) {
        self.approvals.store(approvals as u8, Ordering::Relaxed);
    }

    pub fn plan(&self) -> Option<plan::Pinned> {
        self.plan.lock().ok().and_then(|plan| plan.clone())
    }

    pub fn set_plan(&self, pinned: Option<plan::Pinned>) {
        if let Ok(mut plan) = self.plan.lock() {
            *plan = pinned;
        }
    }

    fn mark_step_done(&self, index: usize) {
        if let Ok(mut plan) = self.plan.lock() {
            if let Some(plan) = plan.as_mut() {
                plan.mark_done(index);
            }
        }
    }
}

/// Code tools for one folder plus the plan-first and auto rules.
pub struct Workspace {
    tools: CodeTools,
    flags: CodeFlags,
    plan_required: bool,
    plan_approved: bool,
    /// Sent on to an open step and no step was marked done since.
    nudged: bool,
}

impl Workspace {
    pub fn new(root: PathBuf, flags: CodeFlags) -> Self {
        Self {
            tools: CodeTools::new(root),
            flags,
            plan_required: false,
            plan_approved: false,
            nudged: false,
        }
    }

    /// The folder the code tools work in.
    pub fn root(&self) -> &std::path::Path {
        &self.tools.root
    }

    /// The latest approved plan with its done steps, for every request.
    pub fn plan_note(&self) -> Option<String> {
        self.flags.plan().map(|plan| plan.note())
    }

    /// The next open step of this turn's approved plan (index and text), when the model ended a
    /// reply before it; only once until another step is marked done, so the model can stop.
    pub fn next_step(&mut self) -> Option<(usize, String)> {
        if !self.plan_approved || self.nudged {
            return None;
        }
        let plan = self.flags.plan()?;
        let index = plan.next_open()?;
        self.nudged = true;
        Some((index, plan.steps[index].clone()))
    }

    pub fn handles(name: &str) -> bool {
        CodeTools::handles(name) || [PROPOSE_PLAN, STEP_DONE].contains(&name)
    }

    /// Starts a user turn; returns the message text the model should see.
    pub fn start_turn(&mut self, text: &str) -> String {
        self.plan_required = self.flags.plan_first.load(Ordering::Relaxed);
        self.plan_approved = false;
        self.nudged = false;
        if self.plan_required {
            format!("{text}{}", plan::PLAN_FIRST_NOTE)
        } else {
            text.to_string()
        }
    }

    pub fn call(
        &mut self,
        name: &str,
        raw: &str,
        mut ask: impl FnMut(Request) -> Answer,
    ) -> Result<String> {
        let arguments = tools::parse_arguments(raw)?;
        match name {
            PROPOSE_PLAN => Ok(self.propose(plan::proposal(&arguments)?, ask)),
            STEP_DONE => {
                let index = plan::step_index(&arguments)?;
                self.flags.mark_step_done(index);
                self.nudged = false;
                ask(Request::StepDone(index));
                Ok("Marked as done.".into())
            }
            _ if !CodeTools::needs_approval(name) => self.tools.call(name, &arguments),
            _ if self.plan_required && !self.plan_approved => Ok(plan::NOT_APPROVED.into()),
            _ => self.change(name, raw, &arguments, ask),
        }
    }

    /// Runs a change: automatically when auto mode allows it, otherwise after the user approves.
    fn change(
        &mut self,
        name: &str,
        raw: &str,
        arguments: &Value,
        mut ask: impl FnMut(Request) -> Answer,
    ) -> Result<String> {
        let risk = (name == RUN_COMMAND).then(|| command_risk(arguments));
        let preview = self.tools.preview(name, arguments)?;
        if self.flags.approvals().skips_asking(risk) {
            let output = self.run_change(name, arguments, preview, &mut ask)?;
            return Ok(format!("{}\n{output}", auto_note(risk)));
        }
        let request = Request::Change {
            name: name.to_string(),
            arguments: raw.to_string(),
            risk,
            preview: preview.clone(),
        };
        match ask(request) {
            Answer::Approve => self.run_change(name, arguments, preview, &mut ask),
            _ => Ok("Denied by the user.".into()),
        }
    }

    fn run_change(
        &mut self,
        name: &str,
        arguments: &Value,
        preview: Option<FileChange>,
        ask: &mut impl FnMut(Request) -> Answer,
    ) -> Result<String> {
        let output = self.tools.call(name, arguments)?;
        if let Some(change) = preview {
            ask(Request::Changed(change));
        }
        Ok(output)
    }

    fn approve(&mut self, proposal: plan::Proposal) {
        self.plan_approved = true;
        self.flags.set_plan(Some(plan::Pinned::new(proposal)));
    }

    fn propose(
        &mut self,
        proposal: plan::Proposal,
        mut ask: impl FnMut(Request) -> Answer,
    ) -> String {
        if self.flags.approvals() == Approvals::Vibe {
            ask(Request::PlanApproved(proposal.clone()));
            let review = plan::Review {
                title: proposal.title.clone(),
                description: proposal.description.clone(),
                steps: proposal.steps.clone(),
                ..Default::default()
            };
            self.approve(proposal);
            return plan::approved_reply(&review);
        }
        match ask(Request::Plan(proposal)) {
            Answer::Plan(review) => {
                self.approve(review.plan());
                plan::approved_reply(&review)
            }
            Answer::Discuss(review) => plan::discuss_reply(&review),
            _ => plan::REJECTED.into(),
        }
    }
}

fn command_risk(arguments: &Value) -> Risk {
    let command = arguments["command"].as_str().unwrap_or_default();
    let declared = arguments["risk"].as_str().and_then(Risk::parse);
    risk::assess(command, declared)
}

fn auto_note(risk: Option<Risk>) -> String {
    match risk {
        Some(risk) => format!("[auto-approved, risk: {}]", risk.name()),
        None => "[auto-approved]".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(plan_first: bool) -> Workspace {
        with_flags(plan_first, false)
    }

    fn with_flags(plan_first: bool, auto: bool) -> Workspace {
        let approvals = if auto {
            Approvals::Auto
        } else {
            Approvals::Manual
        };
        with_approvals(plan_first, approvals)
    }

    fn with_approvals(plan_first: bool, approvals: Approvals) -> Workspace {
        let root = std::env::temp_dir().join("goodagent_workspace_test");
        let _ = std::fs::create_dir_all(&root);
        let flags = CodeFlags::default();
        flags.plan_first.store(plan_first, Ordering::Relaxed);
        flags.set_approvals(approvals);
        Workspace::new(root, flags)
    }

    #[test]
    fn vibe_approves_the_plan_and_every_change_without_asking() {
        let mut ws = with_approvals(true, Approvals::Vibe);
        ws.start_turn("go");
        let mut seen = Vec::new();
        let mut call = |name: &str, raw: &str| {
            ws.call(name, raw, |request| {
                seen.push(match request {
                    Request::PlanApproved(_) => "plan shown",
                    Request::Changed(_) => "change shown",
                    _ => "asked",
                });
                Answer::Deny
            })
            .unwrap()
        };
        let reply = call(PROPOSE_PLAN, r#"{"steps":["write the file"]}"#);
        assert!(reply.contains("approved"));
        let written = call("write_file", WRITE);
        assert!(written.starts_with("[auto-approved]"));
        let risky = call("run_command", r#"{"command":"echo hi","risk":"high"}"#);
        assert!(risky.starts_with("[auto-approved, risk: high]"));
        assert_eq!(seen, vec!["plan shown", "change shown"]);
    }

    #[test]
    fn the_approved_plan_is_pinned_with_its_done_steps() {
        let mut ws = with_approvals(true, Approvals::Vibe);
        ws.start_turn("go");
        assert_eq!(ws.plan_note(), None);
        let steps = r#"{"steps":["read the code","write the fix"]}"#;
        ws.call(PROPOSE_PLAN, steps, |_| Answer::Deny).unwrap();
        ws.call(STEP_DONE, r#"{"step":1}"#, |_| Answer::Deny)
            .unwrap();
        ws.start_turn("next message");
        let note = ws.plan_note().expect("kept across turns");
        assert!(note.contains("1. [done] read the code"), "{note}");
        assert!(note.contains("2. [ ] write the fix"), "{note}");
    }

    #[test]
    fn an_open_step_of_the_approved_plan_is_started_next() {
        let mut ws = with_approvals(true, Approvals::Vibe);
        ws.start_turn("go");
        let steps = r#"{"steps":["read the code","write the fix"]}"#;
        ws.call(PROPOSE_PLAN, steps, |_| Answer::Deny).unwrap();
        ws.call(STEP_DONE, r#"{"step":1}"#, |_| Answer::Deny)
            .unwrap();
        assert_eq!(ws.next_step(), Some((1, "write the fix".into())));
        assert_eq!(ws.next_step(), None, "no progress since");
        ws.call(STEP_DONE, r#"{"step":2}"#, |_| Answer::Deny)
            .unwrap();
        assert_eq!(ws.next_step(), None, "all steps done");
    }

    #[test]
    fn a_plan_from_an_earlier_turn_is_not_continued() {
        let mut ws = with_approvals(true, Approvals::Vibe);
        ws.start_turn("go");
        ws.call(PROPOSE_PLAN, r#"{"steps":["a","b"]}"#, |_| Answer::Deny)
            .unwrap();
        ws.start_turn("an unrelated question");
        assert_eq!(ws.next_step(), None);
    }

    /// Runs a call and returns its output and whether the user was asked.
    fn run(ws: &mut Workspace, name: &str, raw: &str) -> (String, bool) {
        let mut asked = false;
        let output = ws
            .call(name, raw, |_| {
                asked = true;
                Answer::Deny
            })
            .unwrap();
        (output, asked)
    }

    #[test]
    fn auto_runs_risk_none_commands_and_file_edits() {
        let mut ws = with_flags(false, true);
        ws.start_turn("go");
        let (output, asked) = run(
            &mut ws,
            "run_command",
            r#"{"command":"echo hi","risk":"none"}"#,
        );
        assert!(!asked);
        assert!(output.starts_with("[auto-approved, risk: none]"));
        let (_, asked) = run(&mut ws, "write_file", WRITE);
        assert!(asked, "the change is reported");
    }

    #[test]
    fn approved_writes_are_previewed_and_reported() {
        let mut ws = with_flags(false, false);
        ws.start_turn("go");
        let mut seen = Vec::new();
        ws.call("write_file", WRITE, |request| {
            seen.push(match request {
                Request::Change { preview, .. } => format!("ask {}", preview.unwrap().after),
                Request::Changed(change) => format!("changed {}", change.path),
                _ => "other".into(),
            });
            Answer::Approve
        })
        .unwrap();
        assert_eq!(seen, vec!["ask x", "changed plan_test.txt"]);
    }

    #[test]
    fn auto_still_asks_for_risky_or_undeclared_commands() {
        let mut ws = with_flags(false, true);
        ws.start_turn("go");
        for raw in [
            r#"{"command":"echo hi","risk":"low"}"#,
            r#"{"command":"echo hi"}"#,
            r#"{"command":"rm -rf x","risk":"none"}"#,
        ] {
            let (output, asked) = run(&mut ws, "run_command", raw);
            assert!(asked, "{raw}");
            assert_eq!(output, "Denied by the user.");
        }
    }

    #[test]
    fn manual_asks_even_for_risk_none() {
        let mut ws = with_flags(false, false);
        ws.start_turn("go");
        let (_, asked) = run(
            &mut ws,
            "run_command",
            r#"{"command":"echo hi","risk":"none"}"#,
        );
        assert!(asked);
    }

    const WRITE: &str = r#"{"path":"plan_test.txt","content":"x"}"#;

    #[test]
    fn plan_first_blocks_changes_until_a_plan_is_approved() {
        let mut ws = workspace(true);
        ws.start_turn("fix it");
        let blocked = ws.call("write_file", WRITE, |_| Answer::Approve).unwrap();
        assert_eq!(blocked, plan::NOT_APPROVED);
        let plan = r#"{"steps":["write the file"]}"#;
        let reply = ws
            .call(PROPOSE_PLAN, plan, |_| Answer::Plan(review(&["edited"])))
            .unwrap();
        assert!(reply.contains("1. edited"));
        let written = ws.call("write_file", WRITE, |_| Answer::Approve).unwrap();
        assert!(written.starts_with("Wrote"));
    }

    fn review(steps: &[&str]) -> plan::Review {
        plan::Review {
            steps: steps.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn discussing_a_plan_keeps_changes_blocked() {
        let mut ws = workspace(true);
        ws.start_turn("fix it");
        let plan = r#"{"steps":["write the file"]}"#;
        let discuss = Answer::Discuss(plan::Review {
            message: "why this file?".into(),
            ..review(&["write the file"])
        });
        let mut answers = vec![discuss].into_iter();
        let reply = ws
            .call(PROPOSE_PLAN, plan, |_| answers.next().unwrap())
            .unwrap();
        assert!(reply.contains("why this file?"));
        let blocked = ws.call("write_file", WRITE, |_| Answer::Approve).unwrap();
        assert_eq!(blocked, plan::NOT_APPROVED);
    }

    #[test]
    fn without_plan_first_changes_only_need_approval() {
        let mut ws = workspace(false);
        assert_eq!(ws.start_turn("hi"), "hi");
        let denied = ws.call("write_file", WRITE, |_| Answer::Deny).unwrap();
        assert_eq!(denied, "Denied by the user.");
    }

    #[test]
    fn a_new_turn_needs_a_new_plan() {
        let mut ws = workspace(true);
        ws.start_turn("one");
        let plan = r#"{"steps":["a"]}"#;
        ws.call(PROPOSE_PLAN, plan, |_| Answer::Plan(review(&["a"])))
            .unwrap();
        ws.start_turn("two");
        let blocked = ws.call("write_file", WRITE, |_| Answer::Approve).unwrap();
        assert_eq!(blocked, plan::NOT_APPROVED);
    }
}
