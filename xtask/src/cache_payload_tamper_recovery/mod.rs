//! Cache payload tamper/recovery corpus contract (#4515, #4507).
//!
//! The exact-candidate runner and evidence packet emission remain follow-up
//! work under the shared `exact_candidate_harness` module (#4510). This module owns the manifest schema,

use std::path::{Path, PathBuf};

use serde::Deserialize;

pub(crate) const CORPUS_SCHEMA: &str = "cache_payload_tamper_recovery_corpus.v1";
pub(crate) const CORPUS_RELATIVE: &str = "fixtures/cache-payload-tamper-recovery/corpus.json";

pub(crate) fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

pub(crate) fn corpus_path() -> PathBuf {
    workspace_root().join(CORPUS_RELATIVE)
}

pub(crate) const REQUIRED_FAMILY_IDS: [&str; 6] = [
    "repository_file_facts",
    "full_classified_seam_records",
    "compact_classified_seam_records",
    "sharded_classified_records_and_shard_set_metadata",
    "file_fact_inventory_admission_metadata",
    "corpus_fingerprint_mapping_envelope",
];

pub(crate) const REQUIRED_TAMPER_OPERATION_IDS: [&str; 11] = [
    "rename_related_test",
    "rename_owner_or_canonical_subject",
    "alter_classification_or_evidence_field",
    "remove_integrity_field",
    "malformed_digest",
    "stale_or_wrong_digest",
    "corrupt_one_shard_member",
    "corrupt_shard_set_or_inventory_metadata",
    "foreign_or_legacy_schema_identity_control",
    "truncated_json_decode_control",
    "re_sealed_unkeyed_checksum_boundary",
];

pub(crate) const REQUIRED_CONTROL_IDS: [&str; 9] = [
    "disable_checksum_validation",
    "validate_envelope_key_only",
    "corrupt_one_shard_while_siblings_valid",
    "remove_recovery_rewrite",
    "unchanged_current_entries_remain_hits",
    "re_sealed_changed_payload_nonauthentication",
    "nonzero_produced_and_consumed_rows",
    "candidate_or_schema_movement_stales_packet",
    "cancellation_during_recompute_store",
];

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FamilyDisposition {
    IncludedAndExercised,
    NotPersistedOrNotApplicable,
    ExplicitlyExcludedWithNonClaim,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ExactCandidateExecution {
    NotRun,
    Passed,
    Failed,
}

impl ExactCandidateExecution {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::NotRun => "not_run",
            Self::Passed => "passed",
            Self::Failed => "failed",
        }
    }
}

