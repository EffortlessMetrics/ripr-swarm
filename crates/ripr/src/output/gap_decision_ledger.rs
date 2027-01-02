// Operational preview markers emitted by this ledger producer. They retain
// advisory actionability and do not extend the analyzer StaticLimitKind enum.
pub(crate) const PYTHON_PREVIEW_STATIC_LIMIT_KIND: &str = "python_preview";
pub(crate) const TYPESCRIPT_PREVIEW_STATIC_LIMIT_KIND: &str = "typescript_preview";
pub(crate) const TYPESCRIPT_PACKET_NOT_DELEGATABLE_STATIC_LIMIT_KIND: &str =
    "typescript_repair_packet_not_delegatable";
pub(crate) const PYTHON_REPAIR_CARD_UNAVAILABLE_STATIC_LIMIT_KIND: &str =
    "python_repair_card_unavailable";

use crate::agent::command_specs::{command_display_is_nonblank, command_displays_are_complete};
use crate::agent::loop_commands::shell_arg_for;
use crate::app::receipt::receipt_default_path;
use crate::domain::{CommandRole, CommandSpec, EvidenceState};
use crate::output::gap_source_subject::{self, GapSourceSubject};
use crate::output::path::human_path;
use crate::output::receipt_lifecycle::{
    RECEIPT_MOVEMENT_IMPROVED, RECEIPT_MOVEMENT_UNCHANGED, receipt_movement_is_recognized,
    recognized_receipt_movement_lifecycle,
};
use crate::output::receipt_write::receipt_write_command;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const SCHEMA_VERSION: &str = "0.1";
const REPORT_KIND: &str = "gap_decision_ledger";
const DEFAULT_CHECK_AFTER_OUTPUT: &str = "target/ripr/reports/after-check.json";

pub(crate) const DEFAULT_GAP_DECISION_LEDGER_OUT: &str =
    "target/ripr/reports/gap-decision-ledger.json";
pub(crate) const DEFAULT_GAP_DECISION_LEDGER_MD_OUT: &str =
    "target/ripr/reports/gap-decision-ledger.md";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct GapDecisionLedgerInput {
    pub(crate) root: String,
    pub(crate) generated_at: String,
    pub(crate) source_kind: GapDecisionLedgerSourceKind,
    pub(crate) records_path: String,
    pub(crate) records_json: Result<String, String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GapDecisionLedgerSourceKind {
    Records,
    RepoExposure,
    CheckOutput,
}

impl GapDecisionLedgerSourceKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Records => "records",
            Self::RepoExposure => "repo_exposure",
            Self::CheckOutput => "check_output",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct GapDecisionLedgerReport {
    status: String,
    root: String,
    generated_at: String,
    inputs: GapDecisionLedgerInputs,
    summary: GapDecisionLedgerSummary,
    analysis_outcome: Option<Value>,
    /// The source document's `run_limitations[]`, propagated so a ledger
    /// derived from a bounded run never presents as complete (#5203). The
    /// gate reads the same position on the ledger it reads on check output.
    run_limitations: Option<Value>,
    /// The analysis input's `source_subject` stamp and root, kept so a writer
    /// can derive the ledger stamp from them (#4544). The check producer's
    /// root is also retained on the rendered ledger as provenance (#10983).
    input_source_subject: Option<Value>,
    input_root: Option<String>,
    /// Origin of check-output records, carried across `--records` derivation
    /// so an intermediate ledger cannot erase the producer's root/limits.
    check_output_provenance: Option<Value>,
    /// Content digests the analysis saw for the files the records name,
    /// copied from the input stamp. `None` until a writer derives it.
    source_subject: Option<GapSourceSubject>,
    /// Why the writer could not derive a stamp (for example the input carried
    /// none). Editor consumers then report `unverifiable_subject`.
    source_subject_unavailable: Option<&'static str>,
    /// Producer disclosure that the whole Rust workspace was analyzed by a
    /// complete run, independent of which records survive (#9599). Present
    /// only for a complete repo-exposure source.
    analysis_coverage: Option<Value>,
    /// #14898: the source's `owner_opt_outs` disclosure (seams withheld by a
    /// `#[mutants::skip]` owner), copied verbatim from a repo-exposure source
    /// or an earlier ledger. The gate carries it into `analysis_scope` so a
    /// baseline entry whose owner opted out never reads as resolved.
    owner_opt_outs: Option<Value>,
    pub(crate) records: Vec<GapRecord>,
    warnings: Vec<String>,
    limits: Vec<String>,
    /// Why the supplied source could not be read as this source kind (not
    /// JSON, or not a gap-ledger input shape). Not rendered: the CLI writes
    /// the `blocked` ledger, then refuses the run with it (#14311).
    source_parse_error: Option<String>,
    /// Why a source that parsed is a producer refusal (`downstream_consumable:
    /// false`): nothing was analyzed. Not rendered: the CLI writes the
    /// `blocked` ledger, then refuses the run with it (#14434).
    source_refusal: Option<String>,
    /// The `repair_route` the refusing source records, when it records one
    /// (`analysis_scope` or a non-consumable `run_limitations[]` entry). A
    /// saved `blocked` ledger keeps `run_limitations[]` (and any route in
    /// it), but a refusal disclosed only in `analysis_scope` is saved with a
    /// marker-only entry, so this is `None` when that ledger is fed back
    /// (#14434).
    source_refusal_repair_route: Option<String>,
}

impl GapDecisionLedgerReport {
    /// The parse failure of the supplied source, when it was readable but
    /// was not a valid input of the selected source kind.
    pub(crate) fn source_parse_error(&self) -> Option<&str> {
        self.source_parse_error.as_deref()
    }

    /// The producer refusal the supplied source discloses, when it parsed
    /// but nothing was analyzed (#14434).
    pub(crate) fn source_refusal(&self) -> Option<&str> {
        self.source_refusal.as_deref()
    }

    /// The repair route the refusing source records, if any (#14434).
    pub(crate) fn source_refusal_repair_route(&self) -> Option<&str> {
        self.source_refusal_repair_route.as_deref()
    }
}

/// The `repair_route` a refusing source records: `analysis_scope` first,
/// then the first non-consumable `run_limitations[]` entry that carries one.
fn recorded_refusal_repair_route(value: &Value) -> Option<String> {
    let route = |entry: &Value| {
        entry
            .get("repair_route")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|route| !route.is_empty())
            .map(ToOwned::to_owned)
    };
    value.get("analysis_scope").and_then(route).or_else(|| {
        value
            .get("run_limitations")
            .and_then(Value::as_array)?
            .iter()
            .filter(|entry| {
                entry.get("downstream_consumable").and_then(Value::as_bool) == Some(false)
            })
            .find_map(route)
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ParsedGapRecordSource {
    pub(crate) root: Option<String>,
    pub(crate) generated_at: Option<String>,
    pub(crate) source_subject: Option<Value>,
    pub(crate) records: Vec<GapRecord>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct GapDecisionLedgerInputs {
    source_kind: &'static str,
    records: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
struct GapDecisionLedgerSummary {
    records_total: usize,
    repairable_total: usize,
    static_limitation_total: usize,
    no_action_total: usize,
    missing_artifact_total: usize,
    /// Records no named bucket above claims (kind `Unknown`, repairability
    /// `unknown` or `needs_human_design`, or an unrecognized value). Together
    /// the five bucket totals partition `records_total`.
    unknown_total: usize,
    projection_pr_comment_eligible: usize,
    projection_gate_candidate: usize,
    projection_agent_packet_eligible: usize,
    ripr_zero_target_count: usize,
    ripr_plus_target_count: usize,
    preview_ineligible_total: usize,
    receipt_improved_total: usize,
    receipt_unchanged_after_attempt_total: usize,
    missing_output_contract_total: usize,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct GapRecord {
    #[serde(default)]
    pub(crate) gap_id: String,
    #[serde(default)]
    pub(crate) canonical_gap_id: String,
    /// Typed source-seam identity when the producer owns one. `evidence_ids`
    /// are intentionally generic and cannot be used as a positional seam-ID
    /// fallback by consumers such as targeted rerun.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) seam_id: Option<String>,
    #[serde(default)]
    pub(crate) kind: String,
    #[serde(default)]
    pub(crate) language: String,
    #[serde(default)]
    pub(crate) language_status: String,
    #[serde(default)]
    pub(crate) scope: String,
    #[serde(default)]
    pub(crate) evidence_class: String,
    #[serde(default)]
    pub(crate) gap_state: String,
    #[serde(default)]
    pub(crate) policy_state: String,
    #[serde(default)]
    pub(crate) repairability: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) repair_route: Option<GapRepairRoute>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) static_limit_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) static_limit_detail: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) static_limits: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) anchor: Option<GapAnchor>,
    #[serde(default)]
    pub(crate) evidence_ids: Vec<String>,
    #[serde(default)]
    pub(crate) projection_eligibility: BTreeMap<String, ProjectionEligibility>,
    /// Which revision owns the source finding (#3281): `candidate_current`
    /// for established head-side evidence; `None` for sources that predate the
    /// field (legacy pinned reports). Authority projections require
    /// `candidate_current`; markdown advisory visibility does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) source_currentness: Option<String>,
    #[serde(default)]
    pub(crate) verification_commands: Vec<String>,
    /// Producer-owned typed routes. These are the machine-facing authority;
    /// legacy display strings remain separate compatibility fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) command_specs: Option<GapRecordCommandSpecs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) receipt_command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) regeneration_commands: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) receipt: Option<GapReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) safe_gate_predicate: Option<SafeGatePredicate>,
    #[serde(default)]
    pub(crate) authority_boundary: String,
    /// Nearest TypeScript `package.json` directory relative to the workspace root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) typescript_package_root: Option<String>,
    /// Root-relative directory a nested Python project's (#15302) or nested
    /// TypeScript/JavaScript package's (#18019) verify command runs from;
    /// absent when it runs from the selected root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) verify_cwd: Option<String>,
    /// An independent Windows pytest route. Its fixed argv is checked
    /// against the root-relative compatibility command before projection.
    #[serde(
        default,
        deserialize_with = "optional_project_pytest_route",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) project_verify: Option<crate::output::python_repair_card::ProjectPytestRoute>,
    /// What the source preview finding said, so a surface that renders no
    /// repair card for it can still name the gap (#20331). Display only: it
    /// carries no eligibility, route or gate authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) finding_summary: Option<GapFindingSummary>,
}

// An unusable advisory alternative must not invalidate the existing ledger route.
fn optional_project_pytest_route<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<crate::output::python_repair_card::ProjectPytestRoute>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).ok())
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct GapRecordCommandSpecs {
    #[serde(
        default,
        deserialize_with = "deserialize_verify_command_spec_collection",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(crate) verify: Vec<CommandSpec>,
    #[serde(
        default,
        deserialize_with = "deserialize_receipt_command_spec_collection",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(crate) receipt: Vec<CommandSpec>,
    /// FIX #1617 slice 2: typed regeneration specs — either carried by the
    /// upstream producer or recovered at read time from the canonical
    /// report-regeneration displays.
    #[serde(
        default,
        deserialize_with = "deserialize_regeneration_command_spec_collection",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(crate) regeneration: Vec<CommandSpec>,
}

/// FIX (round-1 review): the regeneration collection shares the
/// object-or-array parsing contract and role validation with the
/// verify/receipt collections — no forked parser.
fn deserialize_regeneration_command_spec_collection<'de, D>(
    deserializer: D,
) -> Result<Vec<CommandSpec>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_command_spec_collection(deserializer, CommandRole::Regeneration)
}

/// FIX #1617 slice 2: legacy regeneration strings for the canonical
/// report-regeneration routes gain their typed specs at read time — a pure
/// enrichment; records whose routes are not canonical keep empty typed
/// collections and stay legacy-string-only.
fn recover_regeneration_command_specs(record: &mut GapRecord, selected_root: &Path) {
    let already_typed = record
        .command_specs
        .as_ref()
        .is_some_and(|specs| !specs.regeneration.is_empty());
    if already_typed {
        return;
    }
    let mut recovered = Vec::new();
    for display in &record.regeneration_commands {
        if let Some(spec) =
            crate::agent::command_specs::report_regeneration_command_spec_from_display(
                display,
                selected_root,
            )
        {
            recovered.push(spec);
        }
    }
    if recovered.is_empty() {
        return;
    }
    record
        .command_specs
        .get_or_insert_with(GapRecordCommandSpecs::default)
        .regeneration = recovered;
}

fn deserialize_verify_command_spec_collection<'de, D>(
    deserializer: D,
) -> Result<Vec<CommandSpec>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_command_spec_collection(deserializer, CommandRole::Verify)
}

fn deserialize_receipt_command_spec_collection<'de, D>(
    deserializer: D,
) -> Result<Vec<CommandSpec>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_command_spec_collection(deserializer, CommandRole::Receipt)
}

fn deserialize_command_spec_collection<'de, D>(
    deserializer: D,
    expected_role: CommandRole,
) -> Result<Vec<CommandSpec>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    let value = match value {
        Value::Null => return Ok(Vec::new()),
        Value::Array(_) => value,
        Value::Object(_) => Value::Array(vec![value]),
        _ => {
            return Err(serde::de::Error::custom(
                "command spec collection must be an object or array",
            ));
        }
    };
    let specs: Vec<CommandSpec> = serde_json::from_value(value)
        .map_err(|error| serde::de::Error::custom(error.to_string()))?;
    for spec in &specs {
        spec.validate()
            .map_err(|error| serde::de::Error::custom(error.to_string()))?;
        if spec.role != expected_role {
            return Err(serde::de::Error::custom(format!(
                "command spec role {} does not match {} collection",
                command_role_label(spec.role),
                command_role_label(expected_role)
            )));
        }
    }
    Ok(specs)
}

fn command_role_label(role: CommandRole) -> &'static str {
    match role {
        CommandRole::Verify => "verify",
        CommandRole::Receipt => "receipt",
        CommandRole::Regeneration => "regeneration",
        CommandRole::Inspection => "inspection",
        CommandRole::TargetedRerun => "targeted_rerun",
        CommandRole::RepairStart => "repair_start",
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct GapRepairRoute {
    #[serde(default)]
    pub(crate) route_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) target_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) target_line: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) related_test: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) assertion_shape: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) missing_discriminator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) changed_behavior: Option<String>,
    /// Exact producer-owned command for inspecting the selected seam. This is
    /// intentionally separate from verification and receipt commands; gate
    /// consumers must not synthesize it from a path, line, or display label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) inspection_command: Option<String>,
    /// Producer-owned new-test proposal. Distinct from `related_test`: kept
    /// off the existing-test fields so a ledger cannot present a proposal as
    /// an observed test. The gate projects this fail-closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) proposed_target: Option<GapProposedRepairTarget>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) stop_conditions: Vec<String>,
}

/// Governed new-test proposal carried on a gap-ledger repair route.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct GapProposedRepairTarget {
    pub(crate) proposal_kind: String,
    pub(crate) file: String,
    pub(crate) owner: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) provenance: Option<String>,
}

/// Reject ambiguous producer identity while preserving readable legacy rows.
/// A single row without a seam ID remains route-limited; multiple legacy rows
/// without any seam IDs are also left readable so their existing advisory
/// projection can explain the missing identity. Once a canonical gap contains
/// any producer-owned seam identity, duplicates or mixed missing identities are
/// configuration errors rather than a choice for the gate adapter to guess.
///
/// Two gaps in one function can share a canonical gap id, for example the same
/// comparison on two lines (#20367). Those rows are separate gaps, not a
/// conflict: each names its own seam at its own anchor, and the gate decides
/// each one. Two seam ids for one anchor are still a conflict.
pub(crate) fn validate_gap_record_seam_identities(
    records: &[GapRecord],
) -> Result<(), Vec<String>> {
    let mut grouped: BTreeMap<&str, Vec<&GapRecord>> = BTreeMap::new();
    for record in records {
        let canonical_gap_id = record.canonical_gap_id.trim();
        if !canonical_gap_id.is_empty() {
            grouped.entry(canonical_gap_id).or_default().push(record);
        }
    }

    let mut errors = Vec::new();
    for (canonical_gap_id, group) in grouped {
        if group.len() < 2 {
            continue;
        }
        let seam_ids = group
            .iter()
            .filter_map(|record| record.seam_id.as_deref())
            .map(str::trim)
            .filter(|seam_id| !seam_id.is_empty())
            .collect::<BTreeSet<_>>();
        let has_missing_identity = group.iter().any(|record| {
            record
                .seam_id
                .as_deref()
                .is_none_or(|seam_id| seam_id.trim().is_empty())
        });
        let anchors = group
            .iter()
            .filter_map(|record| {
                let anchor = record.anchor.as_ref()?;
                Some((anchor.file.as_deref()?, anchor.line?))
            })
            .collect::<BTreeSet<_>>();
        if seam_ids.len() == group.len() && anchors.len() == group.len() {
            continue;
        }
        if seam_ids.len() > 1 || (has_missing_identity && !seam_ids.is_empty()) {
            errors.push(format!(
                "conflicting seam identities for canonical gap {canonical_gap_id}"
            ));
        } else if seam_ids.len() == 1 {
            errors.push(format!(
                "duplicate gap-ledger records with seam identity for canonical gap {canonical_gap_id}"
            ));
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct GapAnchor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) line: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) dedupe_fingerprint: Option<String>,
    /// The changed line as written, so a surface can quote the code under
    /// review (#20338). Set for Python and TypeScript repair records; display
    /// only, with no identity, eligibility or gate authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) changed_expression: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct ProjectionEligibility {
    #[serde(default)]
    pub(crate) eligible: bool,
    #[serde(default)]
    pub(crate) reason: String,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct GapReceipt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) movement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) path: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct SafeGatePredicate {
    #[serde(default)]
    pub(crate) policy_target_enabled: bool,
    #[serde(default)]
    pub(crate) suppressed: bool,
    #[serde(default)]
    pub(crate) waived: bool,
    #[serde(default)]
    pub(crate) acknowledged_only: bool,
    #[serde(default)]
    pub(crate) baseline_known: bool,
    #[serde(default)]
    pub(crate) preview_language: bool,
    #[serde(default)]
    pub(crate) static_unknown_only: bool,
}

