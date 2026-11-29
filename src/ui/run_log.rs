use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::run::{Entry, Phase, Run};
use crate::agent::Task;
use crate::config;
use crate::llm::Message;
use crate::plan::{Comment, Step, StepStatus};

const MAX_SLUG: usize = 40;

/// The JSON file one run is saved to; rewritten whenever the run changes.
pub struct RunLog {
    path: PathBuf,
    goal: String,
    input: String,
    started_at: u64,
}

/// Everything needed to show a run again and resume it, including the model conversation.
#[derive(Serialize, Deserialize)]
pub struct SavedRun {
    pub goal: String,
    #[serde(default)]
    pub input: String,
    pub started_at: u64,
    #[serde(default)]
    pub saved_at: u64,
    pub phase: Phase,
    #[serde(default)]
    pub plan_title: String,
    #[serde(default)]
    pub plan_description: String,
    #[serde(default = "enabled")]
    pub auto_retry: bool,
    #[serde(default)]
    pub followup_rounds: usize,
    #[serde(default)]
    pub steps: Vec<SavedStep>,
    #[serde(default)]
    pub transcript: Vec<Entry>,
    #[serde(default)]
    pub conversation: Vec<Message>,
    /// The project folder the run worked in; None for the run's own temp folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<std::path::PathBuf>,
}

#[derive(Serialize, Deserialize)]
pub struct SavedStep {
    /// Display number, for people reading the file; recomputed on load.
    #[serde(default)]
    label: String,
    text: String,
    status: StepStatus,
    #[serde(default)]
    note: String,
    #[serde(default)]
    substep: bool,
    #[serde(default)]
    retries: usize,
    #[serde(default)]
    comments: Vec<Comment>,
}

/// One row of the history list.
pub struct RunSummary {
    pub path: PathBuf,
    pub goal: String,
    pub started_at: u64,
    pub phase: Phase,
    pub done: usize,
    pub total: usize,
}

impl SavedStep {
    pub fn into_step(self) -> Step {
        Step {
            text: self.text,
            status: self.status,
            note: self.note,
            substep: self.substep,
            retries: self.retries,
            comments: self.comments,
            user_note: None,
            editing: false,
        }
    }
}

impl RunLog {
    pub fn new(goal: &str, input: &str) -> Self {
        let started_at = unix_now();
        let file = format!("{started_at}-{}.json", slug(goal));
        Self {
            path: runs_dir().join(file),
            goal: goal.to_string(),
            input: input.to_string(),
            started_at,
        }
    }

    /// Continues saving to the file a run was loaded from.
    pub fn existing(path: PathBuf, saved: &SavedRun) -> Self {
        Self {
            path,
            goal: saved.goal.clone(),
            input: saved.input.clone(),
            started_at: saved.started_at,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Where this run's code tools work: `<temp>/goodagent/<run file name>`.
    pub fn folder(&self) -> PathBuf {
        let id = self.path.file_stem().unwrap_or_default();
        std::env::temp_dir().join("goodagent").join(id)
    }

    pub fn task(&self) -> Task {
        Task {
            goal: self.goal.clone(),
            input: self.input.clone(),
        }
    }

    /// Writes to a temporary file first so a crash never leaves a half-written run.
    pub fn save(&self, run: &Run) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).context("creating runs directory")?;
        }
        let json = serde_json::to_string_pretty(&self.snapshot(run))?;
        let temp = self.path.with_extension("json.tmp");
        fs::write(&temp, json).context("writing run file")?;
        fs::rename(&temp, &self.path).context("replacing run file")
    }

    fn snapshot(&self, run: &Run) -> SavedRun {
        let steps = run
            .plan
            .steps
            .iter()
            .enumerate()
            .map(|(i, step)| SavedStep {
                label: run.plan.label(i),
                text: step.text.clone(),
                status: step.status,
                note: step.note.clone(),
                substep: step.substep,
                retries: step.retries,
                comments: step.comments.clone(),
            })
            .collect();
        SavedRun {
            goal: self.goal.clone(),
            input: self.input.clone(),
            started_at: self.started_at,
            saved_at: unix_now(),
            phase: run.phase,
            plan_title: run.plan_title.clone(),
            plan_description: run.plan_description.clone(),
            auto_retry: run.auto_retry,
            followup_rounds: run.followup_rounds,
            steps,
            transcript: run.transcript.clone(),
            conversation: run.conversation.clone(),
            project: run.project.clone(),
        }
    }
}

pub fn load(path: &Path) -> Result<SavedRun> {
    let raw = fs::read_to_string(path).context("reading run file")?;
    serde_json::from_str(&raw).context("run file is not valid")
}

/// Saved runs, newest first. Files that can't be read are skipped.
pub fn list() -> Vec<RunSummary> {
    list_in(&runs_dir())
}

fn list_in(dir: &Path) -> Vec<RunSummary> {
    let Ok(dir) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut runs: Vec<RunSummary> = dir
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| summarize(path).ok())
        .collect();
    runs.sort_by_key(|run| std::cmp::Reverse(run.started_at));
    runs
}

/// The fields the history list shows; transcripts and step results are skipped, not kept.
#[derive(Deserialize)]
struct RunHeader {
    goal: String,
    started_at: u64,
    phase: Phase,
    #[serde(default)]
    steps: Vec<StepHeader>,
}

