//! Render the targeted-test before/after outcome receipt.
//!
//! `ripr outcome` compares two previously rendered RIPR static snapshots.
//! Repo-exposure snapshots are matched by seam identity; check-output snapshots
//! can also be matched by canonical gap identity. It does not run analysis or
//! mutation testing; it only reports whether static evidence moved after a
//! focused test change.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

use crate::analysis::test_grip_evidence::CONTRADICTION_DISCLOSURE;
use crate::output::markdown::code_span;

mod heads;
use heads::{OutcomeHeadIdentity, ReportedHead};
mod markdown;
mod path;
mod release_change;
mod render_json;
mod review;

pub(crate) use markdown::render_targeted_test_outcome_md;
pub(crate) use path::display_path;
use path::normalize_report_path;
#[cfg(test)]
pub(crate) use render_json::render_agent_verify_json_with_currentness;
pub(crate) use render_json::{
    render_agent_verify_json_with_bound_gap, render_targeted_test_outcome_json,
};
use review::review_attention_class;

pub(crate) const TARGETED_TEST_OUTCOME_SCHEMA_VERSION: &str = "0.1";
// #2922 PR B: version 0.2 adds the artifact content-commitment binding
// (`inputs.before_content_sha256` / `inputs.after_content_sha256`) so a
// verify result is bound to the exact artifact bytes it compared; the
// receipt path fails closed on older or newer schema versions. The shape is
// otherwise unchanged from 0.1 (#2646).
// #3027: version 0.3 corrects the pair-level `artifact_currentness` value
// domain (mixed pairs were mislabeled `dirty_worktree`; the closed
// vocabulary now names each side). A consumer dispatching on 0.2 values
// breaks, so this is a breaking family change: 0.2 documents keep their own
// version and are NOT current evidence — there is no migration path.
pub(crate) const AGENT_VERIFY_SCHEMA_VERSION: &str = "0.3";

/// The exact-bytes content commitments of the validated before/after
/// artifacts a verify result was computed from (#2922 PR B). Every canonical
/// agent-verify render carries this binding: it is the replay defense that
/// lets a downstream consumer detect artifact bytes changed after verify.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentVerifyArtifactBinding {
    pub(crate) before_content_sha256: String,
    pub(crate) after_content_sha256: String,
    /// #3056: the before/after artifact is `Historical` and was produced from
    /// a dirty worktree. Rendered only when true (additive, byte-stable
    /// otherwise).
    pub(crate) before_produced_from_dirty: bool,
    pub(crate) after_produced_from_dirty: bool,
}

/// The one gap an `agent verify --gap-id` run bound its result to: open in
/// `before_classification`, `exposed` in the after artifact (RIPR-SPEC-0310).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentVerifyBoundGap {
    pub(crate) gap_id: String,
    pub(crate) before_classification: String,
    pub(crate) after_classification: String,
    pub(crate) file: String,
    pub(crate) line: u64,
}

const SEAM_GRIP_CLASS_ORDER: &[&str] = &[
    "strongly_gripped",
    "weakly_gripped",
    "ungripped",
    "reachable_unrevealed",
    "activation_unknown",
    "propagation_unknown",
    "observation_unknown",
    "discrimination_unknown",
    "opaque",
    "intentional",
    "suppressed",
];

const EVIDENCE_STAGES: &[&str] = &["reach", "activate", "propagate", "observe", "discriminate"];

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct StaticSeamRecord {
    seam_id: String,
    seam_kind: String,
    file: String,
    line: usize,
    seam_grip_class: String,
    oracle_kind: String,
    oracle_strength: String,
    observed_values: Vec<String>,
    /// False when the source rendered a bounded projection of the values
    /// (check JSON `observed_values_total`), so a value missing from the list
    /// may still be present and value-level deltas are not established.
    observed_values_complete: bool,
    missing_discriminators: Vec<String>,
    /// Whether the source recorded a `missing_discriminators` field at all.
    /// An absent field parses to the same empty list as an explicitly empty
    /// one, but only the explicit form can establish satisfaction (#5250
    /// review: receipt guidance must not promote unrecorded to satisfied).
    missing_discriminators_present: bool,
    /// Related tests whose evidence summary names the analysis layer's
    /// static-contradiction disclosure (#7007): each entry is
    /// `{name}: {summary}`. Rendered from the snapshot's capped
    /// `related_tests` projection, so this list can miss a contradicted
    /// test ranked outside it.
    contradicted_related_tests: Vec<String>,
    /// #7007 review: the producer-owned contradiction count over the FULL
    /// related set, when the snapshot records it. `None` means the source
    /// did not record the field, which establishes nothing either way —
    /// a positive count is the completeness authority that keeps the gate
    /// closed when the rendered subset omits the contradicted test.
    statically_contradicted_related_tests: Option<usize>,
    evidence_source: String,
    evidence_path: BTreeMap<String, StaticEvidenceStage>,
    related_tests_total: usize,
}