/// Tamper-evident digest of the ledger's complete record set (#9599): every
/// record's canonical JSON serialization, ordered by `gap_id` then content, so a
/// consumer can tell a ledger that still holds exactly the records the coverage
/// disclosure was made for from one filtered, edited or re-labelled afterwards.
/// It detects accidental or casual change; it is not an authenticated
/// signature. The covered file membership is derived from the workspace, not
/// from the records; the records are committed only by this digest and
/// `records_total`, so a writer who deletes records and recomputes both still
/// earns the disclosure. Out of scope: producer authentication.
pub(crate) fn gap_records_digest(records: &[GapRecord]) -> String {
    use sha2::{Digest, Sha256};
    let mut canonical = records
        .iter()
        .map(|record| {
            (
                record.gap_id.as_str(),
                serde_json::to_value(record)
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>();
    canonical.sort_unstable();
    let mut hasher = Sha256::new();
    for (gap_id, body) in canonical {
        hasher.update(gap_id.len().to_le_bytes());
        hasher.update(gap_id.as_bytes());
        hasher.update(body.len().to_le_bytes());
        hasher.update(body.as_bytes());
    }
    format!("sha256:{:x}", hasher.finalize())
}

/// The corpus identity a coverage disclosure may carry: a complete
/// `rust_workspace` corpus stamped by this build's cache schema, with the
/// producer's hash spelling and no `unavailable` marker.
fn corpus_identity_is_well_formed(corpus: &Value) -> bool {
    corpus.get("scope").and_then(Value::as_str) == Some("rust_workspace")
        && corpus.get("unavailable").is_none()
        && corpus.get("cache_schema_version").and_then(Value::as_str)
            == Some(crate::analysis::seam_cache::CACHE_SCHEMA_VERSION)
        && corpus
            .get("files_content_hash")
            .and_then(Value::as_str)
            .is_some_and(crate::output::gap_source_subject::is_corpus_hash_shape)
}

/// `run_status` / limitation categories that do not narrow Rust coverage.
const COVERAGE_NEUTRAL_LIMITATIONS: [&str; 2] = ["typescript_diff_first", "python_diff_first"];

/// Coverage disclosure for a ledger derived from a repo-exposure document:
/// the producer's complete whole-Rust-workspace run (no seam limit, no
/// parse-declined files, no skipped generated files), bound to the corpus
/// identity the producer stamped and to this ledger's exact record set.
/// `None` for any other source state, which keeps the ledger fail-closed for
/// baseline resolution.
fn repo_exposure_analysis_coverage(
    source: Option<&Value>,
    content_committed: bool,
    records: &[GapRecord],
) -> Option<Value> {
    let source = source?;
    // Producer envelope: a repo-exposure artifact whose governed content
    // commitment still matches the bytes read. A hand-written minimal
    // document has neither.
    if !content_committed
        || source.pointer("/artifact/kind").and_then(Value::as_str) != Some("repo_exposure")
        || source
            .pointer("/artifact/producer/tool")
            .and_then(Value::as_str)
            != Some("ripr")
    {
        return None;
    }
    // A seam the converter could not turn into a record would leave the
    // record set smaller than the run's population.
    if source.get("seams").and_then(Value::as_array).map(Vec::len) != Some(records.len()) {
        return None;
    }
    if source.get("scope").and_then(Value::as_str) != Some("repo")
        || source.get("run_status").and_then(Value::as_str) != Some("complete")
    {
        return None;
    }
    let neutral_only = match source.get("limitations") {
        None => true,
        Some(Value::Array(items)) => items.iter().all(|item| {
            item.get("category")
                .and_then(Value::as_str)
                .is_some_and(|category| COVERAGE_NEUTRAL_LIMITATIONS.contains(&category))
        }),
        Some(_) => false,
    };
    if !neutral_only
        || source.get("analysis_outcome").is_some_and(|outcome| {
            outcome.get("analysis_complete").and_then(Value::as_bool) != Some(true)
        })
        || source.get("run_limitations").is_some()
    {
        return None;
    }
    // The input identity is a top-level producer field (not part of the
    // checkout-path independent `source_subject`); the coverage corpus carries
    // both.
    let mut corpus = source.pointer("/source_subject/corpus")?.clone();
    corpus.as_object_mut()?.insert(
        "analysis_inputs".to_string(),
        source.get("analysis_inputs")?.clone(),
    );
    // #10166: the checkout-path independent workspace identity, when the
    // producer could describe the tree by itself. Absent otherwise.
    if let Some(identity) = source.get("portable_workspace_identity")
        && identity.as_str().is_some_and(|text| !text.is_empty())
    {
        corpus
            .as_object_mut()?
            .insert("portable_workspace_identity".to_string(), identity.clone());
    }
    let corpus = &corpus;
    if !corpus_identity_is_well_formed(corpus)
        || crate::output::gap_source_subject::analyzed_production_files(corpus).is_none()
        || crate::output::gap_source_subject::analysis_inputs(corpus).is_none()
    {
        return None;
    }
    Some(serde_json::json!({
        "scope": "rust_workspace",
        "basis": "repo_exposure_complete_run",
        "run_status": "complete",
        "corpus": corpus,
        "records_total": records.len(),
        "records_digest": gap_records_digest(records),
    }))
}

/// The ledger document's coverage disclosure when it is well formed and still
/// describes exactly these records; `None` otherwise (fail closed).
pub(crate) fn verified_analysis_coverage(document: &Value, records: &[GapRecord]) -> Option<Value> {
    let coverage = document.get("analysis_coverage")?.as_object()?;
    if coverage.get("scope").and_then(Value::as_str) != Some("rust_workspace")
        || coverage.get("run_status").and_then(Value::as_str) != Some("complete")
        || coverage.get("basis").and_then(Value::as_str) != Some("repo_exposure_complete_run")
        || coverage.get("records_total").and_then(Value::as_u64) != Some(records.len() as u64)
        || coverage.get("records_digest").and_then(Value::as_str)
            != Some(gap_records_digest(records).as_str())
        || !coverage
            .get("corpus")
            .is_some_and(corpus_identity_is_well_formed)
        || coverage
            .get("corpus")
            .and_then(crate::output::gap_source_subject::analyzed_production_files)
            .is_none()
        || coverage
            .get("corpus")
            .and_then(crate::output::gap_source_subject::analysis_inputs)
            .is_none()
    {
        return None;
    }
    Some(Value::Object(coverage.clone()))
}

/// #10733: the saved ledger's schema keeps no `analysis_scope`, so a refusal
/// disclosed only under the source's `analysis_scope` would be lost in the
/// saved document and the gate would read a healthy ledger. Stamp the
/// explicit `downstream_consumable: false` marker into the propagated
/// `run_limitations` position the gate's generic non-consumable check reads.
/// Producer entries keep their members; only the marker is added, and only
/// when no propagated entry already carries an explicit false. Typed
/// entries naming the refusal are stamped; with no typed status (or no
/// matching entry) a marker-only record is appended, so the retention is
/// visible as retention rather than a silent edit of producer diagnostics.
fn retain_non_consumable_marker(run_limitations: &mut Option<Value>, refusal_status: Option<&str>) {
    let has_marker = |entries: &[Value]| {
        entries
            .iter()
            .any(|entry| entry.get("downstream_consumable").and_then(Value::as_bool) == Some(false))
    };
    match run_limitations {
        Some(Value::Array(entries)) => {
            if has_marker(entries) {
                return;
            }
            let mut stamped = false;
            if let Some(status) = refusal_status {
                for entry in entries.iter_mut() {
                    let names_refusal = entry.get("category").and_then(Value::as_str)
                        == Some(status)
                        || entry.get("run_status").and_then(Value::as_str) == Some(status);
                    if names_refusal && let Some(object) = entry.as_object_mut() {
                        object.insert("downstream_consumable".to_string(), Value::Bool(false));
                        stamped = true;
                    }
                }
            }
            if !stamped {
                entries.push(serde_json::json!({"downstream_consumable": false}));
            }
        }
        // A non-array run_limitations member is malformed producer data; it
        // cannot carry the marker honestly and is left for the downstream
        // validators to reject.
        Some(_) => {}
        None => {
            *run_limitations = Some(serde_json::json!([{"downstream_consumable": false}]));
        }
    }
}

pub(crate) fn build_gap_decision_ledger_report(
    input: GapDecisionLedgerInput,
) -> GapDecisionLedgerReport {
    let mut warnings = Vec::new();
    let mut analysis_outcome = None;
    let mut run_limitations = None;
    let mut owner_opt_outs = None;
    let mut input_source_subject = None;
    let mut input_root = None;
    // #5264: "input parsed, zero records derived" is a different state from
    // "input unreadable or malformed". Only the latter is `blocked`; the
    // former is the honest healthy no-op for languages a route does not
    // project, and it must be distinguishable by `status` alone.
    let mut parsed_cleanly = false;
    let mut source_value_snapshot = None;
    let mut source_content_committed = false;
    let mut source_parse_error = None;
    let mut source_refusal = None;
    let mut source_refusal_repair_route = None;
    let mut records = match input.records_json {
        Ok(contents) => {
            let mut source_value = serde_json::from_str::<Value>(&contents).ok();
            // #16512: validate the stamped schema before any metadata is
            // snapshotted. An unsupported-version envelope is rejected by the
            // parse below; its `analysis_outcome`, `run_limitations`, root and
            // provenance members must not ride into the blocked replacement,
            // which this binary stamps with its own supported version.
            if matches!(input.source_kind, GapDecisionLedgerSourceKind::Records)
                && source_value
                    .as_ref()
                    .is_some_and(|value| validate_stamped_gap_ledger_schema(value).is_err())
            {
                source_value = None;
            }
            source_content_committed = source_value
                .as_ref()
                .and_then(|value| value.pointer("/artifact/content_sha256"))
                .and_then(Value::as_str)
                .is_some_and(|declared| {
                    crate::agent::artifact::recompute_content_commitment(&contents)
                        .is_ok_and(|recomputed| recomputed == declared)
                });
            analysis_outcome = source_value
                .as_ref()
                .and_then(|value| value.get("analysis_outcome").cloned());
            // #5203: propagate the producer's run-state disclosure (for
            // example `limited_findings_bound`) so a ledger built from a
            // bounded check document stays visibly bounded. Without this the
            // gate would evaluate the rendered subset as a complete
            // denominator. Any source kind may carry the entry; only
            // presence propagates.
            run_limitations = source_value
                .as_ref()
                .and_then(|value| value.get("run_limitations").cloned());
            // #14898: a withheld seam is absent from `seams`, so the
            // disclosure is the only record that it was opted out rather
            // than resolved. Copied verbatim; the consumer validates it.
            owner_opt_outs = match input.source_kind {
                GapDecisionLedgerSourceKind::RepoExposure
                | GapDecisionLedgerSourceKind::Records => source_value
                    .as_ref()
                    .and_then(|value| value.get("owner_opt_outs").cloned()),
                GapDecisionLedgerSourceKind::CheckOutput => None,
            };
            // #4544: the ledger's stamp is derived from the stamp the analysis
            // output (or an earlier ledger) carries, never from the workspace
            // as it is when this ledger is written.
            if let Some(value) = source_value.as_ref() {
                input_source_subject = value.get("source_subject").cloned();
                input_root = value
                    .get("root")
                    .or_else(|| value.pointer("/artifact/repository/root"))
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned);
            }
            let parsed = match parse_gap_decision_source(input.source_kind, &contents) {
                Ok(records) => {
                    parsed_cleanly = true;
                    records
                }
                Err(err) => {
                    warnings.push(format!("parse {} failed: {err}", input.records_path));
                    source_parse_error = Some(err);
                    Vec::new()
                }
            };
            source_value_snapshot = source_value;
            parsed
        }
        Err(err) => {
            warnings.push(err);
            Vec::new()
        }
    };

    // #10733: a producer refusal envelope (exit 2, empty findings,
    // `downstream_consumable: false`) parses cleanly to zero records, but it
    // is not a healthy empty run — nothing was analyzed. Admitting it as
    // `no_records` lets a saved refusal ride into a gate pass as an empty
    // denominator; refuse admission with the typed reason and land on
    // `blocked`, the ledger's existing rejected-input status. The marker
    // counts from EITHER position the check schema opens for it —
    // `analysis_scope` or `run_limitations[]` — and it must be explicit: a
    // known refusal status without the flag is the healthy complete shape
    // (RIPR-SPEC-0362 identity) and keeps its ordinary admission. Bounded,
    // partial and incomplete documents keep their existing handling: the
    // gate refuses them by their own typed names, so the ledger does not
    // steal that vocabulary (a bounded envelope also carries an explicit
    // false flag, which is exactly why the exclusion is required here).
    let refusal_status = source_value_snapshot
        .as_ref()
        .and_then(crate::output::gate::refusal_run_status);
    let refuses_typed_handling = source_value_snapshot.as_ref().is_some_and(|value| {
        crate::output::gate::discloses_limited_findings_bound(value)
            || crate::output::gate::discloses_limited_partial_scope(value)
            || crate::output::gate::discloses_incomplete_analysis_outcome(value)
    });
    if !refuses_typed_handling
        && source_value_snapshot
            .as_ref()
            .is_some_and(crate::output::gate::discloses_non_consumable_record)
    {
        source_refusal_repair_route = source_value_snapshot
            .as_ref()
            .and_then(recorded_refusal_repair_route);
        match refusal_status {
            Some(status) => {
                source_refusal = Some(format!("a producer refusal (run_status: {status})"));
                warnings.push(format!(
                    "gap decision ledger input {} is a producer refusal (run_status: {status}, \
                     downstream_consumable: false): nothing was analyzed, so no gap records can \
                     be derived; follow the refusal's repair_route (narrower diff or scope \
                     budget), re-run the check, and rebuild this ledger before gating",
                    input.records_path,
                ));
            }
            None => {
                source_refusal = Some("a non-consumable producer record".to_string());
                warnings.push(format!(
                    "gap decision ledger input {} discloses a non-consumable producer record \
                     (downstream_consumable: false) with no known typed run status: nothing \
                     was analyzed, so no gap records can be derived; follow its repair_route \
                     and re-run before gating",
                    input.records_path,
                ));
            }
        }
        parsed_cleanly = false;
        // The saved ledger's schema keeps no `analysis_scope`, so a refusal
        // disclosed only there would be lost in the saved document — the
        // gate would read a healthy ledger and pass it. Retain the marker in
        // the propagated `run_limitations` position the gate's generic
        // non-consumable check reads, whichever source position disclosed it.
        retain_non_consumable_marker(&mut run_limitations, refusal_status);
    }

    if input.source_kind == GapDecisionLedgerSourceKind::CheckOutput {
        attach_check_output_preview_receipt_routes(&mut records, &input.root);
    }

    // FIX #1617 slice 2: legacy regeneration strings for the canonical
    // report-regeneration routes gain their typed specs at read time, so
    // every downstream surface (LSP projections, first-pr, review packets)
    // sees the typed form without any upstream emitter change.
    for record in &mut records {
        recover_regeneration_command_specs(record, Path::new(&input.root));
    }

    for record in &records {
        validate_record(record, &mut warnings);
    }

    let summary = summarize_records(&records);
    // #9500 (a): an unenveloped repo-exposure document carries no producer
    // identity, canonicalization or currentness, and this route does not
    // run the artifact envelope validation `agent verify` applies. Reading
    // it silently as a clean advisory ledger overstated what was checked.
    if parsed_cleanly
        && input.source_kind == GapDecisionLedgerSourceKind::RepoExposure
        && !source_value_snapshot
            .as_ref()
            .is_some_and(|value| value.get("artifact").is_some_and(Value::is_object))
    {
        warnings.push(
            "repo exposure input has no artifact envelope (an unversioned or legacy document): \
             its producer identity and currentness are not established and were not validated. \
             Regenerate it with `ripr check --format repo-exposure-json` before relying on \
             this ledger"
                .to_string(),
        );
    }
    // #5264: name the route's language coverage when a valid check output
    // carried findings but none projected. Without this, a machine consumer
    // keying on `status` reads a healthy Rust run exactly like corrupted
    // input, because both used to end at an empty `blocked` ledger.
    if parsed_cleanly
        && records.is_empty()
        && input.source_kind == GapDecisionLedgerSourceKind::CheckOutput
    {
        let input_items = input_findings_total_from_source_value(source_value_snapshot.as_ref());
        if input_items > 0 {
            warnings.push(format!(
                // #7753: count-aware noun — "1 finding", never "1 findings".
                "check output contained {findings}, but the --check-output route \
                 projects presentation/output-text and Python/TypeScript/Perl findings only; \
                 no gap records were derived from them. For Rust findings, use `ripr check` \
                 to read them and `ripr repair` to start a repair",
                findings =
                    crate::output::count_noun::count_noun(input_items, "finding", "findings"),
            ));
        }
    }
    let analysis_coverage =
        if parsed_cleanly && input.source_kind == GapDecisionLedgerSourceKind::RepoExposure {
            repo_exposure_analysis_coverage(
                source_value_snapshot.as_ref(),
                source_content_committed,
                &records,
            )
        } else {
            None
        };
    let status = if records.is_empty() {
        if parsed_cleanly {
            "no_records"
        } else {
            "blocked"
        }
    } else if warnings.is_empty() {
        "advisory"
    } else {
        "advisory_with_warnings"
    }
    .to_string();

    let check_output_provenance = match input.source_kind {
        GapDecisionLedgerSourceKind::CheckOutput => {
            let mut origin = serde_json::Map::new();
            origin.insert("root".to_string(), serde_json::json!(input_root));
            // Retain the producer's own values verbatim, including malformed
            // values. This is provenance, not a currentness decision: the
            // derived source_subject and its limitation remain authoritative
            // for existing consumers, and absent fields stay absent.
            if let Some(source) = source_value_snapshot.as_ref().and_then(Value::as_object) {
                if let Some(raw_root) = source.get("root") {
                    origin.insert("source_root_raw".to_string(), raw_root.clone());
                }
                for key in ["source_subject", "base", "base_commit", "head", "mode"] {
                    if let Some(value) = source.get(key) {
                        origin.insert(key.to_string(), value.clone());
                    }
                }
            }
            Some(Value::Object(origin))
        }
        GapDecisionLedgerSourceKind::Records => source_value_snapshot.as_ref().and_then(|value| {
            value.get("check_output_provenance").cloned().or_else(|| {
                (value.pointer("/inputs/source_kind").and_then(Value::as_str)
                    == Some("check_output"))
                .then(|| {
                    serde_json::json!({
                        "root": value.get("input_root"),
                        "source_subject_unavailable": value.get("source_subject_unavailable"),
                    })
                })
            })
        }),
        GapDecisionLedgerSourceKind::RepoExposure => None,
    };
    GapDecisionLedgerReport {
        status,
        root: input.root,
        generated_at: input.generated_at,
        inputs: GapDecisionLedgerInputs {
            source_kind: input.source_kind.as_str(),
            records: input.records_path,
        },
        summary,
        analysis_outcome,
        run_limitations,
        input_source_subject,
        input_root,
        check_output_provenance,
        source_subject: None,
        source_subject_unavailable: None,
        analysis_coverage,
        owner_opt_outs,
        records,
        warnings,
        source_parse_error,
        source_refusal,
        source_refusal_repair_route,
        limits: vec![
            "Advisory static gap decisions only.".to_string(),
            "Gate-decision artifacts remain the only configured pass/fail authority.".to_string(),
            "This report does not rerun analysis, execute mutation tests, edit source, generate tests, call providers, publish comments, or change default CI blocking.".to_string(),
        ],
    }
}

pub(crate) fn render_gap_decision_ledger_json(
    report: &GapDecisionLedgerReport,
) -> Result<String, String> {
    let records = report
        .records
        .iter()
        .map(gap_record_json_value)
        .collect::<Result<Vec<_>, _>>()?;
    #[derive(Serialize)]
    struct JsonReport<'a> {
        schema_version: &'static str,
        tool: &'static str,
        kind: &'static str,
        status: &'a str,
        root: &'a str,
        generated_at: &'a str,
        inputs: &'a GapDecisionLedgerInputs,
        #[serde(skip_serializing_if = "Option::is_none")]
        input_root: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        check_output_provenance: Option<&'a Value>,
        summary: &'a GapDecisionLedgerSummary,
        #[serde(skip_serializing_if = "Option::is_none")]
        analysis_outcome: Option<&'a Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        run_limitations: Option<&'a Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        source_subject: Option<&'a GapSourceSubject>,
        #[serde(skip_serializing_if = "Option::is_none")]
        source_subject_unavailable: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        analysis_coverage: Option<&'a Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        owner_opt_outs: Option<&'a Value>,
        records: &'a [Value],
        warnings: &'a [String],
        limits: &'a [String],
    }

    serde_json::to_string_pretty(&JsonReport {
        schema_version: SCHEMA_VERSION,
        tool: "ripr",
        kind: REPORT_KIND,
        status: &report.status,
        root: &report.root,
        generated_at: &report.generated_at,
        inputs: &report.inputs,
        input_root: report
            .check_output_provenance
            .as_ref()
            .and_then(|origin| origin.get("root"))
            .and_then(Value::as_str),
        check_output_provenance: report.check_output_provenance.as_ref(),
        summary: &report.summary,
        analysis_outcome: report.analysis_outcome.as_ref(),
        run_limitations: report.run_limitations.as_ref(),
        source_subject: report.source_subject.as_ref(),
        source_subject_unavailable: report.source_subject_unavailable,
        analysis_coverage: report.analysis_coverage.as_ref(),
        owner_opt_outs: report.owner_opt_outs.as_ref(),
        records: &records,
        warnings: &report.warnings,
        limits: &report.limits,
    })
    .map_err(|err| format!("serialize gap decision ledger JSON failed: {err}; this is a ripr bug, report it with the command you ran"))
}

/// Derive the ledger's `source_subject` for the selected `root` (#4544).
/// Every file a record names must appear in the analysis input's stamp, whose
/// digest is copied; nothing is hashed here. So a ledger written after a
/// checkout or an edit still describes the bytes the analysis saw, and the
/// editor discloses it as stale. When the input carries no usable stamp, or
/// omits a named file, the ledger gets no stamp and records why in
/// `source_subject_unavailable`; editors then report `unverifiable_subject`.
pub(crate) fn stamp_gap_decision_ledger_source_subject(
    report: &mut GapDecisionLedgerReport,
    root: &Path,
) -> Result<(), String> {
    let mut required = BTreeSet::new();
    for record in &report.records {
        required.extend(gap_source_subject::gap_record_subject_paths(
            root,
            &gap_record_json_value(record)?,
        ));
    }
    let input_root = report.input_root.as_deref().map_or(root, Path::new);
    match gap_source_subject::derive_source_subject(
        report.input_source_subject.as_ref(),
        input_root,
        root,
        &required,
    ) {
        Ok(mut subject) => {
            if report
                .input_root
                .as_deref()
                .is_none_or(|input_root| !Path::new(input_root).is_absolute())
                && subject.corpus.is_some()
            {
                // A relative producer label cannot recover the working
                // directory of captured aggregate inputs. Preserve existing
                // named-file legacy rebasing without blessing the corpus.
                subject.corpus = Some(serde_json::json!({
                    "unavailable": "input_source_subject_corpus_root_missing"
                }));
            }
            report.source_subject = Some(subject);
            report.source_subject_unavailable = None;
        }
        Err(reason) => {
            report.source_subject = None;
            report.source_subject_unavailable = Some(reason);
        }
    }
    if report.inputs.source_kind == "check_output"
        && let Some(origin) = report
            .check_output_provenance
            .as_mut()
            .and_then(Value::as_object_mut)
    {
        origin.insert(
            "source_subject_unavailable".to_string(),
            serde_json::json!(report.source_subject_unavailable),
        );
    }
    Ok(())
}

/// Every workspace file a ledger derived from this analysis output would
/// name, spelled relative to `root`. The `ripr check` JSON producer stamps
/// exactly these files so the ledger writer can copy their digests.
pub(crate) fn check_output_subject_paths(
    contents: &str,
    root: &Path,
) -> Result<BTreeSet<String>, String> {
    let records = check_output_gap_records(contents, &root.to_string_lossy())?;
    let mut paths = BTreeSet::new();
    for record in &records {
        paths.extend(gap_source_subject::gap_record_subject_paths(
            root,
            &gap_record_json_value(record)?,
        ));
    }
    Ok(paths)
}

/// The gap records a `ripr check` JSON document projects, with the preview
/// receipt and regeneration routes attached for `root`: the records
/// `ripr reports gap-ledger --check-output` would write for that document.
pub(crate) fn check_output_gap_records(
    contents: &str,
    root: &str,
) -> Result<Vec<GapRecord>, String> {
    let mut records = gap_records_from_check_output_json(contents)?;
    attach_check_output_preview_receipt_routes(&mut records, root);
    Ok(records)
}

fn gap_record_json_value(record: &GapRecord) -> Result<Value, String> {
    serde_json::to_value(record).map_err(|err| format!("serialize gap record JSON failed: {err}; this is a ripr bug, report it with the command you ran"))
}

/// Producer-supplied typed command specs parsed from one canonical item.
/// FIX (round-1 review): carries the regeneration collection beside
/// verify/receipt instead of discarding it.
#[derive(Debug, Default)]
struct ParsedCommandSpecCollections {
    verify: Vec<CommandSpec>,
    receipt: Vec<CommandSpec>,
    regeneration: Vec<CommandSpec>,
}

fn command_specs_from_value(value: Option<&Value>) -> Result<ParsedCommandSpecCollections, String> {
    let Some(command_specs) = value.and_then(|value| value.get("command_specs")) else {
        return Ok(ParsedCommandSpecCollections::default());
    };
    let object = command_specs
        .as_object()
        .ok_or_else(|| "command_specs must be an object; regenerate the input with the command that wrote it, then rerun".to_string())?;
    let parse = |field: &str, expected_role: CommandRole| -> Result<Vec<CommandSpec>, String> {
        let Some(value) = object.get(field) else {
            return Ok(Vec::new());
        };
        let values = match value {
            Value::Null => return Ok(Vec::new()),
            Value::Array(values) => values.clone(),
            Value::Object(_) => vec![value.clone()],
            _ => {
                return Err(format!(
                    "command_specs.{field} must be an object or array; regenerate the input with the command that wrote it, then rerun"
                ));
            }
        };
        values
            .into_iter()
            .map(|value| {
                let spec: CommandSpec = serde_json::from_value(value)
                    .map_err(|error| format!("command_specs.{field} is malformed: {error}; regenerate the input with the command that wrote it, then rerun"))?;
                spec.validate()
                    .map_err(|error| format!("command_specs.{field} is invalid: {error}; regenerate the input with the command that wrote it, then rerun"))?;
                if spec.role != expected_role {
                    return Err(format!(
                        "command_specs.{field} contains {} role, expected {}; regenerate the input with the command that wrote it, then rerun",
                        command_role_label(spec.role),
                        command_role_label(expected_role)
                    ));
                }
                Ok(spec)
            })
            .collect()
    };
    Ok(ParsedCommandSpecCollections {
        verify: parse("verify", CommandRole::Verify)?,
        receipt: parse("receipt", CommandRole::Receipt)?,
        regeneration: parse("regeneration", CommandRole::Regeneration)?,
    })
}

/// Parse a persisted ledger for a CLI consumer. The CLI resolves `--root .`
/// against its own working directory, so that directory is the selected root
/// typed recovery binds to (#3999).
pub(crate) fn parse_gap_records_json(contents: &str) -> Result<Vec<GapRecord>, String> {
    parse_gap_record_source_json(contents).map(|source| source.records)
}

/// Parse a persisted ledger for a consumer that owns its selected root
/// rather than inheriting the process working directory (#4287). The LSP
/// passes its workspace root, so a root-bound regeneration display keeps its
/// typed route when the editor starts the server elsewhere. `None` is the
/// legacy-only path for a caller without a trusted root: records keep their
/// displays and gain no recovered typed regeneration specs.
pub(crate) fn parse_gap_records_json_for_root(
    contents: &str,
    selected_root: Option<&Path>,
) -> Result<Vec<GapRecord>, String> {
    parse_gap_record_source_json_with_root(contents, selected_root).map(|source| source.records)
}

pub(crate) fn parse_gap_record_source_json(
    contents: &str,
) -> Result<ParsedGapRecordSource, String> {
    parse_gap_record_source_json_with_root(
        contents,
        Some(Path::new(crate::agent::command_specs::PORTABLE_ROOT)),
    )
}

/// Validate the stamped ledger envelope before reading any records from it.
/// Bare `records`/`gap_records` arrays and fixture-case envelopes are legacy
/// parser inputs, not ledgers, so they keep their compatibility path. Once a
/// document stamps `schema_version` or names itself `gap_decision_ledger`, a
/// reader must not silently apply the supported-version contract to bytes it
/// does not understand (#16512).
pub(crate) fn validate_stamped_gap_ledger_schema(value: &Value) -> Result<(), String> {
    let Some(object) = value.as_object() else {
        return Ok(());
    };
    let schema = object.get("schema_version");
    let names_ledger = object.get("kind").and_then(Value::as_str) == Some(REPORT_KIND);
    if schema.is_none() && !names_ledger {
        return Ok(());
    }
    if schema.and_then(Value::as_str) == Some(SCHEMA_VERSION) {
        return Ok(());
    }
    let found = match schema {
        None => "missing".to_string(),
        Some(Value::String(found)) => format!("`{found}`"),
        Some(found) => format!("not a string (found {})", json_type_name(found)),
    };
    Err(format!(
        "[unsupported_schema] the gap decision ledger schema_version is {found}, but this binary supports `{SCHEMA_VERSION}`; regenerate the ledger with a compatible ripr or read it with the ripr version that wrote it instead of treating it as `{SCHEMA_VERSION}` records"
    ))
}

fn json_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

fn parse_gap_record_source_json_with_root(
    contents: &str,
    selected_root: Option<&Path>,
) -> Result<ParsedGapRecordSource, String> {
    let value: Value = serde_json::from_str(contents).map_err(|err| {
        format!(
            "invalid JSON: {err}; regenerate the input with the command that wrote it, then rerun"
        )
    })?;
    validate_stamped_gap_ledger_schema(&value)?;
    let root = value
        .as_object()
        .and_then(|object| object.get("root"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let generated_at = value
        .as_object()
        .and_then(|object| object.get("generated_at"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let mut records = gap_records_from_value(&value)?;
    // FIX (round-1 review): every persisted-ledger parse path enriches
    // legacy string-only records with the typed regeneration specs, so the
    // LSP loaders (diagnostics/backend) see the typed form too. The
    // enrichment is idempotent: a record already carrying typed
    // regeneration specs is left untouched. A persisted ledger carries no
    // selected-root authority of its own (its `root` field is producer text,
    // not a consumer selection), so a display bound to a concrete root gains
    // a typed spec here only when that root is the consumer's selected root;
    // any other bound root stays legacy-string-only (#3999). Without a
    // trusted selected root nothing is recovered (#4287).
    if let Some(selected_root) = selected_root {
        for record in &mut records {
            recover_regeneration_command_specs(record, selected_root);
        }
    }
    Ok(ParsedGapRecordSource {
        root,
        generated_at,
        source_subject: value.get("source_subject").cloned(),
        records,
    })
}

fn parse_gap_decision_source(
    source_kind: GapDecisionLedgerSourceKind,
    contents: &str,
) -> Result<Vec<GapRecord>, String> {
    match source_kind {
        GapDecisionLedgerSourceKind::Records => parse_gap_records_json(contents),
        GapDecisionLedgerSourceKind::RepoExposure => gap_records_from_repo_exposure_json(contents),
        GapDecisionLedgerSourceKind::CheckOutput => gap_records_from_check_output_json(contents),
    }
}

/// A finding about code the change removed or moved. It never becomes a record,
/// whatever its language.
fn is_base_side_finding(finding: &Value) -> bool {
    matches!(
        finding.get("source_currentness").and_then(Value::as_str),
        Some("base_deleted" | "moved_or_renamed")
    )
}

/// Input size the `--check-output` route was asked to project (#5264): the
/// current-side `findings` when present, else the `finding_alignment.items` array.
/// Used only to disclose why zero records were derived from a valid document;
/// the projection itself stays owned by [`gap_records_from_check_output_json`].
fn input_findings_total_from_source_value(source_value: Option<&Value>) -> usize {
    let Some(value) = source_value else {
        return 0;
    };
    let findings = value
        .get("findings")
        .and_then(Value::as_array)
        .map(|findings| {
            findings
                .iter()
                .filter(|finding| finding.is_object() && !is_base_side_finding(finding))
                .count()
        });
    let alignment_items = value
        .pointer("/finding_alignment/items")
        .and_then(Value::as_array)
        .map(|items| items.len());
    match (findings, alignment_items) {
        (Some(findings), Some(items)) => findings.max(items),
        (Some(findings), None) => findings,
        (None, Some(items)) => items,
        (None, None) => 0,
    }
}

fn gap_records_from_check_output_json(contents: &str) -> Result<Vec<GapRecord>, String> {
    let mut value: Value = serde_json::from_str(contents).map_err(|err| {
        format!(
            "invalid JSON: {err}; regenerate the input with the command that wrote it, then rerun"
        )
    })?;
    // A `json-terse` file codes and indexes repeated text; read it as `json`.
    crate::output::json::restore_terse_document(&mut value)?;
    let items = value
        .get("finding_alignment")
        .and_then(|alignment| alignment.get("items"))
        .and_then(Value::as_array);
    let findings = value.get("findings").and_then(Value::as_array);
    if items.is_none() && findings.is_none() {
        return Err(
            "expected check output object with finding_alignment.items or findings array; regenerate the input with the command that wrote it, then rerun"
                .to_string(),
        );
    }
    // A non-object entry in the findings array is malformed input, not an
    // unprojectable finding (review round 1, #5264): JSON decoding alone
    // does not establish the expected record shape, and letting it through
    // would render a corrupt document as a healthy no_records ledger.
    if let Some(findings) = findings {
        for (index, finding) in findings.iter().enumerate() {
            if !finding.is_object() {
                return Err(format!(
                    "findings array entry {index} is not a JSON object; regenerate the input with the command that wrote it, then rerun"
                ));
            }
        }
    }

    let mut records = Vec::new();
    // Alignment items group findings that fresh renders only admit when
    // candidate-actionable (#3281); rendered payloads carry the per-finding
    // dispositions alongside, so an item's record is candidate-current only
    // when every raw finding it grouped is — conservative when the payload
    // predates the field (empty set ⇒ unknown ⇒ authorities off).
    let candidate_current_ids: std::collections::BTreeSet<String> = findings
        .map(|findings| {
            findings
                .iter()
                .filter(|finding| {
                    finding.get("source_currentness").and_then(Value::as_str)
                        == Some("candidate_current")
                })
                .filter_map(|finding| finding.get("id").and_then(Value::as_str))
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    if let Some(items) = items {
        for (index, item) in items.iter().enumerate() {
            let Some(mut record) = gap_record_from_finding_alignment_item(item, index) else {
                continue;
            };
            let raw_ids = item
                .get("raw_findings")
                .and_then(Value::as_array)
                .map(|raws| {
                    raws.iter()
                        .filter_map(|raw| raw.get("source_id").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let item_is_current =
                !raw_ids.is_empty() && raw_ids.iter().all(|id| candidate_current_ids.contains(*id));
            if item_is_current {
                record.source_currentness = Some("candidate_current".to_string());
            }
            if record.gap_id.is_empty() {
                return Err(format!(
                    "finding_alignment item {index} produced an empty gap_id"
                ));
            }
            records.push(record);
        }
    }
    if let Some(findings) = findings {
        for (index, finding) in findings.iter().enumerate() {
            // Candidate-actionable eligibility (#3281): established base-side
            // evidence never becomes a gap record. Missing fields (legacy
            // pinned reports) and the explicit unknown keep forming
            // bounded records; their authority projections stay off via
            // `projection_eligible`.
            if is_base_side_finding(finding) {
                continue;
            }
            let Some(mut record) = gap_record_from_python_repair_finding(finding, index)
                .or_else(|| gap_record_from_typescript_repair_finding(finding, index))
                .or_else(|| gap_record_from_typescript_not_delegatable_finding(finding, index))
                .or_else(|| gap_record_from_typescript_no_action_finding(finding, index))
                .or_else(|| gap_record_from_python_static_limit_finding(finding, index))
                .or_else(|| gap_record_from_python_no_action_finding(finding, index))
                .or_else(|| gap_record_from_python_no_repair_card_finding(finding, index))
                .or_else(|| gap_record_from_embedded_preview_projection(finding))
            else {
                continue;
            };
            record.source_currentness = finding
                .get("source_currentness")
                .and_then(Value::as_str)
                .map(str::to_string);
            record.finding_summary = finding_summary::from_preview_finding(finding);
            if finding.get("suppressed").and_then(Value::as_bool) == Some(true)
                && record.policy_state != "not_policy_targeted"
            {
                record.policy_state = "suppressed".to_string();
            }
            if record.gap_id.is_empty() {
                return Err(format!("finding {index} produced an empty gap_id"));
            }
            records.push(record);
        }
    }
    Ok(records)
}

fn gap_records_from_repo_exposure_json(contents: &str) -> Result<Vec<GapRecord>, String> {
    let value: Value = serde_json::from_str(contents).map_err(|err| {
        format!(
            "invalid JSON: {err}; regenerate the input with the command that wrote it, then rerun"
        )
    })?;
    let seams = value
        .get("seams")
        .and_then(Value::as_array)
        .ok_or_else(|| "expected repo exposure object with seams array; regenerate the input with the command that wrote it, then rerun".to_string())?;
    // #23777: a seam-file snapshot reads complete but holds one file's seams;
    // a ledger built from it, and any badge count read from that ledger,
    // would present one file as the repository.
    crate::output::repo_exposure::require_repo_scope(
        &value,
        "the ledger and any badge count read from it would present one file's gaps as the repository's",
    )?;
    let mut records = Vec::new();
    for (index, seam) in seams.iter().enumerate() {
        if let Some(canonical_item) = seam
            .get("evidence_record")
            .and_then(|evidence| evidence.get("canonical_item"))
        {
            command_specs_from_value(Some(canonical_item)).map_err(|error| {
                format!("seam {index} contains invalid typed command specs: {error}")
            })?;
        }
        let Some(mut record) = gap_record_from_repo_exposure_seam(seam) else {
            continue;
        };
        // Repo-exposure seams are classified from the current tree, so
        // their source is candidate-side by construction (#3281).
        record.source_currentness = Some("candidate_current".to_string());
        if record.gap_id.is_empty() {
            return Err(format!("seam {index} produced an empty gap_id"));
        }
        records.push(record);
    }
    Ok(records)
}

fn gap_record_from_repo_exposure_seam(seam: &Value) -> Option<GapRecord> {
    let evidence = seam.get("evidence_record")?;
    let canonical_item = evidence.get("canonical_item")?;
    let gap_state = string_at(canonical_item, &["gap_state"]).unwrap_or("unknown");
    let actionability = string_at(canonical_item, &["actionability"]).unwrap_or("unknown");
    let seam_kind = string_at(evidence, &["seam_kind"])
        .or_else(|| string_at(canonical_item, &["evidence_class"]))
        .unwrap_or("unknown");
    let repairability = repairability_from_evidence(gap_state, actionability);
    let repair_route =
        repair_route_from_evidence(evidence, canonical_item, seam_kind, repairability);
    let verify_command = string_at(canonical_item, &["verify_command"])
        .or_else(|| string_at(evidence, &["recommendation", "verify_command"]))
        .filter(|command| command_display_is_nonblank(command));
    let verification_commands = verify_command
        .map(|command| vec![command.to_string()])
        .unwrap_or_default();
    let static_limits = array_values_at(canonical_item, &["static_limits"])
        .or_else(|| array_values_at(evidence, &["static_limits"]))
        .unwrap_or_default();
    let static_limit_kind = string_at(canonical_item, &["static_limit_kind"])
        .or_else(|| string_at(evidence, &["static_limit_kind"]))
        .or_else(|| {
            static_limits.iter().find_map(|limit| {
                string_at(limit, &["static_limit_kind"]).or_else(|| string_at(limit, &["kind"]))
            })
        })
        .map(ToString::to_string);
    let static_limit_detail = string_at(canonical_item, &["static_limit_detail"])
        .or_else(|| string_at(evidence, &["static_limit_detail"]))
        .or_else(|| {
            static_limits.iter().find_map(|limit| {
                string_at(limit, &["detail"])
                    .or_else(|| string_at(limit, &["reason"]))
                    .or_else(|| string_at(limit, &["message"]))
            })
        })
        .map(ToString::to_string);
    let command_specs = match command_specs_from_value(Some(canonical_item)) {
        // FIX (round-1 review): producer-supplied regeneration specs are
        // preserved beside verify/receipt instead of being discarded.
        Ok(parsed)
            if !parsed.verify.is_empty()
                || !parsed.receipt.is_empty()
                || !parsed.regeneration.is_empty() =>
        {
            Some(GapRecordCommandSpecs {
                verify: parsed.verify,
                receipt: parsed.receipt,
                regeneration: parsed.regeneration,
            })
        }
        Ok(_) => None,
        Err(_) => return None,
    };
    let seam_id = string_at(evidence, &["seam_id"])
        .or_else(|| string_at(seam, &["seam_id"]))
        .unwrap_or("unknown-seam");
    let canonical_gap_id = string_at(evidence, &["canonical_gap_id"])
        .or_else(|| string_at(canonical_item, &["canonical_gap_id"]))
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("gap:rust:{seam_id}"));
    let gap_id = format!("gap:repo:{canonical_gap_id}");
    // #16329: the Rust packet's `receipt_command` writes the agent workflow
    // document, which `ripr receipt check --ledger` refuses (no `kind`). The
    // ledger instead prints the canonical writer, keyed by this record's
    // `canonical_gap_id` (the key the ledger cross-reference matches), and
    // replaces the typed spec of the legacy writer with the canonical one so
    // the string and typed routes name the same command.
    let receipt_route = (repairability == "repairable")
        .then_some(verify_command)
        .flatten()
        .map(|verify| {
            let display = receipt_write_command(&canonical_gap_id, verify, None);
            let expected_write = crate::app::receipt::receipt_default_path(&canonical_gap_id)
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let spec = crate::agent::command_specs::receipt_write_command_spec(
                &canonical_gap_id,
                verify,
                expected_write,
                display.clone(),
            );
            (display, spec)
        });
    let receipt_command = receipt_route.as_ref().map(|(display, _)| display.clone());
    // A typed route that fails validation (for example a display past the
    // command-spec length cap) would make the written ledger unreadable, so
    // the row keeps only the printed string route.
    let receipt_spec = receipt_route
        .map(|(_, spec)| spec)
        .filter(|spec| spec.validate().is_ok());
    let command_specs = command_specs.and_then(|mut specs| {
        specs.receipt = receipt_spec.into_iter().collect();
        (!specs.verify.is_empty() || !specs.regeneration.is_empty()).then_some(specs)
    });
    let file = string_at(evidence, &["location", "file"])
        .or_else(|| string_at(seam, &["file"]))
        .map(ToString::to_string);
    let line = u64_at(evidence, &["location", "line"]).or_else(|| u64_at(seam, &["line"]));
    let owner = string_at(evidence, &["owner"]).map(ToString::to_string);
    let anchor = GapAnchor {
        file,
        line,
        owner,
        dedupe_fingerprint: Some(canonical_gap_id.clone()),
        changed_expression: None,
    };
    let projection_eligibility = projection_eligibility_from_repo_evidence(
        repairability,
        repair_route.is_some(),
        command_displays_are_complete(&verification_commands),
        anchor.file.is_some() && anchor.line.is_some(),
        gap_state,
    );

    Some(GapRecord {
        source_currentness: None,
        gap_id,
        canonical_gap_id,
        seam_id: Some(seam_id.to_string()),
        kind: gap_kind_from_evidence(gap_state, seam_kind).to_string(),
        language: "rust".to_string(),
        language_status: "stable".to_string(),
        scope: "repo_scoped".to_string(),
        evidence_class: seam_kind.to_string(),
        gap_state: gap_state.to_string(),
        policy_state: if gap_state == "actionable" {
            "new".to_string()
        } else {
            "not_policy_targeted".to_string()
        },
        repairability: repairability.to_string(),
        repair_route,
        static_limit_kind,
        static_limit_detail,
        static_limits,
        anchor: Some(anchor),
        evidence_ids: evidence_ids_from_repo_evidence(evidence, seam_id),
        projection_eligibility,
        verification_commands,
        command_specs,
        receipt_command,
        regeneration_commands: Vec::new(),
        receipt: None,
        safe_gate_predicate: None,
        authority_boundary: "gate_decision_artifact_only".to_string(),
        typescript_package_root: None,
        verify_cwd: None,
        project_verify: None,
        finding_summary: None,
    })
}

fn array_values_at(value: &Value, path: &[&str]) -> Option<Vec<Value>> {
    let mut cursor = value;
    for segment in path {
        cursor = cursor.get(*segment)?;
    }
    cursor.as_array().map(|values| values.to_vec())
}

fn string_at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut cursor = value;
    for segment in path {
        cursor = cursor.get(*segment)?;
    }
    cursor.as_str()
}

fn non_empty(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

fn string_array_at(value: &Value, path: &[&str]) -> Vec<String> {
    let mut cursor = value;
    for segment in path {
        let Some(next) = cursor.get(*segment) else {
            return Vec::new();
        };
        cursor = next;
    }
    cursor
        .as_array()
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn u64_at(value: &Value, path: &[&str]) -> Option<u64> {
    let mut cursor = value;
    for segment in path {
        cursor = cursor.get(*segment)?;
    }
    cursor.as_u64()
}

fn repairability_from_evidence(gap_state: &str, actionability: &str) -> &'static str {
    match gap_state {
        "actionable"
            if matches!(
                actionability,
                "add_focused_test"
                    | "upgrade_assertion"
                    | "extend_related_test"
                    | "add_output_observer"
            ) =>
        {
            "repairable"
        }
        "already_observed" | "internal_only" | "no_related_test" | "heuristic_only" => "no_action",
        "static_limitation" => "analyzer_limitation",
        _ => "unknown",
    }
}

pub(crate) fn gap_kind_from_evidence(gap_state: &str, seam_kind: &str) -> &'static str {
    match gap_state {
        "already_observed" => "NoActionAlreadyObserved",
        "internal_only" => "NoActionInternal",
        "no_related_test" => "NoActionNoRelatedTest",
        "heuristic_only" => "NoActionHeuristicOnly",
        "static_limitation" => "StaticLimitation",
        "actionable" => match seam_kind {
            "presentation_text" => "MissingOutputContract",
            "predicate_boundary" | "match_arm" => "MissingBoundaryAssertion",
            "error_variant" | "exception_path" => "MissingErrorDiscriminator",
            "field_construction" | "field" | "dict_field" | "return_value" => {
                "MissingValueAssertion"
            }
            "call_presence" | "side_effect" | "output_log" => "MissingSideEffectObserver",
            _ => "Unknown",
        },
        _ => "Unknown",
    }
}

/// Whether a ledger record's language is one of the preview source adapters
/// whose rows quote the changed source.
pub(crate) fn is_preview_source_language(language: &str) -> bool {
    matches!(language, "python" | "typescript" | "javascript")
}

/// The probe's changed line, without its indentation.
fn changed_expression(finding: &Value) -> Option<String> {
    string_at(finding, &["probe", "after"])
        .or_else(|| string_at(finding, &["probe", "expression"]))
        .map(str::trim)
        .filter(|expression| !expression.is_empty())
        .map(ToString::to_string)
}

fn gap_record_from_python_repair_finding(finding: &Value, index: usize) -> Option<GapRecord> {
    let card = finding.get("python_repair_card")?;
    if string_at(card, &["language"]) != Some("python") {
        return None;
    }

    let canonical_gap_id = string_at(card, &["canonical_gap_id"])
        .or_else(|| string_at(finding, &["canonical_gap_id"]))
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("gap:python:check-output:item_{index}"));
    let behavior_kind = string_at(finding, &["canonical_gap", "behavior_kind"])
        .or_else(|| string_at(finding, &["probe", "family"]))
        .unwrap_or("unknown");
    let source_file = string_at(finding, &["probe", "file"])
        .or_else(|| string_at(finding, &["canonical_gap", "file"]))
        .map(ToString::to_string);
    let source_line = u64_at(finding, &["probe", "line"]);
    let changed_owner = string_at(card, &["changed_owner"])
        .or_else(|| string_at(finding, &["canonical_gap", "owner"]))
        .map(ToString::to_string);
    let suggested_test_file =
        string_at(card, &["suggested_location", "test_file"]).map(ToString::to_string);
    let suggested_test_name =
        string_at(card, &["suggested_location", "test_name"]).map(ToString::to_string);
    let related_test_line = python_selected_related_test_line(finding, card);
    let verify_command = string_at(card, &["verify", "command"])
        .filter(|command| command_display_is_nonblank(command))
        .map(ToString::to_string);
    let verify_cwd = string_at(card, &["verify", "cwd"]).map(ToString::to_string);
    let repair_action = string_at(card, &["repair_action"]).unwrap_or("add_or_strengthen_test");
    let repairability = if suggested_test_file.is_some() && verify_command.is_some() {
        "repairable"
    } else {
        "unknown"
    };
    let anchor = GapAnchor {
        file: source_file,
        line: source_line,
        owner: changed_owner,
        dedupe_fingerprint: Some(canonical_gap_id.clone()),
        changed_expression: changed_expression(finding),
    };
    let repair_route = if repairability == "repairable" {
        Some(GapRepairRoute {
            route_kind: python_route_kind(behavior_kind, repair_action).to_string(),
            target_file: suggested_test_file,
            target_line: related_test_line,
            related_test: suggested_test_name,
            assertion_shape: string_at(card, &["suggested_assertion"])
                .or_else(|| string_at(card, &["missing_discriminator"]))
                .map(ToString::to_string),
            missing_discriminator: string_at(card, &["missing_discriminator"])
                .map(ToString::to_string),
            changed_behavior: string_at(card, &["changed_behavior"]).map(ToString::to_string),
            inspection_command: string_at(card, &["inspection_command"]).map(ToString::to_string),
            proposed_target: None,
            stop_conditions: string_array_at(card, &["stop_conditions"]),
        })
    } else {
        None
    };
    let verification_commands = verify_command.into_iter().collect::<Vec<_>>();
    let mut projection_eligibility = projection_eligibility_from_pr_evidence(
        repairability,
        repair_route.is_some(),
        command_displays_are_complete(&verification_commands),
        anchor.file.is_some() && anchor.line.is_some(),
        "actionable",
    );
    let (agent_packet_eligible, agent_packet_reason) = python_agent_packet_eligibility(
        repairability,
        repair_route.is_some(),
        command_displays_are_complete(&verification_commands),
        anchor.file.is_some() && anchor.line.is_some(),
        "actionable",
        python_card_oracle_alignment(finding, card),
        string_at(finding, &["alignment_reason"]),
        python_card_unread_owner_result_field(finding, card),
        python_card_len_only_append_effect(finding, card),
        python_card_adds_new_test(finding, card),
    );
    insert_projection(
        &mut projection_eligibility,
        "agent_packet",
        agent_packet_eligible,
        agent_packet_reason,
    );
    let receipt_command = (repairability == "repairable")
        .then(|| string_at(card, &["receipt", "command"]))
        .flatten()
        .filter(|command| command_display_is_nonblank(command))
        .map(ToString::to_string);
    let mut evidence_ids = Vec::new();
    if let Some(id) = string_at(finding, &["id"]) {
        evidence_ids.push(id.to_string());
    }
    if !evidence_ids.iter().any(|id| id == &canonical_gap_id) {
        evidence_ids.push(canonical_gap_id.clone());
    }

    let mut record = GapRecord {
        source_currentness: None,
        gap_id: format!("gap:pr:{canonical_gap_id}"),
        canonical_gap_id,
        seam_id: None,
        kind: gap_kind_from_evidence("actionable", behavior_kind).to_string(),
        language: "python".to_string(),
        language_status: string_at(card, &["language_status"])
            .unwrap_or("preview")
            .to_string(),
        scope: "pr_local".to_string(),
        evidence_class: behavior_kind.to_string(),
        gap_state: "actionable".to_string(),
        policy_state: "new".to_string(),
        repairability: repairability.to_string(),
        repair_route,
        static_limit_kind: Some(PYTHON_PREVIEW_STATIC_LIMIT_KIND.to_string()),
        static_limit_detail: Some("Python repair cards are preview advisory evidence.".to_string()),
        static_limits: string_array_at(card, &["limits"])
            .into_iter()
            .map(|limit| {
                serde_json::json!({
                    "kind": "python_preview_limit",
                    "detail": limit,
                })
            })
            .collect(),
        anchor: Some(anchor),
        evidence_ids,
        projection_eligibility,
        verification_commands,
        command_specs: None,
        receipt_command,
        regeneration_commands: Vec::new(),
        receipt: None,
        safe_gate_predicate: None,
        authority_boundary: string_at(card, &["authority_boundary"])
            .unwrap_or("preview_advisory_only")
            .to_string(),
        typescript_package_root: None,
        verify_cwd,
        project_verify: card
            .pointer("/verify/project")
            .and_then(|value| serde_json::from_value(value.clone()).ok()),
        finding_summary: None,
    };
    record.project_verify =
        crate::output::python_repair_card::ProjectPytestRoute::from_record(&record);
    Some(record)
}

/// Whether the finding carries the analyzer's unread-owner-result-field fact
/// for the card's own selected test and `self.<field>` discriminator.
fn python_card_unread_owner_result_field(finding: &Value, card: &Value) -> bool {
    let (Some(test_name), Some(missing_discriminator)) = (
        string_at(card, &["suggested_location", "test_name"]),
        string_at(card, &["missing_discriminator"]),
    ) else {
        return false;
    };
    crate::domain::python_unread_owner_result_field(
        string_array_at(finding, &["evidence"])
            .iter()
            .map(String::as_str),
        test_name,
        missing_discriminator,
    )
    .is_some()
}

/// Why a repair that adds a new test for a changed `raise` may start (#22006).
pub(crate) const PYTHON_NEW_ERROR_TEST: &str = "python_new_error_test_beside_related_test";

/// Why a repair that adds the first test of a new function may start (#21206).
pub(crate) const PYTHON_NEW_FUNCTION_TEST: &str = "python_first_test_of_new_function";

/// Why the card may add a new test: for a changed `raise`, beside the related
/// test the producer named for it (#22006), or for a function the change adds
/// and no test calls, beside a test of its module (#21206). On Windows the
/// command for a nested project stays at the root, where the project may not
/// import, so none starts.
fn python_card_adds_new_test(finding: &Value, card: &Value) -> Option<&'static str> {
    let new_function = string_array_at(finding, &["evidence"])
        .iter()
        .any(|line| line.starts_with(crate::domain::PYTHON_NEW_FUNCTION));
    let (family, reason) = if new_function {
        ("return_value", PYTHON_NEW_FUNCTION_TEST)
    } else {
        ("error_path", PYTHON_NEW_ERROR_TEST)
    };
    let adds = string_at(card, &["repair_action"]) == Some("add_new_test")
        && !string_array_at(finding, &["evidence"])
            .iter()
            .any(|line| line.starts_with(crate::domain::WINDOWS_PYTEST_PROJECT_CWD))
        && string_at(finding, &["probe", "family"]) == Some(family)
        && string_at(card, &["suggested_location", "test_name"]).is_some_and(|name| {
            string_array_at(finding, &["evidence"])
                .iter()
                .filter_map(|line| line.strip_prefix(crate::domain::PYTHON_NEW_TEST_BESIDE))
                .eq([name])
        });
    adds.then_some(reason)
}

/// The alignment a repair may rest on. A card that adds a new test and may not
/// start has none: no other reason fits a test that does not exist yet.
fn python_card_oracle_alignment<'a>(finding: &'a Value, card: &Value) -> Option<&'a str> {
    let refused = string_at(card, &["repair_action"]) == Some("add_new_test")
        && python_card_adds_new_test(finding, card).is_none();
    (!refused)
        .then(|| string_at(finding, &["oracle_alignment"]))
        .flatten()
}

/// Whether the card's selected test observes the mutated container only
/// through `len(...)` while the changed effect appends to that container:
/// the producer selected the exact test (a direct syntactic call), named
/// the appended-contents discriminator, and the observed sink is a pure
/// length aggregate. Every other orthogonal finding stays denied.
fn python_card_len_only_append_effect(finding: &Value, card: &Value) -> bool {
    let (Some(test_name), Some(missing_discriminator)) = (
        string_at(card, &["suggested_location", "test_name"]),
        string_at(card, &["missing_discriminator"]),
    ) else {
        return false;
    };
    let Some(container) = python_append_contents_container(missing_discriminator) else {
        return false;
    };
    let append_receiver =
        string_at(finding, &["probe", "expression"]).and_then(python_append_receiver);
    let len_argument = string_at(finding, &["observed_sink"]).and_then(python_len_argument);
    append_receiver == Some(container)
        && len_argument == Some(container)
        && string_at(finding, &["probe", "family"]) == Some("side_effect")
        && string_array_at(finding, &["evidence"])
            .iter()
            .any(|line| line == &format!("related_test_relation: syntactic_call ({test_name})"))
}

/// The container named by a `<container> contents == [<expected value>]`
/// discriminator, when the whole shape is that placeholder form.
fn python_append_contents_container(missing_discriminator: &str) -> Option<&str> {
    let (container, expected) = missing_discriminator.trim().split_once(" contents == [")?;
    (expected == "<expected value>]"
        && !container.is_empty()
        && container
            .chars()
            .next()
            .is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && container
            .chars()
            .all(|ch| ch == '_' || ch.is_ascii_alphanumeric()))
    .then_some(container)
}

/// The final receiver segment of a `<receiver>.append(` call in `expression`
/// (`self.buf.append(` reads `buf`). A `.push(` call reads nothing: it is
/// not a Python list append.
fn python_append_receiver(expression: &str) -> Option<&str> {
    let idx = expression.find(".append(")?;
    let receiver = expression[..idx]
        .rsplit(|ch: char| !(ch == '_' || ch.is_ascii_alphanumeric()))
        .next()?;
    (!receiver.is_empty()
        && receiver
            .chars()
            .next()
            .is_some_and(|first| first == '_' || first.is_ascii_alphabetic()))
    .then_some(receiver)
}

/// The final segment of the argument of the first `len(...)` call in
/// `observed_sink` (`len(self.buf)` reads `buf`), when the argument is a
/// plain dotted name.
fn python_len_argument(observed_sink: &str) -> Option<&str> {
    let mut search_from = 0usize;
    while let Some(relative_idx) = observed_sink[search_from..].find("len(") {
        let idx = search_from + relative_idx;
        let boundary_ok = idx == 0
            || !observed_sink[..idx]
                .chars()
                .next_back()
                .is_some_and(|ch| ch == '_' || ch.is_ascii_alphanumeric());
        // A len() call inside a subscript, as in buf[len(buf) - 1], indexes
        // into the contents; it is not a length only observation.
        let bracket_depth = observed_sink[..idx]
            .chars()
            .fold(0i32, |depth, ch| match ch {
                '[' => depth + 1,
                ']' => depth - 1,
                _ => depth,
            });
        if boundary_ok && bracket_depth > 0 {
            return None;
        }
        if boundary_ok {
            let args_start = idx + "len(".len();
            let mut depth = 1usize;
            let mut end = None;
            for (offset, ch) in observed_sink[args_start..].char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(args_start + offset);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let argument = observed_sink[args_start..end?].trim();
            if argument.is_empty()
                || !argument
                    .chars()
                    .all(|ch| ch == '_' || ch == '.' || ch.is_ascii_alphanumeric())
            {
                return None;
            }
            let segment = argument.rsplit('.').next()?;
            return (!segment.is_empty()
                && segment
                    .chars()
                    .next()
                    .is_some_and(|first| first == '_' || first.is_ascii_alphabetic()))
            .then_some(segment);
        }
        search_from = idx + "len(".len();
    }
    None
}

#[allow(
    clippy::too_many_arguments,
    reason = "each input is an independent fail-closed eligibility condition"
)]
fn python_agent_packet_eligibility(
    repairability: &str,
    has_repair_route: bool,
    has_verify_command: bool,
    has_local_anchor: bool,
    gap_state: &str,
    oracle_alignment: Option<&str>,
    alignment_reason: Option<&str>,
    unread_owner_result_field: bool,
    len_only_append_effect: bool,
    new_test: Option<&'static str>,
) -> (bool, &'static str) {
    let ordinary_requirements = repairability == "repairable"
        && has_repair_route
        && has_verify_command
        && has_local_anchor
        && gap_state == "actionable";
    if !ordinary_requirements {
        return (
            false,
            "python_not_repairable_or_missing_route_verify_anchor",
        );
    }
    match (oracle_alignment, alignment_reason) {
        // The repair adds a test instead of editing a related one, so what the
        // related tests check does not matter: the producer established that
        // none checks an exception and that the named check fails on the code
        // before the edit (#22006).
        (_, Some("no_family_relevant_assertion")) if new_test == Some(PYTHON_NEW_ERROR_TEST) => {
            (true, PYTHON_NEW_ERROR_TEST)
        }
        // No test calls the function, so none has a check to align (#21206).
        (Some("unknown"), Some("no_strong_oracle"))
            if new_test == Some(PYTHON_NEW_FUNCTION_TEST) =>
        {
            (true, PYTHON_NEW_FUNCTION_TEST)
        }
        // A related row with no family-relevant assertion, or one that now
        // shows a different assertion than the strength-only pick
        // (RIPR-SPEC-0224, #5572), is not an established bounded repair route: the
        // suggested test may exercise another behavior or owner.
        (_, Some("no_family_relevant_assertion" | "other_behavior_assertion_passed_over")) => {
            (false, "python_family_selection_not_delegatable")
        }
        (Some("direct"), Some("strong_oracle_observes_owner_name")) => {
            (true, "python_direct_owner_oracle")
        }
        (Some("direct"), Some("strong_oracle_observes_owner_method_on_bound_receiver")) => {
            (true, "python_direct_bound_receiver_oracle")
        }
        (Some("unknown"), Some("no_strong_oracle")) => {
            (true, "python_no_strong_oracle_with_bounded_repair_route")
        }
        // The strong oracle observes another attribute of the instance the
        // owner returned, and the analyzer established that the one related
        // test binds that instance once and never reads the changed field.
        // Every other orthogonal finding stays denied.
        (Some("orthogonal"), Some("strong_oracle_observes_different_sink"))
            if unread_owner_result_field =>
        {
            (
                true,
                "python_unread_owner_result_field_with_bounded_repair_route",
            )
        }
        // The selected test reaches the owner directly and observes the
        // mutated container only through its length, while the card names
        // the appended contents as the missing check: strengthening that
        // one test to assert the contents is a bounded route.
        (Some("orthogonal"), Some("strong_oracle_observes_different_sink"))
            if len_only_append_effect =>
        {
            (
                true,
                "python_len_only_append_effect_with_bounded_repair_route",
            )
        }
        _ => (false, "python_oracle_alignment_pair_not_delegatable"),
    }
}

/// Reconstruct an actionable TypeScript-family preview gap record from a
/// check-output repair packet. The packet is already the shared-contract
/// projection; this reader preserves its producer language and fails closed
/// when packet and finding identity disagree rather than re-deciding readiness.
fn gap_record_from_typescript_repair_finding(finding: &Value, index: usize) -> Option<GapRecord> {
    let packet = finding.get("typescript_repair_packet")?;
    if string_at(packet, &["source"]) != Some("typescript_preview_projection") {
        return None;
    }
    let language = string_at(packet, &["language"])?;
    if !matches!(language, "typescript" | "javascript") {
        return None;
    }
    if let Some(finding_language) = string_at(finding, &["language"])
        && finding_language != language
    {
        return None;
    }

    let canonical_gap_id = string_at(packet, &["canonical_gap_id"])
        .or_else(|| string_at(finding, &["canonical_gap_id"]))
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("gap:typescript:check-output:item_{index}"));
    let behavior_kind = string_at(finding, &["canonical_gap", "behavior_kind"])
        .or_else(|| string_at(finding, &["probe", "family"]))
        .or_else(|| string_at(packet, &["repair_kind"]))
        .unwrap_or("unknown");
    let repair_kind = string_at(packet, &["repair_kind"]).unwrap_or("AddValueAssertion");
    let source_file = string_at(packet, &["file"])
        .or_else(|| string_at(finding, &["probe", "file"]))
        .or_else(|| string_at(finding, &["canonical_gap", "file"]))
        .map(ToString::to_string);
    let source_line = u64_at(packet, &["line"]).or_else(|| u64_at(finding, &["probe", "line"]));
    let changed_owner = string_at(packet, &["owner"])
        .or_else(|| string_at(finding, &["canonical_gap", "owner"]))
        .map(ToString::to_string);
    let allowed_edit_surface = string_array_at(packet, &["allowed_edit_surface"]);
    let target_file = allowed_edit_surface
        .first()
        .and_then(|file| non_empty(file))
        .map(ToString::to_string)
        .or_else(|| {
            string_at(packet, &["target_test"])
                .and_then(|target| {
                    target
                        .split_once("::")
                        .map(|(file, _)| file)
                        .or(Some(target))
                })
                .and_then(non_empty)
                .map(ToString::to_string)
        });
    let target_test = string_at(packet, &["target_test"]).map(ToString::to_string);
    let target_line = first_related_test_line(finding);
    let verify_command = string_at(packet, &["verify_command"])
        .filter(|command| command_display_is_nonblank(command))
        .map(ToString::to_string);
    let repairability = if target_file.is_some() && verify_command.is_some() {
        "repairable"
    } else {
        "unknown"
    };
    let anchor = GapAnchor {
        file: source_file,
        line: source_line,
        owner: changed_owner,
        dedupe_fingerprint: Some(canonical_gap_id.clone()),
        changed_expression: changed_expression(finding),
    };
    let missing_discriminator = string_at(packet, &["missing_discriminator"])
        .or_else(|| first_missing_discriminator_value(finding))
        .map(ToString::to_string);
    let repair_route = if repairability == "repairable" {
        Some(GapRepairRoute {
            route_kind: typescript_route_kind(repair_kind, behavior_kind).to_string(),
            target_file,
            target_line,
            related_test: target_test,
            assertion_shape: string_at(packet, &["assertion_shape"]).map(ToString::to_string),
            missing_discriminator,
            changed_behavior: string_at(finding, &["typescript_preview_card", "changed_behavior"])
                .map(ToString::to_string),
            inspection_command: string_at(packet, &["inspection_command"]).map(ToString::to_string),
            proposed_target: None,
            stop_conditions: vec![
                "Stop if the TypeScript preview packet loses repair_packet_ready=true.".to_string(),
                "Stop if the verification command cannot run from this workspace.".to_string(),
                "Stop if the repair appears to require a production-code edit.".to_string(),
            ],
        })
    } else {
        None
    };
    let verification_commands = verify_command.into_iter().collect::<Vec<_>>();
    let projection_eligibility = projection_eligibility_from_pr_evidence(
        repairability,
        repair_route.is_some(),
        command_displays_are_complete(&verification_commands),
        anchor.file.is_some() && anchor.line.is_some(),
        "actionable",
    );
    let mut evidence_ids = Vec::new();
    if let Some(id) = string_at(finding, &["id"]) {
        evidence_ids.push(id.to_string());
    }
    if let Some(id) = string_at(packet, &["gap_id"])
        && !evidence_ids.iter().any(|existing| existing == id)
    {
        evidence_ids.push(id.to_string());
    }
    if !evidence_ids.iter().any(|id| id == &canonical_gap_id) {
        evidence_ids.push(canonical_gap_id.clone());
    }

    Some(GapRecord {
        source_currentness: None,
        gap_id: format!("gap:pr:{canonical_gap_id}"),
        canonical_gap_id,
        seam_id: None,
        kind: typescript_gap_kind(repair_kind, behavior_kind).to_string(),
        language: language.to_string(),
        language_status: string_at(packet, &["language_status"])
            .unwrap_or("preview")
            .to_string(),
        scope: "pr_local".to_string(),
        evidence_class: typescript_evidence_class(repair_kind, behavior_kind).to_string(),
        gap_state: "actionable".to_string(),
        policy_state: "new".to_string(),
        repairability: repairability.to_string(),
        repair_route,
        static_limit_kind: Some(TYPESCRIPT_PREVIEW_STATIC_LIMIT_KIND.to_string()),
        static_limit_detail: Some(
            "TypeScript repair packets are preview advisory evidence.".to_string(),
        ),
        static_limits: string_array_at(packet, &["must_not_change"])
            .into_iter()
            .map(|limit| {
                serde_json::json!({
                    "kind": "typescript_preview_limit",
                    "detail": limit,
                })
            })
            .collect(),
        anchor: Some(anchor),
        evidence_ids,
        projection_eligibility,
        verification_commands,
        command_specs: None,
        receipt_command: (repairability == "repairable")
            .then(|| string_at(packet, &["receipt_command"]))
            .flatten()
            .filter(|command| command_display_is_nonblank(command))
            .map(ToString::to_string),
        regeneration_commands: Vec::new(),
        receipt: None,
        safe_gate_predicate: None,
        authority_boundary: string_at(packet, &["authority_boundary"])
            .unwrap_or("preview_advisory_only")
            .to_string(),
        typescript_package_root: crate::output::markdown::typescript_package_root_from_gap_record(
            finding,
        ),
        verify_cwd: string_at(packet, &["verify_cwd"])
            .filter(|cwd| !cwd.trim().is_empty())
            .map(ToString::to_string),
        project_verify: None,
        finding_summary: None,
    })
}

/// A TypeScript preview finding whose repair packet the shared validator kept
/// closed (#4224). `check` emits `typescript_repair_packet` only for a ready
/// packet, so without this record the ledger stayed empty, reported
/// `blocked`, and first-pr looped on "refresh the evidence".
///
/// Readiness and the reason are read from `preview_actionability`, which is
/// the JSON projection of `preview_actionability_for` (the only flip
/// authority). This path never promotes: it requires
/// `repair_packet_ready == false`, emits no repair route, verify command or
/// receipt, and is shaped like the Python static-limit record so every
/// authority projection (agent packet, PR comment, gate, badge) stays off.
fn gap_record_from_typescript_not_delegatable_finding(
    finding: &Value,
    index: usize,
) -> Option<GapRecord> {
    let language = string_at(finding, &["language"])?;
    if !matches!(language, "typescript" | "javascript")
        || finding.get("typescript_repair_packet").is_some()
    {
        return None;
    }
    let actionability = finding.get("preview_actionability")?;
    if actionability
        .get("repair_packet_ready")
        .and_then(Value::as_bool)
        != Some(false)
    {
        return None;
    }
    // A weak or explicitly unknown preview finding with a closed packet and
    // a producer reason is an advisory limitation, not missing input. Exposed
    // and no-path findings must not be reframed as analyzer limitations.
    if !matches!(
        string_at(finding, &["classification"]),
        Some("weakly_exposed" | "static_unknown" | "infection_unknown")
    ) || string_at(actionability, &["gap_state"]) == Some("already_observed")
    {
        return None;
    }
    let reason = string_at(actionability, &["why_not_actionable"]).and_then(non_empty)?;
    let category =
        string_at(actionability, &["actionability_category"]).unwrap_or("incomplete_repair_packet");
    let behavior_kind = string_at(finding, &["typescript_preview_card", "probe_family"])
        .or_else(|| string_at(finding, &["probe", "family"]))
        .unwrap_or("typescript_preview");
    let source_file = string_at(finding, &["probe", "file"]).map(ToString::to_string);
    let source_line = u64_at(finding, &["probe", "line"]);
    let changed_owner = string_at(finding, &["typescript_preview_card", "owner"])
        .or_else(|| string_at(finding, &["probe", "owner"]))
        .map(ToString::to_string);
    let static_limit_kind = TYPESCRIPT_PACKET_NOT_DELEGATABLE_STATIC_LIMIT_KIND;
    let canonical_gap_id = string_at(finding, &["canonical_gap_id"])
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            let file = source_file
                .as_deref()
                .map(|file| file.replace('\\', "/"))
                .filter(|file| !file.trim().is_empty())
                .unwrap_or_else(|| format!("check-output-item-{index}"));
            let owner = changed_owner
                .as_deref()
                .and_then(non_empty)
                .map(python_static_limit_gap_component)
                .unwrap_or_else(|| "module".to_string());
            format!(
                "gap:{language}:{file}:{owner}:not_delegatable:{}",
                python_static_limit_gap_component(behavior_kind)
            )
        });
    let mut static_limits = vec![serde_json::json!({
        "kind": category,
        "detail": reason,
    })];
    let discriminator = string_at(
        finding,
        &["typescript_preview_card", "missing_discriminator"],
    )
    .or_else(|| first_missing_discriminator_value(finding))
    .and_then(non_empty);
    let shape = string_at(
        finding,
        &["typescript_preview_card", "suggested_assertion_shape"],
    )
    .and_then(non_empty)
    .map(ToString::to_string)
    .or_else(|| discriminator.map(|d| format!("an exact assertion for `{d}`")));
    if let Some(shape) = shape {
        static_limits.push(serde_json::json!({
            "kind": "not_delegatable_target_shape",
            "detail": shape,
        }));
    }
    let has_local_anchor = source_file.is_some() && source_line.is_some();
    let anchor = GapAnchor {
        file: source_file,
        line: source_line,
        owner: changed_owner,
        dedupe_fingerprint: Some(canonical_gap_id.clone()),
        changed_expression: None,
    };
    let mut evidence_ids = Vec::new();
    if let Some(id) = string_at(finding, &["id"]) {
        evidence_ids.push(id.to_string());
    }
    if !evidence_ids.iter().any(|id| id == &canonical_gap_id) {
        evidence_ids.push(canonical_gap_id.clone());
    }

    Some(GapRecord {
        source_currentness: None,
        gap_id: format!("gap:pr:{canonical_gap_id}"),
        canonical_gap_id,
        seam_id: None,
        kind: "StaticLimitation".to_string(),
        language: language.to_string(),
        language_status: string_at(finding, &["language_status"])
            .unwrap_or("preview")
            .to_string(),
        scope: "pr_local".to_string(),
        evidence_class: category.to_string(),
        gap_state: "static_limitation".to_string(),
        policy_state: "not_policy_targeted".to_string(),
        repairability: "analyzer_limitation".to_string(),
        repair_route: None,
        static_limit_kind: Some(static_limit_kind.to_string()),
        static_limit_detail: Some(reason.to_string()),
        static_limits,
        anchor: Some(anchor),
        evidence_ids,
        projection_eligibility: projection_eligibility_from_pr_evidence(
            "analyzer_limitation",
            false,
            false,
            has_local_anchor,
            "static_limitation",
        ),
        verification_commands: Vec::new(),
        command_specs: None,
        receipt_command: None,
        regeneration_commands: Vec::new(),
        receipt: None,
        safe_gate_predicate: None,
        authority_boundary: "preview_advisory_only".to_string(),
        typescript_package_root: None,
        verify_cwd: None,
        project_verify: None,
        finding_summary: None,
    })
}

