//! The environment section of the code prompt: OS, shell, date and the project's git state,
//! taken when the chat starts.

use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Changed files listed before the rest are only counted.
const MAX_STATUS_LINES: usize = 20;
const RECENT_COMMITS: &str = "-5";

pub fn block(root: &Path) -> String {
    format!(
        "# Environment\n- OS: {}\n- Shell for run_command: {}\n- Today's date: {}\n{}",
        std::env::consts::OS,
        if cfg!(windows) { "cmd" } else { "sh" },
        today(),
        git(root)
    )
}

fn today() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (year, month, day) = civil_date((seconds / 86_400) as i64);
    format!("{year}-{month:02}-{day:02}")
}

/// Year, month and day of `days` since 1970-01-01 (Howard Hinnant's civil-from-days).
fn civil_date(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn git(root: &Path) -> String {
    let Some(branch) = run_git(root, &["rev-parse", "--abbrev-ref", "HEAD"]) else {
        return "- Git: not a git repository".into();
    };
    let status = run_git(root, &["status", "--short"]).unwrap_or_default();
    let commits = run_git(root, &["log", "--oneline", RECENT_COMMITS]).unwrap_or_default();
    format!(
        "- Git: branch {branch}\n- Git status when this chat started:\n{}\n- Recent commits:\n{}",
        status_lines(&status),
        indented(&commits)
    )
}

fn status_lines(status: &str) -> String {
    let lines: Vec<&str> = status.lines().collect();
    if lines.is_empty() {
        return "  (clean)".into();
    }
    let shown = indented(&lines[..lines.len().min(MAX_STATUS_LINES)].join("\n"));
    match lines.len().checked_sub(MAX_STATUS_LINES) {
        Some(more) if more > 0 => format!("{shown}\n  ... and {more} more"),
        _ => shown,
    }
}

fn indented(text: &str) -> String {
    text.lines()
        .map(|line| format!("  {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Trimmed stdout of a successful git command in `root`.
fn run_git(root: &Path, args: &[&str]) -> Option<String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(root).args(args);
    hide_window(&mut command);
    let output = command.output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(windows)]
fn hide_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_command: &mut Command) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_since_1970_become_a_calendar_date() {
        assert_eq!(civil_date(0), (1970, 1, 1));
        assert_eq!(civil_date(20_000), (2024, 10, 4));
        assert_eq!(civil_date(19_782), (2024, 2, 29));
    }

    /// The prompt named only the folder, so the model guessed between cmd and sh.
    #[test]
    fn the_block_names_the_os_shell_date_and_git_state() {
        let root = std::env::temp_dir().join("goodagent_env_test_no_git");
        let _ = std::fs::create_dir_all(&root);
        let block = block(&root);
        assert!(block.starts_with("# Environment\n"), "{block}");
        assert!(block.contains(&format!("- OS: {}", std::env::consts::OS)));
        let shell = if cfg!(windows) { "cmd" } else { "sh" };
        assert!(block.contains(&format!("- Shell for run_command: {shell}")));
        assert!(block.contains("- Today's date: "));
        assert!(block.contains("- Git:"), "{block}");
    }

    #[test]
    fn long_status_lists_are_cut_with_a_count() {
        let status: String = (0..25).map(|n| format!(" M f{n}.rs\n")).collect();
        let lines = status_lines(&status);
        assert_eq!(lines.lines().count(), MAX_STATUS_LINES + 1);
        assert!(lines.ends_with("  ... and 5 more"));
        assert_eq!(status_lines(""), "  (clean)");
    }
}