/// The minimal fact set a targeted rerun owns. This deliberately contains
/// analysis facts rather than rendered outcome JSON, so the rerun command can
/// reuse the same static-movement rules without treating a report as input
/// evidence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TargetedRerunStaticSeam {
    pub(crate) seam_id: String,
    pub(crate) seam_kind: String,
    pub(crate) file: String,
    pub(crate) line: usize,
    pub(crate) static_class: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TargetedRerunMovement {
    pub(crate) state: &'static str,
    pub(crate) before_seam_count: usize,
    pub(crate) matched_seam_count: usize,
    pub(crate) limitation: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct StaticEvidenceStage {
    state: String,
    confidence: String,
    summary: String,
}

struct TargetedOutcomeEvidenceDelta<'a> {
    stage_deltas: [&'a Option<TargetedTestOutcomeStageDelta>; 5],
    observed_values_added: &'a [String],
    observed_values_removed: &'a [String],
    missing_discriminators_resolved: &'a [String],
    missing_discriminators_reopened: &'a [String],
    oracle_strength_delta: Option<&'a str>,
    related_test_delta: isize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TargetedTestOutcomeReport {
    before_path: String,
    after_path: String,
    /// The repository head each compared snapshot reports, when it carries
    /// one (#6031). A head-carrying pair that disagrees renders the
    /// mismatch in the receipt itself instead of leaving it on stderr only.
    heads: OutcomeHeadIdentity,
    /// Set when the snapshots show they came from different ripr releases.
    release_change: Option<String>,
    before_counts: BTreeMap<String, usize>,
    after_counts: BTreeMap<String, usize>,
    moved: Vec<TargetedTestOutcomeMovement>,
    unchanged: Vec<TargetedTestOutcomeMovement>,
    regressed: Vec<TargetedTestOutcomeMovement>,
    new: Vec<TargetedTestOutcomeSeam>,
    removed: Vec<TargetedTestOutcomeSeam>,
    /// #14139: ids of the seams excluded from both sides before matching
    /// because either snapshot withheld them by an owner opt-out: every id a
    /// snapshot names in `owner_opt_outs.seam_ids`, plus every seam whose
    /// `owner` a snapshot names in `owner_opt_outs.owners` (adding the
    /// attribute line moves the owner's offset-derived ids). Sorted. Such a
    /// seam never reads as removed (resolved) or new; the reports disclose
    /// them instead.
    owner_opt_out_seam_ids: Vec<String>,
    /// The withheld owners either snapshot names, sorted.
    owner_opt_out_owners: Vec<String>,
    /// #22429: ids withheld from movement comparison because the id repeats
    /// on either snapshot of a bound comparison: a dropped twin must not pair
    /// with a different finding. Sorted. Disclosed like the owner opt-outs
    /// (each document names them and the side that repeated each id), and
    /// such a seam is compared nowhere, so it never reads as removed
    /// (resolved) or new either.
    duplicate_excluded_seam_ids: Vec<String>,
    /// The side (`before`, `after`) that repeated each excluded id, sorted.
    duplicate_excluded_sides: BTreeMap<String, Vec<&'static str>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TargetedTestOutcomeMovement {
    seam_id: String,
    seam_kind: String,
    file: String,
    line: usize,
    before: String,
    after: String,
    direction: String,
    gap_movement: String,
    evidence_delta: Vec<String>,
    evidence_source: String,
    reach_delta: Option<TargetedTestOutcomeStageDelta>,
    activate_delta: Option<TargetedTestOutcomeStageDelta>,
    propagate_delta: Option<TargetedTestOutcomeStageDelta>,
    observe_delta: Option<TargetedTestOutcomeStageDelta>,
    discriminate_delta: Option<TargetedTestOutcomeStageDelta>,
    observed_values_added: Vec<String>,
    observed_values_removed: Vec<String>,
    missing_discriminators_resolved: Vec<String>,
    missing_discriminators_reopened: Vec<String>,
    oracle_strength_delta: Option<String>,
    related_test_delta: isize,
    no_movement_reason: Option<String>,
    /// #5250: the after-side signals receipt guidance needs so it can name
    /// the remaining gate instead of repeating a satisfied discriminator
    /// instruction when the class did not move but the evidence did.
    /// `after_missing_discriminators` is `None` when the after snapshot did
    /// not record the field: only an explicitly present (possibly empty)
    /// list can establish satisfaction. `after_discriminate_state` carries
    /// the after-side discriminate leg separately because an empty missing
    /// list does not imply a strong oracle: several seam kinds never name
    /// missing discriminators while their discriminate leg stays weak.
    /// `None` means the leg was not recorded. Legs absent from the after
    /// record render as `stage (not recorded)` in `after_open_legs` rather
    /// than being silently dropped.
    after_missing_discriminators: Option<Vec<String>>,
    after_discriminate_state: Option<String>,
    after_open_legs: Vec<String>,
    /// #7007: the after evidence set's statically contradicted related
    /// tests, each `{name}: {summary}`. While one remains, the gap cannot
    /// be reported closed and the receipt names the contradiction.
    after_contradicted_related_tests: Vec<String>,
    /// #7007 review: the producer count behind those names (`None` when the
    /// snapshot did not record it). When it exceeds the named entries, the
    /// rendered subset omitted a contradicted test and the receipt says so
    /// by count instead of staying silent.
    after_contradicted_test_count: Option<usize>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TargetedTestOutcomeStageDelta {
    before_state: Option<String>,
    after_state: Option<String>,
    before_confidence: Option<String>,
    after_confidence: Option<String>,
    before_summary: Option<String>,
    after_summary: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TargetedTestOutcomeSeam {
    seam_id: String,
    seam_kind: String,
    file: String,
    line: usize,
    grip_class: String,
    /// #7007 review: a seam that exists only in the after snapshot carries
    /// its contradiction disclosure here, so the weak/unknown section can
    /// surface it the same way it does for moved seams.
    contradicted_related_tests: Vec<String>,
    statically_contradicted_related_tests: Option<usize>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct TargetedTestOutcomeGapSummary {
    closed: usize,
    opened: usize,
    strengthened: usize,
    weakened: usize,
    unchanged: usize,
    new: usize,
    removed: usize,
    changed: usize,
}

pub(crate) fn targeted_test_outcome_report_from_json(
    before_json: &str,
    after_json: &str,
    before_path: String,
    after_path: String,
    focus_seam_id: Option<&str>,
) -> Result<TargetedTestOutcomeReport, String> {
    let before = parse_snapshot_json(before_json, "before", &before_path)?;
    let before_snapshot = parse_static_snapshot(&before)?;
    let after = parse_snapshot_json(after_json, "after", &after_path)?;
    let after_snapshot = parse_static_snapshot(&after)?;
    let heads = OutcomeHeadIdentity {
        before: ReportedHead::read(&before),
        after: ReportedHead::read(&after),
    };
    let mut report = build_targeted_test_outcome_report_from_snapshots(
        before_snapshot,
        after_snapshot,
        before_path,
        after_path,
        heads,
        focus_seam_id,
    )?;
    report.release_change = release_change::release_change(&before, &after);
    Ok(report)
}

/// Agent verification supplies the heads validated by its artifact contract.
/// Advisory head fields in check JSON have no authority on this route.
pub(crate) fn targeted_test_outcome_report_from_json_with_heads(
    before_json: &str,
    after_json: &str,
    before_path: String,
    after_path: String,
    before_head: Option<String>,
    after_head: Option<String>,
    focus_seam_id: Option<&str>,
) -> Result<TargetedTestOutcomeReport, String> {
    let heads = OutcomeHeadIdentity {
        before: before_head.map_or(ReportedHead::Absent, ReportedHead::Commit),
        after: after_head.map_or(ReportedHead::Absent, ReportedHead::Commit),
    };
    let before = parse_repo_exposure_static_snapshot(before_json, "before", &before_path)?;
    let after = parse_repo_exposure_static_snapshot(after_json, "after", &after_path)?;
    build_targeted_test_outcome_report_from_snapshots(
        before,
        after,
        before_path,
        after_path,
        heads,
        focus_seam_id,
    )
}

/// Compare explicit static before evidence with current targeted-rerun facts.
///
/// The caller must supply the prior artifact explicitly.  A missing selected
/// seam or an unsupported snapshot is an error so the caller can render a
/// named limitation rather than infer movement.
pub(crate) fn targeted_rerun_movement_from_json(
    before_json: &str,
    current: &[TargetedRerunStaticSeam],
) -> Result<TargetedRerunMovement, String> {
    let before = parse_rerun_before_static_seams(before_json)?;
    let current = current
        .iter()
        .map(|seam| StaticSeamRecord {
            seam_id: seam.seam_id.clone(),
            seam_kind: seam.seam_kind.clone(),
            file: seam.file.clone(),
            line: seam.line,
            seam_grip_class: seam.static_class.clone(),
            oracle_kind: "unknown".to_string(),
            oracle_strength: "unknown".to_string(),
            observed_values: Vec::new(),
            observed_values_complete: true,
            missing_discriminators: Vec::new(),
            // Synthetic current facts carry no source list: never present.
            missing_discriminators_present: false,
            statically_contradicted_related_tests: None,
            contradicted_related_tests: Vec::new(),
            evidence_source: "targeted_rerun_current".to_string(),
            evidence_path: BTreeMap::new(),
            related_tests_total: 0,
        })
        .collect::<Vec<_>>();
    let empty_excluded = BTreeSet::new();
    let before_by_id = targeted_outcome_seams_by_id(&before, "before", &empty_excluded)?;
    let current_by_id = targeted_outcome_seams_by_id(&current, "current", &empty_excluded)?;
    if current_by_id.is_empty() {
        return Err("targeted rerun selected no current seams".to_string());
    }
    let missing = current_by_id
        .keys()
        .filter(|seam_id| !before_by_id.contains_key(*seam_id))
        .cloned()
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        return Err(format!(
            "before artifact does not contain selected seam_id(s): {}",
            missing.join(", ")
        ));
    }

    let mut has_improvement = false;
    let mut all_closed = true;
    for (seam_id, after) in &current_by_id {
        let before = before_by_id
            .get(seam_id)
            .ok_or_else(|| format!("before artifact lost selected seam_id `{seam_id}`"))?;
        let movement = targeted_test_outcome_movement(before, after);
        match movement.gap_movement.as_str() {
            "closed" => has_improvement = true,
            "improved" => {
                has_improvement = true;
                all_closed = false;
            }
            "unchanged" => all_closed = false,
            "regressed" | "opened" => {
                return Ok(TargetedRerunMovement {
                    state: "regressed",
                    before_seam_count: before_by_id.len(),
                    matched_seam_count: current_by_id.len(),
                    limitation: None,
                });
            }
            _ => {
                return Ok(TargetedRerunMovement {
                    state: "limited",
                    before_seam_count: before_by_id.len(),
                    matched_seam_count: current_by_id.len(),
                    limitation: Some(format!(
                        "selected seam_id `{seam_id}` changed from {} to {} without an ordered static movement",
                        movement.before, movement.after
                    )),
                });
            }
        }
    }
    Ok(TargetedRerunMovement {
        state: if all_closed {
            "closed"
        } else if has_improvement {
            "improved"
        } else {
            "unchanged"
        },
        before_seam_count: before_by_id.len(),
        matched_seam_count: current_by_id.len(),
        limitation: None,
    })
}

fn parse_rerun_before_static_seams(json: &str) -> Result<Vec<StaticSeamRecord>, String> {
    let value: Value = serde_json::from_str(json)
        .map_err(|err| format!("--before file is not valid JSON ({err}); pass a file written by `ripr rerun --json` or `ripr check --format repo-exposure-json`"))?;
    if value.get("schema_version").and_then(Value::as_str) == Some("ripr-targeted-rerun-v1") {
        let seams = value
            .get("seams")
            .and_then(Value::as_array)
            .ok_or_else(|| "targeted rerun before artifact is missing `seams` array".to_string())?;
        return seams
            .iter()
            .map(|seam| {
                Ok(StaticSeamRecord {
                    seam_id: optional_json_string(Some(seam), "seam_id").ok_or_else(|| {
                        "targeted rerun seam is missing string `seam_id`".to_string()
                    })?,
                    seam_kind: optional_json_string(Some(seam), "seam_kind")
                        .unwrap_or_else(|| "unknown".to_string()),
                    file: optional_json_string(Some(seam), "file")
                        .map(|path| normalize_report_path(&path))
                        .ok_or_else(|| {
                            "targeted rerun seam is missing string `file`".to_string()
                        })?,
                    line: optional_json_usize(Some(seam), "line").ok_or_else(|| {
                        "targeted rerun seam is missing numeric `line`".to_string()
                    })?,
                    seam_grip_class: optional_json_string(Some(seam), "static_class").ok_or_else(
                        || "targeted rerun seam is missing string `static_class`".to_string(),
                    )?,
                    oracle_kind: "unknown".to_string(),
                    oracle_strength: "unknown".to_string(),
                    observed_values: Vec::new(),
                    observed_values_complete: true,
                    missing_discriminators: Vec::new(),
                    // The minimal rerun shape records no missing list.
                    missing_discriminators_present: false,
                    statically_contradicted_related_tests: None,
                    contradicted_related_tests: Vec::new(),
                    evidence_source: "targeted_rerun_before".to_string(),
                    evidence_path: BTreeMap::new(),
                    related_tests_total: 0,
                })
            })
            .collect();
    }
    // A seam the before snapshot withheld is absent from it, so a selected
    // current seam with that id is refused below as missing, never matched.
    parse_repo_exposure_static_snapshot(json, "before", "--before").map(|snapshot| snapshot.seams)
}

/// One parsed static snapshot: its comparable seams, each repo seam's
/// `owner`, and what it withheld by an owner opt-out (#14139).
#[derive(Default)]
struct StaticSnapshot {
    seams: Vec<StaticSeamRecord>,
    /// `seam_id` -> `owner` for repo-exposure seams that record an owner.
    seam_owners: BTreeMap<String, String>,
    owner_opt_outs: SnapshotOwnerOptOuts,
}

/// The ids and owners one snapshot withheld by an owner opt-out.
#[derive(Default)]
pub(crate) struct SnapshotOwnerOptOuts {
    pub(crate) seam_ids: BTreeSet<String>,
    pub(crate) owners: BTreeSet<String>,
}

fn json_string_set(value: Option<&Value>) -> Option<BTreeSet<String>> {
    value.and_then(Value::as_array).and_then(|items| {
        items
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect::<Option<BTreeSet<String>>>()
    })
}

/// The one reader of an `owner_opt_outs` disclosure (#14139), shared by
/// `ripr outcome` and the baseline delta (#14898). `None` unless it names
/// every withheld seam (`withheld` equals the `seam_ids` count) and at least
/// one owner: otherwise a withheld seam cannot be told from a removed one.
pub(crate) fn owner_opt_out_disclosure(disclosure: &Value) -> Option<SnapshotOwnerOptOuts> {
    let withheld = disclosure.get("withheld").and_then(Value::as_u64)?;
    let seam_ids = json_string_set(disclosure.get("seam_ids"))?;
    let owners = json_string_set(disclosure.get("owners"))?;
    (u64::try_from(seam_ids.len()).ok() == Some(withheld) && !owners.is_empty())
        .then_some(SnapshotOwnerOptOuts { seam_ids, owners })
}

/// What a repo-exposure snapshot withheld by an owner opt-out (#14139), read
/// from `owner_opt_outs`. Fail closed: a disclosure that does not name every
/// withheld seam id and at least one withheld owner cannot tell a withheld
/// seam from a removed one, so the comparison is refused rather than guessed.
fn repo_exposure_owner_opt_outs(value: &Value) -> Result<SnapshotOwnerOptOuts, String> {
    let Some(disclosure) = value.get("owner_opt_outs") else {
        return Ok(SnapshotOwnerOptOuts::default());
    };
    match owner_opt_out_disclosure(disclosure) {
        Some(opt_outs) => Ok(opt_outs),
        None => Err(
            "static snapshot withholds seams by owner opt-out (`owner_opt_outs`) without naming every withheld seam in `owner_opt_outs.seam_ids` and its owners in `owner_opt_outs.owners`, so a withheld seam cannot be told from a removed one; regenerate the snapshot with this ripr's `ripr check --format repo-exposure-json`, then compare"
                .to_string(),
        ),
    }
}

/// `seam_id` -> `owner` for the repo-exposure seams that record a string
/// `owner` (the seam's own key, the same on both sides of a comparison).
fn repo_exposure_seam_owners(seams: &[Value]) -> BTreeMap<String, String> {
    seams
        .iter()
        .filter_map(|seam| {
            let id = seam
                .get("evidence_record")
                .and_then(|record| record.get("seam_id"))
                .and_then(Value::as_str)
                .or_else(|| seam.get("seam_id").and_then(Value::as_str))?;
            let owner = seam.get("owner").and_then(Value::as_str)?;
            Some((id.to_owned(), owner.to_owned()))
        })
        .collect()
}

fn parse_repo_exposure_static_snapshot(
    json: &str,
    role: &str,
    path: &str,
) -> Result<StaticSnapshot, String> {
    parse_static_snapshot(&parse_snapshot_json(json, role, path)?)
}

fn parse_snapshot_json(json: &str, role: &str, path: &str) -> Result<Value, String> {
    let mut value: Value = serde_json::from_str(json).map_err(|err| {
        format!(
            "{role} snapshot {path} is not valid JSON: {err}; regenerate it with the same command as the other snapshot, either `ripr check --format repo-exposure-json` or `ripr check --json`, so both sides use one format"
        )
    })?;
    // A `json-terse` file codes and indexes repeated text; read it as `json`.
    crate::output::json::restore_terse_document(&mut value)
        .map_err(|err| format!("{role} snapshot {path}: {err}"))?;
    Ok(value)
}

fn parse_static_snapshot(value: &Value) -> Result<StaticSnapshot, String> {
    if let Some(seams) = value.get("seams").and_then(Value::as_array) {
        // #12108: a pilot file whose seams[] the byte budget cut lists only
        // some seams, so a seam missing from it would read as removed or
        // fixed. Refuse it rather than compare.
        let cut = crate::output::repo_exposure::seam_limit_cut_controls(value);
        if crate::output::repo_exposure::is_byte_bounded_repo_exposure(value) {
            if !cut.is_empty() {
                // #12226: cut both ways; name every control in this first refusal.
                let controls = crate::output::repo_exposure::byte_and_seam_cut_controls(&cut);
                return Err(format!(
                    "static snapshot is a byte-bounded and seam-limited repo-exposure file (`ripr pilot` cut its seams[] by {}, so a missing seam cannot be read as removed; {})",
                    controls.join(" and "),
                    crate::output::repo_exposure::seam_limit_cut_repair(&controls)
                ));
            }
            return Err(
                "static snapshot is a byte-bounded repo-exposure file (`ripr pilot` cut its seams[] to RIPR_PILOT_REPO_EXPOSURE_BYTES, so a missing seam cannot be read as removed; rerun `ripr pilot` with RIPR_PILOT_REPO_EXPOSURE_BYTES=0, or produce the snapshot with `ripr check --format repo-exposure-json`, then compare)"
                    .to_string(),
            );
        }
        // #12150: a seam-capped file is a prefix of the inventory, so a seam
        // missing from it is unobserved, not removed. Same shared owner.
        if !cut.is_empty() {
            return Err(format!(
                "static snapshot is a seam-limited repo-exposure file (its seams[] is a prefix of the inventory cut by {}, so a missing seam cannot be read as removed; {})",
                cut.join(" and "),
                crate::output::repo_exposure::seam_limit_cut_repair(&cut)
            ));
        }
        let owner_opt_outs = repo_exposure_owner_opt_outs(value)?;
        return Ok(StaticSnapshot {
            seams: parse_repo_exposure_seams(seams)?,
            seam_owners: repo_exposure_seam_owners(seams),
            owner_opt_outs,
        });
    }
    if let Some(findings) = value.get("findings").and_then(Value::as_array) {
        // Check output keeps a withheld finding listed (`withheld_by`), so
        // nothing disappears from it.
        return Ok(StaticSnapshot {
            seams: parse_check_output_findings(findings)?,
            ..StaticSnapshot::default()
        });
    }

    Err("static snapshot JSON is missing repo-exposure `seams` array or check-output `findings` array; regenerate it with the same command as the other snapshot, either `ripr check --format repo-exposure-json` or `ripr check --json`, so both sides use one format".to_string())
}

fn parse_repo_exposure_seams(seams: &[Value]) -> Result<Vec<StaticSeamRecord>, String> {
    let mut records = Vec::new();
    for seam in seams {
        let evidence_record = seam
            .get("evidence_record")
            .filter(|value| value.is_object());
        let location = evidence_record
            .and_then(|record| record.get("location"))
            .filter(|value| value.is_object());
        let seam_id = optional_json_string(evidence_record, "seam_id")
            .or_else(|| optional_json_string(Some(seam), "seam_id"))
            .ok_or_else(|| "repo exposure seam is missing string field `seam_id`; regenerate the snapshot with `ripr check --format repo-exposure-json`".to_string())?;
        let seam_kind = optional_json_string(evidence_record, "seam_kind")
            .or_else(|| optional_json_string(Some(seam), "kind"))
            .ok_or_else(|| "repo exposure seam is missing string field `kind`; regenerate the snapshot with `ripr check --format repo-exposure-json`".to_string())?;
        let file = optional_json_string(location, "file")
            .or_else(|| optional_json_string(Some(seam), "file"))
            .map(|path| normalize_report_path(&path))
            .ok_or_else(|| "repo exposure seam is missing string field `file`; regenerate the snapshot with `ripr check --format repo-exposure-json`".to_string())?;
        let line = optional_json_usize(location, "line")
            .or_else(|| optional_json_usize(Some(seam), "line"))
            .ok_or_else(|| "repo exposure seam is missing numeric field `line`; regenerate the snapshot with `ripr check --format repo-exposure-json`".to_string())?;
        let seam_grip_class = optional_json_string(evidence_record, "grip_class")
            .or_else(|| optional_json_string(Some(seam), "grip_class"))
            .ok_or_else(|| "repo exposure seam is missing string field `grip_class`; regenerate the snapshot with `ripr check --format repo-exposure-json`".to_string())?;
        let oracle_source = match evidence_record {
            Some(record) if record.get("related_tests").is_some() => record,
            _ => seam,
        };
        let (oracle_kind, oracle_strength) = strongest_related_oracle(oracle_source);
        records.push(StaticSeamRecord {
            seam_id,
            seam_kind,
            file,
            line,
            seam_grip_class,
            oracle_kind,
            oracle_strength,
            observed_values: evidence_record_values_or_legacy(
                evidence_record,
                seam,
                "observed_values",
                observed_value_strings,
            ),
            observed_values_complete: true,
            // The consulted source wins for both the list and presence (and
            // presence additionally requires a well-formed string array):
            // the evidence record when it names the key, else the seam.
            missing_discriminators: {
                let consulted = consulted_missing_discriminators_source(evidence_record, seam);
                missing_discriminator_strings(consulted)
            },
            missing_discriminators_present: {
                let consulted = consulted_missing_discriminators_source(evidence_record, seam);
                missing_discriminators_well_formed(consulted)
            },
            contradicted_related_tests: contradicted_related_tests(oracle_source),
            statically_contradicted_related_tests: optional_json_usize(
                evidence_record,
                "statically_contradicted_related_tests",
            ),
            evidence_source: if evidence_record.is_some() {
                "evidence_record".to_string()
            } else {
                "legacy_fields".to_string()
            },
            evidence_path: evidence_path_stages(evidence_record),
            related_tests_total: related_tests_total(evidence_record, seam),
        });
    }
    Ok(records)
}

fn parse_check_output_findings(findings: &[Value]) -> Result<Vec<StaticSeamRecord>, String> {
    let records: Vec<StaticSeamRecord> = findings
        .iter()
        .filter_map(static_seam_record_from_check_finding)
        .collect();
    // Check-output findings are matched by canonical gap id. When a snapshot
    // has findings but none carries one (preview-language check output
    // without an id — Rust findings carry one), an empty comparison would
    // read as "nothing moved"; refuse instead so the receipt cannot hide
    // real movement.
    if records.is_empty() && !findings.is_empty() {
        return Err(format!(
            "check-output snapshot has {} finding(s) but none carries a canonical gap id, so `ripr outcome` cannot match them; for Rust, capture both snapshots with `ripr check --format repo-exposure-json` instead; preview-language findings (Python, TypeScript) without a canonical gap id have no comparable outcome receipt",
            findings.len()
        ));
    }
    Ok(records)
}

fn static_seam_record_from_check_finding(finding: &Value) -> Option<StaticSeamRecord> {
    let canonical_gap_id = string_at_path(
        finding,
        &[
            &["canonical_gap_id"],
            &["canonical_gap", "id"],
            &["python_repair_card", "canonical_gap_id"],
            &["typescript_repair_packet", "canonical_gap_id"],
        ],
    )
    .map(str::to_string)
    .or_else(|| typescript_finding_gap_id(finding))?;
    let canonical_gap = finding
        .get("canonical_gap")
        .filter(|value| value.is_object());
    let seam_kind = string_at_path(
        finding,
        &[
            &["canonical_gap", "behavior_kind"],
            &["probe", "family"],
            &["python_repair_card", "source"],
            &["typescript_repair_packet", "repair_kind"],
        ],
    )
    .unwrap_or("unknown");
    let file = string_at_path(
        finding,
        &[
            &["canonical_gap", "file"],
            &["probe", "file"],
            &["python_repair_card", "suggested_location", "source_file"],
            &["typescript_repair_packet", "file"],
        ],
    )
    .map(normalize_report_path)
    .unwrap_or_else(|| "unknown".to_string());
    let line = usize_at_path(finding, &[&["probe", "line"]]).unwrap_or(0);
    let classification =
        string_at_path(finding, &[&["classification"]]).unwrap_or("static_unknown");
    let (oracle_kind, oracle_strength) = strongest_related_oracle(finding);
    let evidence_path = check_output_ripr_stages(finding);
    let related_tests_total = related_tests_total(None, finding);
    let (observed_values, observed_values_decoded) = check_output_observed_values(finding);
    let missing_discriminators = missing_discriminator_strings(finding);
    // A well-formed empty array is recorded (and satisfiable); a missing key
    // or a malformed value is unrecorded, never `[]` promoted to satisfied.
    let missing_discriminators_present = missing_discriminators_well_formed(finding);

    Some(StaticSeamRecord {
        seam_id: canonical_gap_id,
        seam_kind: canonical_gap
            .and_then(|gap| optional_json_string(Some(gap), "behavior_kind"))
            .unwrap_or_else(|| seam_kind.to_string()),
        file,
        line,
        seam_grip_class: grip_class_from_check_classification(classification).to_string(),
        oracle_kind,
        oracle_strength,
        observed_values,
        observed_values_complete: observed_values_decoded
            && finding.get("observed_values_total").is_none(),
        missing_discriminators,
        missing_discriminators_present,
        contradicted_related_tests: contradicted_related_tests(finding),
        statically_contradicted_related_tests: None,
        evidence_source: "check_output_finding".to_string(),
        evidence_path,
        related_tests_total,
    })
}

/// A TypeScript finding carries its canonical gap id only inside
/// `typescript_repair_packet`, which is emitted only while the finding is
/// repair-ready. A gap that a new test closed reads `exposed` and has no
/// packet, so without this fallback it would drop out of the after snapshot
/// and read as removed instead of closed (#4690). The packet derives the id
/// from the finding id alone (`typescript_canonical_gap_id`), so deriving it
/// here yields the same id on both sides of a comparison. An
/// unsupported-syntax diagnostic names no analyzed behavior, so it is never
/// promoted to a comparable gap.
fn typescript_finding_gap_id(finding: &Value) -> Option<String> {
    if finding.get("language").and_then(Value::as_str) != Some("typescript") {
        return None;
    }
    if finding.get("static_limit_kind").and_then(Value::as_str) == Some("unsupported_syntax") {
        return None;
    }
    let id = finding
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| id.starts_with("probe:") && !id.contains("_unsupported_syntax:"))?;
    Some(crate::output::typescript_packet_projection::typescript_canonical_gap_id(id))
}

/// The slice form the unit tests drive: snapshots that withheld nothing.
#[cfg(test)]
fn build_targeted_test_outcome_report(
    before: &[StaticSeamRecord],
    after: &[StaticSeamRecord],
    before_path: String,
    after_path: String,
    heads: OutcomeHeadIdentity,
    focus_seam_id: Option<&str>,
) -> Result<TargetedTestOutcomeReport, String> {
    build_targeted_test_outcome_report_from_snapshots(
        StaticSnapshot {
            seams: before.to_vec(),
            ..StaticSnapshot::default()
        },
        StaticSnapshot {
            seams: after.to_vec(),
            ..StaticSnapshot::default()
        },
        before_path,
        after_path,
        heads,
        focus_seam_id,
    )
}

fn build_targeted_test_outcome_report_from_snapshots(
    before: StaticSnapshot,
    after: StaticSnapshot,
    before_path: String,
    after_path: String,
    heads: OutcomeHeadIdentity,
    focus_seam_id: Option<&str>,
) -> Result<TargetedTestOutcomeReport, String> {
    // #14139: a seam withheld on either side is excluded from both, so the
    // opted-out owner's seams are neither removed nor new nor counted. Match
    // by id and by owner: a seam id hashes its byte offset, so inserting the
    // attribute line gives the owner's seams new ids on the withheld side.
    let withheld_owners: BTreeSet<String> = before
        .owner_opt_outs
        .owners
        .union(&after.owner_opt_outs.owners)
        .cloned()
        .collect();
    // Same-named owners (cfg-gated twins, say) are told apart by a `#<n>`
    // suffix (`#L<start_line>` before #18075), and an edit that adds or
    // removes a twin renumbers it, so the withheld owner's old key may name
    // no seam. Key every
    // withheld owner by its base (suffix stripped when present) and exclude
    // every seam whose owner shares that base on both sides. An unsuffixed
    // withheld owner also reaches suffixed seams on the other side: one edit
    // can delete a twin (so the survivor loses its suffix) and skip the
    // survivor. This also excludes the twin, which is the conservative
    // direction (disclosed, never read as resolved).
    let withheld_bases: BTreeSet<&str> = withheld_owners
        .iter()
        .map(|owner| duplicate_owner_base(owner).unwrap_or(owner.as_str()))
        .collect();
    let mut withheld: BTreeSet<String> = before
        .owner_opt_outs
        .seam_ids
        .union(&after.owner_opt_outs.seam_ids)
        .cloned()
        .collect();
    let mut keep = |snapshot: StaticSnapshot| -> Vec<StaticSeamRecord> {
        let StaticSnapshot {
            seams, seam_owners, ..
        } = snapshot;
        seams
            .into_iter()
            .filter(|seam| {
                let owner_withheld = seam_owners.get(&seam.seam_id).is_some_and(|owner| {
                    withheld_owners.contains(owner)
                        || withheld_bases
                            .contains(duplicate_owner_base(owner).unwrap_or(owner.as_str()))
                });
                if owner_withheld {
                    withheld.insert(seam.seam_id.clone());
                }
                !owner_withheld && !withheld.contains(&seam.seam_id)
            })
            .collect()
    };
    let before = keep(before);
    let after = keep(after);
    let (before, after) = (before.as_slice(), after.as_slice());
    let duplicate_excluded_sides =
        targeted_outcome_duplicate_seams_excluded_from_movement(before, after, focus_seam_id)?;
    let excluded_duplicate_seam_ids: BTreeSet<String> =
        duplicate_excluded_sides.keys().cloned().collect();
    let before_by_id =
        targeted_outcome_seams_by_id(before, "before", &excluded_duplicate_seam_ids)?;
    let after_by_id = targeted_outcome_seams_by_id(after, "after", &excluded_duplicate_seam_ids)?;
    let mut moved = Vec::new();
    let mut unchanged = Vec::new();
    let mut regressed = Vec::new();
    let mut removed = Vec::new();

    for (seam_id, before_seam) in &before_by_id {
        match after_by_id.get(seam_id) {
            Some(after_seam) => {
                let movement = targeted_test_outcome_movement(before_seam, after_seam);
                if movement.before == movement.after {
                    unchanged.push(movement);
                } else if targeted_outcome_grip_rank(&movement.after)
                    < targeted_outcome_grip_rank(&movement.before)
                {
                    regressed.push(movement);
                } else {
                    moved.push(movement);
                }
            }
            None => removed.push(targeted_test_outcome_seam(before_seam)),
        }
    }

    let mut new = Vec::new();
    for (seam_id, after_seam) in &after_by_id {
        if !before_by_id.contains_key(seam_id) {
            new.push(targeted_test_outcome_seam(after_seam));
        }
    }

    Ok(TargetedTestOutcomeReport {
        before_path,
        after_path,
        heads,
        release_change: None,
        before_counts: targeted_outcome_class_counts(before),
        after_counts: targeted_outcome_class_counts(after),
        moved,
        unchanged,
        regressed,
        new,
        removed,
        owner_opt_out_seam_ids: withheld.into_iter().collect(),
        owner_opt_out_owners: withheld_owners.into_iter().collect(),
        duplicate_excluded_seam_ids: excluded_duplicate_seam_ids.into_iter().collect(),
        duplicate_excluded_sides,
    })
}

/// The base key of an owner id that `disambiguate_duplicate_symbol_ids`
/// suffixed with a `#<ordinal>` (or, in artifacts from before #18075, a
/// `#L<start_line>`), or `None` when the id carries no suffix.
pub(crate) fn duplicate_owner_base(owner: &str) -> Option<&str> {
    let (base, suffix) = owner.rsplit_once('#')?;
    let digits = suffix.strip_prefix('L').unwrap_or(suffix);
    (!base.is_empty() && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        .then_some(base)
}

/// The `owner_opt_outs` disclosure an outcome or verify document adds when
/// either snapshot withheld seams (#14139); `None` otherwise, so every other
/// document is unchanged.
fn outcome_owner_opt_outs_json(report: &TargetedTestOutcomeReport) -> Option<Value> {
    (!report.owner_opt_out_seam_ids.is_empty()).then(|| {
        serde_json::json!({
            "withheld": report.owner_opt_out_seam_ids.len(),
            "reason": crate::analysis::owner_opt_out::OwnerOptOutReason::MutantsSkip.as_str(),
            "seam_ids": report.owner_opt_out_seam_ids,
            "owners": report.owner_opt_out_owners,
            "excluded_from": "both_snapshots",
        })
    })
}

/// The one-line prose disclosure for the same exclusion.
fn outcome_owner_opt_outs_line(report: &TargetedTestOutcomeReport) -> Option<String> {
    let count = report.owner_opt_out_seam_ids.len();
    (count != 0).then(|| {
        format!(
            "Withheld by owner opt-out ({}): {count} {} excluded from both snapshots; not counted as removed, resolved or new.",
            crate::analysis::owner_opt_out::OwnerOptOutReason::MutantsSkip.as_str(),
            if count == 1 { "seam" } else { "seams" },
        )
    })
}

/// The duplicate-exclusion disclosure an outcome or verify document adds when
/// a bound comparison withheld duplicated non-focus seam ids (#22429); `None`
/// otherwise, so every other document is unchanged. Names each excluded id
/// and the side that repeated it, and states that those seams are not
/// compared, so the `before`/`after` counts reconcile with the movement
/// buckets.
fn outcome_duplicate_seams_excluded_json(report: &TargetedTestOutcomeReport) -> Option<Value> {
    (!report.duplicate_excluded_seam_ids.is_empty()).then(|| {
        serde_json::json!({
            "excluded": report.duplicate_excluded_seam_ids.len(),
            "seam_ids": report.duplicate_excluded_seam_ids,
            "repeated_on": report.duplicate_excluded_sides,
            "excluded_from": "movement_comparison",
        })
    })
}

/// The prose disclosure for the same exclusion: names each id, the side that
/// repeated it, and that the seam was not compared.
fn outcome_duplicate_seams_excluded_line(report: &TargetedTestOutcomeReport) -> Option<String> {
    let count = report.duplicate_excluded_seam_ids.len();
    (count != 0).then(|| {
        let named = report
            .duplicate_excluded_seam_ids
            .iter()
            .map(|seam_id| {
                let sides = report
                    .duplicate_excluded_sides
                    .get(seam_id)
                    .map(|sides| sides.join(" and "))
                    .unwrap_or_else(|| "no snapshot".to_string());
                format!("{} (repeated on {sides})", code_span(seam_id))
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "Duplicate seam ids ({count} {}) excluded from movement comparison and not compared; not counted as removed, resolved or new: {named}.",
            if count == 1 { "seam" } else { "seams" },
        )
    })
}

fn targeted_outcome_seam_ids_listed_more_than_once(seams: &[StaticSeamRecord]) -> BTreeSet<String> {
    let mut counts = BTreeMap::new();
    for seam in seams {
        *counts.entry(seam.seam_id.as_str()).or_insert(0usize) += 1;
    }
    counts
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(seam_id, _)| seam_id.to_string())
        .collect()
}

/// Non-focus seam ids repeated on either snapshot are withheld from movement
/// comparison so a dropped twin cannot be paired with a different finding.
/// Each entry's value names the snapshot side(s) that repeated the id, so the
/// disclosure can say where the twins were.
fn targeted_outcome_duplicate_seams_excluded_from_movement(
    before: &[StaticSeamRecord],
    after: &[StaticSeamRecord],
    focus_seam_id: Option<&str>,
) -> Result<BTreeMap<String, Vec<&'static str>>, String> {
    let Some(focus) = focus_seam_id else {
        return Ok(BTreeMap::new());
    };
    let before_dups = targeted_outcome_seam_ids_listed_more_than_once(before);
    let after_dups = targeted_outcome_seam_ids_listed_more_than_once(after);
    if before_dups.contains(focus) {
        return Err(format!(
            "before static snapshot JSON contains duplicate seam_id `{focus}`"
        ));
    }
    if after_dups.contains(focus) {
        return Err(format!(
            "after static snapshot JSON contains duplicate seam_id `{focus}`"
        ));
    }
    let mut sides: BTreeMap<String, Vec<&'static str>> = BTreeMap::new();
    for seam_id in before_dups.union(&after_dups) {
        if seam_id == focus {
            continue;
        }
        let mut repeated_on = Vec::new();
        if before_dups.contains(seam_id.as_str()) {
            repeated_on.push("before");
        }
        if after_dups.contains(seam_id.as_str()) {
            repeated_on.push("after");
        }
        sides.insert(seam_id.clone(), repeated_on);
    }
    Ok(sides)
}

fn targeted_outcome_seams_by_id(
    seams: &[StaticSeamRecord],
    label: &str,
    excluded: &BTreeSet<String>,
) -> Result<BTreeMap<String, StaticSeamRecord>, String> {
    let mut out = BTreeMap::new();
    for seam in seams {
        if excluded.contains(&seam.seam_id) {
            continue;
        }
        if out.insert(seam.seam_id.clone(), seam.clone()).is_some() {
            return Err(format!(
                "{label} static snapshot JSON contains duplicate seam_id `{}`",
                seam.seam_id
            ));
        }
    }
    Ok(out)
}

fn targeted_outcome_class_counts(seams: &[StaticSeamRecord]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    counts.insert("seams_total".to_string(), seams.len());
    for class in SEAM_GRIP_CLASS_ORDER {
        counts.insert((*class).to_string(), 0);
    }
    for seam in seams {
        *counts.entry(seam.seam_grip_class.clone()).or_insert(0) += 1;
    }
    counts
}

fn targeted_test_outcome_movement(
    before: &StaticSeamRecord,
    after: &StaticSeamRecord,
) -> TargetedTestOutcomeMovement {
    let before_rank = targeted_outcome_grip_rank(&before.seam_grip_class);
    let after_rank = targeted_outcome_grip_rank(&after.seam_grip_class);
    let direction = if before.seam_grip_class == after.seam_grip_class {
        "unchanged"
    } else if after_rank > before_rank {
        "improved"
    } else if after_rank < before_rank {
        "regressed"
    } else {
        "changed"
    };
    let gap_movement = targeted_outcome_gap_movement(
        before.seam_grip_class.as_str(),
        after.seam_grip_class.as_str(),
        direction,
    );
    // #7007: while the after evidence set carries a statically contradicted
    // related test, the gap cannot be reported closed: that assert fails at
    // baseline and would pass under the mutation, so the sibling strong
    // oracle cannot vouch for the seam's newest discriminator. The named
    // list comes from the capped rendered projection, so the producer count
    // is the completeness authority: a positive count holds the gate even
    // when every named entry was truncated away. The class movement itself
    // stays honestly `improved`.
    let after_contradicted = !after.contradicted_related_tests.is_empty()
        || after.statically_contradicted_related_tests.unwrap_or(0) > 0;
    let gap_movement = match gap_movement {
        "closed" if after_contradicted => "improved",
        movement => movement,
    };
    let evidence_source = movement_evidence_source(before, after);
    let reach_delta = stage_delta(before, after, "reach");
    let activate_delta = stage_delta(before, after, "activate");
    let propagate_delta = stage_delta(before, after, "propagate");
    let observe_delta = stage_delta(before, after, "observe");
    let discriminate_delta = stage_delta(before, after, "discriminate");
    // A bounded projection on either side cannot say which values appeared
    // or disappeared: a changed value may sit outside the rendered subset,
    // and a new value can displace one that is still present. Report no
    // value-level delta rather than a wrong one.
    let values_comparable = before.observed_values_complete && after.observed_values_complete;
    let (observed_values_added, observed_values_removed) = if values_comparable {
        (
            string_values_added(&before.observed_values, &after.observed_values),
            string_values_removed(&before.observed_values, &after.observed_values),
        )
    } else {
        (Vec::new(), Vec::new())
    };
    let missing_discriminators_resolved = string_values_removed(
        &before.missing_discriminators,
        &after.missing_discriminators,
    );
    let missing_discriminators_reopened = string_values_added(
        &before.missing_discriminators,
        &after.missing_discriminators,
    );
    let oracle_strength_delta = oracle_strength_delta(before, after);
    let related_test_delta = related_test_delta(before, after);
    let delta_inputs = TargetedOutcomeEvidenceDelta {
        stage_deltas: [
            &reach_delta,
            &activate_delta,
            &propagate_delta,
            &observe_delta,
            &discriminate_delta,
        ],
        observed_values_added: &observed_values_added,
        observed_values_removed: &observed_values_removed,
        missing_discriminators_resolved: &missing_discriminators_resolved,
        missing_discriminators_reopened: &missing_discriminators_reopened,
        oracle_strength_delta: oracle_strength_delta.as_deref(),
        related_test_delta,
    };
    let mut evidence_delta = targeted_outcome_evidence_delta(before, after, &delta_inputs);
    // #7007: the moved entry names each contradiction that remains in the
    // after evidence set, so the inverted discriminator sits next to the
    // evidence delta instead of the receipt crediting the sibling test
    // alone. Appended before the no-movement check, an unchanged seam that
    // gained a contradicted test also renders the disclosure.
    for contradiction in &after.contradicted_related_tests {
        evidence_delta.push(format!(
            "contradicted related test remains in the evidence set: {contradiction}"
        ));
    }
    let no_movement_reason = no_movement_reason(
        direction,
        &evidence_delta,
        &evidence_source,
        values_comparable,
    );
    TargetedTestOutcomeMovement {
        seam_id: before.seam_id.clone(),
        seam_kind: before.seam_kind.clone(),
        file: before.file.clone(),
        line: before.line,
        before: before.seam_grip_class.clone(),
        after: after.seam_grip_class.clone(),
        direction: direction.to_string(),
        gap_movement: gap_movement.to_string(),
        evidence_delta,
        evidence_source,
        reach_delta,
        activate_delta,
        propagate_delta,
        observe_delta,
        discriminate_delta,
        observed_values_added,
        observed_values_removed,
        missing_discriminators_resolved,
        missing_discriminators_reopened,
        oracle_strength_delta,
        related_test_delta,
        after_missing_discriminators: after
            .missing_discriminators_present
            .then(|| after.missing_discriminators.clone()),
        after_discriminate_state: after
            .evidence_path
            .get("discriminate")
            .map(|entry| entry.state.clone()),
        after_open_legs: after_open_legs(after),
        after_contradicted_related_tests: after.contradicted_related_tests.clone(),
        after_contradicted_test_count: after.statically_contradicted_related_tests,
        no_movement_reason,
    }
}

fn targeted_test_outcome_seam(seam: &StaticSeamRecord) -> TargetedTestOutcomeSeam {
    TargetedTestOutcomeSeam {
        seam_id: seam.seam_id.clone(),
        seam_kind: seam.seam_kind.clone(),
        file: seam.file.clone(),
        line: seam.line,
        grip_class: seam.seam_grip_class.clone(),
        contradicted_related_tests: seam.contradicted_related_tests.clone(),
        statically_contradicted_related_tests: seam.statically_contradicted_related_tests,
    }
}

fn targeted_outcome_grip_rank(class: &str) -> u8 {
    match class {
        "strongly_gripped" | "intentional" | "suppressed" => 7,
        "weakly_gripped" => 5,
        "reachable_unrevealed" => 4,
        "activation_unknown"
        | "propagation_unknown"
        | "observation_unknown"
        | "discrimination_unknown" => 3,
        "opaque" => 2,
        "ungripped" => 1,
        _ => 0,
    }
}

fn targeted_outcome_gap_movement(before: &str, after: &str, direction: &str) -> &'static str {
    let before_needs_attention = review_attention_class(before);
    let after_needs_attention = review_attention_class(after);
    match (before_needs_attention, after_needs_attention, direction) {
        (true, false, _) => "closed",
        (false, true, _) => "opened",
        (true, true, "improved") => "improved",
        (true, true, "regressed") => "regressed",
        (_, _, "changed") => "changed",
        _ => "unchanged",
    }
}

fn targeted_outcome_evidence_delta(
    before: &StaticSeamRecord,
    after: &StaticSeamRecord,
    delta: &TargetedOutcomeEvidenceDelta<'_>,
) -> Vec<String> {
    let mut deltas = Vec::new();
    if before.seam_grip_class != after.seam_grip_class {
        deltas.push(format!(
            "grip class moved from {} to {}",
            before.seam_grip_class, after.seam_grip_class
        ));
    }

    for (stage, stage_delta) in EVIDENCE_STAGES.iter().zip(delta.stage_deltas.iter()) {
        if let Some(stage_delta) = stage_delta {
            deltas.push(stage_delta_line(stage, stage_delta));
        }
    }

    for value in delta.missing_discriminators_resolved {
        deltas.push(format!(
            "missing discriminator no longer reported: {}",
            value
        ));
    }
    for value in delta.missing_discriminators_reopened {
        deltas.push(format!("new missing discriminator reported: {}", value));
    }

    for value in delta.observed_values_added {
        deltas.push(format!("new observed value: {}", value));
    }
    for value in delta.observed_values_removed {
        deltas.push(format!("previous observed value absent: {}", value));
    }

    if let Some(oracle_delta) = delta.oracle_strength_delta {
        if oracle_strength_rank(&after.oracle_strength)
            > oracle_strength_rank(&before.oracle_strength)
        {
            deltas.push(format!("stronger related oracle visible: {oracle_delta}"));
        } else {
            deltas.push(format!("related oracle strength decreased: {oracle_delta}"));
        }
    }
    if before.oracle_kind != after.oracle_kind && before.oracle_strength == after.oracle_strength {
        deltas.push(format!(
            "related oracle kind changed: {} -> {}",
            before.oracle_kind, after.oracle_kind
        ));
    }
    match delta.related_test_delta.cmp(&0) {
        std::cmp::Ordering::Greater => {
            deltas.push(format!(
                "related test count increased by {}",
                delta.related_test_delta
            ));
        }
        std::cmp::Ordering::Less => {
            deltas.push(format!(
                "related test count decreased by {}",
                delta.related_test_delta.abs()
            ));
        }
        std::cmp::Ordering::Equal => {}
    }

    if deltas.is_empty() && before.seam_grip_class != after.seam_grip_class {
        deltas.push("grip class changed without rendered evidence details".to_string());
    }
    deltas
}

fn targeted_test_outcome_gap_summary_json(report: &TargetedTestOutcomeReport) -> Value {
    let summary = targeted_test_outcome_gap_summary(report);
    serde_json::json!({
        "closed": summary.closed,
        "opened": summary.opened,
        "strengthened": summary.strengthened,
        "weakened": summary.weakened,
        "unchanged": summary.unchanged,
        "new": summary.new,
        "removed": summary.removed,
        "changed": summary.changed,
    })
}

fn targeted_test_outcome_gap_summary(
    report: &TargetedTestOutcomeReport,
) -> TargetedTestOutcomeGapSummary {
    let mut summary = TargetedTestOutcomeGapSummary {
        new: report.new.len(),
        removed: report.removed.len(),
        ..TargetedTestOutcomeGapSummary::default()
    };
    for movement in report
        .moved
        .iter()
        .chain(report.unchanged.iter())
        .chain(report.regressed.iter())
    {
        match movement.gap_movement.as_str() {
            "closed" => summary.closed += 1,
            "opened" => summary.opened += 1,
            "improved" => summary.strengthened += 1,
            "regressed" => summary.weakened += 1,
            "changed" => summary.changed += 1,
            "unchanged" => summary.unchanged += 1,
            _ => summary.changed += 1,
        }
    }
    summary
}

fn optional_json_string(value: Option<&Value>, key: &str) -> Option<String> {
    value?.get(key).and_then(json_scalar_as_string)
}

fn optional_json_usize(value: Option<&Value>, key: &str) -> Option<usize> {
    value?.get(key).and_then(json_scalar_as_usize)
}

fn string_at_path<'a>(value: &'a Value, paths: &[&[&str]]) -> Option<&'a str> {
    paths
        .iter()
        .find_map(|path| path_value(value, path).and_then(Value::as_str))
}

