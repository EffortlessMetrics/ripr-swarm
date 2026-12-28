//! The compact `Hidden:` block of a run that omitted findings on current code
//! (#21212).
//!
//! The rows name the other possible gaps: one row per file and class with
//! every line (or their span), best first when they do not all fit. One line then counts the
//! rest by kind. A row carries no reason, because `ripr explain FILE:LINE`
//! gives it when that selector is unique, or the row's finding id when the
//! line is shared (#22376); JSON and `human-full` keep every finding whole.

use super::{LOWER_PRIORITY_CANDIDATE, hidden_bullet_currentness};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

/// Rows of possible gaps the default screen lists.
const ROWS_LISTED: usize = 5;

/// Separate line runs one row names before it gives the span and a count.
const LINE_RUNS_LISTED: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Gap,
    NotJudged,
    Noticed,
    Old,
    Unresolved,
}

/// The kinds the closing line counts, in its order.
const COUNTED: [(Kind, &str); 4] = [
    (Kind::NotJudged, "ripr could not judge"),
    (Kind::Noticed, "the tests appear to notice"),
    (Kind::Old, "in old code (not an edit target)"),
    (Kind::Unresolved, "ripr could not tie to current code"),
];

impl Kind {
    fn of(finding: &Finding) -> Self {
        match hidden_bullet_currentness(finding) {
            LOWER_PRIORITY_CANDIDATE => {}
            "base-side" => return Self::Old,
            _ => return Self::Unresolved,
        }
        match finding.class {
            ExposureClass::WeaklyExposed
            | ExposureClass::ReachableUnrevealed
            | ExposureClass::NoStaticPath => Self::Gap,
            ExposureClass::Exposed => Self::Noticed,
            ExposureClass::InfectionUnknown
            | ExposureClass::PropagationUnknown
            | ExposureClass::StaticUnknown => Self::NotJudged,
        }
    }
}

/// The omitted findings that keep a row of their own, and the ones this block
/// prints. `has_route` names a finding whose own row carries a command id.
/// When nothing omitted is on current code, every finding keeps its row.
pub(super) fn split<'a>(
    omitted: &[&'a Finding],
    has_route: impl Fn(&Finding) -> bool,
) -> (Vec<&'a Finding>, Vec<&'a Finding>) {
    if omitted
        .iter()
        .all(|finding| matches!(Kind::of(finding), Kind::Old | Kind::Unresolved))
    {
        return (omitted.to_vec(), Vec::new());
    }
    omitted
        .iter()
        .copied()
        .partition(|finding| has_route(finding))
}

/// The printed block and the classes its rows name.
pub(super) struct Block {
    pub(super) text: String,
    pub(super) classes: Vec<ExposureClass>,
}

/// `commands_shown` is whether the screen printed an `ripr explain` command
/// whose flags the reader can reuse. `all_findings` is the full analyzed set
/// so shared `FILE:LINE` selectors can name a finding id when needed (#22376).
pub(super) fn block(
    root: &Path,
    all_findings: &[Finding],
    findings: &[&Finding],
    commands_shown: bool,
) -> Block {
    let mut rows: Vec<Vec<&Finding>> = Vec::new();
    // The shared check-JSON priority order decides which rows fit.
    let gaps: Vec<&Finding> = findings
        .iter()
        .copied()
        .filter(|finding| Kind::of(finding) == Kind::Gap)
        .collect();
    for index in crate::output::json::findings_priority::priority_order(&gaps) {
        let Some(&finding) = gaps.get(index) else {
            continue;
        };
        let same_row = rows.iter_mut().find(|row| {
            row.first().is_some_and(|first| {
                first.class == finding.class
                    && first.probe.location.file == finding.probe.location.file
            })
        });
        match same_row {
            Some(row) => row.push(finding),
            None => rows.push(vec![finding]),
        }
    }
    let mut display_rows: Vec<Vec<&Finding>> = Vec::new();
    for row in rows {
        display_rows.extend(display_segments(root, &row, all_findings));
    }
    let unlisted = display_rows
        .iter()
        .skip(ROWS_LISTED)
        .map(|row| row.len())
        .sum();
    display_rows.truncate(ROWS_LISTED);

    let mut text = String::new();
    let mut classes: Vec<ExposureClass> = Vec::new();
    let mut any_row_needs_finding_id = false;
    for row in &display_rows {
        let Some(bullet) = row_bullet(root, row, all_findings) else {
            continue;
        };
        if bullet.shows_finding_id {
            any_row_needs_finding_id = true;
        }
        text.push_str(&bullet.text);
        classes.push(bullet.class);
    }
    if commands_shown && !display_rows.is_empty() {
        if any_row_needs_finding_id {
            text.push_str(
                "  For the reason behind a row: run the `explain` command above with the row's `id:` when shown, or with FILE:LINE when that line names one finding\n",
            );
        } else {
            text.push_str(
                "  For the reason behind a row: run the `explain` command above with FILE:LINE in place of the finding id\n",
            );
        }
    }
    let mut rest: Vec<String> = Vec::new();
    if unlisted > 0 {
        rest.push(format!("{unlisted} more possible gap{}", plural(unlisted)));
    }
    for (kind, words) in COUNTED {
        let count = findings
            .iter()
            .filter(|finding| Kind::of(finding) == kind)
            .count();
        if count > 0 {
            rest.push(format!("{count} {words}"));
        }
    }
    if !rest.is_empty() {
        text.push_str(&format!("  Not listed: {}\n", rest.join(", ")));
    }
    Block { text, classes }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

struct RowBullet {
    text: String,
    class: ExposureClass,
    shows_finding_id: bool,
}

/// One grouped file/class row becomes one bullet for members with a unique
/// `FILE:LINE` and one bullet per ambiguous member (#22376).
fn display_segments<'a>(
    root: &Path,
    row: &[&'a Finding],
    all_findings: &[Finding],
) -> Vec<Vec<&'a Finding>> {
    let mut unambiguous: Vec<&'a Finding> = Vec::new();
    let mut segments: Vec<Vec<&'a Finding>> = Vec::new();
    for finding in row {
        if finding_needs_explain_id(finding, all_findings, root) {
            segments.push(vec![*finding]);
        } else {
            unambiguous.push(*finding);
        }
    }
    if !unambiguous.is_empty() {
        segments.insert(0, unambiguous);
    }
    segments
}

