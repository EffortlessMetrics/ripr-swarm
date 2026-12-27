//! A whole-repository `ripr check` as the current side of `ripr baseline diff`
//! and `ripr baseline update` (#21852).
//!
//! `ripr baseline create --from-check` records the gap ids `ripr check` prints.
//! A gate decision is built from seams, and several of those ids have no seam
//! of the same name (macro calls, `static_unknown` lines, `?` paths), while a
//! seam can read as observed where the check still reports the gap. So a gate
//! decision that does not mention such an entry has not shown that the gap is
//! fixed. The command that recorded the entry can: a complete run lists every
//! finding, and a fixed gap stays in the list under the same id as `exposed`.

use super::baseline::{
    WHOLE_REPO_CHECK_SOURCE, WHOLE_REPO_GAP_CLASSES, check_finding_identity,
    check_findings_as_decisions, normalize_fallback_path,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Where [`prepare_current`] leaves what the check said about each gap id.
const FACTS_KEY: &str = "whole_repository_check";
const CHECK_ROUTE: &str = "run `ripr check --candidate-tree HEAD --format json > check.json` on the commit with the fix and pass `--current check.json`";

/// What a whole-repository check says about gaps that are not open.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct WholeCheckFacts {
    /// Ids whose every finding is `exposed`, with a finding for every entry.
    exposed_gap_ids: BTreeSet<String>,
    /// Exposed ids whose condition is also an open gap the baseline does not
    /// list, with its `file:line`. The gap may have been renamed or moved, and
    /// tested code may have taken over its old name.
    reused_gap_ids: BTreeMap<String, String>,
    /// Ids with a finding ripr could not classify and none that is a gap.
    unjudged_gap_ids: BTreeSet<String>,
    /// Files with at least one finding, so files the run did read.
    files_with_findings: BTreeSet<String>,
    /// Files of baseline entries that are neither in the run nor on disk.
    removed_files: BTreeSet<String>,
    /// `file:line` of an open gap the baseline has no entry for, or one printed
    /// without an id beyond the number there were at creation. A rename, a
    /// move or a reformat changes a gap's id, so it may be a missing one.
    unrecorded_gap: Option<String>,
    /// The same per file for findings ripr could not classify or give an id.
    /// The baseline never records those, so only the entry's own file is suspect.
    unclassified_in_file: BTreeMap<String, String>,
}

/// Why a baseline entry is absent from the current side.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum CheckAbsence {
    Resolved(String),
    NotEvaluated(String),
}

