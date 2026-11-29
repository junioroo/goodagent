//! Commands started with `background: true`. They keep running while the conversation goes
//! on; the model reads their output and stops them by id. Each job belongs to one workspace,
//! and all of a workspace's jobs are stopped when it is dropped or the app exits.

use std::io::Read;
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

use anyhow::{anyhow, bail, Context, Result};

use super::shell;

/// Output kept per job between reads; older output is dropped first.
const MAX_BUFFER: usize = 100_000;

static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());
static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

struct Job {
    id: usize,
    owner: usize,
    command: String,
    child: Child,
    /// Output not yet read by the model.
    unread: Arc<Mutex<String>>,
}

/// A running job, for the UI.
pub struct Running {
    pub id: usize,
    pub command: String,
}

fn jobs() -> MutexGuard<'static, Vec<Job>> {
    JOBS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn start(owner: usize, root: &Path, command: &str) -> Result<String> {
    if command.trim().is_empty() {
        bail!("command is empty");
    }
    let mut child = shell::background(command)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not start the command")?;
    let unread = Arc::new(Mutex::new(String::new()));
    collect(child.stdout.take(), unread.clone());
    collect(child.stderr.take(), unread.clone());
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    jobs().push(Job {
        id,
        owner,
        command: command.to_string(),
        child,
        unread,
    });
    Ok(format!(
        "Started background command {id}. Read its output with command_output (id {id}) and \
         stop it with stop_command when it is no longer needed."
    ))
}

/// The job's state and the output since the last read.
pub fn output(owner: usize, id: usize) -> Result<String> {
    let mut jobs = jobs();
    let job = find(&mut jobs, owner, id)?;
    let state = match job.child.try_wait()? {
        Some(status) => format!("finished, exit code: {}", exit_code(status.code())),
        None => "running".into(),
    };
    let new = std::mem::take(&mut *lock(&job.unread));
    let new = if new.is_empty() {
        "(no new output)".into()
    } else {
        shell::tail(&new)
    };
    Ok(format!("command {id} is {state}\n{new}"))
}

pub fn stop(owner: usize, id: usize) -> Result<String> {
    let mut jobs = jobs();
    find(&mut jobs, owner, id)?;
    remove(&mut jobs, |job| job.id == id);
    Ok(format!("Stopped command {id}."))
}

/// Stops a job from the UI.
pub fn stop_by_user(id: usize) {
    remove(&mut jobs(), |job| job.id == id);
}

pub fn stop_owner(owner: usize) {
    remove(&mut jobs(), |job| job.owner == owner);
}

pub fn stop_all() {
    remove(&mut jobs(), |_| true);
}

/// Jobs still running, oldest first.
pub fn running() -> Vec<Running> {
    jobs()
        .iter_mut()
        .filter_map(|job| matches!(job.child.try_wait(), Ok(None)).then_some(job))
        .map(|job| Running {
            id: job.id,
            command: job.command.clone(),
        })
        .collect()
}

fn find(jobs: &mut [Job], owner: usize, id: usize) -> Result<&mut Job> {
    jobs.iter_mut()
        .find(|job| job.id == id && job.owner == owner)
        .ok_or_else(|| anyhow!("no background command with id {id}"))
}

fn remove(jobs: &mut Vec<Job>, mut chosen: impl FnMut(&Job) -> bool) {
    jobs.retain_mut(|job| {
        if !chosen(job) {
            return true;
        }
        shell::kill_tree(&mut job.child);
        false
    });
}

fn exit_code(code: Option<i32>) -> String {
    code.map_or_else(|| "none".into(), |c| c.to_string())
}

fn lock(text: &Mutex<String>) -> MutexGuard<'_, String> {
    text.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Appends a pipe's output to `unread` as it arrives.
fn collect(pipe: Option<impl Read + Send + 'static>, unread: Arc<Mutex<String>>) {
    let Some(mut pipe) = pipe else {
        return;
    };
    thread::spawn(move || {
        let mut buffer = [0u8; 4096];
        while let Ok(read) = pipe.read(&mut buffer) {
            if read == 0 {
                break;
            }
            let mut text = lock(&unread);
            text.push_str(&String::from_utf8_lossy(&buffer[..read]));
            trim_front(&mut text);
        }
    });
}

fn trim_front(text: &mut String) {
    if text.len() <= MAX_BUFFER {
        return;
    }
    let mut cut = text.len() - MAX_BUFFER;
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    text.drain(..cut);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait_for(owner: usize, id: usize, text: &str) -> String {
        let started = Instant::now();
        let mut seen = String::new();
        while started.elapsed() < Duration::from_secs(10) {
            seen.push_str(&output(owner, id).unwrap());
            if seen.contains(text) {
                return seen;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("`{text}` never showed up in: {seen}");
    }

    #[test]
    fn output_is_read_once_and_jobs_belong_to_their_owner() {
        let root = std::env::temp_dir();
        let reply = start(9001, &root, "echo started").unwrap();
        let id: usize = reply
            .split_whitespace()
            .nth(3)
            .unwrap()
            .trim_end_matches('.')
            .parse()
            .unwrap();
        wait_for(9001, id, "started");
        let later = wait_for(9001, id, "finished, exit code: 0");
        assert!(!later.contains("started"), "{later}");
        assert!(output(9002, id).is_err(), "another owner can't read it");
        stop(9001, id).unwrap();
        assert!(output(9001, id).is_err());
    }

    #[test]
    fn stopping_an_owner_kills_its_running_jobs() {
        let root = std::env::temp_dir();
        let long = if cfg!(windows) {
            "ping -n 30 127.0.0.1"
        } else {
            "sleep 30"
        };
        start(9003, &root, long).unwrap();
        assert!(running().iter().any(|job| job.command == long));
        stop_owner(9003);
        assert!(!running().iter().any(|job| job.command == long));
    }

    #[test]
    fn the_buffer_keeps_the_newest_output() {
        let mut text = "a".repeat(MAX_BUFFER) + "end";
        trim_front(&mut text);
        assert_eq!(text.len(), MAX_BUFFER);
        assert!(text.ends_with("end"));
    }
}