fn exact_candidate_not_run_label() -> &'static str {
    ExactCandidateExecution::NotRun.label()
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct FamilyRow {
    pub(crate) id: String,
    pub(crate) disposition: FamilyDisposition,
    #[serde(default)]
    pub(crate) library_producer_test: Option<String>,
    #[serde(default)]
    pub(crate) library_consumer_test: Option<String>,
    pub(crate) exact_candidate_execution: ExactCandidateExecution,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct TamperOperationRow {
    pub(crate) id: String,
    pub(crate) library_coverage: String,
    pub(crate) exact_candidate_execution: ExactCandidateExecution,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ControlRow {
    pub(crate) id: String,
    pub(crate) exact_candidate_execution: ExactCandidateExecution,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Corpus {
    pub(crate) schema_version: String,
    pub(crate) owner_issues: Vec<u32>,
    pub(crate) non_claim: String,
    pub(crate) families: Vec<FamilyRow>,
    pub(crate) tamper_operations: Vec<TamperOperationRow>,
    pub(crate) required_controls: Vec<ControlRow>,
}

pub(crate) fn load_corpus(body: &str) -> Result<Corpus, String> {
    serde_json::from_str(body).map_err(|error| format!("corpus JSON: {error}"))
}

pub(crate) fn load_committed_corpus() -> Result<Corpus, String> {
    let path = corpus_path();
    let body = std::fs::read_to_string(&path)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    load_corpus(&body)
}

pub(crate) fn validate_corpus(corpus: &Corpus) -> Result<(), String> {
    if exact_candidate_not_run_label()
        != crate::exact_candidate_harness::model::HarnessExecutionState::NotRun.as_str()
    {
        return Err(
            "exact_candidate_execution::NotRun must stay aligned with the #4510 harness"
                .to_string(),
        );
    }
    let zero_executed = crate::exact_candidate_harness::model::SubjectCounts {
        selected: 1,
        executed: 0,
        passed: 0,
        failed: 0,
        skipped: 1,
    };
    let (aggregate, reasons) = crate::exact_candidate_harness::packet::aggregate_packet(
        &zero_executed,
        &[],
        &[],
        "removed",
    );
    if aggregate == crate::exact_candidate_harness::model::Aggregate::Passed
        || !reasons
            .iter()
            .any(|reason| reason.contains("zero executed"))
    {
        return Err("exact-candidate harness must refuse zero executed rows".to_string());
    }
    if crate::exact_candidate_harness::packet::subject_counts(&[]).selected != 0 {
        return Err("harness subject counter must start empty".to_string());
    }
    let sanity = crate::exact_candidate_harness::model::CandidateProofPacket {
        schema: crate::exact_candidate_harness::model::SCHEMA,
        candidate: crate::exact_candidate_harness::model::BinaryIdentity {
            path: String::new(),
            bytes: 0,
            sha256: String::new(),
            reported_version: String::new(),
            path_resolution: String::new(),
        },
        host: crate::exact_candidate_harness::model::HostIdentity {
            os: String::new(),
            arch: String::new(),
            family: String::new(),
        },
        environment_boundary: Vec::new(),
        counts: zero_executed.clone(),
        rows: Vec::new(),
        controls: Vec::new(),
        aggregate: crate::exact_candidate_harness::model::Aggregate::Failed,
        aggregate_reasons: reasons.clone(),
        non_claims: Vec::new(),
        digest: String::new(),
    };
    if crate::exact_candidate_harness::packet::packet_digest(&sanity)?.is_empty() {
        return Err("harness packet digest must be nonempty".to_string());
    }
    if corpus.schema_version != CORPUS_SCHEMA {
        return Err(format!(
            "schema_version must be {CORPUS_SCHEMA}, got {}",
            corpus.schema_version
        ));
    }
    if !corpus.owner_issues.contains(&4515) {
        return Err("owner_issues must include 4515".to_string());
    }
    if corpus.non_claim.trim().is_empty() {
        return Err("non_claim must be nonempty".to_string());
    }
    validate_unique_ids(corpus.families.iter().map(|row| row.id.as_str()), "family")?;
    for required in REQUIRED_FAMILY_IDS {
        if !corpus.families.iter().any(|row| row.id == required) {
            return Err(format!("missing required family `{required}`"));
        }
    }
    for row in &corpus.families {
        if !REQUIRED_FAMILY_IDS.contains(&row.id.as_str()) {
            return Err(format!("unknown family id `{}`", row.id));
        }
        let id = row.id.as_str();
        match row.disposition {
            FamilyDisposition::IncludedAndExercised => {
                for label in ["library_producer_test", "library_consumer_test"] {
                    let anchor = match label {
                        "library_producer_test" => row.library_producer_test.as_deref(),
                        _ => row.library_consumer_test.as_deref(),
                    };
                    let Some(anchor) = anchor else {
                        return Err(format!(
                            "family `{id}` must name {label} when included_and_exercised"
                        ));
                    };
                    validate_test_anchor(anchor)?;
                }
            }
            FamilyDisposition::NotPersistedOrNotApplicable
            | FamilyDisposition::ExplicitlyExcludedWithNonClaim => {}
        }
        if row.exact_candidate_execution != ExactCandidateExecution::NotRun {
            return Err(format!(
                "family `{id}` exact_candidate_execution must remain not_run in this corpus slice"
            ));
        }
    }
    validate_unique_ids(
        corpus.tamper_operations.iter().map(|row| row.id.as_str()),
        "tamper operation",
    )?;
    for required in REQUIRED_TAMPER_OPERATION_IDS {
        if !corpus
            .tamper_operations
            .iter()
            .any(|row| row.id == required)
        {
            return Err(format!("missing required tamper operation `{required}`"));
        }
    }
    for row in &corpus.tamper_operations {
        if !REQUIRED_TAMPER_OPERATION_IDS.contains(&row.id.as_str()) {
            return Err(format!("unknown tamper operation id `{}`", row.id));
        }
        let id = row.id.as_str();
        if row.exact_candidate_execution != ExactCandidateExecution::NotRun {
            return Err(format!(
                "tamper operation `{id}` exact_candidate_execution must remain not_run in this corpus slice"
            ));
        }
        if row.library_coverage.trim().is_empty() {
            return Err(format!(
                "tamper operation `{id}` must name library_coverage"
            ));
        }
    }
    validate_unique_ids(
        corpus.required_controls.iter().map(|row| row.id.as_str()),
        "required control",
    )?;
    for required in REQUIRED_CONTROL_IDS {
        if !corpus
            .required_controls
            .iter()
            .any(|row| row.id == required)
        {
            return Err(format!("missing required control `{required}`"));
        }
    }
    for row in &corpus.required_controls {
        if !REQUIRED_CONTROL_IDS.contains(&row.id.as_str()) {
            return Err(format!("unknown required control id `{}`", row.id));
        }
        let id = row.id.as_str();
        if row.exact_candidate_execution != ExactCandidateExecution::NotRun {
            return Err(format!(
                "required control `{id}` exact_candidate_execution must remain not_run in this corpus slice"
            ));
        }
    }
    Ok(())
}

fn validate_unique_ids<'a>(ids: impl Iterator<Item = &'a str>, label: &str) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for id in ids {
        if !seen.insert(id) {
            return Err(format!("duplicate {label} id `{id}`"));
        }
    }
    Ok(())
}

fn validate_test_anchor(anchor: &str) -> Result<(), String> {
    let Some((path, symbol_path)) = anchor.split_once("::") else {
        return Err(format!(
            "test anchor `{anchor}` must use path::module::...::symbol form"
        ));
    };
    let test_name = symbol_path
        .rsplit("::")
        .next()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| format!("test anchor `{anchor}` must name a symbol"))?;
    let source_path = workspace_root().join(path);
    if !source_path.exists() {
        return Err(format!(
            "test anchor `{anchor}` source path `{path}` is missing from the workspace"
        ));
    }
    let source = std::fs::read_to_string(&source_path)
        .map_err(|error| format!("test anchor `{anchor}` source read failed: {error}"))?;
    let declared_in_owner_test_file = || {
        owner_test_file(path, symbol_path)
            .and_then(|test_path| std::fs::read_to_string(workspace_root().join(test_path)).ok())
            .is_some_and(|tests| declares_fn(&tests, test_name))
    };
    if !declares_fn(&source, test_name) && !declared_in_owner_test_file() {
        return Err(format!(
            "test anchor `{anchor}` must name a test function declared in `{path}`"
        ));
    }
    Ok(())
}