fn row_bullet(root: &Path, row: &[&Finding], all_findings: &[Finding]) -> Option<RowBullet> {
    let first = row.first().copied()?;
    let shows_finding_id = row.len() == 1 && finding_needs_explain_id(first, all_findings, root);
    let mut line = format!(
        "    - {} ({})\n",
        place(root, row),
        first.class.plain_label_with_stage()
    );
    if shows_finding_id {
        line = format!(
            "    - {} ({}); id: {}\n",
            place(root, row),
            first.class.plain_label_with_stage(),
            first.id
        );
    }
    Some(RowBullet {
        text: line,
        class: first.class.clone(),
        shows_finding_id,
    })
}

fn finding_needs_explain_id(finding: &Finding, all_findings: &[Finding], root: &Path) -> bool {
    for line in lines_to_check(finding) {
        if location_selector_is_ambiguous(finding, line, all_findings, root) {
            return true;
        }
    }
    false
}

fn lines_to_check(finding: &Finding) -> Vec<usize> {
    if let Some(base_line) = finding.base_line {
        return vec![base_line];
    }
    super::finding_lines(finding).collect::<Vec<_>>()
}

fn location_selector_is_ambiguous(
    finding: &Finding,
    line: usize,
    all_findings: &[Finding],
    root: &Path,
) -> bool {
    for selector in location_selectors_for_explain(root, finding, line) {
        let matches = all_findings
            .iter()
            .filter(|candidate| crate::app::selector_matches_location(&selector, candidate))
            .count();
        if matches > 1 {
            return true;
        }
    }
    false
}

fn location_selectors_for_explain(root: &Path, finding: &Finding, line: usize) -> Vec<String> {
    let displayed = crate::output::path::human_location_text(root, &finding.probe.location.file);
    let mut selectors = vec![format!("{displayed}:{line}")];
    if let Some(rest) = displayed.strip_prefix("./") {
        selectors.push(format!("{rest}:{line}"));
    }
    let stable = crate::analysis::stable_path_text(&finding.probe.location.file);
    let stable_selector = format!("{stable}:{line}");
    if !selectors.contains(&stable_selector) {
        selectors.push(stable_selector);
    }
    selectors
}

/// `path:lines` for one row. A finding on a removed line is named by its old
/// line, because the current line at its anchor was never the one removed
/// (#17421).
fn place(root: &Path, row: &[&Finding]) -> String {
    let file = row
        .first()
        .map(|finding| finding.probe.location.file.as_path())
        .unwrap_or(Path::new(""));
    let mut text = crate::output::path::human_location_text(root, file);
    let current: Vec<usize> = row
        .iter()
        .filter(|finding| finding.base_line.is_none())
        .flat_map(|finding| super::finding_lines(finding))
        .collect();
    let old: Vec<usize> = row.iter().filter_map(|finding| finding.base_line).collect();
    if !current.is_empty() {
        text.push(':');
        text.push_str(&super::line_runs_text(
            current.into_iter(),
            LINE_RUNS_LISTED,
        ));
    }
    if !old.is_empty() {
        text.push_str(&format!(
            " (old line{} {})",
            plural(old.len()),
            super::line_runs_text(old.into_iter(), LINE_RUNS_LISTED)
        ));
    }
    text
}

#[cfg(test)]
mod tests;