/// An exposed or no-path TypeScript preview finding as a report-only
/// no-action record, mirroring the Python no-action record. Without it a
/// TypeScript diff whose boundary test now exists (for example after
/// following a delegatable repair packet) left the ledger empty, so it read
/// `blocked` and first-pr looped on "refresh the first-run evidence". It
/// never promotes: no repair route, verify command, receipt, or gate
/// predicate, and every authority projection stays off.
fn gap_record_from_typescript_no_action_finding(
    finding: &Value,
    index: usize,
) -> Option<GapRecord> {
    let language = string_at(finding, &["language"])?;
    if !matches!(language, "typescript" | "javascript")
        || finding.get("typescript_repair_packet").is_some()
        || string_at(finding, &["static_limit_kind"]).is_some()
    {
        return None;
    }
    let (gap_state, kind) = match string_at(finding, &["classification"])? {
        "exposed" => ("already_observed", "NoActionAlreadyObserved"),
        "no_static_path" => ("no_related_test", "NoActionNoRelatedTest"),
        _ => return None,
    };
    let behavior_kind = string_at(finding, &["typescript_preview_card", "probe_family"])
        .or_else(|| string_at(finding, &["probe", "family"]))
        .unwrap_or("typescript_preview");
    let source_file = string_at(finding, &["probe", "file"]).map(ToString::to_string);
    let source_line = u64_at(finding, &["probe", "line"]);
    let changed_owner = string_at(finding, &["typescript_preview_card", "owner"])
        .or_else(|| string_at(finding, &["probe", "owner"]))
        .map(ToString::to_string);
    let canonical_gap_id = string_at(finding, &["canonical_gap_id"])
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            let file = source_file
                .as_deref()
                .map(|file| file.replace('\\', "/"))
                .filter(|file| !file.trim().is_empty())
                .unwrap_or_else(|| format!("check-output-item-{index}"));
            let owner = changed_owner
                .as_deref()
                .and_then(non_empty)
                .map(python_static_limit_gap_component)
                .unwrap_or_else(|| "module".to_string());
            format!(
                "gap:typescript:{file}:{owner}:{gap_state}:{}",
                python_static_limit_gap_component(behavior_kind)
            )
        });
    let has_local_anchor = source_file.is_some() && source_line.is_some();
    let anchor = GapAnchor {
        file: source_file,
        line: source_line,
        owner: changed_owner,
        dedupe_fingerprint: Some(canonical_gap_id.clone()),
        changed_expression: None,
    };
    let mut evidence_ids = Vec::new();
    if let Some(id) = string_at(finding, &["id"]) {
        evidence_ids.push(id.to_string());
    }
    if !evidence_ids.iter().any(|id| id == &canonical_gap_id) {
        evidence_ids.push(canonical_gap_id.clone());
    }

    Some(GapRecord {
        gap_id: format!("gap:pr:{canonical_gap_id}"),
        canonical_gap_id,
        seam_id: None,
        source_currentness: None,
        kind: kind.to_string(),
        language: language.to_string(),
        language_status: string_at(finding, &["language_status"])
            .unwrap_or("preview")
            .to_string(),
        scope: "pr_local".to_string(),
        evidence_class: behavior_kind.to_string(),
        gap_state: gap_state.to_string(),
        policy_state: "not_policy_targeted".to_string(),
        repairability: "no_action".to_string(),
        repair_route: None,
        static_limit_kind: None,
        static_limit_detail: None,
        static_limits: Vec::new(),
        anchor: Some(anchor),
        evidence_ids,
        projection_eligibility: projection_eligibility_from_pr_evidence(
            "no_action",
            false,
            false,
            has_local_anchor,
            gap_state,
        ),
        verification_commands: Vec::new(),
        command_specs: None,
        receipt_command: None,
        regeneration_commands: Vec::new(),
        receipt: None,
        safe_gate_predicate: None,
        authority_boundary: "preview_advisory_only".to_string(),
        typescript_package_root: None,
        verify_cwd: None,
        project_verify: None,
        finding_summary: None,
    })
}