fn usize_at_path(value: &Value, paths: &[&[&str]]) -> Option<usize> {
    paths
        .iter()
        .find_map(|path| path_value(value, path).and_then(json_scalar_as_usize))
}

fn path_value<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cursor = value;
    for segment in path {
        cursor = cursor.get(*segment)?;
    }
    Some(cursor)
}

fn strongest_related_oracle(seam: &Value) -> (String, String) {
    let mut best_kind = "unknown".to_string();
    let mut best_strength = "unknown".to_string();
    let mut best_rank = 0;

    if let Some(related) = seam.get("related_tests").and_then(Value::as_array) {
        for test in related {
            let strength = test
                .get("oracle_strength")
                .and_then(Value::as_str)
                .map_or("unknown", |strength| strength);
            let rank = oracle_strength_rank(strength);
            if rank > best_rank {
                best_rank = rank;
                best_strength = strength.to_string();
                best_kind = test
                    .get("oracle_kind")
                    .and_then(Value::as_str)
                    .map_or("unknown", |kind| kind)
                    .to_string();
            }
        }
    }

    (best_kind, best_strength)
}

fn oracle_strength_rank(strength: &str) -> u8 {
    match strength {
        "strong" => 5,
        "medium" => 4,
        "weak" => 3,
        "smoke" => 2,
        "none" => 1,
        _ => 0,
    }
}

