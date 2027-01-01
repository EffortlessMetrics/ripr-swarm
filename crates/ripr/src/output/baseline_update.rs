use super::baseline_whole_check::{CheckAbsence, WholeCheckFacts, check_absence};
use crate::output::gate::GATE_STATUS_CONFIG_ERROR;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const SCHEMA_VERSION: &str = "0.1";
const BASELINE_KIND: &str = "gate_baseline";
const LIMITS_NOTE: &str = "Baseline identity refresh over static RIPR gate evidence; update removes resolved reviewed debt only with --remove-resolved, migrates reviewed legacy identities only with --migrate-legacy-identities, and never adopts new current debt.";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BaselineUpdateInput {
    pub(crate) baseline_path: String,
    pub(crate) current_gate_decision_path: String,
    pub(crate) baseline_json: String,
    pub(crate) current_gate_decision_json: String,
    /// Shrink-only removal of resolved reviewed debt (issue #1964, review):
    /// without this flag unmatched entries are preserved, so a
    /// migration-only run cannot silently shrink the reviewed baseline.
    pub(crate) remove_resolved: bool,
    /// Deterministic legacy-to-canonical identity migration (issue #1964):
    /// reviewed fallback-only entries joined unambiguously to a current
    /// decision that carries a canonical gap id gain that canonical identity.
    /// Never adopts new current debt; never overwrites a reviewed canonical.
    pub(crate) migrate_legacy_identities: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BaselineUpdateReport {
    updated_baseline: Value,
    before_entries: usize,
    after_entries: usize,
    removed_resolved: usize,
    preserved_invalid: usize,
    preserved_stale: usize,
    ignored_new_current: usize,
    migrated_legacy_identities: usize,
    warnings: Vec<String>,
}

/// One deterministic legacy migration decision (issue #1964).
enum LegacyMigration {
    /// Replace the reviewed legacy identity with this canonical gap id.
    Apply {
        canonical_gap_id: String,
        legacy_identity: String,
    },
    /// Preserve the entry unchanged and say why.
    Refuse(String),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Identity {
    canonical_gap_id: Option<String>,
    seam_id: Option<String>,
    source_id: Option<String>,
    id: Option<String>,
    dedupe_key: Option<String>,
    fallback: Option<String>,
}

impl Identity {
    fn has_stable_value(&self) -> bool {
        self.canonical_gap_id.is_some()
            || self.seam_id.is_some()
            || self.source_id.is_some()
            || self.id.is_some()
            || self.dedupe_key.is_some()
            || self.fallback.is_some()
    }

    fn sort_key(&self) -> String {
        match self
            .canonical_gap_id
            .as_deref()
            .or(self.seam_id.as_deref())
            .or(self.source_id.as_deref())
            .or(self.id.as_deref())
            .or(self.dedupe_key.as_deref())
            .or(self.fallback.as_deref())
        {
            Some(value) => value.to_string(),
            None => String::new(),
        }
    }
}

#[derive(Clone, Debug)]
struct CurrentRecord {
    identity: Identity,
    check_gap_id: Option<String>,
    moved_from_gap_id: Option<String>,
    already_observed: bool,
}

#[derive(Clone, Debug)]
struct CurrentIndexes {
    canonical_gap_id: BTreeMap<String, Vec<usize>>,
    seam_id: BTreeMap<String, Vec<usize>>,
    source_id: BTreeMap<String, Vec<usize>>,
    id: BTreeMap<String, Vec<usize>>,
    dedupe_key: BTreeMap<String, Vec<usize>>,
    fallback: BTreeMap<String, Vec<usize>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum MatchResult {
    Match { index: usize, matched_by: String },
    Ambiguous { matched_by: String, count: usize },
    None,
}

struct UpdateBaselineValueInput<'a> {
    kept_entries: Vec<Value>,
    valid_entries: usize,
    invalid_entries: usize,
    current_gate_decision_path: &'a str,
    remove_resolved: bool,
    removed_resolved: usize,
    ignored_new_current: usize,
    migrated_legacy_identities: &'a [Value],
    warnings: &'a [String],
}

pub(crate) fn build_baseline_update_remove_resolved(
    input: BaselineUpdateInput,
) -> Result<BaselineUpdateReport, String> {
    let mut baseline = parse_json(
        "baseline",
        &input.baseline_path,
        &input.baseline_json,
        BASELINE_KIND,
    )?;
    let current = parse_json(
        "current gate-decision",
        &input.current_gate_decision_path,
        &input.current_gate_decision_json,
        "",
    )?;
    // #17842: a gate run that stopped on a configuration error evaluated no
    // candidates, so its empty decisions list says nothing about which
    // reviewed entries are resolved. Shrinking against it could drop every
    // reviewed entry; refuse before touching the ledger.
    if current.get("status").and_then(Value::as_str) == Some(GATE_STATUS_CONFIG_ERROR) {
        return Err(format!(
            "refusing to update {} from {}: its gate decision has status `config_error`, so the gate did not complete and evaluated no gaps; fix the configuration error that run reported, rerun `ripr gate evaluate` (or `ripr gate check`), then rerun `ripr baseline update` with the new decision",
            input.baseline_path, input.current_gate_decision_path
        ));
    }
    let absence_scope =
        crate::output::baseline_delta::PreparedAnalysisScope::new(current.get("analysis_scope"));
    let baseline_entries = baseline
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            format!(
                "baseline update input {} is missing entries array; pass the reviewed baseline ledger, restored from version control if this copy is damaged (`ripr baseline create` starts a new, unreviewed one)",
                input.baseline_path
            )
        })?;
    let current_decisions = current
        .get("decisions")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            format!(
                "baseline update current gate-decision input {} is missing decisions array; pass the gate-decision JSON that `ripr gate evaluate` writes",
                input.current_gate_decision_path
            )
        })?;

    let current_records = current_decisions
        .iter()
        .map(current_record_from_value)
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| {
            format!(
                "baseline update current gate-decision input {} contains a decision without stable identity; refusing to remove or migrate reviewed debt; regenerate it with `ripr gate evaluate`, then rerun",
                input.current_gate_decision_path
            )
        })?;
    let current_root = string_field(current.get("root"));
    // Classification authority is `baseline_delta::analyzer_version_discontinuity`
    // (issue #7421). Update must preserve unmatched entries that delta would
    // bucket as stale identity discontinuity rather than resolved debt (#7941).
    let baseline_analyzer_version = string_field(baseline.pointer("/subject/analyzer_version"));
    let current_analyzer_version = string_field(current.pointer("/subject/analyzer_version"));
    let whole_check = WholeCheckFacts::of_current(&current);
    let indexes = build_current_indexes(&current_records);
    let entry_gap_ids = baseline_entries
        .iter()
        .map(|entry| baseline_identity_from_value(entry).canonical_gap_id)
        .collect::<Vec<_>>();
    let entries_per_gap = super::baseline_delta::entries_per_canonical_gap(
        entry_gap_ids.iter().map(Option::as_deref),
    );
    let mut matched_current = BTreeSet::new();
    let mut kept_entries = Vec::new();
    let mut removed_resolved = 0usize;
    let mut preserved_invalid = 0usize;
    let mut preserved_stale = 0usize;
    let mut migrated = Vec::new();
    let mut warnings = Vec::new();

    for entry in baseline_entries {
        let identity = baseline_identity_from_value(entry);
        if !identity.has_stable_value() {
            preserved_invalid += 1;
            warnings.push(
                "preserved malformed baseline entry without stable identity during shrink-only update"
                    .to_string(),
            );
            kept_entries.push(entry.clone());
            continue;
        }

        let covered = identity.canonical_gap_id.as_deref().and_then(|id| {
            super::baseline_delta::covered_shared_gap(
                id,
                identity
                    .seam_id
                    .as_ref()
                    .and_then(|seam| indexes.seam_id.get(seam))
                    .map(Vec::as_slice),
                &indexes.canonical_gap_id,
                &entries_per_gap,
                &matched_current,
            )
        });
        let matched = match covered {
            Some(index) => MatchResult::Match {
                index,
                matched_by: "canonical_gap_id".to_string(),
            },
            None => match_current_decision(&identity, &indexes),
        };
        match matched {
            MatchResult::Match { index, matched_by } if matched_current.contains(&index) => {
                preserved_stale += 1;
                warnings.push(format!(
                    "preserved baseline entry {} because it also matched an already joined current decision by {matched_by}",
                    identity.sort_key()
                ));
                kept_entries.push(entry.clone());
            }
            MatchResult::Match { index, matched_by } => {
                // STALE-JOIN REFUSAL (issue #1964, review): the delta surface
                // refuses diverged and cross-root fallback joins as stale, so
                // the update must agree instead of consuming the current
                // decision as historical. The entry is preserved unchanged
                // and the current index stays unmatched.
                if matched_by == "fallback"
                    && let Some(current_record) = current_records.get(index)
                    && let Some(stale_reason) =
                        stale_fallback_join_reason(entry, current_record, current_root.as_deref())
                {
                    preserved_stale += 1;
                    warnings.push(format!(
                        "preserved baseline entry {} unchanged: {stale_reason}",
                        identity.sort_key()
                    ));
                    kept_entries.push(entry.clone());
                    continue;
                }
                if matched_by != "canonical_gap_id"
                    && let Some(divergence) = current_records.get(index).and_then(|record| {
                        super::baseline_delta::canonical_identity_divergence(
                            identity.canonical_gap_id.as_deref(),
                            record.identity.canonical_gap_id.as_deref(),
                        )
                    })
                {
                    preserved_stale += 1;
                    warnings.push(format!(
                        "preserved baseline entry {} unchanged: it matched by {matched_by} but canonical identity diverged ({divergence}); refresh the baseline identity instead of treating the current gap as historical",
                        identity.sort_key()
                    ));
                    kept_entries.push(entry.clone());
                    continue;
                }
                if matched_by == "fallback" {
                    warnings.push(format!(
                        "preserved baseline entry {} using fallback path/line/static_class identity",
                        identity.sort_key()
                    ));
                }
                matched_current.insert(index);
                let mut kept = entry.clone();
                // DETERMINISTIC MIGRATION (issue #1964): an unambiguous
                // fallback join against a current decision that carries a
                // canonical gap id can replace the reviewed legacy identity
                // with the canonical one. Path, line, decision, evidence, and
                // review travel untouched; no new current debt is adopted.
                if input.migrate_legacy_identities
                    && matched_by == "fallback"
                    && let Some(current_record) = current_records.get(index)
                {
                    match legacy_migration_for(entry, current_record, current_root.as_deref()) {
                        Some(LegacyMigration::Apply {
                            canonical_gap_id,
                            legacy_identity,
                        }) => {
                            migrate_entry_identity_to_canonical(&mut kept, &canonical_gap_id);
                            warnings.push(format!(
                                "migrated baseline entry {legacy_identity} from legacy fallback identity to canonical gap id `{canonical_gap_id}`"
                            ));
                            migrated.push(json!({
                                "legacy_identity": legacy_identity,
                                "canonical_gap_id": canonical_gap_id,
                                "path": string_field(entry.get("path")),
                            }));
                        }
                        Some(LegacyMigration::Refuse(reason)) => warnings.push(format!(
                            "preserved baseline entry {} without legacy migration: {reason}",
                            identity.sort_key()
                        )),
                        None => {}
                    }
                }
                kept_entries.push(kept);
            }
            MatchResult::Ambiguous { matched_by, count } => {
                preserved_stale += 1;
                warnings.push(format!(
                    "preserved baseline entry {} because it matched {count} current decisions by {matched_by}",
                    identity.sort_key()
                ));
                kept_entries.push(entry.clone());
            }
            MatchResult::None => {
                // HONEST SHRINK (issue #1964, review): removal happens only
                // with --remove-resolved. A migration-only run preserves
                // unmatched entries instead of silently shrinking the
                // reviewed baseline. BUILD DISCONTINUITY (issue #7941): when
                // delta would classify the absence as analyzer-build
                // discontinuity, keep the reviewed row instead of treating
                // the missing identity as resolved debt.
                //
                // #21852: an entry recorded from a whole-repository check is
                // judged by one, and by nothing else.
                let check_absence = check_absence(
                    whole_check.as_ref(),
                    string_field(entry.get("source")).as_deref(),
                    identity.canonical_gap_id.as_deref(),
                    string_field(entry.get("path")).as_deref(),
                    (
                        baseline_analyzer_version.as_deref(),
                        current_analyzer_version.as_deref(),
                    ),
                )
                .filter(|_| input.remove_resolved);
                if let Some(absence) = check_absence {
                    match absence {
                        CheckAbsence::Resolved(_) => removed_resolved += 1,
                        CheckAbsence::NotEvaluated(reason) => {
                            preserved_stale += 1;
                            warnings.push(format!(
                                "preserved baseline entry {} because it is absent from current evidence but not evaluated: {reason}",
                                identity.sort_key()
                            ));
                            kept_entries.push(entry.clone());
                        }
                    }
                } else if input.remove_resolved
                    && unmatched_absence_is_build_discontinuity(
                        baseline_analyzer_version.as_deref(),
                        current_analyzer_version.as_deref(),
                    )
                {
                    preserved_stale += 1;
                    warnings.push(format!(
                        "preserved baseline entry {} because it is absent from current evidence but {} (baseline `{}` -> current `{}`); treated as stale identity discontinuity, not resolved debt",
                        identity.sort_key(),
                        super::baseline_delta::build_comparison_clause(
                            baseline_analyzer_version.as_deref(),
                            current_analyzer_version.as_deref(),
                        ),
                        disclosed_analyzer_version(baseline_analyzer_version.as_deref()),
                        disclosed_analyzer_version(current_analyzer_version.as_deref()),
                    ));
                    kept_entries.push(entry.clone());
                } else if input.remove_resolved
                    && let Some(absence) = crate::output::baseline_delta::owner_opt_out_absence(
                        &absence_scope,
                        &crate::output::baseline_delta::AbsentBaselineEntry {
                            path: string_field(entry.get("path"))
                                .or_else(|| string_field(entry.pointer("/placement/path")))
                                .as_deref(),
                            seam_id: identity.seam_id.as_deref(),
                            changed_owner: string_field(entry.get("changed_owner")).as_deref(),
                        },
                    )
                {
                    // #14898: delta reads this absence as withheld (or
                    // not evaluated), so update must keep the live debt.
                    preserved_stale += 1;
                    warnings.push(format!(
                        "preserved baseline entry {} because it is absent from current evidence because {}",
                        identity.sort_key(),
                        absence.reason(),
                    ));
                    kept_entries.push(entry.clone());
                } else if input.remove_resolved
                    && let Some(reason) =
                        crate::output::baseline_delta::absence_not_evaluated_reason(
                            &absence_scope,
                            string_field(entry.get("path"))
                                .or_else(|| string_field(entry.pointer("/placement/path")))
                                .as_deref(),
                            string_field(entry.get("changed_owner")).as_deref(),
                        )
                {
                    // ISSUE #9301 F2: delta buckets this absence as
                    // not_evaluated, so update must keep the live debt.
                    preserved_stale += 1;
                    warnings.push(format!(
                        "preserved baseline entry {} because it is absent from current evidence but not evaluated: {reason}",
                        identity.sort_key()
                    ));
                    kept_entries.push(entry.clone());
                } else if input.remove_resolved {
                    removed_resolved += 1;
                } else {
                    warnings.push(format!(
                        "preserved baseline entry {} without --remove-resolved; rerun with --remove-resolved to drop resolved reviewed debt",
                        identity.sort_key()
                    ));
                    kept_entries.push(entry.clone());
                }
            }
        }
    }

    let ignored_new_current = current_records
        .iter()
        .enumerate()
        .filter(|(index, _record)| !matched_current.contains(index))
        .count();
    // Once this build has printed the id of every kept entry, the ids are its
    // own, so the baseline can name it (#21852). That is how a baseline with
    // no recorded build, or an older one, starts to resolve removed code.
    let adopted_build = whole_check
        .as_ref()
        .filter(|facts| {
            kept_entries.iter().all(|entry| {
                baseline_identity_from_value(entry)
                    .canonical_gap_id
                    .is_some_and(|id| {
                        facts.names(&id) || indexes.canonical_gap_id.contains_key(&id)
                    })
            })
        })
        .and(current_analyzer_version.as_deref());
    let before_entries = baseline_entries.len();
    let after_entries = kept_entries.len();
    let valid_entries = kept_entries
        .iter()
        .filter(|entry| baseline_identity_from_value(entry).has_stable_value())
        .count();
    let invalid_entries = after_entries.saturating_sub(valid_entries);
    update_baseline_value(
        &mut baseline,
        UpdateBaselineValueInput {
            kept_entries,
            valid_entries,
            invalid_entries,
            current_gate_decision_path: &input.current_gate_decision_path,
            remove_resolved: input.remove_resolved,
            removed_resolved,
            ignored_new_current,
            migrated_legacy_identities: &migrated,
            warnings: &warnings,
        },
    )?;
    if let Some(build) = adopted_build {
        baseline["subject"] = json!({ "analyzer_version": build });
    }

    Ok(BaselineUpdateReport {
        updated_baseline: baseline,
        before_entries,
        after_entries,
        removed_resolved,
        preserved_invalid,
        preserved_stale,
        ignored_new_current,
        migrated_legacy_identities: migrated.len(),
        warnings,
    })
}