/// Turn a whole-repository check artifact into the current-side document the
/// delta and the update read. Any other document is returned unchanged.
///
/// Refuses what `--from-check` refuses: a scoped, incomplete or shortened run
/// would make open gaps look absent.
pub(crate) fn prepare_current(
    current_json: String,
    baseline_json: &str,
    root: &Path,
) -> Result<String, String> {
    let Ok(check) = serde_json::from_str::<Value>(&current_json) else {
        // The consumer owns the parse error and its recovery text.
        return Ok(current_json);
    };
    let is_check = check.get("tool").and_then(Value::as_str) == Some("ripr")
        && check.get("findings").is_some_and(Value::is_array)
        && check.get("decisions").is_none();
    if !is_check {
        return Ok(current_json);
    }
    let mut decisions = check_findings_as_decisions(&check)
        .map_err(|error| format!("cannot compare the baseline with this check; write it again with `ripr check --candidate-tree HEAD --format json`: {error}"))?;
    // Findings of any other class are placeholders here.
    decisions.retain(|decision| {
        decision.get("source").and_then(Value::as_str) == Some(WHOLE_REPO_CHECK_SOURCE)
    });
    refuse_requested_scope(&check)?;
    let entries_per_id = baseline_gap_counts(baseline_json);
    let mut unclaimed = entries_per_id.clone();
    let mut open = BTreeSet::new();
    let mut unlisted_without_id = gaps_without_id_at_creation(baseline_json);
    let mut unrecorded_gap = None;
    let mut unrecorded_ids = BTreeMap::new();
    for decision in &decisions {
        let id = decision.get("canonical_gap_id").and_then(Value::as_str);
        open.extend(id.map(str::to_string));
        let known = match id {
            Some(id) => unclaimed.get_mut(id),
            None => Some(&mut unlisted_without_id),
        };
        match known.filter(|count| **count > 0) {
            Some(count) => *count -= 1,
            None => {
                let place = place(
                    decision.pointer("/placement/path").and_then(Value::as_str),
                    decision.pointer("/placement/line"),
                );
                if let Some(id) = id {
                    unrecorded_ids.insert(id.to_string(), place.clone());
                }
                unrecorded_gap.get_or_insert(place);
            }
        }
    }
    // `--from-check` records no finding without a gap id, so one is not new
    // here either.
    decisions.retain(|decision| {
        decision
            .get("canonical_gap_id")
            .is_some_and(Value::is_string)
    });
    let mut facts = WholeCheckFacts {
        unrecorded_gap,
        ..WholeCheckFacts::default()
    };
    let mut exposed = BTreeMap::<String, usize>::new();
    let mut exposed_conditions = Vec::new();
    let mut unrecorded_conditions = BTreeMap::new();
    for finding in check
        .get("findings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let (id, path) = check_finding_identity(finding);
        let class = finding.get("classification").and_then(Value::as_str);
        let is_gap = class.is_some_and(|class| WHOLE_REPO_GAP_CLASSES.contains(&class));
        if let Some(path) = path {
            if class != Some("exposed") && (!is_gap || id.is_none()) {
                facts
                    .unclassified_in_file
                    .entry(path.clone())
                    .or_insert_with(|| place(Some(&path), finding.pointer("/probe/line")));
            }
            facts.files_with_findings.insert(path);
        }
        let Some(id) = id else {
            continue;
        };
        if let Some(condition) = gap_condition(finding) {
            if class == Some("exposed") {
                exposed_conditions.push((id.clone(), condition));
            } else if let Some(place) = unrecorded_ids.get(&id) {
                unrecorded_conditions.insert(condition, place);
            }
        }
        if open.contains(&id) {
            continue;
        }
        if class == Some("exposed") {
            *exposed.entry(id).or_default() += 1;
        } else {
            facts.unjudged_gap_ids.insert(id);
        }
    }
    facts.reused_gap_ids = exposed_conditions
        .into_iter()
        .filter_map(|(id, condition)| Some((id, (*unrecorded_conditions.get(&condition)?).clone())))
        .collect();
    // Two entries can share an id. If one of their gaps is `exposed` and the
    // other was renamed, the one finding does not answer for both.
    facts.exposed_gap_ids = exposed
        .into_iter()
        .filter(|(id, count)| {
            !facts.unjudged_gap_ids.contains(id)
                && *count >= entries_per_id.get(id).copied().unwrap_or(0)
        })
        .map(|(id, _)| id)
        .collect();
    // A file is only gone if this root is the checkout the run read.
    let root_is_the_checkout = facts
        .files_with_findings
        .iter()
        .all(|path| root.join(path).is_file());
    facts.removed_files = baseline_paths(baseline_json)
        .into_iter()
        .filter(|_| root_is_the_checkout)
        .filter(|path| !facts.files_with_findings.contains(path))
        // An unreadable path is not shown to be gone.
        .filter(|path| matches!(root.join(path).try_exists(), Ok(false)))
        .collect();
    let mut current = json!({
        "schema_version": super::baseline::SCHEMA_VERSION,
        "root": check.get("root").cloned().unwrap_or(Value::Null),
        "subject": {
            "analyzer_version": check
                .pointer("/subject/analyzer_version")
                .cloned()
                .unwrap_or(Value::Null),
        },
        "analysis_scope": { "scope": FACTS_KEY, "run_status": "complete" },
        "decisions": decisions,
    });
    current[FACTS_KEY] = serde_json::to_value(&facts)
        .map_err(|err| format!("failed to read check findings: {err}; this is a ripr bug, report it with the command you ran"))?;
    Ok(current.to_string())
}