fn first_missing_discriminator_value(finding: &Value) -> Option<&str> {
    finding
        .get("missing_discriminators")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(|missing| string_at(missing, &["value"]))
        .find(|value| !value.trim().is_empty())
}

/// Read the serialized advisory `GapRecord` embedded in a preview card. This
/// is a mechanical rehydration plus boundary validation of producer-owned
/// shared projection data: the ledger does not infer Perl repair semantics,
/// route kinds, eligibility, or authority from renderer-facing card prose.
fn gap_record_from_embedded_preview_projection(finding: &Value) -> Option<GapRecord> {
    let card = finding.get("perl_preview_card")?;
    if string_at(card, &["language"]) != Some("perl")
        || string_at(card, &["language_status"]) != Some("preview")
        || string_at(card, &["authority_boundary"]) != Some("preview_advisory_only")
        || card.get("public_repair_packet").and_then(Value::as_bool) != Some(false)
        || card.get("repair_packet_ready").and_then(Value::as_bool) != Some(false)
        || card.get("agent_packet_ready").and_then(Value::as_bool) != Some(false)
        || card.get("gate_candidate").and_then(Value::as_bool) != Some(false)
        || card.get("badge_candidate").and_then(Value::as_bool) != Some(false)
        || card.get("baseline_candidate").and_then(Value::as_bool) != Some(false)
        || card.get("ripr_zero_candidate").and_then(Value::as_bool) != Some(false)
        || card.get("ripr_plus_candidate").and_then(Value::as_bool) != Some(false)
        || string_at(card, &["verify", "status"])
            != Some(crate::output::preview_card_projection::PREVIEW_VERIFY_STATUS)
        || string_at(card, &["receipt", "status"])
            != Some(crate::output::preview_card_projection::PREVIEW_RECEIPT_STATUS)
        || !card
            .get("receipt")
            .and_then(|receipt| receipt.get("command"))
            .is_some_and(Value::is_null)
    {
        return None;
    }
    let record: GapRecord = serde_json::from_value(card.get("gap_record")?.clone()).ok()?;
    if !embedded_preview_record_is_redacted(&record) {
        return None;
    }
    let route = record.repair_route.as_ref()?;
    let suggested_test_location =
        match (route.target_file.as_deref(), route.related_test.as_deref()) {
            (Some(file), Some(test)) => Some(format!("{file}::{test}")),
            _ => None,
        };
    if string_at(card, &["canonical_gap_id"]) != Some(record.canonical_gap_id.as_str())
        || string_at(card, &["gap_state"]) != Some(record.gap_state.as_str())
        || string_at(card, &["verify", "command"])
            != record.verification_commands.first().map(String::as_str)
        || string_at(card, &["suggested_assertion"]) != route.assertion_shape.as_deref()
        || string_at(card, &["missing_discriminator"]) != route.missing_discriminator.as_deref()
        || string_at(card, &["suggested_test_location"]) != suggested_test_location.as_deref()
    {
        return None;
    }
    let anchor = record.anchor.as_ref()?;
    if anchor.file.is_none()
        || anchor.line.is_none()
        || string_at(card, &["changed_owner"]) != anchor.owner.as_deref()
    {
        return None;
    }
    Some(record)
}

