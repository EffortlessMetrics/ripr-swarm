//! Per-finding verdict lines for `-v`/`--verbose` and `RIPR_VERBOSE`.
//!
//! When a run looks wrong, the first question is why each finding landed in
//! its class. These lines print, for every finding the run reports (after
//! suppression and owner opt-outs), the class, the five static stage states,
//! the first stage that is not `yes` with the reason ripr recorded for it,
//! and any analysis stop reason. They read only fields the finding already
//! carries, and they are printed only when stderr diagnostics are on: a
//! default run neither formats nor prints them.

use crate::domain::{Finding, StageEvidence, StageState};
use crate::terminal_text::terminal_safe;

/// Most findings traced one line each. A larger run names how many more
/// exist and where to read them, so a huge diff cannot flood stderr.
pub(crate) const MAX_VERDICT_LINES: usize = 50;

/// The longest stage reason printed on a verdict line, in characters.
const MAX_REASON_CHARS: usize = 200;

/// One stderr line per finding (bounded by [`MAX_VERDICT_LINES`]), plus an
/// overflow line when findings were left out.
pub(crate) fn verdict_lines(findings: &[&Finding]) -> Vec<String> {
    let mut lines: Vec<String> = findings
        .iter()
        .take(MAX_VERDICT_LINES)
        .copied()
        .map(verdict_line)
        .collect();
    if findings.len() > MAX_VERDICT_LINES {
        lines.push(format!(
            "ripr: verdict: {} more finding(s) not traced here; `ripr explain <file:line>` shows the stage evidence for one",
            findings.len() - MAX_VERDICT_LINES
        ));
    }
    lines
}

fn verdict_line(finding: &Finding) -> String {
    let ripr = &finding.ripr;
    let stages: [(&str, &StageEvidence); 5] = [
        ("reach", &ripr.reach),
        ("infect", &ripr.infect),
        ("propagate", &ripr.propagate),
        ("observe", &ripr.reveal.observe),
        ("discriminate", &ripr.reveal.discriminate),
    ];
    let states = stages
        .iter()
        .map(|(name, stage)| format!("{name}={}", stage.state.as_str()))
        .collect::<Vec<_>>()
        .join(" ");
    let mut line = format!(
        "ripr: verdict {}:{} {} [{states}]",
        // The same stable spelling `explain` selection matches (#3609), so a
        // copied verdict location selects its finding; then the shared human
        // display rule folds a Windows verbatim prefix from a canonicalized
        // root (`//?/<drive>:/..` renders `<drive>:/..`,
        // `//?/UNC/server/share/..` renders `//server/share/..`); the drive
        // form suffix-matches and the locator matcher equates the two UNC
        // spellings, so both still select (#15921).
        // One stderr line per finding: a line break in the name is spelled.
        crate::output::path::prose_path_text(&crate::output::path::human_path_text(
            &crate::analysis::stable_path_text(&finding.probe.location.file),
            cfg!(windows),
        )),
        finding.probe.location.line,
        finding.class.as_str(),
    );
    if let Some((name, stage)) = stages
        .iter()
        .find(|(_, stage)| !matches!(stage.state, StageState::Yes | StageState::NotApplicable))
    {
        let reason = one_line_bounded(&stage.summary);
        if !reason.is_empty() {
            line.push_str(&format!("; first stage short of yes: {name}: {reason}"));
        }
    }
    if !finding.stop_reasons.is_empty() {
        let stops = finding
            .stop_reasons
            .iter()
            .map(|reason| reason.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        line.push_str(&format!("; stopped: {stops}"));
    }
    terminal_safe(line)
}

/// Collapse a recorded reason onto one line and bound its length, so one
/// finding can never print more than one stderr line.
fn one_line_bounded(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= MAX_REASON_CHARS {
        return collapsed;
    }
    let mut bounded: String = collapsed.chars().take(MAX_REASON_CHARS).collect();
    bounded.push('…');
    bounded
}

#[cfg(test)]
mod tests;