/// The related tests whose evidence summary names the analysis layer's
/// static-contradiction disclosure (#7007), each as `{name}: {summary}`.
/// Only that shared producer constant matches, so a prose summary that
/// merely mentions values cannot manufacture a contradiction, and a
/// snapshot from a producer that never states the disclosure reports none.
fn contradicted_related_tests(source: &Value) -> Vec<String> {
    let mut contradicted = Vec::new();
    let Some(related) = source.get("related_tests").and_then(Value::as_array) else {
        return contradicted;
    };
    for test in related {
        let Some(summary) = test.get("evidence_summary").and_then(Value::as_str) else {
            continue;
        };
        if !summary.starts_with(CONTRADICTION_DISCLOSURE) {
            continue;
        }
        let name = test
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("unnamed related test");
        contradicted.push(format!("{name}: {summary}"));
    }
    contradicted
}

fn evidence_record_values_or_legacy(
    evidence_record: Option<&Value>,
    seam: &Value,
    key: &str,
    parser: fn(&Value) -> Vec<String>,
) -> Vec<String> {
    if let Some(record) = evidence_record.filter(|record| record.get(key).is_some()) {
        parser(record)
    } else {
        parser(seam)
    }
}

fn observed_value_strings(seam: &Value) -> Vec<String> {
    match seam.get("observed_values").and_then(Value::as_array) {
        Some(items) => items
            .iter()
            .filter_map(|item| {
                json_scalar_as_string(item)
                    .or_else(|| item.get("value").and_then(json_scalar_as_string))
            })
            .collect::<Vec<_>>(),
        None => Vec::new(),
    }
}