/// Projections an embedded Perl preview record must declare. Only
/// `markdown_advisory` may be eligible; every other declared projection must
/// be present and ineligible so a missing entry cannot read as "unknown".
const EMBEDDED_PREVIEW_PROJECTIONS: [&str; 6] = [
    "markdown_advisory",
    "agent_packet",
    "pr_comment",
    "gate_candidate",
    "ripr_zero_count",
    "ripr_plus_count",
];

/// The complete redaction invariant for the advisory `GapRecord` embedded in a
/// Perl preview card (#17236 review). It mirrors what
/// `perl_gap_record_projection::perl_preview_gap_record_from_shared` clears,
/// so a card edited after production cannot smuggle a seam identity,
/// inspection/regeneration command, proposed target, receipt route, gate
/// predicate, currentness claim or authority projection into downstream
/// ledgers. The destructuring is exhaustive on purpose: a new `GapRecord` or
/// `GapRepairRoute` field fails to compile here until its preview-advisory
/// disposition is decided.
fn embedded_preview_record_is_redacted(record: &GapRecord) -> bool {
    let GapRecord {
        gap_id: _,
        canonical_gap_id: _,
        seam_id,
        kind: _,
        language,
        language_status,
        scope,
        evidence_class: _,
        gap_state,
        policy_state,
        repairability: _,
        repair_route,
        static_limit_kind,
        static_limit_detail: _,
        static_limits: _,
        anchor,
        evidence_ids: _,
        projection_eligibility,
        source_currentness,
        verification_commands,
        command_specs,
        receipt_command,
        regeneration_commands,
        receipt,
        safe_gate_predicate,
        authority_boundary,
        typescript_package_root,
        verify_cwd,
        project_verify,
        finding_summary,
    } = record;
    let Some(GapRepairRoute {
        route_kind: _,
        target_file: _,
        target_line: _,
        related_test: _,
        assertion_shape: _,
        missing_discriminator: _,
        changed_behavior: _,
        inspection_command,
        proposed_target,
        stop_conditions: _,
    }) = repair_route
    else {
        return false;
    };
    let projections_are_advisory_only = projection_eligibility.len()
        == EMBEDDED_PREVIEW_PROJECTIONS.len()
        && EMBEDDED_PREVIEW_PROJECTIONS.iter().all(|projection| {
            projection_eligibility
                .get(*projection)
                .is_some_and(|eligibility| {
                    eligibility.eligible == (*projection == "markdown_advisory")
                })
        });
    language == "perl"
        && language_status == "preview"
        && scope == "pr_local"
        && authority_boundary == "preview_advisory_only"
        && gap_state == EvidenceState::Actionable.as_str()
        && policy_state == "not_policy_targeted"
        && static_limit_kind.as_deref() == Some("perl_preview")
        && seam_id.is_none()
        && anchor
            .as_ref()
            .is_none_or(|anchor| anchor.changed_expression.is_none())
        && source_currentness.is_none()
        && command_specs.is_none()
        && receipt_command.is_none()
        && regeneration_commands.is_empty()
        && receipt.is_none()
        && safe_gate_predicate.is_none()
        && typescript_package_root.is_none()
        && verify_cwd.is_none()
        && project_verify.is_none()
        && finding_summary.is_none()
        && inspection_command.is_none()
        && proposed_target.is_none()
        && verification_commands.len() == 1
        && command_displays_are_complete(verification_commands)
        && projections_are_advisory_only
}