pub(crate) fn render_baseline_update_json(report: &BaselineUpdateReport) -> Result<String, String> {
    serde_json::to_string_pretty(&report.updated_baseline)
        .map_err(|err| format!("failed to render updated baseline JSON: {err}; this is a ripr bug, report it with the command you ran"))
}

pub(crate) fn baseline_update_before_entry_count(report: &BaselineUpdateReport) -> usize {
    report.before_entries
}

pub(crate) fn baseline_update_after_entry_count(report: &BaselineUpdateReport) -> usize {
    report.after_entries
}

pub(crate) fn baseline_update_removed_resolved_count(report: &BaselineUpdateReport) -> usize {
    report.removed_resolved
}

pub(crate) fn baseline_update_ignored_new_current_count(report: &BaselineUpdateReport) -> usize {
    report.ignored_new_current
}

pub(crate) fn baseline_update_migrated_count(report: &BaselineUpdateReport) -> usize {
    report.migrated_legacy_identities
}

/// The warnings as single terminal lines. They repeat paths and identities from
/// the baseline file, so a control character there must not start a new line or
/// a terminal sequence.
pub(crate) fn baseline_update_warnings(report: &BaselineUpdateReport) -> Vec<String> {
    report
        .warnings
        .iter()
        .map(|warning| crate::terminal_text::single_line(warning))
        .collect()
}

