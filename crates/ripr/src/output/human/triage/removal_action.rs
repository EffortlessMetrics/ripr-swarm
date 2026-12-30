//! #15335: the `Safe next action` line for a run whose only findings are
//! removed lines. Removed code is never an edit target, so nothing is
//! selected for repair. The line still says what the static evidence on the
//! removed lines shows and what the user can still check (#17401: it read as
//! "nothing to check" on a deletion-only diff), instead of "nothing to act on".

use crate::domain::{ExposureClass, Finding, REMOVED_FUNCTION_STILL_CALLED, SourceCurrentness};

/// The `State:` words for a run where nothing is selected and every omitted
/// finding is a removed line. "no gap selected for repair" read as "nothing
/// to look at"; this names why nothing is selected. The state id
/// (`no_actionable_gap`) is unchanged.
pub(super) const REMOVAL_ONLY_STATE: &str =
    "every finding left is on removed code, so ripr suggests no new test";

/// True when the omitted set is non-empty and every finding in it is a
/// removed line (`base_deleted`). Moved or renamed code, unresolved
/// currentness, candidate findings and an empty set are not removal-only.
pub(super) fn is_removal_only(omitted: &[&Finding]) -> bool {
    !omitted.is_empty()
        && omitted
            .iter()
            .all(|finding| finding.source_currentness == SourceCurrentness::BaseDeleted)
}

/// The line when every omitted finding is a removed line (`base_deleted`);
/// `None` for any other mix (moved or renamed code, unresolved currentness,
/// candidate findings, or an empty set), which keeps its earlier wording.
/// `rerun` is the flags before the format value (`rerun_format_flags`).
pub(super) fn removal_only_safe_action_line(omitted: &[&Finding], rerun: &str) -> Option<String> {
    if !is_removal_only(omitted) {
        return None;
    }
    // #20827: a test that names a removed function no longer builds, so that
    // is the thing to do, before any reading of the evidence.
    let mut calls: Vec<String> = Vec::new();
    for call in omitted.iter().filter_map(|finding| still_called(finding)) {
        if !calls.contains(&call) {
            calls.push(call);
        }
    }
    if let Some(first) = calls.first() {
        let more = match calls.len() - 1 {
            0 => String::new(),
            more => format!(" ({more} more removed function(s) listed with --format human-full)"),
        };
        return Some(format!("  Safe next action: {first}{more}\n"));
    }
    Some(format!(
        "  Safe next action: the diff removes code, so ripr suggests no new test; still check the removal: a test that appears to check removed behavior may need updating, and removed behavior no test checks deserves a manual look. Static evidence on the removed code: {}. Rerun with {rerun} human-full for the evidence on each removed line\n",
        removed_class_counts(omitted)
    ))
}

/// How many removed lines the `Removed code` block lists before it points
/// at `--format human-full` for the rest (the Hidden list is bounded too).
const REMOVED_ROW_LIMIT: usize = 3;

/// #15617: the lines under `Safe next action` for a removal-only run. Each
/// row names one removed line, the code that stood there, and what the
/// static evidence on that old line shows, so the default view answers
/// "what was removed, and do tests appear to check it" without a rerun.
/// `None` for any mix `removal_only_safe_action_line` also declines.
///
/// The flag is true when the block names every removed line, so a second list
/// of the same lines would add nothing (#20589).
///
/// The rows restate each finding's class in removal words. They add no
/// verdict, select nothing for repair and claim no runtime outcome.
pub(super) fn removal_only_rows(
    root: &std::path::Path,
    omitted: &[&Finding],
    rerun: &str,
) -> Option<(String, bool)> {
    if !is_removal_only(omitted) {
        return None;
    }
    let mut rows: Vec<String> = Vec::new();
    for finding in omitted {
        let code = super::super::sections::one_line(&finding.probe.expression);
        let subject = if code.is_empty() {
            String::new()
        } else {
            format!(" `{}`", code.replace('`', "'"))
        };
        // #15335: the old-file line when the producer named one. A finding
        // without it keeps the current-file position, labelled as such, so a
        // reader never takes a projected line for an old one.
        let line = match finding.base_line {
            Some(old) => format!(" (old line {old})"),
            None => format!(" (current line {})", finding.probe.location.line),
        };
        let row = format!(
            "    - {}{}{} (kind: {}): {}\n",
            crate::output::path::human_location_text(root, &finding.probe.location.file),
            line,
            subject,
            // The same line can carry two findings; the kind tells them apart.
            super::super::evidence_lines::plain_probe_family(&finding.probe.family),
            still_called(finding).map_or_else(
                || removed_class_words(&finding.class).to_string(),
                |call| format!("part of a removed function; {call}"),
            )
        );
        if !rows.contains(&row) {
            rows.push(row);
        }
    }
    let mut out =
        String::from("  Removed code (static evidence on the old lines, not a test result):\n");
    for row in rows.iter().take(REMOVED_ROW_LIMIT) {
        out.push_str(row);
    }
    if rows.len() > REMOVED_ROW_LIMIT {
        out.push_str(&format!(
            "    - {} more: rerun with {rerun} human-full\n",
            rows.len() - REMOVED_ROW_LIMIT
        ));
    }
    Some((out, rows.len() <= REMOVED_ROW_LIMIT))
}

/// The sentence naming the test that still calls the function this removed
/// line stood in, when the analysis found one.
fn still_called(finding: &Finding) -> Option<String> {
    finding
        .missing
        .iter()
        .find(|missing| missing.contains(REMOVED_FUNCTION_STILL_CALLED))
        .cloned()
}

/// What a class says about a removed line. The class was computed for the
/// old code against the current tests, so it reads as whether a test
/// appears to check the behavior that is now gone.
fn removed_class_words(class: &ExposureClass) -> &'static str {
    match class {
        ExposureClass::Exposed => "a related test appears to check this behavior",
        ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed => class.plain_gloss(),
        ExposureClass::NoStaticPath => "no test path was found",
        ExposureClass::InfectionUnknown
        | ExposureClass::PropagationUnknown
        | ExposureClass::StaticUnknown => {
            "ripr could not tell whether a test checks it (analysis limited, not a verdict)"
        }
    }
}

/// The class counts in the Summary line's plain words, in its order, with
/// zero counts left out.
fn removed_class_counts(omitted: &[&Finding]) -> String {
    let count = |matches: fn(&ExposureClass) -> bool| {
        omitted
            .iter()
            .filter(|finding| matches(&finding.class))
            .count()
    };
    let buckets = [
        (
            count(|class| *class == ExposureClass::Exposed),
            "appear noticed by tests",
        ),
        (
            count(|class| *class == ExposureClass::WeaklyExposed),
            "partly noticed",
        ),
        (
            count(|class| *class == ExposureClass::ReachableUnrevealed),
            "reached but not noticed",
        ),
        (
            count(|class| *class == ExposureClass::NoStaticPath),
            "no test path",
        ),
        (
            count(|class| {
                matches!(
                    class,
                    ExposureClass::InfectionUnknown
                        | ExposureClass::PropagationUnknown
                        | ExposureClass::StaticUnknown
                )
            }),
            "unclear",
        ),
    ];
    buckets
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, words)| format!("{n} {words}"))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests;