#[derive(Deserialize)]
struct StepHeader {
    status: StepStatus,
}

fn summarize(path: PathBuf) -> Result<RunSummary> {
    let file = std::io::BufReader::new(fs::File::open(&path)?);
    let saved: RunHeader = serde_json::from_reader(file).context("run file is not valid")?;
    let done = saved
        .steps
        .iter()
        .filter(|s| s.status == StepStatus::Done)
        .count();
    Ok(RunSummary {
        goal: saved.goal,
        started_at: saved.started_at,
        phase: saved.phase,
        done,
        total: saved.steps.len(),
        path,
    })
}

/// `YYYY-MM-DD HH:MM` in UTC, from unix seconds.
pub fn format_time(unix: u64) -> String {
    let days = (unix / 86_400) as i64;
    let (hour, minute) = ((unix % 86_400) / 3600, (unix % 3600) / 60);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

/// Howard Hinnant's days-since-epoch to calendar date conversion.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn runs_dir() -> PathBuf {
    config::data_dir().join("runs")
}

fn enabled() -> bool {
    true
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn slug(goal: &str) -> String {
    let words: Vec<String> = goal
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let slug: String = words.join("-").chars().take(MAX_SLUG).collect();
    match slug.trim_end_matches('-') {
        "" => "run".to_string(),
        slug => slug.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{Plan, PlanOption};

    /// The history page parsed every run in full (transcripts, step results) to list them.
    #[test]
    fn listing_reads_only_the_summary_fields() {
        let dir = std::env::temp_dir().join("goodagent_run_header_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let raw = r#"{"goal":"g","started_at":7,"phase":"running","steps":[{"status":"done","text":1},{"status":"pending"}],"transcript":"not loaded"}"#;
        fs::write(dir.join("1.json"), raw).unwrap();
        let runs = list_in(&dir);
        assert_eq!(
            runs.len(),
            1,
            "transcripts and step texts are not parsed for the list"
        );
        assert_eq!(
            (runs[0].goal.as_str(), runs[0].done, runs[0].total),
            ("g", 1, 2)
        );
    }

    fn sample_run() -> Run {
        let option = PlanOption {
            title: "Plan A".into(),
            description: String::new(),
            steps: vec!["search".into()],
        };
        let mut run = Run::default();
        run.plan = Plan::from_option(&option);
        run.plan_title = "Plan A".into();
        run.plan_description = "Search first.".into();
        run.plan.steps[0].status = StepStatus::Failed;
        run.plan.steps[0].comments.push(Comment {
            author: crate::plan::Author::You,
            text: "why?".into(),
        });
        run.transcript.push(Entry::Info("hello".into()));
        run.conversation.push(Message::user("task"));
        run
    }

    #[test]
    fn slug_keeps_file_names_short_and_safe() {
        assert_eq!(
            slug("Find the best: Rust/egui agents!"),
            "find-the-best-rust-egui-agents"
        );
        assert_eq!(slug("???"), "run");
        assert!(slug(&"word ".repeat(30)).len() <= MAX_SLUG);
    }

    #[test]
    fn snapshot_contains_steps_transcript_and_conversation() {
        let log = RunLog::new("goal", "");
        let json = serde_json::to_value(log.snapshot(&sample_run())).unwrap();
        assert_eq!(json["plan_title"], "Plan A");
        assert_eq!(json["plan_description"], "Search first.");
        assert_eq!(json["steps"][0]["label"], "1");
        assert_eq!(json["steps"][0]["status"], "failed");
        assert_eq!(json["transcript"][0]["type"], "info");
        assert_eq!(json["conversation"][0]["content"], "task");
    }

    #[test]
    fn snapshot_round_trips_through_json() {
        let log = RunLog::new("goal", "input");
        let json = serde_json::to_string(&log.snapshot(&sample_run())).unwrap();
        let saved: SavedRun = serde_json::from_str(&json).unwrap();
        assert_eq!(saved.input, "input");
        assert_eq!(saved.steps.len(), 1);
        assert_eq!(saved.steps[0].comments[0].text, "why?");
        assert_eq!(saved.transcript.len(), 1);
        assert_eq!(saved.conversation.len(), 1);
    }

    #[test]
    fn interrupted_run_loads_as_resumable() {
        let mut run = sample_run();
        run.plan.steps[0].status = StepStatus::InProgress;
        run.phase = Phase::Running;
        let log = RunLog::new("goal", "");
        let json = serde_json::to_string(&log.snapshot(&run)).unwrap();
        let saved: SavedRun = serde_json::from_str(&json).unwrap();
        let loaded = Run::from_saved(saved, PathBuf::from("run.json"));
        assert!(loaded.phase == Phase::Finished);
        assert!(loaded.plan.steps[0].status == StepStatus::Pending);
        assert!(loaded.can_resume());
        assert_eq!(loaded.conversation.len(), 1);
    }

    #[test]
    fn formats_unix_time_as_utc_date() {
        assert_eq!(format_time(0), "1970-01-01 00:00");
        assert_eq!(format_time(1_793_638_551), "2026-11-02 16:55");
    }
}