#[cfg(test)]
pub(crate) fn baseline_update_preserved_stale_count(report: &BaselineUpdateReport) -> usize {
    report.preserved_stale
}

/// Whether unmatched absence is an analyzer-build discontinuity.
///
/// Must stay aligned with `baseline_delta::analyzer_version_discontinuity`
/// (issue #7421): both sides the same recorded build, or both sides
/// unrecorded, are continuity and may shrink as resolved; a differing pair
/// or exactly one recorded stamp is discontinuity and must stay stale.
fn unmatched_absence_is_build_discontinuity(
    baseline_analyzer_version: Option<&str>,
    current_analyzer_version: Option<&str>,
) -> bool {
    match (baseline_analyzer_version, current_analyzer_version) {
        (Some(baseline), Some(current)) if baseline == current => false,
        (None, None) => false,
        _ => true,
    }
}

fn disclosed_analyzer_version(version: Option<&str>) -> String {
    version.map_or_else(|| "none recorded".to_string(), ToOwned::to_owned)
}

pub(crate) use crate::output::path::display_path;

/// Where a usable `baseline update` input comes from, so a refusal for an
/// unreadable or foreign file names it. A baseline carries review decisions
/// that `ripr baseline create` cannot rebuild (it writes `reviewed: false`),
/// so the advice is to restore the reviewed ledger, not regenerate it.
/// `BASELINE_KIND` is the baseline ledger; every other kind, including the
/// empty kind the current gate-decision input passes, is named as
/// gate-decision JSON. A new input kind needs its own arm here.
fn input_source(expected_kind: &str) -> &'static str {
    if expected_kind == BASELINE_KIND {
        "the reviewed baseline ledger, restored from version control if this copy is damaged (`ripr baseline create` starts a new, unreviewed one)"
    } else {
        "the gate-decision JSON that `ripr gate evaluate` writes"
    }
}

