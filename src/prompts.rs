use crate::agent::Task;
use crate::llm::Message;

/// Added to the chat and code prompts.
pub const ASK_WHEN_UNCLEAR: &str = "# Asking questions\n\
- Ask before starting only when the request itself is unclear: it could be read in ways that \
change the result, or you would have to guess something important (scope, which files, expected \
behaviour). Then ask short clarifying questions, end your reply, and continue after the answers.\n\
- Once the request is clear, finish it without checking in again. Problems you meet on the way \
are yours to work through; ask only when you need something only the user has.";

/// Added to the chat, code and agent prompts, next to the `run_python` tool.
pub const USE_PYTHON: &str = "# Math\n\
- Use run_python for every calculation, even simple arithmetic, and for statistics, \
percentages, dates and unit conversions. Never work numbers out in your head: print the result \
and use it.";

/// Lets the planner ask instead of plan, for the first planning of a goal.
const PLANNER_QUESTIONS: &str = " If the goal is unclear or ambiguous in a way that would change \
the plan, do not guess: reply instead with up to 3 short clarifying questions and no options, as \
{\"options\":[],\"questions\":[\"question one\"]}. Otherwise leave \"questions\" empty.";

pub fn planner_messages(
    task: &Task,
    tools: &str,
    learnings: &str,
    count: usize,
    allow_questions: bool,
) -> Vec<Message> {
    let mut system = format!(
        "You are a planning assistant. Propose {count} distinct alternative plans for the user's \
goal. Each plan has a short title, a description of 2 to 4 sentences (what will be built, the \
approach, and the instructions that apply to every step, such as conventions to follow and what \
not to touch) and 2 to 8 short, concrete, actionable steps. Reply with JSON only, no prose, in \
exactly this shape: {{\"options\":[{{\"title\":\"short name\",\"description\":\"approach and \
instructions\",\"steps\":[\"step one\",\"step two\"]}}]}}"
    );
    if allow_questions {
        system.push_str(PLANNER_QUESTIONS);
    }
    let tools = if tools.is_empty() {
        "No tools are available; every step must be doable by reasoning and writing.".to_string()
    } else {
        format!("Tools the executor can use:\n{tools}")
    };
    let mut user = format!("{}\n\n{tools}", task_text(task));
    if !learnings.is_empty() {
        user = format!("{user}\n\n{learnings}");
    }
    vec![Message::system(&system), Message::user(&user)]
}

/// The user asks about the plan they are reviewing or wants it changed, before approving it.
pub fn discussion_messages(task: &Task, tools: &str, plan: &str, message: &str) -> Vec<Message> {
    let system = "You are a planning assistant. The user is reviewing a plan for their goal \
before approving it, and wrote a question or change request. Answer it briefly in \"reply\". If \
the plan should change, put the full revised plan (2 to 8 short, concrete steps, following the \
user's notes) in \"steps\"; otherwise leave \"steps\" empty. If their request is unclear, ask in \
\"reply\" and leave \"steps\" empty. Reply with JSON only, in exactly this shape: \
{\"reply\":\"text\",\"steps\":[\"step one\"]}";
    let user = format!(
        "{}\n\nTools the executor can use:\n{tools}\n\nThe plan under review:\n{plan}\n\nThe \
         user wrote:\n{message}",
        task_text(task)
    );
    vec![Message::system(system), Message::user(&user)]
}

pub fn task_message(task: &Task) -> Message {
    Message::user(&task_text(task))
}

/// Where the last step's final reply starts in `messages`: after its last tool result, or
/// right after the step request when it ran no tools. `None` when no step ran.
pub fn last_reply_start(messages: &[Message]) -> Option<usize> {
    let request = last_step_request(messages)?;
    let tools = messages[request..].iter().rposition(|m| m.role == "tool");
    Some(request + tools.unwrap_or(0) + 1)
}

/// Where the last step request is in `messages`.
pub fn last_step_request(messages: &[Message]) -> Option<usize> {
    messages
        .iter()
        .rposition(|m| m.role == "user" && m.content.starts_with(STEP_REQUEST_START))
}

const STEP_REQUEST_START: &str = "Plan:\n";

pub fn step_request(overview: &str, label: &str, text: &str) -> String {
    format!(
        "{STEP_REQUEST_START}{overview}\n\nNow carry out step {label} only: {text}\n\nIf something important \
is unclear or ambiguous, call ask_user with your questions instead of guessing. When you are \
finished, reply with a short summary of what you did and the result."
    )
}

fn task_text(task: &Task) -> String {
    let goal = task.goal.trim();
    let input = task.input.trim();
    if input.is_empty() {
        format!("Goal:\n{goal}")
    } else {
        format!("Goal:\n{goal}\n\nInput:\n{input}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_reply_starts_after_the_last_steps_tool_results() {
        let step_one = step_request("1. a", "1", "a");
        let step_two = step_request("1. a\n2. b", "2", "b");
        let messages = vec![
            Message::system("s"),
            Message::user(&step_one),
            Message::tool("c1", "x".into()),
            Message::assistant("one done"),
            Message::user(&step_two),
            Message::assistant("reading"),
            Message::tool("c2", "y".into()),
            Message::assistant("Fixing:"),
            Message::user(crate::unfinished::NUDGE),
            Message::assistant("done"),
        ];
        assert_eq!(last_reply_start(&messages), Some(7));
        assert_eq!(last_reply_start(&messages[..4]), Some(3));
        let no_tools = vec![Message::user(&step_one), Message::assistant("done")];
        assert_eq!(last_reply_start(&no_tools), Some(1));
        assert_eq!(last_reply_start(&messages[..1]), None);
    }
}
