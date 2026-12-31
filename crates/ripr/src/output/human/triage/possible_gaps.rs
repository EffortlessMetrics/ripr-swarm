//! The compact `Hidden:` block of a run that omitted findings on current code
//! (#21212).
//!
//! The rows name the other possible gaps: one row per file and class with
//! every line (or their span), best first when they do not all fit. One line then counts the
//! rest by kind. A row carries no reason, because `ripr explain FILE:LINE`
//! gives it; JSON and `human-full` keep every finding whole.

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
/// whose flags the reader can reuse.
pub(super) fn block(root: &Path, findings: &[&Finding], commands_shown: bool) -> Block {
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
    let unlisted: usize = rows.iter().skip(ROWS_LISTED).map(Vec::len).sum();
    rows.truncate(ROWS_LISTED);

    let mut text = String::new();
    let mut classes: Vec<ExposureClass> = Vec::new();
    for row in &rows {
        let Some(first) = row.first() else { continue };
        text.push_str(&format!(
            "    - {} ({})\n",
            place(root, row),
            first.class.plain_label_with_stage()
        ));
        classes.push(first.class.clone());
    }
    if commands_shown && !rows.is_empty() {
        text.push_str(
            "  For the reason behind a row: run the `explain` command above with FILE:LINE in place of the finding id\n",
        );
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
        let old_file = row
            .iter()
            .find_map(|finding| finding.old_file_text())
            .map_or_else(String::new, |name| format!(" of {name}"));
        text.push_str(&format!(
            " (old line{} {}{old_file})",
            plural(old.len()),
            super::line_runs_text(old.into_iter(), LINE_RUNS_LISTED)
        ));
    }
    text
}

#[cfg(test)]
mod tests;
