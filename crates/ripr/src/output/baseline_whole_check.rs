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
    WHOLE_REPO_CHECK_SOURCE, check_finding_identity, check_findings_as_decisions,
    normalize_fallback_path,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

/// Where [`prepare_current`] leaves what the check said about each gap id.
const FACTS_KEY: &str = "whole_repository_check";
const CHECK_ROUTE: &str = "run `ripr check --candidate-tree HEAD --format json > check.json` on the commit with the fix and pass `--current check.json`";

/// What a whole-repository check says about gaps that are not open.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct WholeCheckFacts {
    /// Ids whose every finding is `exposed`.
    exposed_gap_ids: BTreeSet<String>,
    /// Ids with a finding ripr could not classify and none that is a gap.
    unjudged_gap_ids: BTreeSet<String>,
    /// Files with at least one finding, so files the run did read.
    files_with_findings: BTreeSet<String>,
    /// Files of baseline entries that are neither in the run nor on disk.
    removed_files: BTreeSet<String>,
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
    // `--from-check` records no finding without a gap id, so one is not new
    // here either.
    let decisions = check_findings_as_decisions(&check)?
        .into_iter()
        .filter(|decision| {
            decision
                .get("canonical_gap_id")
                .is_some_and(Value::is_string)
        })
        .collect::<Vec<_>>();
    let open = decisions
        .iter()
        .filter_map(|decision| decision.get("canonical_gap_id")?.as_str())
        .collect::<BTreeSet<_>>();
    let mut facts = WholeCheckFacts::default();
    for finding in check
        .get("findings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let (id, path) = check_finding_identity(finding);
        facts.files_with_findings.extend(path);
        let Some(id) = id.filter(|id| !open.contains(id.as_str())) else {
            continue;
        };
        if finding.get("classification").and_then(Value::as_str) == Some("exposed") {
            facts.exposed_gap_ids.insert(id);
        } else {
            facts.unjudged_gap_ids.insert(id);
        }
    }
    for id in &facts.unjudged_gap_ids {
        facts.exposed_gap_ids.remove(id);
    }
    facts.removed_files = baseline_paths(baseline_json)
        .into_iter()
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
    if facts.removed_files.contains(&path) {
        return Some(CheckAbsence::Resolved(format!(
            "`{path}` no longer exists."
        )));
    }
    if !facts.files_with_findings.contains(&path) {
        return Some(CheckAbsence::NotEvaluated(format!(
            "the current whole-repository check reports nothing in `{path}`, so it may not have read that file; check the language and exclude settings in ripr.toml, or remove the entry by hand if the code is gone"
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
