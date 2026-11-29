//! The code-mode file and command tools for agent steps, inside the run's own folder.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use crate::code::{Answer, CodeFlags, FileChange, Request, Risk, Workspace};

/// A file change or command waiting for the user's approval.
pub struct ChangeRequest {
    pub name: String,
    pub arguments: String,
    pub risk: Option<Risk>,
    pub preview: Option<FileChange>,
}

pub struct AgentCode {
    workspace: Workspace,
    folder: PathBuf,
    /// The user's answers to change requests: true approves.
    verdicts: Receiver<bool>,
}

const VERDICT_POLL: Duration = Duration::from_millis(200);

impl AgentCode {
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn new(folder: PathBuf, flags: CodeFlags, verdicts: Receiver<bool>) -> Self {
        let _ = std::fs::create_dir_all(&folder);
        Self {
            workspace: Workspace::new(folder.clone(), flags),
            folder,
            verdicts,
        }
    }

    /// Tells the planner and the executor about the tools and where they work.
    pub fn note(&self) -> String {
        folder_note(&self.folder)
    }

    /// Runs a code tool; changes the approvals setting does not cover go to `show` and wait.
    pub fn call(
        &mut self,
        name: &str,
        raw: &str,
        cancel: &AtomicBool,
        mut show: impl FnMut(ChangeRequest),
    ) -> String {
        let verdicts = &self.verdicts;
        let ask = |request| match request {
            Request::Change {
                name,
                arguments,
                risk,
                preview,
            } => {
                while verdicts.try_recv().is_ok() {}
                show(ChangeRequest {
                    name,
                    arguments,
                    risk,
                    preview,
                });
                wait_verdict(verdicts, cancel)
            }
            Request::Plan(_) => Answer::Deny,
            _ => Answer::Approve,
        };
        self.workspace
            .call(name, raw, ask)
            .unwrap_or_else(|err| format!("Error: {err:#}"))
    }
}

fn folder_note(folder: &Path) -> String {
    format!(
        "Besides the listed tools, steps can use read_file (with offset and limit for large \
         files), list_dir, search, glob, write_file (with append for long files), edit_file and \
         run_command (with background for servers, then command_output and stop_command), and \
         task to hand a self-contained piece to a sub-agent with a fresh context. They \
         work in this run's folder `{}`; paths are relative to it.",
        folder.display()
    )
}

/// A stopped run counts as a denial.
fn wait_verdict(verdicts: &Receiver<bool>, cancel: &AtomicBool) -> Answer {
    while !cancel.load(Ordering::Relaxed) {
        match verdicts.recv_timeout(VERDICT_POLL) {
            Ok(true) => return Answer::Approve,
            Ok(false) => return Answer::Deny,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    Answer::Deny
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::Approvals;
    use std::sync::mpsc;

    const WRITE: &str = r#"{"path":"out.txt","content":"hi"}"#;

    fn agent_code(name: &str, approvals: Approvals) -> (AgentCode, mpsc::Sender<bool>, PathBuf) {
        let folder = std::env::temp_dir().join(format!("goodagent_agent_code_{name}"));
        let _ = std::fs::remove_dir_all(&folder);
        let flags = CodeFlags::default();
        flags.set_approvals(approvals);
        let (tx, rx) = mpsc::channel();
        (AgentCode::new(folder.clone(), flags, rx), tx, folder)
    }

    #[test]
    fn vibe_writes_in_the_run_folder_without_asking() {
        let (mut code, _tx, folder) = agent_code("vibe", Approvals::Vibe);
        let mut asked = false;
        let output = code.call("write_file", WRITE, &AtomicBool::new(false), |_| {
            asked = true
        });
        assert!(!asked, "{output}");
        assert_eq!(
            std::fs::read_to_string(folder.join("out.txt")).unwrap(),
            "hi"
        );
    }

    #[test]
    fn manual_waits_for_the_verdict() {
        let (mut code, tx, folder) = agent_code("manual", Approvals::Manual);
        let mut shown = Vec::new();
        let cancel = AtomicBool::new(false);
        let output = code.call("write_file", WRITE, &cancel, |request| {
            shown.push(request.name);
            tx.send(false).unwrap();
        });
        assert_eq!(shown, vec!["write_file"]);
        assert_eq!(output, "Denied by the user.");
        assert!(!folder.join("out.txt").exists());
    }
}