/// `--path` and `--exclude` leave files out at the user's request, and the run
/// still counts as complete. A gap that moved into one of them would look gone.
/// Files that `ripr.toml` or `.gitattributes` leaves out carry the same kind
/// from a later stage. Those rules are part of the repository and also applied
/// when the baseline was made, so they do not refuse the check.
fn refuse_requested_scope(check: &Value) -> Result<(), String> {
    let scoped = check
        .pointer("/analysis_outcome/outcome/limitations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|limitation| {
            let text = |field: &str| limitation.get(field).and_then(Value::as_str);
            text("kind") == Some("requested_scope_excluded")
                && text("producer_stage") == Some("diff_load")
        });
    let Some(scoped) = scoped else {
        return Ok(());
    };
    let detail = scoped
        .get("bounded_detail")
        .and_then(Value::as_str)
        .unwrap_or("`--path` or `--exclude` left files out");
    Err(format!(
        "cannot compare the baseline with this check: it did not read the whole repository ({detail}), so a gap that moved into one of those files would look fixed; run `ripr check --candidate-tree HEAD --format json > check.json` without `--path` or `--exclude` and pass that file"
    ))
}

/// What the gap is about, apart from where the code is: a rename or a move
/// keeps it. TypeScript findings carry no structured gap, so their changed line
/// stands in for the discriminator.
fn gap_condition(finding: &Value) -> Option<Vec<String>> {
    let read = |pointers: &[&str]| {
        pointers
            .iter()
            .map(|pointer| Some(finding.pointer(pointer)?.as_str()?.trim().to_string()))
            .collect::<Option<Vec<_>>>()
    };
    read(&[
        "/canonical_gap/language",
        "/canonical_gap/behavior_kind",
        "/canonical_gap/probe_kind",
        "/canonical_gap/normalized_discriminator",
    ])
    .or_else(|| read(&["/probe/family", "/probe/expression"]))
}

fn place(path: Option<&str>, line: Option<&Value>) -> String {
    let path = path.unwrap_or("an unnamed file");
    match line.and_then(Value::as_u64) {
        Some(line) => format!("{path}:{line}"),
        None => path.to_string(),
    }
}

/// How many entries the baseline has for each gap id.
fn baseline_gap_counts(baseline_json: &str) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    let baseline = serde_json::from_str::<Value>(baseline_json).unwrap_or_default();
    for entry in baseline
        .get("entries")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(id) = super::baseline_delta::canonical_gap_id_from_value(entry) {
            *counts.entry(id).or_default() += 1;
        }
    }
    counts
}

/// How many open gaps had no id when the baseline was made. `create` cannot
/// list those, so it counts them; only one more than that is a new one.
fn gaps_without_id_at_creation(baseline_json: &str) -> usize {
    serde_json::from_str::<Value>(baseline_json)
        .ok()
        .and_then(|baseline| baseline.pointer("/summary/skipped/fallback_only")?.as_u64())
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or(0)
}

fn baseline_paths(baseline_json: &str) -> BTreeSet<String> {
    serde_json::from_str::<Value>(baseline_json)
        .ok()
        .as_ref()
        .and_then(|baseline| baseline.get("entries")?.as_array())
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.get("path")?.as_str())
        .map(normalize_fallback_path)
        .collect()
}

impl WholeCheckFacts {
    pub(super) fn of_current(current: &Value) -> Option<Self> {
        serde_json::from_value(current.get(FACTS_KEY)?.clone()).ok()
    }

    /// Whether this run printed `id` for a finding that is not an open gap.
    pub(super) fn names(&self, id: &str) -> bool {
        self.exposed_gap_ids.contains(id) || self.unjudged_gap_ids.contains(id)
    }
}

/// The path/line/class fallback of a current decision. A whole-repository
/// check names its gaps by the id its entries carry, so another gap that now
/// sits on the same line must not be joined to an entry whose own gap is gone.
pub(super) fn current_fallback_identity(
    decision: &Value,
    path: Option<&str>,
    line: Option<u64>,
    static_class: Option<&str>,
) -> Option<String> {
    if decision.get("source").and_then(Value::as_str) == Some(WHOLE_REPO_CHECK_SOURCE) {
        return None;
    }
    super::baseline::fallback_identity(path, line, static_class)
}

