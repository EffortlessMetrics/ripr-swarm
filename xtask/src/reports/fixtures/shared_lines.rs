//! Report-wide human lines that the goldens gate compares by class instead of
//! byte for byte, outside a few pinned fixtures (#18710, #18169).
//!
//! Every human golden repeats the same legend pointer and preview-support
//! note. A change to their wording re-blesses well over a thousand goldens on
//! `main`, but not the goldens that queued fixture PRs blessed before it, so
//! each such change ejected every queued fixture PR behind it. The gate now
//! treats exactly these lines as follows:
//!
//! - [`LEGEND_POINTER_LINES`]: a line equal to one of them is dropped, so its
//!   presence or absence is not compared.
//! - [`PREVIEW_NOTE_CAVEATS`]: in a line that is exactly
//!   `Note: <count> <language> file(s)` + [`PREVIEW_NOTE_MIDDLE`] + a listed
//!   caveat, the caveat is replaced by its class. The count, the language, the
//!   middle and the empty-result versus findings class stay compared.
//!
//! - [`LEGEND_BLOCK`]: the first-run `Evidence terms:` block (heading and
//!   eleven definition lines) is dropped when all twelve lines match, so its
//!   position in the report is not compared (#17835 moved it above
//!   `Start here:`). A block with any edited, missing or extra line is not a
//!   match and is compared as written.
//!
//! Nothing else is touched: an unlisted variant, or any finding, class or
//! verdict line, is compared as written. [`PINNED_FIXTURES`] are compared
//! verbatim, so they still catch a wording regression or a lost line. Bless
//! keeps writing the actual bytes; only the gate's equivalence changes.

/// Exact legend pointer lines (indentation included). Since #18710 a run that
/// prints the legend block omits the pointer; goldens blessed before that still
/// carry it, and this class comparison lets them pass until their next bless.
pub(super) const LEGEND_POINTER_LINES: [&str; 1] =
    ["    Terms: rerun with `--legend` for the stage, state and summary definitions"];

/// The first-run legend block, exactly as `ripr check` prints it: the heading
/// and the eleven lines of `HUMAN_EVIDENCE_LEGEND`
/// (`crates/ripr/src/output/human/sections.rs`). The unit tests bind this copy
/// to the pinned golden that carries it.
pub(super) const LEGEND_BLOCK: [&str; 12] = [
    "  Evidence terms:",
    "    Stages (static evidence): reach = test path to changed owner; infection = inputs can activate change;",
    "      propagation = changed effect reaches output; observation = related test/assertion evidence;",
    "      assertion = a test assertion tells intended from wrong behavior",
    "    States: yes = evidence found; weak = partial evidence; no = evidence not found; unknown/opaque = analysis limited;",
    "      missing = a needed test input or assertion is absent; not established = assertion unconfirmed; not applicable = stage unused",
    "    Summary terms: changed behavior = one change point ripr checked; appear noticed by tests = a test appears to notice the change;",
    "      partly noticed = tests appear to notice it only partly; reached but not noticed = linked to a test, but nothing appears to notice;",
    "      both can rest on a test link ripr could not confirm; the reach stage says which;",
    "      no test path = no test path found; unclear = analysis limited, not a verdict;",
    "      found = listed for review; suppressed by your settings = hidden by your suppression policy;",
    "      base-side = evidence from the old code, not an edit target; candidate line = changed line ripr considers",
];

/// The fixed text between the file count and the caveat.
pub(super) const PREVIEW_NOTE_MIDDLE: &str =
    " analyzed under preview support — preview evidence is advisory and may be incomplete. ";

/// Known caveat wordings, each mapped to the class it stands for.
pub(super) const PREVIEW_NOTE_CAVEATS: [(&str, &str); 4] = [
    (
        "An empty result here is NOT a clean Rust-grade result.",
        "<empty-result caveat>",
    ),
    (
        "An empty result here is not an all-clear.",
        "<empty-result caveat>",
    ),
    (
        "Treat its findings as advisory, not Rust-grade.",
        "<findings caveat>",
    ),
    ("Treat its findings as advisory.", "<findings caveat>"),
];

/// Fixtures whose human goldens keep the shared lines byte-exact: one that
/// prints the legend block (and, since #18710, no legend pointer), one with
/// each preview caveat class.
pub(super) const PINNED_FIXTURES: [&str; 3] = [
    "asserting_same_file_test_positive_control",
    "python_deleted_guarded_assignment_entered",
    "python_noop_annotation_only_change",
];

/// Apply the class comparison to one human golden of `fixture`.
pub(super) fn mask_shared_report_lines(fixture: &str, text: &str) -> String {
    if PINNED_FIXTURES.contains(&fixture) {
        return text.to_string();
    }
    let segments: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < segments.len() {
        let segment = segments[index];
        let line = body(segment);
        // The whole block or nothing: a partial or edited block stays.
        if line == LEGEND_BLOCK[0]
            && segments.len() - index >= LEGEND_BLOCK.len()
            && LEGEND_BLOCK
                .iter()
                .zip(&segments[index..])
                .all(|(expected, found)| body(found) == *expected)
        {
            index += LEGEND_BLOCK.len();
            continue;
        }
        index += 1;
        if LEGEND_POINTER_LINES.contains(&line) {
            continue;
        }
        match preview_note_class(line) {
            Some((head, class)) => {
                out.push_str(head);
                out.push_str(class);
                out.push_str(&segment[line.len()..]);
            }
            None => out.push_str(segment),
        }
    }
    out
}

/// One `split_inclusive` segment without its line ending.
fn body(segment: &str) -> &str {
    segment.trim_end_matches(['\r', '\n'])
}

/// For an exact preview note line, the text before the caveat and the
/// caveat's class.
fn preview_note_class(line: &str) -> Option<(&str, &'static str)> {
    let rest = line.strip_prefix("Note: ")?;
    let (files, caveat) = rest.split_once(PREVIEW_NOTE_MIDDLE)?;
    let (count, label) = files.split_once(' ')?;
    if count.is_empty() || !count.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let language = label
        .strip_suffix(" files")
        .or_else(|| label.strip_suffix(" file"))?;
    if !matches!(
        language,
        "Python" | "TypeScript" | "JavaScript" | "TypeScript/JavaScript"
    ) {
        return None;
    }
    let class = PREVIEW_NOTE_CAVEATS
        .iter()
        .find(|(wording, _)| *wording == caveat)
        .map(|(_, class)| *class)?;
    Some((&line[..line.len() - caveat.len()], class))
}

#[cfg(test)]
mod tests;
