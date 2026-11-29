use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Pending,
    InProgress,
    /// The step failed and the run is paused until the user retries or skips it.
    Waiting,
    /// The step failed and the run ended without it being retried or skipped.
    Failed,
    Done,
    Skipped,
}

impl StepStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in progress",
            Self::Waiting => "waiting",
            Self::Failed => "failed",
            Self::Done => "done",
            Self::Skipped => "skipped",
        }
    }

    fn is_closed(self) -> bool {
        matches!(self, Self::Done | Self::Skipped)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Author {
    You,
    Model,
}

/// One message of the side chat about a step.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Comment {
    pub author: Author,
    pub text: String,
}

pub struct Step {
    pub text: String,
    pub status: StepStatus,
    /// Completion summary or failure reason.
    pub note: String,
    /// Sub-steps sit right after their parent step; only one level deep.
    pub substep: bool,
    /// Automatic retries used after failures.
    pub retries: usize,
    /// Side chat about this step; kept when the step is retried.
    pub comments: Vec<Comment>,
    /// The user's note while reviewing the plan; `None` while no note field is open.
    /// Approving the plan moves it into the step text.
    pub user_note: Option<String>,
    /// A finished step's text is open for editing before it runs again.
    pub editing: bool,
}

impl Step {
    pub fn new(text: String, substep: bool) -> Self {
        Self {
            text,
            status: StepStatus::Pending,
            note: String::new(),
            substep,
            retries: 0,
            comments: Vec::new(),
            user_note: None,
            editing: false,
        }
    }

    fn written_note(&self) -> Option<&str> {
        self.user_note
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
    }
}

#[derive(Default)]
pub struct Plan {
    pub steps: Vec<Step>,
}

#[derive(Clone, Default, Deserialize)]
pub struct PlanOption {
    #[serde(default)]
    pub title: String,
    /// The approach and the instructions that apply to every step.
    #[serde(default)]
    pub description: String,
    pub steps: Vec<String>,
}

#[derive(Deserialize)]
struct OptionsDoc {
    #[serde(default)]
    options: Vec<PlanOption>,
    #[serde(default)]
    questions: Vec<String>,
}

/// What the planner answered: plan options, or questions when the goal is unclear.
pub enum PlannerReply {
    Options(Vec<PlanOption>),
    Questions(Vec<String>),
}

impl Plan {
    pub fn from_option(option: &PlanOption) -> Self {
        let steps = option
            .steps
            .iter()
            .map(|text| Step::new(text.clone(), false))
            .collect();
        Self { steps }
    }

    pub fn next_pending(&self) -> Option<usize> {
        self.position(StepStatus::Pending)
    }

    pub fn position(&self, status: StepStatus) -> Option<usize> {
        self.steps.iter().position(|s| s.status == status)
    }

    /// Display number of a step: `3` for a top-level step, `3.1` for its first sub-step.
    pub fn label(&self, index: usize) -> String {
        let top = self.steps[..=index].iter().filter(|s| !s.substep).count();
        if !self.steps[index].substep {
            return top.to_string();
        }
        let sub = self.steps[..=index]
            .iter()
            .rev()
            .take_while(|s| s.substep)
            .count();
        format!("{top}.{sub}")
    }