/// Read the absence of one baseline entry when the entry or the current side
/// came from a whole-repository check. `None` leaves it to the gate rules.
pub(super) fn check_absence(
    facts: Option<&WholeCheckFacts>,
    entry_source: Option<&str>,
    gap_id: Option<&str>,
    path: Option<&str>,
    (baseline_build, current_build): (Option<&str>, Option<&str>),
) -> Option<CheckAbsence> {
    let from_check = entry_source == Some(WHOLE_REPO_CHECK_SOURCE);
    let Some(facts) = facts else {
        return from_check.then(|| {
            CheckAbsence::NotEvaluated(format!(
                "this entry was recorded from a whole-repository `ripr check`, and a gate decision does not list every gap that check reports; {CHECK_ROUTE}"
            ))
        });
    };
    let Some(gap_id) = gap_id.filter(|_| from_check) else {
        return Some(CheckAbsence::NotEvaluated(
            "this entry was not recorded by `ripr baseline create --from-check`, so a whole-repository `ripr check` may print another id for it; pass the gate decision that `ripr gate evaluate` or `ripr gate check` writes"
                .to_string(),
        ));
    };
    if let Some(place) = facts.reused_gap_ids.get(gap_id) {
        return Some(CheckAbsence::NotEvaluated(format!(
            "the current whole-repository check reports this gap id as `exposed`, but it also reports the same condition as an open gap at `{place}`, which the baseline does not list; the gap may have moved there while tested code took over its old name; add a test for `{place}`, or remove the entry by hand if the two are unrelated"
        )));
    }
    if facts.exposed_gap_ids.contains(gap_id) {
        return Some(CheckAbsence::Resolved(
            "The current whole-repository check reports this gap as `exposed`.".to_string(),
        ));
    }
    if facts.unjudged_gap_ids.contains(gap_id) {
        return Some(CheckAbsence::NotEvaluated(
            "the current whole-repository check could not classify this gap".to_string(),
        ));
    }
    let path = path.map(normalize_fallback_path).unwrap_or_default();
    let removed_file = facts.removed_files.contains(&path);
    if !removed_file && !facts.files_with_findings.contains(&path) {
        return Some(CheckAbsence::NotEvaluated(format!(
            "the current whole-repository check reports nothing in `{path}`, so it may not have read that file; check the language and exclude settings in ripr.toml, or remove the entry by hand if the code is gone"
        )));
    }
    let successor = facts
        .unrecorded_gap
        .as_ref()
        .or_else(|| facts.unclassified_in_file.get(&path));
    if let Some(successor) = successor {
        return Some(CheckAbsence::NotEvaluated(format!(
            "the current whole-repository check prints no gap with this id, but it reports `{successor}`, which the baseline does not list and which may be the same gap after a rename, move or reformat; remove the entry by hand if the gap is fixed or its code is gone"
        )));
    }
    if removed_file {
        return Some(CheckAbsence::Resolved(format!(
            "`{path}` no longer exists."
        )));
    }
    if baseline_build.is_none() || baseline_build != current_build {
        let build = |build: Option<&str>| build.unwrap_or("none recorded").to_string();
        return Some(CheckAbsence::NotEvaluated(format!(
            "the current whole-repository check prints no gap with this id, but the baseline and the check are not known to come from the same ripr build (baseline `{}`, current `{}`), and another build may print another id; remove the entry by hand if the code is gone, or re-create the baseline with `ripr baseline create --from-check check.json --force`",
            build(baseline_build),
            build(current_build),
        )));
    }
    Some(CheckAbsence::Resolved(
        "The current whole-repository check, made by the same ripr build, no longer reports this gap."
            .to_string(),
    ))
}

#[cfg(test)]
#[path = "baseline_whole_check/tests.rs"]
mod tests;