fn parse_json(
    label: &str,
    path: &str,
    json_text: &str,
    expected_kind: &str,
) -> Result<Value, String> {
    let source = input_source(expected_kind);
    let value = serde_json::from_str::<Value>(json_text)
        .map_err(|err| format!("parse {label} {path} failed: {err}; pass {source}"))?;
    let schema_version = value
        .get("schema_version")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{label} {path} missing schema_version; pass {source}"))?;
    if schema_version != SCHEMA_VERSION {
        return Err(format!(
            "{label} {path} has unsupported schema_version `{schema_version}`; expected `{SCHEMA_VERSION}`; pass {source}"
        ));
    }
    if !expected_kind.is_empty() {
        let kind = value
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{label} {path} missing kind; pass {source}"))?;
        if kind != expected_kind {
            return Err(format!(
                "{label} {path} has unsupported kind `{kind}`; expected `{expected_kind}`; pass {source}"
            ));
        }
    }
    Ok(value)
}

fn update_baseline_value(
    baseline: &mut Value,
    input: UpdateBaselineValueInput<'_>,
) -> Result<(), String> {
    let entry_count = input.kept_entries.len();
    let Some(object) = baseline.as_object_mut() else {
        return Err("baseline update input must be a JSON object".to_string());
    };
    object.insert("entries".to_string(), Value::Array(input.kept_entries));
    object.insert(
        "update".to_string(),
        json!({
            "remove_resolved": input.remove_resolved,
            "current_gate_decision": input.current_gate_decision_path,
            "removed_resolved": input.removed_resolved,
            "ignored_new_current": input.ignored_new_current,
            "migrated_legacy_identities": input.migrated_legacy_identities,
        }),
    );
    object.insert(
        "limits_note".to_string(),
        Value::String(LIMITS_NOTE.to_string()),
    );

    let summary = object
        .entry("summary".to_string())
        .or_insert_with(|| json!({}));
    if !summary.is_object() {
        *summary = json!({});
    }
    let Some(summary_object) = summary.as_object_mut() else {
        return Err("baseline update summary must be a JSON object".to_string());
    };
    summary_object.insert("entries".to_string(), json!(entry_count));
    summary_object.insert("included".to_string(), json!(input.valid_entries));
    let skipped = summary_object
        .entry("skipped".to_string())
        .or_insert_with(|| json!({}));
    if !skipped.is_object() {
        *skipped = json!({});
    }
    let Some(skipped_object) = skipped.as_object_mut() else {
        return Err("baseline update skipped summary must be a JSON object".to_string());
    };
    skipped_object.insert("malformed".to_string(), json!(input.invalid_entries));

    let warnings_value = object
        .entry("warnings".to_string())
        .or_insert_with(|| json!([]));
    if !warnings_value.is_array() {
        *warnings_value = json!([]);
    }
    let Some(warnings_array) = warnings_value.as_array_mut() else {
        return Err("baseline update warnings must be a JSON array".to_string());
    };
    // The ledger is committed, and an entry that stays unresolved warns on
    // every run: record each warning once.
    for warning in input.warnings {
        let warning = Value::String(warning.clone());
        if !warnings_array.contains(&warning) {
            warnings_array.push(warning);
        }
    }

    Ok(())
}