fn gap_record_from_python_static_limit_finding(finding: &Value, index: usize) -> Option<GapRecord> {
    if string_at(finding, &["language"]) != Some("python") {
        return None;
    }
    let static_limit_kind = string_at(finding, &["static_limit_kind"])?;
    let behavior_kind = string_at(finding, &["canonical_gap", "behavior_kind"])
        .or_else(|| string_at(finding, &["probe", "family"]))
        .unwrap_or("python_static_limit");
    let source_file = string_at(finding, &["canonical_gap", "file"])
        .or_else(|| string_at(finding, &["probe", "file"]))
        .map(ToString::to_string);
    let source_line = u64_at(finding, &["probe", "line"]);
    let changed_owner = string_at(finding, &["canonical_gap", "owner"])
        .or_else(|| string_at(finding, &["probe", "owner"]))
        .map(ToString::to_string);
    let canonical_gap_id = string_at(finding, &["canonical_gap_id"])
        .or_else(|| string_at(finding, &["canonical_gap", "id"]))
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            python_static_limit_gap_id(
                source_file.as_deref(),
                changed_owner.as_deref(),
                behavior_kind,
                static_limit_kind,
                index,
            )
        });
    let static_limit_detail = python_static_limit_detail(finding, static_limit_kind);
    let has_local_anchor = source_file.is_some() && source_line.is_some();
    let anchor = GapAnchor {
        file: source_file,
        line: source_line,
        owner: changed_owner,
        dedupe_fingerprint: Some(canonical_gap_id.clone()),
        changed_expression: None,
    };
    let mut evidence_ids = Vec::new();
    if let Some(id) = string_at(finding, &["id"]) {
        evidence_ids.push(id.to_string());
    }
    if !evidence_ids.iter().any(|id| id == &canonical_gap_id) {
        evidence_ids.push(canonical_gap_id.clone());
    }

    Some(GapRecord {
        source_currentness: None,
        gap_id: format!("gap:pr:{canonical_gap_id}"),
        canonical_gap_id,
        seam_id: None,
        kind: "StaticLimitation".to_string(),
        language: "python".to_string(),
        language_status: string_at(finding, &["language_status"])
            .unwrap_or("preview")
            .to_string(),
        scope: "pr_local".to_string(),
        evidence_class: static_limit_kind.to_string(),
        gap_state: "static_limitation".to_string(),
        policy_state: "not_policy_targeted".to_string(),
        repairability: "analyzer_limitation".to_string(),
        repair_route: None,
        static_limit_kind: Some(static_limit_kind.to_string()),
        static_limit_detail: Some(static_limit_detail.clone()),
        static_limits: vec![serde_json::json!({
            "kind": static_limit_kind,
            "detail": static_limit_detail,
        })],
        anchor: Some(anchor),
        evidence_ids,
        projection_eligibility: projection_eligibility_from_pr_evidence(
            "analyzer_limitation",
            false,
            false,
            has_local_anchor,
            "static_limitation",
        ),
        verification_commands: Vec::new(),
        command_specs: None,
        receipt_command: None,
        regeneration_commands: Vec::new(),
        receipt: None,
        safe_gate_predicate: None,
        authority_boundary: "preview_advisory_only".to_string(),
        typescript_package_root: None,
        verify_cwd: None,
        project_verify: None,
        finding_summary: None,
    })
}

fn gap_record_from_python_no_action_finding(finding: &Value, index: usize) -> Option<GapRecord> {
    if string_at(finding, &["language"]) != Some("python") {
        return None;
    }
    if finding.get("python_repair_card").is_some()
        || string_at(finding, &["static_limit_kind"]).is_some()
    {
        return None;
    }

    let classification = string_at(finding, &["classification"])?;
    let (gap_state, kind) = match classification {
        "exposed" => ("already_observed", "NoActionAlreadyObserved"),
        "no_static_path" => ("no_related_test", "NoActionNoRelatedTest"),
        "weakly_exposed" if python_finding_is_heuristic_only(finding) => {
            ("heuristic_only", "NoActionHeuristicOnly")
        }
        _ => return None,
    };
    let behavior_kind = string_at(finding, &["canonical_gap", "behavior_kind"])
        .or_else(|| string_at(finding, &["probe", "family"]))
        .unwrap_or("python_no_action");
    let source_file = string_at(finding, &["canonical_gap", "file"])
        .or_else(|| string_at(finding, &["probe", "file"]))
        .map(ToString::to_string);
    let source_line = u64_at(finding, &["probe", "line"]);
    let changed_owner = string_at(finding, &["canonical_gap", "owner"])
        .or_else(|| string_at(finding, &["probe", "owner"]))
        .map(ToString::to_string);
    let canonical_gap_id = string_at(finding, &["canonical_gap_id"])
        .or_else(|| string_at(finding, &["canonical_gap", "id"]))
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("gap:python:check-output:item_{index}:{gap_state}"));
    let has_local_anchor = source_file.is_some() && source_line.is_some();
    let anchor = GapAnchor {
        file: source_file,
        line: source_line,
        owner: changed_owner,
        dedupe_fingerprint: Some(canonical_gap_id.clone()),
        changed_expression: None,
    };
    let mut evidence_ids = Vec::new();
    if let Some(id) = string_at(finding, &["id"]) {
        evidence_ids.push(id.to_string());
    }
    if !evidence_ids.iter().any(|id| id == &canonical_gap_id) {
        evidence_ids.push(canonical_gap_id.clone());
    }

    Some(GapRecord {
        gap_id: format!("gap:pr:{canonical_gap_id}"),
        canonical_gap_id,
        seam_id: None,
        source_currentness: None,
        kind: kind.to_string(),
        language: "python".to_string(),
        language_status: string_at(finding, &["language_status"])
            .unwrap_or("preview")
            .to_string(),
        scope: "pr_local".to_string(),
        evidence_class: behavior_kind.to_string(),
        gap_state: gap_state.to_string(),
        policy_state: "not_policy_targeted".to_string(),
        repairability: "no_action".to_string(),
        repair_route: None,
        static_limit_kind: None,
        static_limit_detail: None,
        static_limits: Vec::new(),
        anchor: Some(anchor),
        evidence_ids,
        projection_eligibility: projection_eligibility_from_pr_evidence(
            "no_action",
            false,
            false,
            has_local_anchor,
            gap_state,
        ),
        verification_commands: Vec::new(),
        command_specs: None,
        receipt_command: None,
        regeneration_commands: Vec::new(),
        receipt: None,
        safe_gate_predicate: None,
        authority_boundary: "preview_advisory_only".to_string(),
        typescript_package_root: None,
        verify_cwd: None,
        project_verify: None,
        finding_summary: None,
    })
}

