//! Gaps that a check snapshot names without listing them as findings: a finding
//! can count more gaps than the report shows, and can hold places that stayed
//! undecided. Their ids are in its `unlisted_gaps` field. Such a gap did not
//! appear or go away because it entered or left the list.

use super::{StaticSeamRecord, TargetedTestOutcomeReport, review::review_attention_class};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// How many ids one sentence of the report names.
const NAMED: usize = 5;

/// One gap that at least one snapshot does not list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct UnlistedGap {
    seam_id: String,
    /// The grip class when the snapshot lists the gap, `gap_not_listed`,
    /// `undecided`, or `absent`.
    before: String,
    after: String,
}

/// The state of each unlisted gap in a snapshot's findings, by gap id.
pub(super) fn read(findings: &[Value]) -> BTreeMap<String, String> {
    findings
        .iter()
        .filter_map(|finding| finding.get("unlisted_gaps").and_then(Value::as_array))
        .flatten()
        .filter_map(|gap| {
            let id = gap.get("canonical_gap_id").and_then(Value::as_str)?;
            let state = match gap.get("state").and_then(Value::as_str)? {
                "gap" => "gap_not_listed",
                _ => "undecided",
            };
            Some((id.to_string(), state.to_string()))
        })
        .collect()
}

type Side<'a> = (
    &'a BTreeMap<String, StaticSeamRecord>,
    &'a BTreeMap<String, String>,
);

pub(super) fn compare(before: Side<'_>, after: Side<'_>) -> Vec<UnlistedGap> {
    let state = |(listed, unlisted): Side<'_>, id: &String| {
        listed
            .get(id)
            .map(|seam| &seam.seam_grip_class)
            .or_else(|| unlisted.get(id))
            .map_or_else(|| "absent".to_string(), String::clone)
    };
    let one_side = |id: &&String| !(before.0.contains_key(*id) && after.0.contains_key(*id));
    before
        .1
        .keys()
        .chain(after.1.keys())
        .filter(one_side)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|id| UnlistedGap {
            seam_id: id.clone(),
            before: state(before, id),
            after: state(after, id),
        })
        .collect()
}

pub(super) fn json(gaps: &[UnlistedGap]) -> Value {
    gaps.iter()
        .map(|gap| json!({"seam_id": gap.seam_id, "before": gap.before, "after": gap.after}))
        .collect()
}

/// What the reader of the movement counts must know. Empty when both snapshots
/// list everything and the after run covered the whole diff.
pub(super) fn lines(report: &TargetedTestOutcomeReport) -> Vec<String> {
    let mut lines = Vec::new();
    if report.after_run_partial {
        lines.push(PARTIAL.to_string());
    }
    if !report.unlisted_gaps.is_empty() {
        lines.push(format!(
            "Not in the movement counts: {} that a snapshot counted or left undecided without listing. {}.",
            counted(report.unlisted_gaps.len()),
            named(&report.unlisted_gaps.iter().collect::<Vec<_>>())
        ));
    }
    lines
}

/// The unlisted gaps that are still open in the after snapshot.
pub(super) fn open_after(report: &TargetedTestOutcomeReport) -> Vec<String> {
    let open: Vec<&UnlistedGap> = report
        .unlisted_gaps
        .iter()
        .filter(|gap| gap.after != "absent" && review_attention_class(&gap.after))
        .collect();
    let mut lines = Vec::new();
    if !open.is_empty() {
        lines.push(format!(
            "Still open or undecided in the after snapshot: {}. {}.",
            counted(open.len()),
            named(&open)
        ));
    }
    if report.after_run_partial {
        lines.push(PARTIAL.to_string());
    }
    lines
}

const PARTIAL: &str = "The after run was partial: it did not compare the whole diff, so a gap that is missing from it may be undecided instead of closed.";

fn counted(count: usize) -> String {
    format!("{count} {}", if count == 1 { "gap" } else { "gaps" })
}

fn named(gaps: &[&UnlistedGap]) -> String {
    let mut text = gaps
        .iter()
        .take(NAMED)
        .map(|gap| format!("{}: {} -> {}", gap.seam_id, gap.before, gap.after))
        .collect::<Vec<_>>()
        .join("; ");
    if gaps.len() > NAMED {
        text.push_str(&format!(
            "; and {} more in the JSON report",
            gaps.len() - NAMED
        ));
    }
    text
}