fn current_record_from_value(value: &Value) -> Option<CurrentRecord> {
    let path = string_field(value.pointer("/placement/path"));
    let line = value.pointer("/placement/line").and_then(Value::as_u64);
    let static_class = string_field(value.get("static_class"));
    let identity = Identity {
        canonical_gap_id: canonical_gap_id_from_value(value),
        seam_id: string_field(value.get("seam_id")),
        source_id: string_field(value.get("source_id")),
        id: string_field(value.get("id")),
        dedupe_key: string_field(value.get("dedupe_key")),
        fallback: super::baseline_whole_check::current_fallback_identity(
            value,
            path.as_deref(),
            line,
            static_class.as_deref(),
        ),
    };
    if !identity.has_stable_value() {
        return None;
    }
    Some(CurrentRecord {
        identity,
        check_gap_id: super::baseline_delta::check_gap_id_from_value(value),
        moved_from_gap_id: string_field(value.get("moved_from_gap_id")),
        already_observed: super::baseline_delta::is_already_observed(value),
    })
}

fn baseline_identity_from_value(value: &Value) -> Identity {
    let identity_value = match value.get("identity") {
        Some(identity) => identity,
        None => value,
    };
    let path =
        string_field(value.get("path")).or_else(|| string_field(value.pointer("/placement/path")));
    let line = value
        .get("line")
        .and_then(Value::as_u64)
        .or_else(|| value.pointer("/placement/line").and_then(Value::as_u64));
    let static_class = string_field(value.get("static_class"));
    Identity {
        canonical_gap_id: canonical_gap_id_from_value(value),
        seam_id: string_field(identity_value.get("seam_id"))
            .or_else(|| string_field(value.get("seam_id"))),
        source_id: string_field(identity_value.get("source_id"))
            .or_else(|| string_field(value.get("source_id"))),
        id: string_field(identity_value.get("id")).or_else(|| string_field(value.get("id"))),
        dedupe_key: string_field(identity_value.get("dedupe_key"))
            .or_else(|| string_field(value.get("dedupe_key"))),
        fallback: string_field(identity_value.get("fallback")).or_else(|| {
            crate::output::baseline::fallback_identity(
                path.as_deref(),
                line,
                static_class.as_deref(),
            )
        }),
    }
}

