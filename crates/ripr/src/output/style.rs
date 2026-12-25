//! Shared terminal styling policy for human output.
//!
//! Styling is presentation only: it is applied after the report has been
//! terminal-escaped, wraps only ripr-owned structural tokens at the start
//! of a line, and never touches repository-derived text, which the escape
//! layer has already neutralized. Machine formats never pass through here.

use std::io::IsTerminal as _;

/// The user's explicit styling choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ColorChoice {
    /// Style only when stdout is a terminal and `NO_COLOR` is unset.
    #[default]
    Auto,
    /// Style even when redirected (still suppressed by an explicit never).
    Always,
    /// Never style.
    Never,
}

impl ColorChoice {
    /// Parse the `RIPR_COLOR` value; unknown values fall back to `auto`
    /// rather than failing a report over a presentation preference.
    pub(crate) fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "always" => Self::Always,
            "never" => Self::Never,
            _ => Self::Auto,
        }
    }

    /// Whether styling applies for this invocation. `NO_COLOR` (any value,
    /// including empty, per the convention) suppresses `auto` and `always`;
    /// only an explicit choice from the user is overridden by it, matching
    /// the shared human-output policy.
    pub(crate) fn enabled(self, stdout_is_terminal: bool, no_color_set: bool) -> bool {
        match self {
            Self::Never => false,
            Self::Always => !no_color_set,
            Self::Auto => stdout_is_terminal && !no_color_set,
        }
    }

    /// [`Self::enabled`] for this process's stdout and environment. Call it
    /// just before writing the styled report: on Windows it also switches the
    /// console to interpret the styling.
    pub(crate) fn enabled_for_stdout(self) -> bool {
        self.enabled_on(
            std::io::stdout().is_terminal(),
            std::env::var_os("NO_COLOR").is_some(),
            console_interprets_styling,
        )
    }

    /// `auto` styles a terminal only when its console interprets styling.
    /// `always` keeps its promise either way. The console is asked only when
    /// styled text is about to reach it.
    fn enabled_on(
        self,
        stdout_is_terminal: bool,
        no_color_set: bool,
        console_interprets_styling: impl FnOnce() -> bool,
    ) -> bool {
        self.enabled(stdout_is_terminal, no_color_set)
            && (!stdout_is_terminal || console_interprets_styling() || self == Self::Always)
    }
}

/// Terminals outside Windows interpret ANSI styling as it is written.
#[cfg(not(windows))]
fn console_interprets_styling() -> bool {
    true
}

/// The classic Windows console prints escape sequences as text until a program
/// asks for virtual terminal processing (#20661). Windows Terminal and VS Code
/// accept the request too. `false` only when a console refuses it: a terminal
/// that is not a console, such as Git Bash's, has no mode to set and
/// interprets styling itself.
#[cfg(windows)]
fn console_interprets_styling() -> bool {
    use winsafe::{HSTD, co};
    let Ok(mut guard) = HSTD::GetStdHandle(co::STD_HANDLE::OUTPUT) else {
        return true;
    };
    // The guard would close the process's stdout when dropped.
    let stdout = guard.leak();
    let Ok(mode) = stdout.GetConsoleMode() else {
        return true;
    };
    stdout
        .SetConsoleMode(mode | co::CONSOLE::ENABLE_VIRTUAL_TERMINAL_PROCESSING)
        .is_ok()
}

/// One trusted structural style. Codes are constants owned here; callers
/// never supply escape sequences.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Style {
    Heading,
    Warning,
    Error,
    Success,
    Dim,
}

impl Style {
    fn codes(self) -> &'static str {
        match self {
            Self::Heading => "\u{1b}[1m",
            Self::Warning => "\u{1b}[33m",
            Self::Error => "\u{1b}[31m",
            Self::Success => "\u{1b}[32m",
            Self::Dim => "\u{1b}[2m",
        }
    }
}

const RESET: &str = "\u{1b}[0m";

/// Wrap one trusted token when styling is enabled; the token is unchanged
/// otherwise, so the report stays byte-identical and readable without color.
pub(crate) fn paint(enabled: bool, style: Style, token: &str) -> String {
    if enabled {
        format!("{}{token}{RESET}", style.codes())
    } else {
        token.to_string()
    }
}

/// Style the ripr-owned structural tokens at line starts of a finished,
/// terminal-escaped human report: section headings (`Finding N:`, the
/// `Summary:` header) and the severity word on a finding's
/// `Static exposure:` line. Repository text is indented under those lines
/// and is never matched here.
pub(crate) fn style_human_report(report: &str, enabled: bool) -> String {
    if !enabled {
        return report.to_string();
    }
    let mut out = String::with_capacity(report.len() + 64);
    for line in report.split_inclusive('\n') {
        let (text, newline) = match line.strip_suffix('\n') {
            Some(text) => (text, "\n"),
            None => (line, ""),
        };
        out.push_str(&style_line(text));
        out.push_str(newline);
    }
    out
}

fn style_line(line: &str) -> String {
    for prefix in ["Finding ", "Summary:", "  Evidence terms:"] {
        if let Some(rest) = line.strip_prefix(prefix) {
            return format!("{}{}", paint(true, Style::Heading, prefix), rest);
        }
    }
    // Doctor's status glyphs are ripr-owned line starts: a pass, a failure
    // and an advisory never borrow their meaning from repository text.
    for (glyph, style) in [
        ("✓ ", Style::Success),
        ("! ", Style::Error),
        ("~ ", Style::Dim),
    ] {
        if let Some(rest) = line.strip_prefix(glyph) {
            return format!("{}{}", paint(true, style, glyph), rest);
        }
    }
    // Severity styling is restricted to the ripr-owned `Static exposure:`
    // structural line. A repository line that merely contains the same
    // words (a changed-behavior or test line) is never painted.
    if line.starts_with("  Static exposure:")
        && let Some(at) = line.find("severity: ")
    {
        let after = &line[at + "severity: ".len()..];
        let word_end = after
            .find(|c: char| !(c.is_ascii_alphabetic() || c == '_'))
            .unwrap_or(after.len());
        let (word, rest) = after.split_at(word_end);
        let style = match word {
            "warning" => Style::Warning,
            "note" | "info" => Style::Dim,
            _ => return line.to_string(),
        };
        return format!(
            "{}severity: {}{}",
            &line[..at],
            paint(true, style, word),
            rest
        );
    }
    line.to_string()
}

#[cfg(test)]
mod tests;
