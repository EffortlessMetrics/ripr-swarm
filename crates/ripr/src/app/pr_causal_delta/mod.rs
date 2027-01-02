//! Canonical PR comparison shared by the installed CLI and the source-repository driver.

use super::domain::{
    AttributionBasis, CanonicalEvidenceState, ComparisonConfidence, ComparisonCoverage,
    DeltaAttribution, GapState, OracleStrength, compare_fixture_delta,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const CANONICAL_DELTA_SCHEMA_VERSION: &str = "0.1";

/// A parsed pilot snapshot used to compare the same evidence across two revisions.
#[derive(Clone, Debug)]
pub(super) struct Snapshot {
    pub(super) available: bool,
    pub(super) status: String,
    pub(super) limitations: Vec<String>,
    pub(super) items: Vec<SnapshotItem>,
    pub(super) unknown_items: usize,
}

impl Snapshot {
    /// Preserve the cause when a snapshot could not be obtained.
    pub(super) fn unavailable(reason: String) -> Self {
        Self {
            available: false,
            status: "unavailable".to_string(),
            limitations: vec![reason],
            items: Vec::new(),
            unknown_items: 0,
        }
    }

    fn comparable(&self) -> bool {
        self.available && self.unknown_items == 0 && self.limitations.is_empty()
    }
}

#[derive(Clone, Debug)]
pub(super) struct SnapshotItem {
    gap_id: String,
    semantic_key: String,
    state: CanonicalEvidenceState,
    file: String,
    line: usize,
    seam_id: String,
    /// The emitted related-test rows are a capped prefix and none of them is
    /// strong, so a stronger row may sit past the cap: the seam's strongest
    /// oracle is not known from this snapshot.
    strength_truncated: bool,
}

/// #23777: a seam-file snapshot reads complete but holds one file's seams, so
/// every gap outside that file would read as removed or added. Only a
/// repository snapshot (`"scope": "repo"`, or no scope member) is a delta
/// side. The check lives here, not in the ripr output layer, because the
/// source-repository driver compiles this file too. The command writes its
/// own snapshots, so the step is to rerun it, not to pass another file.
fn require_repository_snapshot(value: &Value, label: &str) -> Result<(), String> {
    // A null `scope_file` names no file and reads as absent.
    let scope_file = value.get("scope_file").filter(|file| !file.is_null());
    match (value.get("scope"), scope_file) {
        (None, None) => Ok(()),
        (Some(Value::String(scope)), None) if scope == "repo" => Ok(()),
        (Some(Value::String(scope)), file) if scope == "seam_file" => Err(format!(
            "{label} snapshot: repo exposure JSON covers only the seams of `{}` (`\"scope\": \"seam_file\"`, a snapshot of one file), not the repository, so gaps in every other file would read as removed or added; next step: rerun this command with the current ripr so it writes whole-repository snapshots",
            file.and_then(Value::as_str).unwrap_or("an unnamed file")
        )),
        (scope, _) => Err(format!(
            "{label} snapshot: repo exposure JSON declares scope {}{}, which is not the repository, so gaps in every other file would read as removed or added; next step: rerun this command with the current ripr so it writes whole-repository snapshots",
            scope.map_or_else(|| "none".to_string(), Value::to_string),
            if scope_file.is_some() {
                " with a `scope_file`"
            } else {
                ""
            }
        )),
    }
}

/// Decode one pilot repo-exposure report using the canonical identity rules.
pub(super) fn parse_snapshot(text: &str, label: &str) -> Result<Snapshot, String> {
    let value: Value = serde_json::from_str(text)
        .map_err(|err| format!("parse {label} canonical snapshot: {err}"))?;
    require_repository_snapshot(&value, label)?;
    let status = value
        .get("run_status")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let limitations = value
        .get("limitations")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|row| {
                    row.get("category")
                        .and_then(Value::as_str)
                        .unwrap_or("unnamed_limitation")
                        .to_string()
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut limitations = limitations;
    if status != "complete" && status != "seam_limit_applied" {
        limitations.push(format!("{label} run status: {status}"));
    }
    let mut items = Vec::new();
    let mut unknown_items = 0usize;
    for seam in value
        .get("seams")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{label} snapshot has no seams array; regenerate the repo-exposure snapshot with the same ripr build"))?
    {
        match snapshot_item(seam) {
            Some(item) => items.push(item),
            None if seam_parse_failure_counts_as_unknown(seam) => unknown_items += 1,
            None => {}
        }
    }
    // A repeated gap identity makes matching order-dependent: the later base
    // row wins the lookup and the earlier one is read as a disappearance. The
    // downstream artifact already rejects duplicate output ids, so the
    // producer withholds the whole snapshot instead of guessing which row to
    // keep (#12727).
    if let Some(reason) = duplicate_gap_reason(&items, label) {
        return Ok(Snapshot::unavailable(reason));
    }
    Ok(Snapshot {
        available: true,
        status,
        limitations,
        items,
        unknown_items,
    })
}

fn duplicate_gap_reason(items: &[SnapshotItem], label: &str) -> Option<String> {
    let mut seen = HashSet::new();
    let mut repeated = BTreeSet::new();
    for item in items {
        if !seen.insert(item.gap_id.as_str()) {
            repeated.insert(item.gap_id.as_str());
        }
    }
    if repeated.is_empty() {
        return None;
    }
    let total = repeated.len();
    let mut ids = repeated.into_iter().take(3).collect::<Vec<_>>().join(", ");
    if total > 3 {
        ids.push_str(", ...");
    }
    Some(format!(
        "{label} snapshot repeats canonical gap id(s) {ids}; withheld because attribution would depend on row order"
    ))
}

/// Rows that are not canonical-gap participants are omitted from the delta
/// inventory; only genuine parse failures become `unknown_items`.
fn seam_parse_failure_counts_as_unknown(value: &Value) -> bool {
    let record = match value.get("evidence_record") {
        Some(record) => record,
        None => return true,
    };
    let canonical = match record.get("canonical_item") {
        Some(item) => item,
        None => return true,
    };
    let has_gap_id = canonical
        .get("canonical_gap_id")
        .or_else(|| record.get("canonical_gap_id"))
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty());
    if has_gap_id {
        return true;
    }
    !canonical
        .get("gap_state")
        .and_then(Value::as_str)
        .is_some_and(|state| GapState::from(state) == GapState::AlreadyObserved)
}

fn snapshot_item(value: &Value) -> Option<SnapshotItem> {
    let record = value.get("evidence_record")?;
    let canonical = record.get("canonical_item")?;
    let gap_id = canonical
        .get("canonical_gap_id")
        .or_else(|| record.get("canonical_gap_id"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())?
        .to_string();
    let owner = record.get("owner")?.as_str()?;
    let seam_kind = record
        .get("seam_kind")
        .and_then(Value::as_str)
        .or_else(|| value.get("kind").and_then(Value::as_str))
        .unwrap_or("unknown");
    let item_kind = canonical
        .get("canonical_item_kind")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let evidence_class = canonical
        .get("evidence_class")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let discriminator_identity = discriminator_identity(value, canonical, evidence_class);
    let semantic_key = format!("{owner}|{seam_kind}|{item_kind}|{discriminator_identity}");
    let state = CanonicalEvidenceState::new(
        owner,
        format!("{seam_kind}|{item_kind}"),
        discriminator_identity,
        GapState::from(
            canonical
                .get("gap_state")
                .and_then(Value::as_str)
                .unwrap_or("unknown"),
        ),
        strongest_oracle_strength(value),
    );
    Some(SnapshotItem {
        gap_id,
        semantic_key,
        state,
        file: value
            .get("file")
            .and_then(Value::as_str)
            .unwrap_or("<unknown>")
            .to_string(),
        line: value.get("line").and_then(Value::as_u64).unwrap_or(0) as usize,
        seam_id: value
            .get("seam_id")
            .and_then(Value::as_str)
            .unwrap_or("<unknown>")
            .to_string(),
        strength_truncated: related_tests_truncated_below_strong(value),
    })
}

/// Whether `related_tests_total` exceeds the emitted rows while no emitted
/// row is strong. A visible strong row already is the maximum, so only then
/// can the omitted rows change the strongest strength.
fn related_tests_truncated_below_strong(value: &Value) -> bool {
    let emitted = value
        .get("related_tests")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let total = value
        .get("related_tests_total")
        .and_then(Value::as_u64)
        .unwrap_or(emitted as u64);
    total > emitted as u64 && strongest_oracle_strength(value) != OracleStrength::Strong
}

fn discriminator_identity(value: &Value, canonical: &Value, evidence_class: &str) -> String {
    let mut parts = vec![
        evidence_class.to_string(),
        canonical
            .get("canonical_item_kind")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string(),
    ];
    if let Some(rows) = value
        .get("missing_discriminators")
        .and_then(Value::as_array)
    {
        for row in rows {
            let item = format!(
                "{}:{}",
                row.get("value")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown"),
                row.get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
            );
            parts.push(item);
        }
    }
    parts.sort();
    parts.join("|")
}

fn strongest_oracle_strength(value: &Value) -> OracleStrength {
    let mut best = OracleStrength::Unknown;
    if let Some(rows) = value.get("related_tests").and_then(Value::as_array) {
        for row in rows {
            let candidate = match row.get("oracle_strength").and_then(Value::as_str) {
                Some("strong") | Some("Strong") => OracleStrength::Strong,
                Some("medium") | Some("Medium") => OracleStrength::Medium,
                Some("weak") | Some("Weak") => OracleStrength::Weak,
                Some("smoke") | Some("Smoke") => OracleStrength::Smoke,
                Some("none") | Some("None") => OracleStrength::None,
                _ => OracleStrength::Unknown,
            };
            if candidate.rank() > best.rank() {
                best = candidate;
            }
        }
    }
    best
}

/// Produce the versioned causal delta for the two selected revisions.
pub(super) fn compare_snapshots(
    base_revision: &str,
    head_revision: &str,
    base: &Snapshot,
    head: &Snapshot,
    changed_files: &BTreeSet<String>,
) -> Value {
    let mut base_by_gap = HashMap::<String, usize>::new();
    for (index, item) in base.items.iter().enumerate() {
        base_by_gap.insert(item.gap_id.clone(), index);
    }
    let mut used_base = HashSet::new();
    let mut deltas = Vec::new();
    let mut coverage = ComparisonCoverage {
        base_items: base.items.len(),
        head_items: head.items.len(),
        ..ComparisonCoverage::default()
    };
    let mut ambiguous = 0usize;
    let mut unknown = base.unknown_items
        + head.unknown_items
        + usize::from(!base.available)
        + usize::from(!head.available);

    for head_item in &head.items {
        let exact = base_by_gap
            .get(&head_item.gap_id)
            .copied()
            .filter(|index| !used_base.contains(index));
        let (base_item, mapped) = if let Some(index) = exact {
            used_base.insert(index);
            (Some(&base.items[index]), false)
        } else {
            let candidates = base
                .items
                .iter()
                .enumerate()
                .filter(|(index, item)| {
                    !used_base.contains(index) && item.semantic_key == head_item.semantic_key
                })
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            match candidates.as_slice() {
                [index] => {
                    used_base.insert(*index);
                    (Some(&base.items[*index]), true)
                }
                [] => (None, false),
                _ => {
                    ambiguous += 1;
                    let mut delta = compare_fixture_delta(
                        head_item.gap_id.clone(),
                        base.comparable(),
                        head.comparable(),
                        None,
                        Some(head_item.state.clone()),
                    );
                    delta.delta_attribution = DeltaAttribution::ComparisonUnknown;
                    delta.comparison_confidence = ComparisonConfidence::Unknown;
                    delta.attribution_basis = vec![AttributionBasis::IdentityAmbiguous];
                    deltas.push(delta_value(delta, None, Some(head_item), "ambiguous"));
                    continue;
                }
            }
        };

        let Some(base_item) = base_item else {
            let mut delta = compare_fixture_delta(
                head_item.gap_id.clone(),
                base.comparable(),
                head.comparable(),
                None,
                Some(head_item.state.clone()),
            );
            delta.delta_attribution = DeltaAttribution::ComparisonUnknown;
            delta.comparison_confidence = ComparisonConfidence::Unknown;
            delta.attribution_basis = vec![AttributionBasis::IdentityAmbiguous];
            unknown += 1;
            deltas.push(delta_value(delta, None, Some(head_item), "head_only"));
            continue;
        };

        // Keyed by the head id: head-side readers look a delta up by the id
        // of the gap they are rendering, which for a moved or renamed item is
        // not the base id (#19196). `base_canonical_gap_id` keeps the base
        // identity.
        let mut delta = compare_fixture_delta(
            head_item.gap_id.clone(),
            base.available,
            head.available,
            Some(base_item.state.clone()),
            Some(head_item.state.clone()),
        );
        // A strength relation read from a capped list is not a relation
        // between the seams' strongest oracles: a strong row past the cap
        // on either side reverses or cancels it.
        if (base_item.strength_truncated || head_item.strength_truncated)
            && delta.attribution_basis.iter().any(|basis| {
                matches!(
                    basis,
                    AttributionBasis::OracleStrengthDecreased
                        | AttributionBasis::OracleStrengthIncreased
                        | AttributionBasis::UnchangedEvidence
                )
            })
        {
            delta.delta_attribution = DeltaAttribution::ComparisonUnknown;
            delta.comparison_confidence = ComparisonConfidence::Unknown;
            delta.attribution_basis.retain(|basis| {
                !matches!(
                    basis,
                    AttributionBasis::OracleStrengthDecreased
                        | AttributionBasis::OracleStrengthIncreased
                        | AttributionBasis::UnchangedEvidence
                )
            });
        }
        if mapped || base_item.file != head_item.file || base_item.line != head_item.line {
            delta
                .attribution_basis
                .push(AttributionBasis::RenameOrMoveMapped);
        }
        if delta.delta_attribution == DeltaAttribution::ChangedSurfaceExisting
            && !changed_files.contains(&normalize_path(&head_item.file))
        {
            delta.delta_attribution = DeltaAttribution::BaselineExisting;
            delta
                .attribution_basis
                .push(AttributionBasis::BaselineReceipt);
        }
        if delta.delta_attribution == DeltaAttribution::ComparisonUnknown {
            unknown += 1;
        }
        coverage.matched_items += 1;
        deltas.push(delta_value(
            delta,
            Some(base_item),
            Some(head_item),
            if mapped { "rename_or_move" } else { "exact" },
        ));
    }

    for (index, base_item) in base.items.iter().enumerate() {
        if used_base.contains(&index) {
            continue;
        }
        let delta = compare_fixture_delta(
            base_item.gap_id.clone(),
            base.comparable(),
            head.comparable(),
            Some(base_item.state.clone()),
            None,
        );
        if delta.delta_attribution == DeltaAttribution::ComparisonUnknown {
            unknown += 1;
        }
        deltas.push(delta_value(delta, Some(base_item), None, "base_only"));
    }

    deltas.sort_by(|left, right| {
        left.get("canonical_gap_id")
            .and_then(Value::as_str)
            .cmp(&right.get("canonical_gap_id").and_then(Value::as_str))
    });
    coverage.ambiguous_items = ambiguous;
    coverage.unknown_items = unknown;
    let mut attribution_counts = BTreeMap::<String, usize>::new();
    for delta in &deltas {
        if let Some(attribution) = delta.get("delta_attribution").and_then(Value::as_str) {
            *attribution_counts
                .entry(attribution.to_string())
                .or_default() += 1;
        }
    }
    let coverage_complete = coverage.is_complete()
        && base.limitations.is_empty()
        && head.limitations.is_empty()
        && base.available
        && head.available;
    json!({
        "schema_version": CANONICAL_DELTA_SCHEMA_VERSION,
        "base": {"revision": base_revision, "status": base.status, "available": base.available},
        "head": {"revision": head_revision, "status": head.status, "available": head.available},
        "coverage": {
            "base_items": coverage.base_items,
            "head_items": coverage.head_items,
            "matched_items": coverage.matched_items,
            "ambiguous_items": coverage.ambiguous_items,
            "unknown_items": coverage.unknown_items,
            "complete": coverage_complete,
            "low_coverage_disclosed": !coverage_complete,
        },
        "summary": {"attribution_counts": attribution_counts},
        "limitations": base.limitations.iter().chain(head.limitations.iter()).collect::<Vec<_>>(),
        "deltas": deltas,
    })
}

fn delta_value(
    delta: super::domain::CanonicalDelta,
    base: Option<&SnapshotItem>,
    head: Option<&SnapshotItem>,
    match_kind: &str,
) -> Value {
    let mut value = serde_json::to_value(delta).unwrap_or_else(|_| {
        json!({
            "delta_attribution": "comparison_unknown",
            "comparison_confidence": "unknown"
        })
    });
    if let Some(object) = value.as_object_mut() {
        object.insert("match_kind".to_string(), json!(match_kind));
        if let (Some(base), Some(head)) = (base, head)
            && base.gap_id != head.gap_id
        {
            object.insert("base_canonical_gap_id".to_string(), json!(base.gap_id));
        }
        object.insert("base_location".to_string(), location_value(base));
        object.insert("head_location".to_string(), location_value(head));
        object.insert(
            "base_seam_id".to_string(),
            base.map(|item| json!(item.seam_id)).unwrap_or(Value::Null),
        );
        object.insert(
            "head_seam_id".to_string(),
            head.map(|item| json!(item.seam_id)).unwrap_or(Value::Null),
        );
    }
    value
}

fn location_value(item: Option<&SnapshotItem>) -> Value {
    item.map(|item| json!({"file": item.file, "line": item.line}))
        .unwrap_or(Value::Null)
}

fn normalize_path(path: &str) -> String {
    path.replace('\\', "/")
}

/// Record the commits the comparison resolved next to the spelled revisions
/// (#18061). Consumers apply the artifact only when these match the run
/// reading it, so a delta left from another branch or an older head cannot
/// serve as causal authority. An unresolved side records no commit, which
/// every consumer treats as not applicable.
pub(super) fn record_resolved_commits(
    artifact: &mut Value,
    base_commit: Option<String>,
    head_commit: Option<String>,
) {
    for (side, commit) in [("base", base_commit), ("head", head_commit)] {
        if let (Some(object), Some(commit)) = (
            artifact.get_mut(side).and_then(Value::as_object_mut),
            commit,
        ) {
            object.insert("commit".to_string(), Value::String(commit));
        }
    }
}

#[cfg(test)]
mod tests;