fn build_current_indexes(records: &[CurrentRecord]) -> CurrentIndexes {
    let mut indexes = CurrentIndexes {
        canonical_gap_id: BTreeMap::new(),
        seam_id: BTreeMap::new(),
        source_id: BTreeMap::new(),
        id: BTreeMap::new(),
        dedupe_key: BTreeMap::new(),
        fallback: BTreeMap::new(),
    };
    for (index, record) in records.iter().enumerate() {
        if record.already_observed {
            continue;
        }
        push_index(
            &mut indexes.canonical_gap_id,
            record.identity.canonical_gap_id.as_ref(),
            index,
        );
        if record.check_gap_id != record.identity.canonical_gap_id {
            push_index(
                &mut indexes.canonical_gap_id,
                record.check_gap_id.as_ref(),
                index,
            );
        }
        push_index(
            &mut indexes.canonical_gap_id,
            record.moved_from_gap_id.as_ref(),
            index,
        );
        push_index(
            &mut indexes.seam_id,
            record.identity.seam_id.as_ref(),
            index,
        );
        push_index(
            &mut indexes.source_id,
            record.identity.source_id.as_ref(),
            index,
        );
        push_index(&mut indexes.id, record.identity.id.as_ref(), index);
        push_index(
            &mut indexes.dedupe_key,
            record.identity.dedupe_key.as_ref(),
            index,
        );
        push_index(
            &mut indexes.fallback,
            record.identity.fallback.as_ref(),
            index,
        );
    }
    indexes
}

