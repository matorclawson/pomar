//! Passive diagnostics for an already-rendered terminal snapshot.
pub const PATTERN_VERSION: &str = "pomar.seat-health-patterns/v1";
const HISTORY_LINES: usize = 200;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Health<'a> {
    pub possible_panic: bool,
    pub possible_readonly_refusal: bool,
    pub possible_approval_prompt: bool,
    pub last_output: &'a str,
    pub pattern_version: &'static str,
}

pub fn health<'a>(history: &[&str], screen: &[&str], last_output: &'a str) -> Health<'a> {
    let mut result = Health {
        last_output,
        pattern_version: PATTERN_VERSION,
        ..Default::default()
    };
    for line in history[history.len().saturating_sub(HISTORY_LINES)..]
        .iter()
        .chain(screen)
    {
        let contains_any = |patterns: &[&str]| patterns.iter().any(|p| line.contains(*p));
        result.possible_panic |= contains_any(&[
            "panic:",
            "Traceback (most recent call last)",
            "Unhandled exception",
            "goroutine ",
        ]);
        result.possible_readonly_refusal |= contains_any(&[
            "read-only file system",
            "Read-only file system",
            "Permission denied",
            "EROFS",
        ]);
        result.possible_approval_prompt |= contains_any(&[
            "proceed?",
            "Do you want to",
            "approve",
            "(y/n)",
            "[y/N]",
            "[Y/n]",
        ]);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_two_hundred_history_lines_plus_all_screen_lines() {
        let mut history = vec![""; 201];
        history[0] = "panic: too old";
        history[1] = "Permission denied";
        let report = health(&history, &["Do you want to continue?"], "2026-01-01");
        assert_eq!(
            report,
            Health {
                possible_panic: false,
                possible_readonly_refusal: true,
                possible_approval_prompt: true,
                last_output: "2026-01-01",
                pattern_version: PATTERN_VERSION
            }
        );
    }

    #[test]
    fn patterns_are_case_sensitive_and_line_local() {
        let report = health(&[], &["PANIC:", "Permission", " denied", "Approve"], "");
        assert!(
            !report.possible_panic
                && !report.possible_readonly_refusal
                && !report.possible_approval_prompt
        );
        let report = health(&[], &["goroutine 1: EROFS [y/N]"], "");
        assert!(
            report.possible_panic
                && report.possible_readonly_refusal
                && report.possible_approval_prompt
        );
    }
}