/// A weakly exposed Python preview finding that `check` emitted without a
/// repair card (the card is the Python repair-route authority) and without a
/// structured static limit. Without this record the ledger held only no-action
/// records and first-pr ended at a bare generic "no actionable gap", while
/// check already said why no ripr command routes the finding (#4216). Mirrors
/// the TypeScript not-delegatable record (#4224): it never promotes, carries
/// no repair route, verify command, receipt or gate predicate, and every
/// authority projection stays off. Exposed and no-path findings are not
/// analyzer limitations, and heuristic-only findings already get a no-action
/// record, so none of them reach this producer.
fn gap_record_from_python_no_repair_card_finding(
    finding: &Value,
    index: usize,
) -> Option<GapRecord> {
    if string_at(finding, &["language"]) != Some("python")
        || finding.get("python_repair_card").is_some()
        || string_at(finding, &["static_limit_kind"]).is_some()
        || string_at(finding, &["classification"]) != Some("weakly_exposed")
        || python_finding_is_heuristic_only(finding)
    {
        return None;
    }
    let static_limit_kind = PYTHON_REPAIR_CARD_UNAVAILABLE_STATIC_LIMIT_KIND;
    // #5531: the finding JSON serializes the typed scope only for repo
    // (`"analysis_scope": "repo"`); that, not placement, is why no card exists.
    let repo_reason = (string_at(finding, &["analysis_scope"]) == Some("repo"))
        .then(|| {
            ripr_contract::domain::language_capability::repo_mode_no_repair_routing_reason(
                crate::domain::LanguageId::Python,
            )
        })
        .flatten();
    // The producer distinguishes an unreadable computed operand from an established
    // missing boundary. Read its stable code, independent of the Missing prose.
    let unplaced = crate::domain::ConfidenceCap::BoundaryInputNotEstablished;
    let unplaced_operand = finding["confidence_basis"].as_array().is_some_and(|basis| {
        basis
            .iter()
            .any(|cap| cap["code"].as_str() == Some(unplaced.as_str()))
    });
    // #11103: the boundary decline already names the equality in the Missing
    // check but cannot bind one operand to a test input, so no repair card
    // exists. Name that operand instead of the generic line; routing stays
    // fail-closed (no gap id, no card). The extraction is shared with the
    // human triage surface so the two wordings cannot drift.
    let missing = string_array_at(finding, &["missing"]);
    let unresolved_operand = crate::output::human::unresolved_boundary_operand(&missing);
    // #13790: a predicate with several comparisons names that reason, through
    // the same extraction the human triage and the agent refusal use.
    let multi_comparison = crate::output::human::multi_comparison_predicate(&missing)
        .filter(|_| first_missing_discriminator_value(finding).is_none());
    // #17344: an existing test already calls the owner on the changed
    // boundary; ask to run it first, through the same wording as human triage.
    // #17435: an uncredited membership check on the owner's result reads the same.
    let uncredited = crate::output::human::uncredited_assertion_reason_and_step(&string_array_at(
        finding,
        &["evidence"],
    ))
    .filter(|_| repo_reason.is_none());
    let mut manual_step = if unplaced_operand {
        crate::output::gap_vocabulary::INSPECT_BOUNDARY_INPUTS
    } else {
        crate::output::gap_vocabulary::ADD_TEST_BY_HAND
    };
    let reason = if let Some(repo_reason) = repo_reason.as_deref() {
        repo_reason.to_string()
    } else if let Some((reason, step)) = uncredited {
        manual_step = step;
        reason
    } else if unplaced_operand {
        missing
            .first()
            .cloned()
            .unwrap_or_else(|| unplaced.summary(Some(crate::domain::LanguageId::Python)))
    } else if crate::output::gap_vocabulary::reached_only_through_helpers(&missing) {
        // #20570: same reason and step as human triage.
        manual_step = crate::output::gap_vocabulary::CHECK_EXISTING_TESTS_FIRST;
        crate::output::gap_vocabulary::HELPER_ONLY_REASON.to_string()
    } else if let Some(predicate) = multi_comparison {
        predicate.reason()
    } else if let Some(operand) = unresolved_operand {
        format!(
            "static evidence cannot bind `{operand}` to a test input, so the boundary equality cannot become a repair target"
        )
    } else if first_missing_discriminator_value(finding).is_none() {
        // #19532: this reads the raw `missing` list, while `ripr check` keys on
        // the digest's printed label. They agree because this producer only
        // takes `weakly_exposed` findings with no static limit kind, which the
        // digest never labels as an analyzer limit.
        crate::output::human::python_no_card_generic_reason(&missing).to_string()
    } else {
        "its test placement or related-test evidence is incomplete".to_string()
    };
    let manual_step = crate::output::gap_vocabulary::python_manual_step(&missing, manual_step);
    let detail = format!(
        "this Python preview finding has no repair card ({reason}), so `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it; {manual_step}, then rerun `ripr check`"
    );
    let behavior_kind = string_at(finding, &["canonical_gap", "behavior_kind"])
        .or_else(|| string_at(finding, &["probe", "family"]))
        .unwrap_or("python_preview");
    let source_file = string_at(finding, &["canonical_gap", "file"])
        .or_else(|| string_at(finding, &["probe", "file"]))
        .map(ToString::to_string);
    let source_line = u64_at(finding, &["probe", "line"]);
    let changed_owner = string_at(finding, &["canonical_gap", "owner"])
        .or_else(|| string_at(finding, &["probe", "owner"]))
        .map(ToString::to_string);
    let canonical_gap_id = string_at(finding, &["canonical_gap_id"])
        .or_else(|| string_at(finding, &["canonical_gap", "id"]))
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            python_static_limit_gap_id(
                source_file.as_deref(),
                changed_owner.as_deref(),
                behavior_kind,
                static_limit_kind,
                index,
            )
        });
    let has_local_anchor = source_file.is_some() && source_line.is_some();
    let anchor = GapAnchor {
        file: source_file,
        line: source_line,
        owner: changed_owner,
        dedupe_fingerprint: Some(canonical_gap_id.clone()),
        changed_expression: None,
    };
    let mut evidence_ids = Vec::new();
    if let Some(id) = string_at(finding, &["id"]) {
        evidence_ids.push(id.to_string());
    }
    if !evidence_ids.iter().any(|id| id == &canonical_gap_id) {
        evidence_ids.push(canonical_gap_id.clone());
    }

    Some(GapRecord {
        source_currentness: None,
        gap_id: format!("gap:pr:{canonical_gap_id}"),
        canonical_gap_id,
        seam_id: None,
        kind: "StaticLimitation".to_string(),
        language: "python".to_string(),
        language_status: string_at(finding, &["language_status"])
            .unwrap_or("preview")
            .to_string(),
        scope: "pr_local".to_string(),
        evidence_class: static_limit_kind.to_string(),
        gap_state: "static_limitation".to_string(),
        policy_state: "not_policy_targeted".to_string(),
        repairability: "analyzer_limitation".to_string(),
        repair_route: None,
        static_limit_kind: Some(static_limit_kind.to_string()),
        static_limit_detail: Some(detail.clone()),
        static_limits: vec![serde_json::json!({
            "kind": static_limit_kind,
            "detail": detail,
        })],
        anchor: Some(anchor),
        evidence_ids,
        projection_eligibility: projection_eligibility_from_pr_evidence(
            "analyzer_limitation",
            false,
            false,
            has_local_anchor,
            "static_limitation",
        ),
        verification_commands: Vec::new(),
        command_specs: None,
        receipt_command: None,
        regeneration_commands: Vec::new(),
        receipt: None,
        safe_gate_predicate: None,
        authority_boundary: "preview_advisory_only".to_string(),
        typescript_package_root: None,
        verify_cwd: None,
        project_verify: None,
        finding_summary: None,
    })
}

fn python_finding_is_heuristic_only(finding: &Value) -> bool {
    string_array_at(finding, &["evidence"])
        .into_iter()
        .any(|item| item.starts_with("related_test_uncertain:"))
        || finding
            .get("ripr")
            .and_then(|ripr| string_at(ripr, &["reach", "summary"]))
            .is_some_and(|summary| summary.contains("heuristic Python test link"))
}

fn python_static_limit_gap_id(
    source_file: Option<&str>,
    changed_owner: Option<&str>,
    behavior_kind: &str,
    static_limit_kind: &str,
    index: usize,
) -> String {
    let file = source_file
        .map(|file| file.replace('\\', "/"))
        .filter(|file| !file.trim().is_empty())
        .unwrap_or_else(|| format!("check-output-item-{index}"));
    let owner = changed_owner
        .and_then(non_empty)
        .and_then(|owner| owner.rsplit("::").next())
        .map(python_static_limit_gap_component)
        .unwrap_or_else(|| "module".to_string());
    format!(
        "gap:python:{}:{}:static_limit:{}:{}",
        file,
        owner,
        python_static_limit_gap_component(behavior_kind),
        python_static_limit_gap_component(static_limit_kind)
    )
}

fn python_static_limit_gap_component(value: &str) -> String {
    let mut out = String::new();
    let mut last_separator = false;
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.') {
            out.push(ch.to_ascii_lowercase());
            last_separator = false;
        } else if !last_separator {
            out.push('_');
            last_separator = true;
        }
    }
    let component = out.trim_matches('_');
    if component.is_empty() {
        "unknown".to_string()
    } else {
        component.to_string()
    }
}

fn python_static_limit_detail(finding: &Value, static_limit_kind: &str) -> String {
    string_array_at(finding, &["missing"])
        .into_iter()
        .find_map(|detail| non_empty(&detail).map(ToString::to_string))
        .or_else(|| {
            string_array_at(finding, &["evidence"])
                .into_iter()
                .find(|detail| detail.contains("static_limit"))
        })
        .unwrap_or_else(|| {
            format!(
                "Python preview reported static limit `{static_limit_kind}` without a bounded repair route."
            )
        })
}

fn attach_check_output_preview_receipt_routes(records: &mut [GapRecord], root: &str) {
    // Stored in versioned records: canonical POSIX quoting on every
    // host (#8437), like the receipt command.
    let after_check_command = format!(
        "ripr check --root {} --json > {}",
        shell_arg_for(root, false),
        shell_arg_for(DEFAULT_CHECK_AFTER_OUTPUT, false)
    );

    for record in records {
        if !matches!(
            record.language.as_str(),
            "python" | "typescript" | "javascript"
        ) || record.language_status != "preview"
            || record.repairability != "repairable"
            || (record.language == "python" && !projection_eligible(record, "agent_packet"))
        {
            continue;
        }
        if record
            .receipt_command
            .as_deref()
            .and_then(non_empty)
            .is_none()
            || !record
                .receipt_command
                .as_deref()
                .is_some_and(|command| command.starts_with("ripr receipt write --gap "))
        {
            record.receipt_command = Some(preview_receipt_write_command(record));
        }
        if !record
            .regeneration_commands
            .iter()
            .any(|command| command == &after_check_command)
        {
            record
                .regeneration_commands
                .push(after_check_command.clone());
        }
    }
}

/// Canonical `ripr receipt write` command for a Python or TypeScript preview
/// gap record (RIPR-SPEC-0079).
///
/// Shared by the ledger's check-output fallback and the TypeScript preview
/// packet projection so every surface emits the same command string for the
/// same gap: the record's canonical gap id, its first verification command,
/// and the ledger's default preview receipt path.
pub(crate) fn preview_receipt_write_command(record: &GapRecord) -> String {
    let fallback_id = match record.language.as_str() {
        "typescript" => "typescript-gap",
        "javascript" => "javascript-gap",
        _ => "python-gap",
    };
    let gap_id_for_receipt = non_empty(&record.canonical_gap_id)
        .or_else(|| non_empty(&record.gap_id))
        .unwrap_or(fallback_id);
    let verify_cmd = record
        .verification_commands
        .first()
        .map(|s| s.as_str())
        .unwrap_or("ripr check --root . --json");
    let receipt_path = human_path(&receipt_default_path(gap_id_for_receipt));
    // #18020: a nested project's verify command is spelled relative to its
    // `verify_cwd`, so the embedded verify string uses the rooted form a
    // reader can run from the workspace root; root-level records (no
    // `verify_cwd`) keep the previous string byte-identically. This is the
    // receipt design decision: always-rooted, no `--verify-cwd` flag.
    let rooted_verify;
    let verify_cmd = match record
        .verify_cwd
        .as_deref()
        .filter(|cwd| !cwd.trim().is_empty())
    {
        Some(cwd) => {
            rooted_verify =
                crate::output::python_repair_card::rooted_verify_display(Some(cwd), verify_cmd);
            rooted_verify.as_str()
        }
        None => verify_cmd,
    };
    receipt_write_command(gap_id_for_receipt, verify_cmd, Some(&receipt_path))
}

fn typescript_gap_kind(repair_kind: &str, behavior_kind: &str) -> &'static str {
    match typescript_evidence_class(repair_kind, behavior_kind) {
        "predicate_boundary" | "match_arm" => "MissingBoundaryAssertion",
        "error_variant" | "exception_path" | "error_path" => "MissingErrorDiscriminator",
        "field_construction" | "field" | "return_value" => "MissingValueAssertion",
        "call_presence" | "side_effect" | "output_log" => "MissingSideEffectObserver",
        _ => "Unknown",
    }
}

fn typescript_evidence_class<'a>(repair_kind: &str, behavior_kind: &'a str) -> &'a str {
    match repair_kind {
        "AddBoundaryAssertion" => "predicate_boundary",
        "AddErrorDiscriminator" => "error_variant",
        "AddValueAssertion" => {
            if matches!(behavior_kind, "field_construction" | "field") {
                behavior_kind
            } else {
                "return_value"
            }
        }
        "AddSideEffectObserver" | "AddOutputObserver" => "side_effect",
        _ => behavior_kind,
    }
}

fn typescript_route_kind<'a>(repair_kind: &'a str, behavior_kind: &str) -> &'a str {
    match repair_kind {
        "AddBoundaryAssertion"
        | "AddErrorDiscriminator"
        | "AddValueAssertion"
        | "AddSideEffectObserver"
        | "AddOutputObserver"
        | "StrengthenExistingTest" => repair_kind,
        _ => match behavior_kind {
            "predicate" | "predicate_boundary" | "match_arm" => "AddBoundaryAssertion",
            "error_path" | "exception_path" | "error_variant" => "AddErrorDiscriminator",
            "side_effect" | "call_presence" | "output_log" => "AddSideEffectObserver",
            _ => "AddValueAssertion",
        },
    }
}

// Card file/name is selected identity. A unique complete related-row match
// supplies the line; same-file namesakes also leave `suggested_test_line` in
// evidence. Truncated check-JSON inventories cannot prove uniqueness, so a
// visible namesake is not enough without that selected evidence line.
fn python_selected_related_test_line(finding: &Value, card: &Value) -> Option<u64> {
    let file = string_at(card, &["suggested_location", "test_file"])?;
    let name = string_at(card, &["suggested_location", "test_name"])?;
    if file.trim().is_empty() || name.trim().is_empty() {
        return None;
    }
    let evidence_line = python_evidence_selected_line(finding, file, name);
    let row_line = python_unique_complete_related_line(finding, file, name);
    match (evidence_line, row_line) {
        (Some(left), Some(right)) if left == right => Some(left),
        (Some(_), Some(_)) => None,
        (Some(line), None) | (None, Some(line)) => Some(line),
        (None, None) => None,
    }
}

fn python_evidence_selected_line(finding: &Value, file: &str, name: &str) -> Option<u64> {
    let evidence = finding.get("evidence")?.as_array()?;
    let mut evidence_file = None;
    let mut evidence_name = None;
    let mut evidence_line = None;
    for entry in evidence.iter().filter_map(Value::as_str) {
        if let Some(value) = entry.strip_prefix("suggested_test_file: ") {
            evidence_file = Some(value);
        } else if let Some(value) = entry.strip_prefix("suggested_test_name: ") {
            evidence_name = Some(value);
        } else if let Some(value) = entry.strip_prefix("suggested_test_line: ") {
            evidence_line = value.parse::<u64>().ok();
        }
    }
    if evidence_file != Some(file) || evidence_name != Some(name) {
        return None;
    }
    evidence_line.filter(|line| *line > 0)
}

fn python_unique_complete_related_line(finding: &Value, file: &str, name: &str) -> Option<u64> {
    let rows = finding.get("related_tests")?.as_array()?;
    let total = u64_at(finding, &["related_tests_total"]).unwrap_or(rows.len() as u64);
    if usize::try_from(total).ok()? > rows.len() {
        return None;
    }
    let mut matches = rows.iter().filter(|test| {
        string_at(test, &["file"]) == Some(file) && string_at(test, &["name"]) == Some(name)
    });
    let selected = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    u64_at(selected, &["line"]).filter(|line| *line > 0)
}

fn first_related_test_line(finding: &Value) -> Option<u64> {
    finding
        .get("related_tests")
        .and_then(Value::as_array)
        .and_then(|tests| tests.first())
        .and_then(|test| u64_at(test, &["line"]))
}

fn python_route_kind(behavior_kind: &str, repair_action: &str) -> &'static str {
    if repair_action == "strengthen_existing_test" {
        return "StrengthenExistingTest";
    }
    match behavior_kind {
        "predicate_boundary" | "match_arm" => "AddBoundaryAssertion",
        "exception_path" | "error_variant" => "AddErrorDiscriminator",
        "call_presence" | "side_effect" | "output_log" => "AddSideEffectObserver",
        "field_construction" | "field" | "dict_field" | "return_value" => "AddValueAssertion",
        _ => "AddValueAssertion",
    }
}

fn gap_record_from_finding_alignment_item(item: &Value, index: usize) -> Option<GapRecord> {
    let evidence_class = string_at(item, &["evidence_class"]).unwrap_or("unknown");
    if evidence_class != "presentation_text" {
        return None;
    }

    let gap_state = string_at(item, &["gap_state"]).unwrap_or("unknown");
    let actionability = string_at(item, &["actionability"]).unwrap_or("unknown");
    let repairability = repairability_from_evidence(gap_state, actionability);
    let canonical_gap_id = string_at(item, &["canonical_gap_id"])
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("presentation_text::item_{index}"));
    let presentation_text = item.get("presentation_text");
    let raw_findings = array_values_at(item, &["raw_findings"]).unwrap_or_default();
    let first_raw = raw_findings.first();
    let anchor = GapAnchor {
        file: first_raw.and_then(|raw| string_at(raw, &["file"]).map(ToString::to_string)),
        line: first_raw.and_then(|raw| u64_at(raw, &["line"])),
        owner: presentation_text
            .and_then(|text| string_at(text, &["constant_name"]))
            .map(ToString::to_string),
        dedupe_fingerprint: Some(canonical_gap_id.clone()),
        changed_expression: None,
    };
    let static_limits = array_values_at(item, &["static_limitations"]).unwrap_or_default();
    let static_limit_kind = static_limits
        .iter()
        .find_map(|limit| string_at(limit, &["category"]).or_else(|| string_at(limit, &["kind"])))
        .map(ToString::to_string);
    let static_limit_detail = static_limits
        .iter()
        .find_map(|limit| {
            string_at(limit, &["repair_route"])
                .or_else(|| string_at(limit, &["detail"]))
                .or_else(|| string_at(limit, &["reason"]))
        })
        .map(ToString::to_string);
    let repair_route = presentation_text_repair_route_from_alignment_item(item, repairability);
    let verification_commands =
        verification_commands_from_alignment_item(item, evidence_class, repairability);
    let projection_eligibility = projection_eligibility_from_pr_evidence(
        repairability,
        repair_route.is_some(),
        command_displays_are_complete(&verification_commands),
        anchor.file.is_some() && anchor.line.is_some(),
        gap_state,
    );

    Some(GapRecord {
        gap_id: format!("gap:pr:{canonical_gap_id}"),
        source_currentness: None,
        canonical_gap_id: canonical_gap_id.clone(),
        seam_id: string_at(item, &["seam_id"]).map(ToString::to_string),
        kind: gap_kind_from_evidence(gap_state, evidence_class).to_string(),
        language: "rust".to_string(),
        language_status: "stable".to_string(),
        scope: "pr_local".to_string(),
        evidence_class: evidence_class.to_string(),
        gap_state: gap_state.to_string(),
        policy_state: if gap_state == "actionable" {
            "new".to_string()
        } else {
            "not_policy_targeted".to_string()
        },
        repairability: repairability.to_string(),
        repair_route,
        static_limit_kind,
        static_limit_detail,
        static_limits,
        anchor: Some(anchor),
        evidence_ids: evidence_ids_from_alignment_item(item, &canonical_gap_id),
        projection_eligibility,
        verification_commands,
        command_specs: None,
        receipt_command: None,
        regeneration_commands: Vec::new(),
        receipt: None,
        safe_gate_predicate: None,
        authority_boundary: "gate_decision_artifact_only".to_string(),
        typescript_package_root: None,
        verify_cwd: None,
        project_verify: None,
        finding_summary: None,
    })
}