fn push_index(index: &mut BTreeMap<String, Vec<usize>>, key: Option<&String>, value: usize) {
    if let Some(key) = key {
        index.entry(key.clone()).or_default().push(value);
    }
}

fn match_current_decision(identity: &Identity, indexes: &CurrentIndexes) -> MatchResult {
    let mut first_ambiguity = None;
    for (method, key, index) in [
        (
            "canonical_gap_id",
            identity.canonical_gap_id.as_ref(),
            &indexes.canonical_gap_id,
        ),
        ("seam_id", identity.seam_id.as_ref(), &indexes.seam_id),
        ("source_id", identity.source_id.as_ref(), &indexes.source_id),
        ("id", identity.id.as_ref(), &indexes.id),
        (
            "dedupe_key",
            identity.dedupe_key.as_ref(),
            &indexes.dedupe_key,
        ),
        ("fallback", identity.fallback.as_ref(), &indexes.fallback),
    ] {
        if let Some(key) = key
            && let Some(matches) = index.get(key)
        {
            if matches.len() == 1 {
                return MatchResult::Match {
                    index: matches[0],
                    matched_by: method.to_string(),
                };
            }
            if first_ambiguity.is_none() {
                first_ambiguity = Some(MatchResult::Ambiguous {
                    matched_by: method.to_string(),
                    count: matches.len(),
                });
            }
        }
    }
    first_ambiguity.unwrap_or(MatchResult::None)
}