    /// The whole plan with statuses, given to the model as context for each step.
    pub fn overview(&self) -> String {
        (0..self.steps.len())
            .map(|i| {
                let step = &self.steps[i];
                let indent = if step.substep { "  " } else { "" };
                let status = step.status.label();
                let note = match step.note.as_str() {
                    "" => String::new(),
                    note => format!(" (result: {note})"),
                };
                format!("{indent}{}. [{status}] {}{note}", self.label(i), step.text)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The plan under review, numbered, with the user's notes.
    pub fn review_text(&self) -> String {
        self.steps
            .iter()
            .enumerate()
            .map(|(i, step)| match step.written_note() {
                Some(note) => format!("{}. {}\n   Note: {note}", i + 1, step.text),
                None => format!("{}. {}", i + 1, step.text),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Moves each user note into its step text, so it is shown, saved and sent with the step.
    pub fn apply_user_notes(&mut self) {
        for step in &mut self.steps {
            if let Some(note) = step.written_note() {
                step.text = format!("{}\n(Note: {note})", step.text.trim_end());
            }
            step.user_note = None;
        }
    }

    pub fn add_steps(&mut self, texts: Vec<String>) {
        self.steps
            .extend(texts.into_iter().map(|text| Step::new(text, false)));
    }

    /// Puts a finished step back to pending so it runs again; its sub-steps are removed
    /// because running the step again may split it differently.
    pub fn reset_step(&mut self, index: usize) {
        let children = self.children(index).len();
        self.steps.drain(index + 1..index + 1 + children);
        let step = &mut self.steps[index];
        step.status = StepStatus::Pending;
        step.note.clear();
        step.retries = 0;
        step.editing = false;
    }

    /// The step at `hint` if it still has `text`, otherwise the first step with that text.
    /// Steps shift when sub-steps are added, so an index alone can point at another step.
    pub fn find(&self, hint: usize, text: &str) -> Option<usize> {
        match self.steps.get(hint) {
            Some(step) if step.text == text => Some(hint),
            _ => self.steps.iter().position(|s| s.text == text),
        }
    }

    pub fn insert_substeps(&mut self, parent: usize, texts: Vec<String>) {
        let substeps = texts.into_iter().map(|text| Step::new(text, true));
        self.steps.splice(parent + 1..parent + 1, substeps);
    }

    /// Marks a parent done once all of its sub-steps are done or skipped.
    pub fn close_finished_parents(&mut self) {
        for parent in 0..self.steps.len() {
            let children = self.children(parent);
            let finished = !children.is_empty() && children.iter().all(|s| s.status.is_closed());
            if finished && self.steps[parent].status == StepStatus::InProgress {
                self.steps[parent].status = StepStatus::Done;
            }
        }
    }

    /// Ends the run's view of unfinished work: paused steps become failed, running ones pending.
    pub fn settle(&mut self) {
        for step in &mut self.steps {
            match step.status {
                StepStatus::Waiting => step.status = StepStatus::Failed,
                StepStatus::InProgress => {
                    step.status = StepStatus::Pending;
                    step.note = "stopped".into();
                }
                _ => {}
            }
        }
    }

    fn children(&self, parent: usize) -> &[Step] {
        if self.steps[parent].substep {
            return &[];
        }
        let rest = &self.steps[parent + 1..];
        let count = rest.iter().take_while(|s| s.substep).count();
        &rest[..count]
    }
}

/// JSON schema of the planner reply, used to force structured output. With questions allowed,
/// the planner fills either `options` or `questions`.
pub fn options_schema(allow_questions: bool) -> Value {
    let mut schema = options_only_schema();
    if allow_questions {
        schema["properties"]["questions"] =
            json!({ "type": "array", "items": { "type": "string" } });
        schema["properties"]["options"]["minItems"] = json!(0);
        schema["required"] = json!(["options", "questions"]);
    }
    schema
}

fn options_only_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "options": {
                "type": "array",
                "minItems": 1,
                "items": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "description": { "type": "string" },
                        "steps": { "type": "array", "minItems": 1, "items": { "type": "string" } }
                    },
                    "required": ["title", "description", "steps"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["options"],
        "additionalProperties": false
    })
}

/// Parses the planner reply; questions count only when allowed and there are no plans needed.
pub fn parse_reply(raw: &str, allow_questions: bool) -> Result<PlannerReply> {
    let doc = parse_doc(raw)?;
    let questions = crate::questions::clean(doc.questions.clone());
    if allow_questions && !questions.is_empty() {
        return Ok(PlannerReply::Questions(questions));
    }
    usable_options(doc).map(PlannerReply::Options)
}

/// Tolerates prose or code fences around the JSON object.
fn parse_doc(raw: &str) -> Result<OptionsDoc> {
    serde_json::from_str(extract_json(raw)?).context("planner reply is not valid plan JSON")
}

fn usable_options(doc: OptionsDoc) -> Result<Vec<PlanOption>> {
    let options: Vec<PlanOption> = doc
        .options
        .into_iter()
        .map(clean_option)
        .filter(|o| !o.steps.is_empty())
        .collect();
    if options.is_empty() {
        return Err(anyhow!("planner returned no usable plans"));
    }
    Ok(options)
}

/// The planner's answer to a question or change request about the plan.
#[derive(Debug, Deserialize)]
pub struct Discussion {
    pub reply: String,
    /// The revised plan; empty when the plan stays as it is.
    #[serde(default)]
    pub steps: Vec<String>,
}

pub fn discussion_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "reply": { "type": "string" },
            "steps": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["reply", "steps"],
        "additionalProperties": false
    })
}

/// The plan options as text, for the planner while the user is still choosing.
pub fn options_text(options: &[PlanOption]) -> String {
    options
        .iter()
        .enumerate()
        .map(|(i, option)| {
            let steps: Vec<String> = option
                .steps
                .iter()
                .enumerate()
                .map(|(n, step)| format!("   {}. {step}", n + 1))
                .collect();
            let heading = heading(&option.title, &option.description);
            format!("Option {}:\n{heading}{}", i + 1, steps.join("\n"))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn parse_discussion(raw: &str) -> Result<Discussion> {
    let mut discussion: Discussion = serde_json::from_str(extract_json(raw)?)
        .context("planner reply is not valid discussion JSON")?;
    discussion.steps.retain(|s| !s.trim().is_empty());
    Ok(discussion)
}

/// The title and description lines that start a plan's text; blank ones are left out.
pub fn heading(title: &str, description: &str) -> String {
    let mut text = String::new();
    if !title.trim().is_empty() {
        text.push_str(&format!("Title: {}\n", title.trim()));
    }
    if !description.trim().is_empty() {
        text.push_str(&format!("Description: {}\n", description.trim()));
    }
    text
}

/// The outermost `{...}` in a model reply, ignoring prose or code fences around it.
pub fn extract_json(raw: &str) -> Result<&str> {
    let start = raw.find('{');
    let end = raw.rfind('}');
    match (start, end) {
        (Some(start), Some(end)) if start < end => Ok(&raw[start..=end]),
        _ => Err(anyhow!("no JSON in reply: {raw}")),
    }
}

fn clean_option(mut option: PlanOption) -> PlanOption {
    option.steps.retain(|s| !s.trim().is_empty());
    option
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_options(raw: &str) -> Result<Vec<PlanOption>> {
        match parse_reply(raw, false)? {
            PlannerReply::Options(options) => Ok(options),
            PlannerReply::Questions(_) => Err(anyhow!("unexpected questions")),
        }
    }

    #[test]
    fn options_carry_their_description_into_the_text() {
        let raw = r#"{"options":[{"title":"A","description":"Keep it small.","steps":["one"]}]}"#;
        let options = parse_options(raw).unwrap();
        assert_eq!(options[0].description, "Keep it small.");
        let text = options_text(&options);
        assert_eq!(
            text,
            "Option 1:
Title: A
Description: Keep it small.
   1. one"
        );
    }

    #[test]
    fn parses_options_wrapped_in_code_fence() {
        let raw = "Here you go:\n```json\n{\"options\":[{\"title\":\"A\",\"steps\":[\"one\",\" \"]}]}\n```";
        let options = parse_options(raw).unwrap();
        assert_eq!(options.len(), 1);
        assert_eq!(options[0].steps, vec!["one".to_string()]);
    }

    fn plan_with_substeps() -> Plan {
        let option = PlanOption {
            title: String::new(),
            description: String::new(),
            steps: vec!["a".into(), "b".into(), "c".into()],
        };
        let mut plan = Plan::from_option(&option);
        plan.steps[1].status = StepStatus::InProgress;
        plan.insert_substeps(1, vec!["b1".into(), "b2".into()]);
        plan
    }

    #[test]
    fn labels_substeps_under_their_parent() {
        let plan = plan_with_substeps();
        let labels: Vec<_> = (0..plan.steps.len()).map(|i| plan.label(i)).collect();
        assert_eq!(labels, vec!["1", "2", "2.1", "2.2", "3"]);
        assert_eq!(plan.next_pending(), Some(0));
    }

    #[test]
    fn parent_closes_only_when_all_substeps_finish() {
        let mut plan = plan_with_substeps();
        plan.steps[2].status = StepStatus::Done;
        plan.close_finished_parents();
        assert!(plan.steps[1].status == StepStatus::InProgress);
        plan.steps[3].status = StepStatus::Skipped;
        plan.close_finished_parents();
        assert!(plan.steps[1].status == StepStatus::Done);
    }

    #[test]
    fn reset_step_removes_substeps_and_makes_it_pending() {
        let mut plan = plan_with_substeps();
        plan.steps[1].status = StepStatus::Done;
        plan.steps[1].retries = 2;
        plan.steps[1].editing = true;
        plan.steps[1].text = "edited".into();
        plan.reset_step(1);
        assert_eq!(plan.steps.len(), 3);
        assert!(plan.steps[1].status == StepStatus::Pending);
        assert_eq!(plan.steps[1].retries, 0);
        assert!(!plan.steps[1].editing);
        assert_eq!(
            plan.steps[1].text, "edited",
            "the rerun uses the edited text"
        );
    }

    #[test]
    fn find_follows_a_step_that_moved() {
        let plan = plan_with_substeps();
        assert_eq!(plan.find(2, "b1"), Some(2));
        assert_eq!(plan.find(1, "c"), Some(4));
        assert_eq!(plan.find(0, "gone"), None);
    }

    #[test]
    fn questions_replace_plans_only_when_allowed() {
        let raw = r#"{"options":[],"questions":["Which site?"," "]}"#;
        match parse_reply(raw, true).unwrap() {
            PlannerReply::Questions(questions) => assert_eq!(questions, vec!["Which site?"]),
            PlannerReply::Options(_) => panic!("expected questions"),
        }
        assert!(parse_reply(raw, false).is_err());
        let raw = r#"{"options":[{"title":"A","steps":["one"]}],"questions":[]}"#;
        assert!(matches!(
            parse_reply(raw, true).unwrap(),
            PlannerReply::Options(_)
        ));
        let schema = options_schema(true);
        assert_eq!(schema["required"], json!(["options", "questions"]));
        assert!(options_schema(false)["properties"]["questions"].is_null());
    }

    #[test]
    fn user_notes_show_in_the_review_and_move_into_the_step_on_approval() {
        let mut plan = Plan {
            steps: vec![
                Step::new("read".into(), false),
                Step::new("edit".into(), false),
            ],
        };
        plan.steps[0].user_note = Some(" ".into());
        plan.steps[1].user_note = Some("use sqlx".into());
        assert_eq!(plan.review_text(), "1. read\n2. edit\n   Note: use sqlx");
        plan.apply_user_notes();
        assert_eq!(plan.steps[0].text, "read");
        assert_eq!(plan.steps[1].text, "edit\n(Note: use sqlx)");
        assert!(plan.steps.iter().all(|s| s.user_note.is_none()));
    }

    #[test]
    fn discussion_keeps_the_reply_and_drops_blank_steps() {
        let raw = "ok:\n```json\n{\"reply\":\"Step 2 checks it.\",\"steps\":[\"a\",\" \"]}\n```";
        let discussion = parse_discussion(raw).unwrap();
        assert_eq!(discussion.reply, "Step 2 checks it.");
        assert_eq!(discussion.steps, vec!["a"]);
        let unchanged = parse_discussion("{\"reply\":\"yes\"}").unwrap();
        assert!(unchanged.steps.is_empty());
    }

    #[test]
    fn rejects_reply_without_plans() {
        assert!(parse_options("{\"options\":[]}").is_err());
        assert!(parse_options("no json here").is_err());
    }
}