fn presentation_text_repair_route_from_alignment_item(
    item: &Value,
    repairability: &str,
) -> Option<GapRepairRoute> {
    if repairability != "repairable" {
        return None;
    }
    let presentation_text = item.get("presentation_text");
    Some(GapRepairRoute {
        route_kind: "AddOutputGolden".to_string(),
        target_file: string_at(item, &["related_test", "file"]).map(ToString::to_string),
        target_line: u64_at(item, &["related_test", "line"]),
        related_test: string_at(item, &["related_test", "name"]).map(ToString::to_string),
        assertion_shape: presentation_text
            .and_then(|text| string_at(text, &["suggested_assertion"]))
            .or_else(|| string_at(item, &["recommended_repair"]))
            .map(ToString::to_string),
        missing_discriminator: None,
        changed_behavior: presentation_text
            .and_then(|text| string_at(text, &["text_literal"]))
            .or_else(|| presentation_text.and_then(|text| string_at(text, &["constant_name"])))
            .map(ToString::to_string),
        inspection_command: string_at(item, &["inspection_command"]).map(ToString::to_string),
        proposed_target: None,
        stop_conditions: vec![
            "Stop if the changed text is not user-facing in the current product surface."
                .to_string(),
            "Stop if the output/golden fixture would assert unrelated formatting churn."
                .to_string(),
        ],
    })
}

fn verification_commands_from_alignment_item(
    item: &Value,
    evidence_class: &str,
    repairability: &str,
) -> Vec<String> {
    if evidence_class == "presentation_text" && repairability == "repairable" {
        return vec!["cargo xtask goldens check".to_string()];
    }
    string_at(item, &["verify_command"])
        .map(|command| vec![command.to_string()])
        .unwrap_or_default()
}

fn evidence_ids_from_alignment_item(item: &Value, canonical_gap_id: &str) -> Vec<String> {
    let mut ids = Vec::new();
    if let Some(raw_findings) = array_values_at(item, &["raw_findings"]) {
        for raw in raw_findings {
            if let Some(id) = string_at(&raw, &["evidence_record_ref"])
                .or_else(|| string_at(&raw, &["source_id"]))
                && !ids.iter().any(|existing| existing == id)
            {
                ids.push(id.to_string());
            }
        }
    }
    if ids.is_empty() {
        ids.push(canonical_gap_id.to_string());
    }
    ids
}

fn repair_route_from_evidence(
    evidence: &Value,
    canonical_item: &Value,
    seam_kind: &str,
    repairability: &str,
) -> Option<GapRepairRoute> {
    if repairability != "repairable" {
        return None;
    }
    let route_kind = match seam_kind {
        "predicate_boundary" | "match_arm" => "AddBoundaryAssertion",
        "error_variant" => "AddErrorAssertion",
        "field_construction" | "return_value" => "AddValueAssertion",
        "call_presence" | "side_effect" => "AddSideEffectObserver",
        _ => "AddValueAssertion",
    };
    Some(GapRepairRoute {
        route_kind: route_kind.to_string(),
        target_file: string_at(canonical_item, &["related_test", "file"])
            .or_else(|| string_at(evidence, &["recommendation", "recommended_test", "file"]))
            .map(ToString::to_string),
        target_line: u64_at(canonical_item, &["related_test", "line"]),
        related_test: string_at(canonical_item, &["related_test", "name"]).map(ToString::to_string),
        assertion_shape: string_at(evidence, &["recommendation", "assertion_shape", "example"])
            .or_else(|| string_at(canonical_item, &["recommended_repair"]))
            .map(ToString::to_string),
        missing_discriminator: string_at(canonical_item, &["missing_discriminator"])
            .or_else(|| string_at(evidence, &["recommendation", "missing_discriminator"]))
            .or_else(|| {
                (seam_kind == "predicate_boundary")
                    .then(|| unique_drafted_boundary_discriminator(evidence))
                    .flatten()
            })
            .map(ToString::to_string),
        changed_behavior: first_raw_finding_expression(evidence).map(ToString::to_string),
        inspection_command: string_at(canonical_item, &["inspection_command"])
            .or_else(|| string_at(evidence, &["inspection_command"]))
            .map(ToString::to_string),
        proposed_target: None,
        stop_conditions: vec![
            "Stop if the related test is outside the current workspace.".to_string(),
            "Stop if the suggested assertion would require changing production behavior first."
                .to_string(),
        ],
    })
}

// Repo exposure renders Rust discriminator facts as a typed array, not
// the legacy singular fields. Only carry an unambiguous, fully drafted
// predicate boundary here; do not use assertion prose or choose a first row.
fn unique_drafted_boundary_discriminator(evidence: &Value) -> Option<&str> {
    let [entry] = evidence
        .get("missing_discriminators")?
        .as_array()?
        .as_slice()
    else {
        return None;
    };
    if entry.get("reason")?.as_str()?.trim().is_empty() {
        return None;
    }
    let drafted = entry.get("drafted_boundary")?;
    let expected = drafted.get("expected")?.as_str()?.trim();
    let arguments = drafted.get("arguments")?.as_array()?;
    if expected.is_empty()
        || arguments.is_empty()
        || arguments
            .iter()
            .any(|value| value.as_str().is_none_or(|text| text.trim().is_empty()))
    {
        return None;
    }
    let value = entry.get("value")?.as_str()?.trim();
    (!value.is_empty()).then_some(value)
}

fn first_raw_finding_expression(evidence: &Value) -> Option<&str> {
    evidence
        .get("raw_findings")
        .and_then(Value::as_array)?
        .first()
        .and_then(|finding| finding.get("expression"))
        .and_then(Value::as_str)
}

fn projection_eligibility_from_repo_evidence(
    repairability: &str,
    has_repair_route: bool,
    has_verify_command: bool,
    has_local_anchor: bool,
    gap_state: &str,
) -> BTreeMap<String, ProjectionEligibility> {
    let mut projections = BTreeMap::new();
    insert_projection(
        &mut projections,
        "ci_summary",
        true,
        "repo_scoped_gap_record",
    );
    insert_projection(
        &mut projections,
        "report_packet",
        true,
        "all_gap_records_are_reportable",
    );
    insert_projection(
        &mut projections,
        "pr_comment",
        false,
        "repo_scoped_not_pr_local",
    );
    insert_projection(
        &mut projections,
        "gate_candidate",
        false,
        "repo_scoped_not_pr_local",
    );
    let repairable = repairability == "repairable" && has_repair_route && has_verify_command;
    insert_projection(
        &mut projections,
        "agent_packet",
        repairable,
        if repairable {
            "bounded_repair_route"
        } else {
            "not_repairable"
        },
    );
    insert_projection(
        &mut projections,
        "lsp_diagnostic",
        repairable && has_local_anchor,
        if repairable && has_local_anchor {
            "local_file_scope"
        } else {
            "not_repairable_or_missing_anchor"
        },
    );
    insert_projection(
        &mut projections,
        "ripr_zero_count",
        repairable && gap_state == "actionable",
        if repairable && gap_state == "actionable" {
            "repo_scoped_policy_targeted_rust_gap"
        } else {
            "not_unresolved_repairable_repo_gap"
        },
    );
    insert_projection(
        &mut projections,
        "ripr_plus_count",
        repairable && gap_state == "actionable",
        if repairable && gap_state == "actionable" {
            "repo_scoped_advisory_rust_gap"
        } else {
            "not_unresolved_repairable_repo_gap"
        },
    );
    projections
}

fn projection_eligibility_from_pr_evidence(
    repairability: &str,
    has_repair_route: bool,
    has_verify_command: bool,
    has_local_anchor: bool,
    gap_state: &str,
) -> BTreeMap<String, ProjectionEligibility> {
    let mut projections = BTreeMap::new();
    insert_projection(&mut projections, "ci_summary", true, "pr_local_gap_record");
    insert_projection(
        &mut projections,
        "report_packet",
        true,
        "all_gap_records_are_reportable",
    );
    let repairable = repairability == "repairable" && has_repair_route && has_verify_command;
    insert_projection(
        &mut projections,
        "pr_comment",
        repairable && has_local_anchor,
        if repairable && has_local_anchor {
            "stable_anchor_and_repair_route"
        } else {
            "not_repairable_or_missing_anchor"
        },
    );
    insert_projection(
        &mut projections,
        "gate_candidate",
        false,
        "policy_target_not_supplied",
    );
    insert_projection(
        &mut projections,
        "agent_packet",
        repairable,
        if repairable {
            "bounded_repair_route"
        } else {
            "not_repairable"
        },
    );
    insert_projection(
        &mut projections,
        "lsp_diagnostic",
        repairable && has_local_anchor,
        if repairable && has_local_anchor {
            "local_file_scope"
        } else {
            "not_repairable_or_missing_anchor"
        },
    );
    insert_projection(
        &mut projections,
        "ripr_zero_count",
        false,
        "pr_local_not_repo_scoped",
    );
    insert_projection(
        &mut projections,
        "ripr_plus_count",
        false,
        "pr_local_not_repo_scoped",
    );
    if gap_state != "actionable" {
        insert_projection(&mut projections, "pr_comment", false, "not_actionable_gap");
    }
    projections
}

fn insert_projection(
    projections: &mut BTreeMap<String, ProjectionEligibility>,
    name: &str,
    eligible: bool,
    reason: &str,
) {
    projections.insert(
        name.to_string(),
        ProjectionEligibility {
            eligible,
            reason: reason.to_string(),
        },
    );
}

fn evidence_ids_from_repo_evidence(evidence: &Value, seam_id: &str) -> Vec<String> {
    let mut ids = vec![seam_id.to_string()];
    if let Some(raw_findings) = evidence.get("raw_findings").and_then(Value::as_array) {
        for finding in raw_findings {
            if let Some(source_id) = finding.get("source_id").and_then(Value::as_str)
                && !ids.iter().any(|id| id == source_id)
            {
                ids.push(source_id.to_string());
            }
        }
    }
    ids
}

fn gap_records_from_value(value: &Value) -> Result<Vec<GapRecord>, String> {
    if let Some(records) = value.as_array() {
        return parse_record_array(records);
    }
    let Some(object) = value.as_object() else {
        return Err("expected object or array at gap record root; regenerate the input with the command that wrote it, then rerun".to_string());
    };
    if let Some(records) = object.get("records").and_then(Value::as_array) {
        return parse_record_array(records);
    }
    if let Some(records) = object.get("gap_records").and_then(Value::as_array) {
        return parse_record_array(records);
    }
    if let Some(cases) = object.get("cases").and_then(Value::as_array) {
        let mut records = Vec::new();
        for case in cases {
            let case_id = case.get("id").and_then(Value::as_str).unwrap_or("unknown");
            let Some(record) = case.get("expected_gap_record") else {
                return Err(format!(
                    "case {case_id} is missing expected_gap_record; regenerate the input with the command that wrote it, then rerun"
                ));
            };
            records.push(parse_record(record).map_err(|err| format!("case {case_id}: {err}"))?);
        }
        return Ok(records);
    }
    Err("expected records, gap_records, cases, or record array".to_string())
}

fn parse_record_array(records: &[Value]) -> Result<Vec<GapRecord>, String> {
    records
        .iter()
        .enumerate()
        .map(|(index, record)| parse_record(record).map_err(|err| format!("record {index}: {err}")))
        .collect()
}

fn parse_record(record: &Value) -> Result<GapRecord, String> {
    let mut record: GapRecord = serde_json::from_value(record.clone()).map_err(|err| format!("invalid GapRecord: {err}; regenerate the input with the command that wrote it, then rerun"))?;
    // Saved ledgers used the gap-state spelling for this receipt movement.
    if let Some(receipt) = &mut record.receipt
        && receipt.movement.as_deref() == Some("unchanged_after_attempt")
    {
        receipt.movement = Some("unchanged".to_string());
    }
    Ok(record)
}

/// The one displayed summary bucket a record belongs to. Precedence is
/// missing artifact, static limitation, no action, repairable, then unknown,
/// so each record is counted exactly once and the buckets sum to
/// `records_total`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SummaryBucket {
    MissingArtifact,
    StaticLimitation,
    NoAction,
    Repairable,
    Unknown,
}

fn classify_summary_bucket(record: &GapRecord) -> SummaryBucket {
    if record.scope == "artifact_missing" {
        SummaryBucket::MissingArtifact
    } else if record.kind == "StaticLimitation" {
        SummaryBucket::StaticLimitation
    } else if record.repairability == "no_action"
        || matches!(
            record.kind.as_str(),
            "NoActionAlreadyObserved" | "NoActionInternal"
        )
    {
        SummaryBucket::NoAction
    } else if record.repairability == "repairable" {
        SummaryBucket::Repairable
    } else {
        SummaryBucket::Unknown
    }
}

fn summarize_records(records: &[GapRecord]) -> GapDecisionLedgerSummary {
    let mut summary = GapDecisionLedgerSummary {
        records_total: records.len(),
        ..GapDecisionLedgerSummary::default()
    };
    for record in records {
        let commands_complete = command_displays_are_complete(&record.verification_commands);
        match classify_summary_bucket(record) {
            SummaryBucket::MissingArtifact => summary.missing_artifact_total += 1,
            SummaryBucket::StaticLimitation => summary.static_limitation_total += 1,
            SummaryBucket::NoAction => summary.no_action_total += 1,
            SummaryBucket::Repairable => summary.repairable_total += 1,
            SummaryBucket::Unknown => summary.unknown_total += 1,
        }
        if commands_complete && projection_eligible(record, "pr_comment") {
            summary.projection_pr_comment_eligible += 1;
        }
        if commands_complete && projection_eligible(record, "gate_candidate") {
            summary.projection_gate_candidate += 1;
        }
        if commands_complete && projection_eligible(record, "agent_packet") {
            summary.projection_agent_packet_eligible += 1;
        }
        if commands_complete && projection_eligible(record, "ripr_zero_count") {
            summary.ripr_zero_target_count += 1;
        }
        if commands_complete && projection_eligible(record, "ripr_plus_count") {
            summary.ripr_plus_target_count += 1;
        }
        if record.language_status == "preview"
            && !(commands_complete && projection_eligible(record, "gate_candidate"))
            && !(commands_complete && projection_eligible(record, "ripr_zero_count"))
            && !(commands_complete && projection_eligible(record, "ripr_plus_count"))
        {
            summary.preview_ineligible_total += 1;
        }
        if record.kind == "MissingOutputContract" {
            summary.missing_output_contract_total += 1;
        }
        match record
            .receipt
            .as_ref()
            .and_then(|receipt| receipt.movement.as_deref())
            .and_then(recognized_receipt_movement_lifecycle)
        {
            Some(RECEIPT_MOVEMENT_IMPROVED) => summary.receipt_improved_total += 1,
            Some(RECEIPT_MOVEMENT_UNCHANGED) => summary.receipt_unchanged_after_attempt_total += 1,
            _ => {}
        }
    }
    summary
}

fn validate_record(record: &GapRecord, warnings: &mut Vec<String>) {
    if record.gap_id.trim().is_empty() {
        warnings.push("gap record is missing gap_id".to_string());
    }
    if record.kind.trim().is_empty() {
        warnings.push(format!(
            "gap record {} is missing kind",
            fallback_gap_id(record)
        ));
    }
    if record.repairability == "repairable" && record.repair_route.is_none() {
        warnings.push(format!(
            "gap record {} is repairable but missing repair_route",
            fallback_gap_id(record)
        ));
    }
    if record.repairability == "repairable"
        && !command_displays_are_complete(&record.verification_commands)
    {
        warnings.push(format!(
            "gap record {} is repairable but missing verification_commands",
            fallback_gap_id(record)
        ));
    }
    if projection_eligible(record, "pr_comment")
        && record
            .anchor
            .as_ref()
            .and_then(|anchor| anchor.dedupe_fingerprint.as_deref())
            .is_none()
    {
        warnings.push(format!(
            "gap record {} is PR-comment eligible but missing anchor.dedupe_fingerprint",
            fallback_gap_id(record)
        ));
    }
    if projection_eligible(record, "gate_candidate") && !safe_gate_predicate_satisfied(record) {
        warnings.push(format!(
            "gap record {} is gate-candidate eligible but safe_gate_predicate is incomplete",
            fallback_gap_id(record)
        ));
    }
    if record.language_status == "preview"
        && (projection_eligible(record, "gate_candidate")
            || projection_eligible(record, "ripr_zero_count")
            || projection_eligible(record, "ripr_plus_count"))
    {
        warnings.push(format!(
            "gap record {} is preview evidence but eligible for gate or badge authority",
            fallback_gap_id(record)
        ));
    }
    if record.scope == "artifact_missing" && record.regeneration_commands.is_empty() {
        warnings.push(format!(
            "gap record {} has artifact_missing scope but no regeneration_commands",
            fallback_gap_id(record)
        ));
    }
    if let Some(movement) = record
        .receipt
        .as_ref()
        .and_then(|receipt| receipt.movement.as_deref())
        && !receipt_movement_is_recognized(movement)
    {
        warnings.push(format!(
            "gap record {} has unknown receipt movement `{movement}`",
            fallback_gap_id(record)
        ));
    }
}

pub(crate) fn safe_gate_predicate_satisfied(record: &GapRecord) -> bool {
    let Some(predicate) = &record.safe_gate_predicate else {
        return false;
    };
    record.language == "rust"
        && record.language_status == "stable"
        && record.scope == "pr_local"
        && matches!(record.policy_state.as_str(), "new" | "blocked")
        && record.repairability == "repairable"
        && record.repair_route.is_some()
        && command_displays_are_complete(&record.verification_commands)
        && predicate.policy_target_enabled
        && !predicate.suppressed
        && !predicate.waived
        && !predicate.acknowledged_only
        && !predicate.baseline_known
        && !predicate.preview_language
        && !predicate.static_unknown_only
}

pub(crate) fn projection_eligible(record: &GapRecord, projection: &str) -> bool {
    // RIPR-SPEC-0152: authority projections require the record's source to
    // be established candidate-current. Advisory visibility (markdown) is
    // unaffected, so base-side and unresolved records stay inspectable
    // without becoming obligations.
    if matches!(
        projection,
        "agent_packet"
            | "pr_comment"
            | "gate_candidate"
            | "ripr_zero_count"
            | "ripr_plus_count"
            | "lsp_diagnostic"
    ) && record.source_currentness.as_deref() != Some("candidate_current")
    {
        return false;
    }
    record
        .projection_eligibility
        .get(projection)
        .is_some_and(|projection| projection.eligible)
}

pub(crate) fn projection_eligible_from_value(record: &Value, projection: &str) -> bool {
    serde_json::from_value::<GapRecord>(record.clone())
        .ok()
        .is_some_and(|record| projection_eligible(&record, projection))
}

fn eligible_projection_names(record: &GapRecord) -> Vec<String> {
    record
        .projection_eligibility
        .iter()
        .filter(|(_, projection)| projection.eligible)
        .map(|(name, _)| name.clone())
        .collect()
}

fn fallback_gap_id(record: &GapRecord) -> String {
    if record.gap_id.trim().is_empty() {
        "unknown-gap".to_string()
    } else {
        record.gap_id.clone()
    }
}

mod finding_summary;
pub(crate) use finding_summary::GapFindingSummary;
mod markdown;
pub(crate) use markdown::render_gap_decision_ledger_markdown;
#[cfg(test)]
use markdown::render_record_markdown;

#[cfg(all(test, feature = "lang-python"))]
mod python_identity_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod candidate_actionable_ledger_tests;

#[cfg(test)]
mod identity_checks_tests;

#[cfg(test)]
mod source_currentness_authority_tests;