/// Decide the deterministic legacy migration for one fallback-joined baseline
/// entry (issue #1964). `None` means no migration applies and the preserved
/// entry needs no extra warning beyond the standard fallback notice.
fn legacy_migration_for(
    entry: &Value,
    current: &CurrentRecord,
    current_root: Option<&str>,
) -> Option<LegacyMigration> {
    let identity = baseline_identity_from_value(entry);
    let legacy_identity = identity.fallback?;
    if let Some(reviewed) = identity.canonical_gap_id {
        return Some(LegacyMigration::Refuse(format!(
            "entry already carries reviewed canonical gap id `{reviewed}`; refusing to overwrite it"
        )));
    }
    let canonical_gap_id = current.identity.canonical_gap_id.clone()?;
    if roots_disagree(string_field(entry.get("root")).as_deref(), current_root) {
        let entry_root = string_field(entry.get("root")).unwrap_or_default();
        let current_root = current_root.unwrap_or_default();
        return Some(LegacyMigration::Refuse(format!(
            "entry belongs to another repository root ({entry_root} -> {current_root}); cross-root migration is refused"
        )));
    }
    Some(LegacyMigration::Apply {
        canonical_gap_id,
        legacy_identity,
    })
}

/// True when both roots are present and name different repositories after
/// spelling normalization (issue #1964, review). Shared by the stale-join
/// refusal and the migration refusal so delta and update agree.
fn roots_disagree(entry_root: Option<&str>, current_root: Option<&str>) -> bool {
    match (entry_root, current_root) {
        (Some(entry_root), Some(current_root)) => {
            super::baseline_delta::normalize_root_for_comparison(entry_root)
                != super::baseline_delta::normalize_root_for_comparison(current_root)
        }
        _ => false,
    }
}

/// The stale-join reason when a fallback-joined update pair must not consume
/// the current decision (issue #1964, review): canonical divergence or a
/// cross-root join. Mirrors the delta refusal so `baseline diff` and
/// `baseline update` tell the same story about the same evidence.
fn stale_fallback_join_reason(
    entry: &Value,
    current: &CurrentRecord,
    current_root: Option<&str>,
) -> Option<String> {
    let identity = baseline_identity_from_value(entry);
    match (
        identity.canonical_gap_id.as_deref(),
        current.identity.canonical_gap_id.as_deref(),
    ) {
        (Some(old), Some(new)) if old != new => {
            return Some(format!(
                "canonical identity diverged ({old} -> {new}); refresh the baseline identity instead of treating the current gap as historical"
            ));
        }
        _ => {}
    }
    if roots_disagree(string_field(entry.get("root")).as_deref(), current_root) {
        let entry_root = string_field(entry.get("root")).unwrap_or_default();
        let current_root = current_root.unwrap_or_default();
        return Some(format!(
            "entry belongs to another repository root ({entry_root} -> {current_root}); the current gap is evaluated on this repository's own history"
        ));
    }
    None
}

/// Write the migrated canonical gap id into a kept baseline entry, preserving
/// every other field (path, line, decision, evidence, review, and the legacy
/// fallback string for traceability). Handles both the `identity`-object and
/// the flat legacy entry shapes.
fn migrate_entry_identity_to_canonical(entry: &mut Value, canonical_gap_id: &str) {
    // Explicit object insert, never subscript assignment (review): the
    // identity object of a legacy entry typically lacks `canonical_gap_id`,
    // which is exactly what migration adds.
    if let Some(object) = entry.get_mut("identity").and_then(Value::as_object_mut) {
        object.insert(
            "canonical_gap_id".to_string(),
            Value::String(canonical_gap_id.to_string()),
        );
        return;
    }
    if let Some(object) = entry.as_object_mut() {
        object.insert(
            "canonical_gap_id".to_string(),
            Value::String(canonical_gap_id.to_string()),
        );
    }
}

fn canonical_gap_id_from_value(value: &Value) -> Option<String> {
    string_field(value.get("canonical_gap_id"))
        .or_else(|| string_field(value.pointer("/identity/canonical_gap_id")))
        .or_else(|| string_field(value.pointer("/evidence_record/canonical_gap_id")))
}

fn string_field(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests;