/// Check output only defines integer rows as terse table indexes. A valid
/// terse input has already been restored before this parser runs, so any
/// integer still present is not evidence of that value; drop it and mark the
/// list incomplete rather than inventing a value-level delta.
fn check_output_observed_values(seam: &Value) -> (Vec<String>, bool) {
    let Some(items) = seam.get("observed_values").and_then(Value::as_array) else {
        return (Vec::new(), true);
    };
    let mut decoded = true;
    let values = items
        .iter()
        .filter_map(|item| {
            if item.as_u64().is_some() {
                decoded = false;
                return None;
            }
            json_scalar_as_string(item)
                .or_else(|| item.get("value").and_then(json_scalar_as_string))
        })
        .collect::<Vec<_>>();
    (values, decoded)
}

fn missing_discriminator_strings(seam: &Value) -> Vec<String> {
    match seam.get("missing_discriminators").and_then(Value::as_array) {
        Some(items) => items
            .iter()
            .filter_map(|item| {
                if let Some(value) = json_scalar_as_string(item) {
                    return Some(value);
                }
                let value = item.get("value").and_then(json_scalar_as_string)?;
                match item.get("reason").and_then(json_scalar_as_string) {
                    Some(reason) if !reason.is_empty() => Some(format!("{value} ({reason})")),
                    _ => Some(value),
                }
            })
            .collect::<Vec<_>>(),
        None => Vec::new(),
    }
}

