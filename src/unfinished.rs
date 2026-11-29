//! Spots replies that announce more work ("Fixing:") but end without a tool call, so the
//! model can be asked to carry on instead of the turn ending there.

/// Nudges per reply (chat/code) or per step (agent).
pub const MAX_NUDGES: usize = 2;

pub const NUDGE: &str = "You said you would continue, but your reply had no tool call. Do it \
now with a tool call. If the work is already finished, give your final answer instead.";

pub const NOTICE: &str = "The reply stopped mid-task; asked the model to continue";

/// How the last sentence of an unfinished reply tends to start.
const ANNOUNCEMENTS: [&str; 16] = [
    "let me",
    "let's",
    "now i'll",
    "now i will",
    "now let",
    "i'll now",
    "i will now",
    "next i'll",
    "next, i'll",
    "next i will",
    "next, i will",
    "fixing",
    "now fixing",
    "updating",
    "applying",
    "running",
];

/// Closing lines that start like an announcement but end the reply.
const SIGN_OFFS: [&str; 2] = ["let me know", "let's discuss"];

/// True when a reply without tool calls reads like it meant to keep going.
pub fn stopped_early(content: &str) -> bool {
    let text = content.trim().trim_end_matches(['*', '_', '`', ' ']);
    if text.is_empty() || text.ends_with("```") {
        return false;
    }
    text.ends_with(':') || announces_work(last_sentence(text))
}

/// Sentences end at a stop followed by a space or a new line, so `main.rs` stays whole.
fn last_sentence(text: &str) -> &str {
    let body = text.trim_end_matches(['.', '!', '…']);
    let start = [". ", "! ", "? ", "\n"]
        .iter()
        .filter_map(|end| body.rfind(end).map(|i| i + end.len()))
        .max()
        .unwrap_or(0);
    &body[start..]
}

fn announces_work(sentence: &str) -> bool {
    let start = sentence
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    if SIGN_OFFS.iter().any(|s| start.starts_with(s)) {
        return false;
    }
    ANNOUNCEMENTS.iter().any(|a| start.starts_with(a))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trailing_colon_means_more_was_coming() {
        assert!(stopped_early(
            "Code validated; but my search loop lacks a primality check. Fixing:"
        ));
        assert!(stopped_early("Here is the change:**"));
        assert!(stopped_early(
            " Re-proposing so I can continue step 1 with the fixed probe:"
        ));
    }

    #[test]
    fn an_announced_next_step_means_more_was_coming() {
        assert!(stopped_early("The test fails.\nLet me fix the parser."));
        assert!(stopped_early("Found it. Now I'll update `main.rs`..."));
        assert!(stopped_early("- **Next, I'll** run the tests"));
    }

    #[test]
    fn finished_answers_are_left_alone() {
        assert!(!stopped_early(
            "All tests pass. Let me know if you need anything else."
        ));
        assert!(!stopped_early("Done: the parser now handles empty input."));
        assert!(!stopped_early("Run it with:\n```\ncargo run\n```"));
        assert!(!stopped_early(""));
        assert!(!stopped_early("Which file should I change?"));
    }
}