/// Whether `source` has `fn <name>` with `name` as the whole identifier, so a
/// stale anchor that is a prefix of another function's name does not match.
fn declares_fn(source: &str, name: &str) -> bool {
    let needle = format!("fn {name}");
    source.match_indices(&needle).any(|(start, _)| {
        !source[start + needle.len()..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
    })
}

/// The owner-local file that holds an owner's out-of-line `mod tests;` body
/// (#15193): `a/b.rs` and `a/b/mod.rs` keep `tests` in `a/b/tests.rs`, and a crate root
/// `a/lib.rs` or `a/main.rs` keeps it in `a/tests.rs`. The
/// anchor keeps the owner path so its module identity survives the move.
fn owner_test_file(owner: &str, symbol_path: &str) -> Option<String> {
    // Only a direct `tests::<identifier>` path: a nested or empty segment
    // (`tests::typo::name`, `tests::::name`) names no test in that file.
    let name = symbol_path.strip_prefix("tests::")?;
    let direct = name
        .chars()
        .next()
        .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
        && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_');
    if !direct {
        return None;
    }
    owner_local_tests_path(std::path::Path::new(owner))
        .map(|path| path.to_string_lossy().replace('\\', "/"))
}

pub(crate) fn owner_local_tests_path(owner: &std::path::Path) -> Option<std::path::PathBuf> {
    if owner.extension()? != "rs" {
        return None;
    }
    let directory = match owner.file_name()?.to_str()? {
        "mod.rs" | "lib.rs" | "main.rs" => owner.parent()?.to_path_buf(),
        _ => owner.with_extension(""),
    };
    Some(directory.join("tests.rs"))
}

#[cfg(test)]
mod tests;