/// Mirrors the evidence-record-first selection in
/// [`evidence_record_values_or_legacy`] for the missing-discriminators key:
/// the evidence record wins when it names the key, otherwise the seam.
fn consulted_missing_discriminators_source<'a>(
    evidence_record: Option<&'a Value>,
    seam: &'a Value,
) -> &'a Value {
    evidence_record
        .filter(|record| record.get("missing_discriminators").is_some())
        .unwrap_or(seam)
}

/// Presence means recorded *and* well-formed: a string array whose items all
/// render through the [`missing_discriminator_strings`] rules. A well-formed
/// empty array is recorded (satisfiable); a missing key or a malformed value
/// (scalar, object, or an array with an unrenderable item) is unrecorded, so
/// it can never surface downstream as a satisfied empty list.
fn missing_discriminators_well_formed(source: &Value) -> bool {
    match source
        .get("missing_discriminators")
        .and_then(Value::as_array)
    {
        Some(items) => items.iter().all(|item| {
            if json_scalar_as_string(item).is_some() {
                return true;
            }
            item.get("value").and_then(json_scalar_as_string).is_some()
        }),
        None => false,
    }
}

fn related_tests_total(evidence_record: Option<&Value>, seam: &Value) -> usize {
    let source = match evidence_record {
        Some(record) if record.get("related_tests_total").is_some() => record,
        _ => seam,
    };
    if let Some(total) = source
        .get("related_tests_total")
        .and_then(json_scalar_as_usize)
    {
        return total;
    }
    match source.get("related_tests").and_then(Value::as_array) {
        Some(related_tests) => related_tests.len(),
        None => 0,
    }
}

