//! The `+N more ... not shown` line of `check --format agent` (#21275).
//!
//! An agent has to know which lines the cap hid. Pointing it at
//! `--format json` instead cost up to 1 MB on real pull requests, and that
//! document has its own byte budget, so it could omit the same findings.

use super::repository_display_path;
use crate::domain::Finding;
use std::collections::BTreeSet;
use std::path::Path;

/// Character budget for the location list, so a very large diff cannot push
/// `limits=`, `next=` and `verify=` out of a bounded report.
const LOCATION_BUDGET: usize = 400;

/// One line naming how many `kind` rows the cap hid and where they are, as
/// `FILE:LINE,LINE-LINE` groups in row order. `ripr explain FILE:LINE` reads
/// any of them. Locations past the budget are counted, never dropped silently.
pub(super) fn line(root: &Path, kind: &str, hidden: &[&Finding]) -> String {
    let mut files: Vec<(String, BTreeSet<usize>)> = Vec::new();
    for finding in hidden {
        let location = &finding.probe.location;
        let path = super::field(&repository_display_path(root, &location.file));
        match files.iter_mut().find(|(file, _)| *file == path) {
            Some((_, lines)) => {
                lines.insert(location.line);
            }
            None => files.push((path, BTreeSet::from([location.line]))),
        }
    }
    let mut shown = String::new();
    let mut unlisted = 0;
    for (file, lines) in &files {
        let mut named = false;
        for (start, end) in line_ranges(lines) {
            let range = if start == end {
                start.to_string()
            } else {
                format!("{start}-{end}")
            };
            let entry = match (named, shown.is_empty()) {
                (true, _) => format!(",{range}"),
                (false, true) => format!("{file}:{range}"),
                (false, false) => format!("; {file}:{range}"),
            };
            if unlisted > 0 || (!shown.is_empty() && shown.len() + entry.len() > LOCATION_BUDGET) {
                unlisted += lines.range(start..=end).count();
                continue;
            }
            shown.push_str(&entry);
            named = true;
        }
    }
    if unlisted > 0 {
        shown.push_str(&format!(
            "; {unlisted} further lines: `--format human-full` lists all"
        ));
    }
    format!("+{} more {kind} not shown: {shown}\n", hidden.len())
}

/// Sorted lines as inclusive runs: 136, 137, 138, 144 reads (136, 138), (144, 144).
fn line_ranges(lines: &BTreeSet<usize>) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for &line in lines {
        match ranges.last_mut() {
            Some((_, end)) if *end + 1 == line => *end = line,
            _ => ranges.push((line, line)),
        }
    }
    ranges
}

#[cfg(test)]
mod tests;