fn evidence_path_stages(evidence_record: Option<&Value>) -> BTreeMap<String, StaticEvidenceStage> {
    let mut stages = BTreeMap::new();
    let Some(path) = evidence_record
        .and_then(|record| record.get("evidence_path"))
        .and_then(Value::as_object)
    else {
        return stages;
    };
    for stage in EVIDENCE_STAGES {
        let Some(value) = path.get(*stage) else {
            continue;
        };
        stages.insert(
            (*stage).to_string(),
            StaticEvidenceStage {
                state: optional_json_string_or_empty(Some(value), "state"),
                confidence: optional_json_string_or_empty(Some(value), "confidence"),
                summary: optional_json_string_or_empty(Some(value), "summary"),
            },
        );
    }
    stages
}

fn check_output_ripr_stages(finding: &Value) -> BTreeMap<String, StaticEvidenceStage> {
    let mut stages = BTreeMap::new();
    let Some(ripr) = finding.get("ripr").and_then(Value::as_object) else {
        return stages;
    };
    for (stage, source_stage) in [
        ("reach", "reach"),
        ("activate", "infect"),
        ("propagate", "propagate"),
        ("observe", "observe"),
        ("discriminate", "discriminate"),
    ] {
        let Some(value) = ripr.get(source_stage) else {
            continue;
        };
        stages.insert(
            stage.to_string(),
            StaticEvidenceStage {
                state: optional_json_string_or_empty(Some(value), "state"),
                confidence: optional_json_string_or_empty(Some(value), "confidence"),
                summary: optional_json_string_or_empty(Some(value), "summary"),
            },
        );
    }
    stages
}

fn grip_class_from_check_classification(classification: &str) -> &'static str {
    match classification {
        "exposed" => "strongly_gripped",
        "weakly_exposed" => "weakly_gripped",
        "reachable_unrevealed" => "reachable_unrevealed",
        "no_static_path" => "ungripped",
        "infection_unknown" => "activation_unknown",
        "propagation_unknown" => "propagation_unknown",
        "observation_unknown" => "observation_unknown",
        "discrimination_unknown" => "discrimination_unknown",
        "static_unknown" => "opaque",
        _ => "opaque",
    }
}

fn optional_json_string_or_empty(value: Option<&Value>, key: &str) -> String {
    let mut text = String::new();
    if let Some(value) = optional_json_string(value, key) {
        text = value;
    }
    text
}

fn movement_evidence_source(before: &StaticSeamRecord, after: &StaticSeamRecord) -> String {
    if before.evidence_source == after.evidence_source {
        before.evidence_source.clone()
    } else {
        format!("{} -> {}", before.evidence_source, after.evidence_source)
    }
}

fn stage_delta(
    before: &StaticSeamRecord,
    after: &StaticSeamRecord,
    stage: &str,
) -> Option<TargetedTestOutcomeStageDelta> {
    let before_stage = before.evidence_path.get(stage);
    let after_stage = after.evidence_path.get(stage);
    if before_stage == after_stage {
        return None;
    }
    if before_stage.is_none() && after_stage.is_none() {
        return None;
    }
    Some(TargetedTestOutcomeStageDelta {
        before_state: before_stage.map(|stage| stage.state.clone()),
        after_state: after_stage.map(|stage| stage.state.clone()),
        before_confidence: before_stage.map(|stage| stage.confidence.clone()),
        after_confidence: after_stage.map(|stage| stage.confidence.clone()),
        before_summary: before_stage.map(|stage| stage.summary.clone()),
        after_summary: after_stage.map(|stage| stage.summary.clone()),
    })
}

fn stage_delta_json(delta: &TargetedTestOutcomeStageDelta) -> Value {
    serde_json::json!({
        "before_state": delta.before_state.as_deref(),
        "after_state": delta.after_state.as_deref(),
        "before_confidence": delta.before_confidence.as_deref(),
        "after_confidence": delta.after_confidence.as_deref(),
        "before_summary": delta.before_summary.as_deref(),
        "after_summary": delta.after_summary.as_deref(),
    })
}

fn string_values_added(before: &[String], after: &[String]) -> Vec<String> {
    let before_values = before.iter().collect::<BTreeSet<_>>();
    let after_values = after.iter().collect::<BTreeSet<_>>();
    after_values
        .difference(&before_values)
        .map(|value| (*value).clone())
        .collect()
}

fn string_values_removed(before: &[String], after: &[String]) -> Vec<String> {
    let before_values = before.iter().collect::<BTreeSet<_>>();
    let after_values = after.iter().collect::<BTreeSet<_>>();
    before_values
        .difference(&after_values)
        .map(|value| (*value).clone())
        .collect()
}

fn oracle_strength_delta(before: &StaticSeamRecord, after: &StaticSeamRecord) -> Option<String> {
    (before.oracle_strength != after.oracle_strength)
        .then(|| format!("{} -> {}", before.oracle_strength, after.oracle_strength))
}

fn related_test_delta(before: &StaticSeamRecord, after: &StaticSeamRecord) -> isize {
    match (
        isize::try_from(after.related_tests_total),
        isize::try_from(before.related_tests_total),
    ) {
        (Ok(after_total), Ok(before_total)) => after_total - before_total,
        _ => 0,
    }
}

/// #5250: the after-side RIPR legs that are not `yes`, in canonical order,
/// each with its recorded state. A leg absent from the after record is an
/// unknown gate, not a satisfied one, so it renders as `stage (not
/// recorded)` instead of being dropped.
fn after_open_legs(after: &StaticSeamRecord) -> Vec<String> {
    EVIDENCE_STAGES
        .iter()
        .filter_map(|stage| match after.evidence_path.get(*stage) {
            Some(entry) if entry.state == "yes" => None,
            Some(entry) => Some(format!("{stage} ({})", entry.state)),
            None => Some(format!("{stage} (not recorded)")),
        })
        .collect()
}

fn no_movement_reason(
    direction: &str,
    evidence_delta: &[String],
    evidence_source: &str,
    values_comparable: bool,
) -> Option<String> {
    if direction != "unchanged" || !evidence_delta.is_empty() {
        return None;
    }
    // A capped value list hides value-level movement, so it cannot vouch
    // that the evidence was unchanged.
    Some(if values_comparable {
        format!("grip class and {evidence_source} evidence were unchanged")
    } else {
        format!(
            "grip class and {evidence_source} evidence were unchanged; observed-value movement is unknown because a value list was capped"
        )
    })
}

/// One human line for a stage whose evidence changed. A stage can change
/// without its state moving (its confidence or summary did), and "moved from
/// yes to yes" would claim movement that did not happen.
fn stage_delta_line(stage: &str, delta: &TargetedTestOutcomeStageDelta) -> String {
    let before = optional_delta_value(delta.before_state.as_deref());
    let after = optional_delta_value(delta.after_state.as_deref());
    if before != after {
        return format!("{stage} evidence moved from {before} to {after}");
    }
    let before_confidence = optional_delta_value(delta.before_confidence.as_deref());
    let after_confidence = optional_delta_value(delta.after_confidence.as_deref());
    if before_confidence != after_confidence {
        return format!(
            "{stage} evidence stayed {after}; its confidence moved from {before_confidence} to {after_confidence}"
        );
    }
    format!("{stage} evidence stayed {after}; only its summary changed")
}

fn optional_delta_value(value: Option<&str>) -> &str {
    match value {
        Some(text) if !text.is_empty() => text,
        _ => "missing",
    }
}

fn json_scalar_as_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn json_scalar_as_usize(value: &Value) -> Option<usize> {
    match value {
        Value::Number(number) => number
            .as_u64()
            .and_then(|value| usize::try_from(value).ok()),
        Value::String(text) => text.trim().parse::<usize>().ok(),
        _ => None,
    }
}

/// The repository head a snapshot reports, when it carries one.
///
/// `repo_exposure_artifact_metadata` writes `artifact.repository.head` from
/// `git rev-parse HEAD`, keeping it only when it is a full Git object name and
/// substituting a placeholder otherwise. This asks the producer's own
/// [`is_full_sha`](crate::agent::artifact::is_full_sha) rather than comparing
/// against that placeholder's spelling, so today's `"unavailable"` and any
/// later sentinel are both read as an absent head instead of being reported as
/// a commit.
///
/// Snapshots written without artifact identity (the plain
/// `write_repo_exposure_json` path, which is what `ripr pilot` emits) have no
/// `artifact` key at all.
pub(crate) fn snapshot_repository_head(snapshot: &str) -> Option<String> {
    match snapshot_repository_head_detail(snapshot) {
        SnapshotRepositoryHead::Unique(head) => Some(head),
        SnapshotRepositoryHead::Absent | SnapshotRepositoryHead::Conflicting(_) => None,
    }
}

/// The head identity a snapshot document carries, keeping the multi-head
/// case explicit instead of collapsing it into "no head".
///
/// `ripr calibrate cargo-mutants` combines a headed cargo-mutants
/// directory (`outcomes.json` + `mutants.json`) into a top-level JSON array
/// before joining. Each member may record its own
/// `artifact.repository.head`, so a combined input can carry one distinct
/// head (the members agree), none (the usual cargo-mutants case), or more
/// than one (the members disagree). Callers that disclose provenance must
/// not render disagreement as "does not carry a head SHA".
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum SnapshotRepositoryHead {
    /// No member of the document records a usable head.
    Absent,
    /// Exactly one distinct head across the document and its array members.
    Unique(String),
    /// The document's members record more than one distinct head; the
    /// listed heads are every distinct full SHA found, sorted.
    Conflicting(Vec<String>),
}

/// The repository head(s) a snapshot reports, with array members read
/// individually.
///
/// Behaves exactly like [`snapshot_repository_head`] for top-level objects.
/// A top-level array — the combined cargo-mutants directory shape — contributes
/// the head of each member object; placeholders and short SHAs are still read
/// as absent via the same `is_full_sha` rule.
pub(crate) fn snapshot_repository_head_detail(snapshot: &str) -> SnapshotRepositoryHead {
    let Ok(value) = serde_json::from_str::<Value>(snapshot) else {
        return SnapshotRepositoryHead::Absent;
    };
    let mut heads = BTreeSet::new();
    collect_snapshot_heads(&value, &mut heads);
    let mut heads = heads.into_iter();
    match (heads.next(), heads.next()) {
        (None, _) => SnapshotRepositoryHead::Absent,
        (Some(head), None) => SnapshotRepositoryHead::Unique(head),
        (Some(first), Some(second)) => {
            let mut all = vec![first, second];
            all.extend(heads);
            SnapshotRepositoryHead::Conflicting(all)
        }
    }
}

/// Valid full-SHA heads recorded by the object itself or, recursively, by
/// the members of an array.
fn collect_snapshot_heads(value: &Value, heads: &mut BTreeSet<String>) {
    match value {
        Value::Object(object) => {
            if let Some(head) = object
                .get("artifact")
                .and_then(|artifact| artifact.get("repository"))
                .and_then(|repository| repository.get("head"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|head| crate::agent::artifact::is_full_sha(head))
            {
                heads.insert(head.to_string());
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_snapshot_heads(item, heads);
            }
        }
        _ => {}
    }
}

impl TargetedTestOutcomeReport {
    pub(crate) fn head_provenance_disclosure(&self) -> String {
        let mut line = format!(
            "ripr outcome: comparison matches seams/findings by id. {}",
            self.heads.disclosure()
        );
        if let Some(change) = &self.release_change {
            line.push(' ');
            line.push_str(change);
        }
        line
    }
}

#[cfg(test)]
mod tests;
