//! MCP repair projection: bounded repair transactions, durable attempt
//! reads, and receipt status — all without execution authority (ADR 0022).
//!
//! `ripr_prepare_repair` evaluates the producer repair-readiness facts the
//! snapshot committed on one canonical item and, only when every gate is
//! established, creates one session repair transaction with a deterministic,
//! root-bound attempt identity. The transaction is in-memory like the
//! snapshot: a restart drops it, and durable attempts remain owned by the
//! CLI before phase (`ripr agent repair --phase before`), which MCP reads
//! read-only through the shared [`crate::app::repair_attempt`] store.
//!
//! Boundary: this module never edits source or tests, never launches a
//! process, never executes verification or mutation commands, and never
//! loads project-local provider configuration. A missing readiness fact
//! stays a typed limitation; the tool must not guess it or create a
//! misleading attempt.

use super::gaps::{GapItem, RepairFixSite};
use super::workspace::{
    AttemptFailure, RECOVERY_REPAIR_TOO_LARGE, WorkspaceSession, bounded_document,
};
use crate::app::agent_brief::AgentBriefPolicy;
use crate::app::diff_source::{DiffSourceRequest, select_live_diff_source};
use crate::app::gap_bound_repair::gap_bound_start_command;
use crate::app::repair_attempt::{
    AttemptTerminalReceipt, RepairAttemptInventoryEntry, RepairAttemptState,
    find_manifest_artifact_by_role, find_terminal_artifact_by_role, inventory_repair_attempts_from,
    load_attempt_terminal_receipt, repair_attempt_baseline_reading, repair_attempt_head_reading,
    repair_attempt_state_label,
};
use crate::app::task_first::{
    RefusalRoot, RepairSubjectOutcome, SeamStartHold, resolve_repair_subject_in, seam_start_hold,
};
use crate::app::{FindingNavigation, GapRepairRoute};
use crate::domain::ReceiptId;
use crate::edit_cage::BuildOutputPreconditionError;
use crate::output::agent_receipt::AgentReceiptReading;
use crate::output::receipt_lifecycle::receipt_lifecycle_state_from_receipt_value;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(test)]
#[path = "repair_freshness_tests.rs"]
mod freshness_tests;

#[cfg(test)]
pub(super) fn receipt_id_for_test_wire(wire: impl AsRef<str>) -> Result<ReceiptId, String> {
    ReceiptId::parse(wire.as_ref()).map_err(|error| error.to_string())
}

pub(crate) const REPAIR_PACKET_SCHEMA_VERSION: &str = "ripr-mcp-repair-packet-v1";
pub(crate) const REPAIR_ATTEMPT_SCHEMA_VERSION: &str = "ripr-mcp-repair-attempt-v1";
pub(crate) const RECEIPT_STATUS_SCHEMA_VERSION: &str = "ripr-mcp-receipt-status-v1";

pub(crate) const REPAIR_ATTEMPT_TEMPLATE: &str = "ripr://repair-attempt/{attempt_id}";
pub(crate) const RECEIPT_TEMPLATE: &str = "ripr://receipt/{receipt_id}";

/// Durable repair read target: attempt document vs receipt status (#4808).
pub(crate) enum RepairDurableReadId<'a> {
    Attempt(&'a str),
    Receipt(&'a ReceiptId),
}

/// Owned durable read handle for blocking workers (#4808).
#[derive(Clone)]
pub(crate) enum OwnedRepairDurableRead {
    Attempt(String),
    Receipt(ReceiptId),
}

impl OwnedRepairDurableRead {
    pub(crate) fn from_read_id(target: RepairDurableReadId<'_>) -> Self {
        match target {
            RepairDurableReadId::Attempt(id) => Self::Attempt(id.to_string()),
            RepairDurableReadId::Receipt(id) => Self::Receipt(id.clone()),
        }
    }

    pub(crate) fn as_read_id(&self) -> RepairDurableReadId<'_> {
        match self {
            Self::Attempt(id) => RepairDurableReadId::Attempt(id.as_str()),
            Self::Receipt(id) => RepairDurableReadId::Receipt(id),
        }
    }

    pub(crate) fn storage_key(&self) -> &str {
        match self {
            Self::Attempt(id) => id.as_str(),
            Self::Receipt(id) => id.as_str(),
        }
    }
}

/// Typed failure codes this slice adds to the shared wire vocabulary. The
/// reserved codes from slice B stay owned by their states; unknown attempt
/// and receipt identities and canonically invalid durable manifests are
/// reachable only in this slice.
pub(crate) const CODE_ATTEMPT_NOT_FOUND: &str = "attempt_not_found";
pub(crate) const CODE_ATTEMPT_INVALID: &str = "attempt_invalid";

const ATTEMPT_ID_PREFIX: &str = "repair-attempt-";
const ATTEMPT_ID_HEX_LEN: usize = 24;

/// Cap on `superseded_attempts` tombstones (#5254 item 7). Eviction is
/// oldest-first via the session's insertion-order queue, so recent
/// supersedes keep their typed `superseded` reads; a tombstone older than
/// the cap degrades to `attempt_not_found` for MCP-only ids (#6291).
const MAX_SUPERSEDED_TOMBSTONES: usize = 64;

/// The product repair transaction's shared non-claims, verbatim from the
/// durable manifest authority; MCP repeats them on every prepared packet so
/// no surface can read preparation as completion.
const NON_CLAIMS: [&str; 3] = [
    "RIPR does not author or apply the focused test edit",
    "prepared evidence does not mean the gap is fixed or verified",
    "this transaction does not authorize mutation execution or merge",
];

/// One session repair transaction. Immutable once created: replay returns
/// the same transaction, and no path mutates the state back to an earlier
/// value. The durable start on a served packet is read on each call and is
/// not stored ([`with_cli_start`]).
#[derive(Clone, Debug)]
pub(crate) struct RepairTransaction {
    pub(crate) attempt_id: String,
    pub(crate) snapshot_id: String,
    pub(crate) canonical_id: String,
    /// The id that reads exactly the prepared item (#20431): equal to
    /// `canonical_id` unless several items share it.
    pub(crate) item_address: String,
    pub(crate) root_identity: Option<String>,
    pub(crate) created_unix_ms: u64,
    /// The bounded packet `ripr_prepare_repair` built at creation, without
    /// the per-call durable start.
    pub(crate) packet: Value,
}

/// Extract the attempt id from a `ripr://repair-attempt/{attempt_id}` URI.
/// One trailing slash is normalized away (#9895, `trim_one_trailing_slash`).
pub(crate) fn repair_attempt_resource_id(uri: &str) -> Option<&str> {
    uri.strip_prefix("ripr://repair-attempt/")
        .map(super::gaps::trim_one_trailing_slash)
        .filter(|id| !id.is_empty() && !id.contains('/'))
}

/// Extract the receipt id from a `ripr://receipt/{receipt_id}` URI. Receipt
/// ids are attempt-bound: one retained receipt per durable attempt identity.
/// One trailing slash is normalized away (#9895, `trim_one_trailing_slash`).
pub(crate) fn receipt_resource_wire(uri: &str) -> Option<&str> {
    uri.strip_prefix("ripr://receipt/")
        .map(super::gaps::trim_one_trailing_slash)
        .filter(|id| !id.is_empty() && !id.contains('/'))
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn current_unix_ms() -> Result<u64, AttemptFailure> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .map_err(|_error| {
            AttemptFailure::new(
                super::workspace::CODE_ANALYSIS_FAILED,
                "the system clock predates the Unix epoch; no attempt identity can be bound",
                "retry ripr_prepare_repair once the clock is sane",
            )
        })
}

/// Deterministic, root-bound session attempt identity: the same current
/// snapshot, item, and root always prepare the same `repair-attempt-` id, so
/// a repeated prepare is a replay, never a second transaction. An attempt
/// prepared under root A cannot collide with root B's identity because the
/// host-local root identity is part of the digest input.
fn session_attempt_id(
    snapshot_id: &str,
    canonical_id: &str,
    root_identity: Option<&str>,
) -> Result<String, AttemptFailure> {
    let payload = json!({
        "schema": REPAIR_ATTEMPT_SCHEMA_VERSION,
        "snapshot_id": snapshot_id,
        "canonical_id": canonical_id,
        "root_identity": root_identity.unwrap_or("root:unavailable"),
    });
    let bytes = serde_json::to_vec(&payload).map_err(|error| {
        AttemptFailure::new(
            super::workspace::CODE_ANALYSIS_FAILED,
            format!("serialize attempt identity: {error}"),
            "retry ripr_prepare_repair",
        )
    })?;
    let digest = sha256_hex(&bytes);
    let suffix = digest.get(..ATTEMPT_ID_HEX_LEN).ok_or_else(|| {
        AttemptFailure::new(
            super::workspace::CODE_ANALYSIS_FAILED,
            "attempt identity digest shorter than its grammar allows",
            "retry ripr_prepare_repair",
        )
    })?;
    Ok(format!("{ATTEMPT_ID_PREFIX}{suffix}"))
}

/// Project one accepted product [`crate::domain::CommandSpec`] onto the MCP
/// wire exactly: every field the issue contract names travels under its
/// producer name, and the human display string is explicitly marked as
/// never-executable authority. MCP does not tokenize a display string and
/// does not reconstruct `program`/`args` from prose.
pub(crate) fn command_spec_document(spec: &crate::domain::CommandSpec) -> Value {
    let mut document = serde_json::to_value(spec).unwrap_or_else(|_error| {
        // CommandSpec is Serialize by contract; a serialization failure here
        // is an instrument problem. The bounded adapter must not panic, so a
        // minimal honest marker keeps the wire alive without fabricating
        // route fields.
        json!({ "command_id": spec.command_id.clone() })
    });
    let directness = match spec.execution_mode {
        crate::domain::CommandExecutionMode::Direct => "direct",
        crate::domain::CommandExecutionMode::ShellRequired
        | crate::domain::CommandExecutionMode::Manual => "visibly_non_direct",
    };
    if let Some(object) = document.as_object_mut() {
        object.insert("directness".to_string(), Value::from(directness));
        object.insert(
            "display_is_execution_authority".to_string(),
            Value::from(false),
        );
    }
    document
}

/// Project one authentic terminal receipt through the same semantic reading
/// as CLI status. Authentic bytes establish receipt presence, not producer
/// completeness or gap closure; static movement remains separate evidence.
fn terminal_receipt_status(value: &Value) -> &'static str {
    use crate::output::receipt_lifecycle as lifecycle;

    let reading = AgentReceiptReading::from_value(value);
    if reading.status.as_deref() == Some("invalid") {
        return "invalid";
    }
    match reading.receipt_state.as_str() {
        lifecycle::RECEIPT_GAP_MISMATCH => return "invalid",
        lifecycle::RECEIPT_STALE => return "stale",
        _ => {}
    }
    if !reading.is_advisory() {
        return "limited";
    }
    // Retain the existing adapter's legacy movement field and normalization.
    // This only preserves regression after the completeness gate; it cannot
    // promote an incomplete/invalid receipt or turn presence into closure.
    let movement_regressed = value
        .pointer("/provenance/movement")
        .or(value.pointer("/static_movement/state"))
        .or(value.pointer("/seam/change"))
        .and_then(Value::as_str)
        .is_some_and(|movement| movement.trim().eq_ignore_ascii_case("regressed"));
    if movement_regressed {
        return "regressed";
    }
    if reading.shows_gap_closed() {
        return "improved";
    }
    receipt_status_from_lifecycle(&reading.receipt_state)
}

/// Project the lifecycle only as a non-closure fallback. Affirmative static
/// improvement is earned above through the shared receipt reading, never
/// through presence or a movement token alone.
fn receipt_status_from_lifecycle(normalized: &str) -> &'static str {
    use crate::output::receipt_lifecycle as lifecycle;
    match normalized {
        lifecycle::RECEIPT_MOVEMENT_IMPROVED => "limited",
        lifecycle::RECEIPT_MOVEMENT_UNCHANGED => "unchanged",
        lifecycle::RECEIPT_FOUND => "limited",
        lifecycle::RECEIPT_STALE => "stale",
        lifecycle::RECEIPT_GAP_MISMATCH => "invalid",
        lifecycle::RECEIPT_MISSING => "after_pending",
        lifecycle::RECEIPT_NOT_APPLICABLE => "limited",
        "regressed" => "regressed",
        _other => "limited",
    }
}

/// Typed CommandSpec routes carried by a durable attempt's retained packet,
/// projected through [`command_spec_document`]. Absence (legacy packets) is
/// normal and yields an empty route list plus one honest limitation; a
/// packet whose `command_specs` block does not validate as typed
/// `CommandSpec` values is omitted, never reconstructed from its display.
fn durable_command_routes(
    root: &Path,
    manifest: &crate::app::repair_attempt::RepairAttemptManifest,
) -> (Vec<Value>, Vec<String>) {
    let mut routes = Vec::new();
    let mut limitations = Vec::new();
    let Some(artifact) = find_manifest_artifact_by_role(manifest, "agent_packet") else {
        return (routes, limitations);
    };
    let path = root.join(&artifact.path);
    let Ok(bytes) = crate::bounded_input::read_repository_file_bytes(&path) else {
        limitations.push(format!(
            "the retained packet {} could not be read; command routes stay unprojected",
            artifact.path
        ));
        return (routes, limitations);
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        limitations
            .push("the retained packet is not JSON; command routes stay unprojected".to_string());
        return (routes, limitations);
    };
    let specs = value
        .pointer("/command_specs")
        .or_else(|| value.pointer("/packets/0/command_specs"));
    let Some(specs) = specs else {
        return (routes, limitations);
    };
    for (role, expected) in [
        ("verify", crate::domain::CommandRole::Verify),
        ("receipt", crate::domain::CommandRole::Receipt),
    ] {
        let Some(raw) = specs.get(role) else {
            continue;
        };
        let parsed = serde_json::from_value::<crate::domain::CommandSpec>(raw.clone());
        match parsed {
            Ok(spec) if spec.role == expected && spec.validate().is_ok() => {
                let mut document = command_spec_document(&spec);
                if let Some(object) = document.as_object_mut() {
                    object.insert("route_role".to_string(), Value::from(role));
                }
                routes.push(document);
            }
            _ok_or_err => {
                limitations.push(format!(
                    "the retained packet's {role} route is not a valid typed CommandSpec and stays unprojected"
                ));
            }
        }
    }
    (routes, limitations)
}

fn session_attempt_document(transaction: &RepairTransaction) -> Value {
    json!({
        "schema_version": REPAIR_ATTEMPT_SCHEMA_VERSION,
        "attempt_id": transaction.attempt_id,
        "origin": "mcp_session",
        "state": "awaiting_edit",
        "snapshot_id": transaction.snapshot_id,
        "canonical_id": transaction.canonical_id,
        "root_identity": transaction.root_identity,
        "created_unix_ms": transaction.created_unix_ms,
        "packet": transaction.packet.clone(),
        "links": {
            "repair_attempt": format!("ripr://repair-attempt/{}", transaction.attempt_id),
            "receipt": format!("ripr://receipt/{}", transaction.attempt_id),
        },
        "claim_boundary": "One session repair transaction bound to one committed snapshot and one canonical item. The server prepared evidence only: it never edits source, never launches a process, and never executes verification or mutation commands.",
        "limitations": [
            "the transaction is in-memory: restarting the server drops it; the durable CLI before phase owns cross-session attempts (ripr_prepare_repair returns its current command in `next.cli_repair_route` when one is offered)",
            "command routes stay unprojected until a producer publishes typed CommandSpec routes on a durable packet",
        ],
    })
}

/// MCP retains the typed failure but never copies host-local filesystem
/// diagnostics into its portable document (ADR 0022). The CLI owns the full
/// artifact-specific diagnostic under the caller's selected root.
fn baseline_unavailable_note(
    baseline: &crate::app::repair_attempt::RepairAttemptBaselineReading,
) -> Option<&'static str> {
    baseline.unavailable_reason().map(|_| {
        "the retained edit-cage baseline could not be read or decoded; inspect `ripr agent status --attempt <id>` for the artifact-specific diagnostic"
    })
}

fn baseline_projection_limitation(
    baseline: &crate::app::repair_attempt::RepairAttemptBaselineReading,
) -> Option<String> {
    match baseline_unavailable_note(baseline) {
        Some(reason) => Some(format!(
            "the retained before baseline is unavailable: {reason}; ambiguity is unknown and no after continuation is offered"
        )),
        None => baseline.limitation(),
    }
}

fn durable_attempt_document(
    manifest: &crate::app::repair_attempt::RepairAttemptManifest,
    root: &Path,
    root_identity: Option<&str>,
) -> Value {
    let current_head = crate::agent::artifact::current_git_head(root).ok();
    // The CLI binds the selected repository in every next-action display
    // (paste-and-run from any working directory); this bounded MCP projection
    // renders the same actions with the portable root `.`, exactly like the
    // repair card's next-action display (ADR 0022): the host-local checkout
    // path is intentionally not projected and the display is never execution
    // authority.
    let selected = crate::app::agent_status::selected_attempt_status_reading(
        root,
        &crate::agent::loop_commands::root_display(crate::agent::command_specs::PORTABLE_ROOT),
        crate::app::repair_attempt::REPAIR_ATTEMPT_DIRECTORY,
        "",
        manifest,
        current_head.as_deref(),
    );
    // Historical/unknown reads keep the freshness refusal. At a current HEAD,
    // use the shared selected action: a finished result has none, and failed
    // or open-gap work restarts before instead of repeating the old after.
    let next_action = selected
        .next_action
        .as_ref()
        .filter(|_| selected.view.head_current == Some(true));
    let continues_after = next_action.is_some_and(|action| action.step == "repair_attempt_after");
    let (command_routes, route_limitations) = if continues_after {
        durable_command_routes(root, manifest)
    } else {
        (Vec::new(), vec![
            "this selected attempt has no current after continuation; retained packet routes are not a restart authority".to_string(),
        ])
    };
    let terminal_receipt = match &manifest.state {
        RepairAttemptState::ReadyToFinish => match load_attempt_terminal_receipt(root, manifest) {
            AttemptTerminalReceipt::Issued { .. } => "issued",
            AttemptTerminalReceipt::Unavailable { .. } => "unavailable",
            AttemptTerminalReceipt::NotRetained => "not_retained",
        },
        _other => "not_applicable",
    };
    let after = manifest.after.as_ref().map(|after| {
        json!({
            "attempt_id": after.attempt_id.as_str(),
            "repository_head": after.repository_head,
            "delta_sha256": after.delta_sha256,
            "packet_sha256": after.packet_sha256,
            "current": after.current,
            "edit_cage_verdict": serde_json::to_value(&after.verdict).unwrap_or(Value::Null),
        })
    });
    let mut limitations = manifest.limitations.clone();
    if matches!(
        manifest.state,
        RepairAttemptState::Prepared | RepairAttemptState::AwaitingEdit
    ) && let Some(limitation) = baseline_projection_limitation(&selected.view.baseline)
    {
        limitations.insert(0, limitation);
    }
    limitations.extend(route_limitations);
    if let Some(limitation) = route_projection_limitation(&command_routes) {
        limitations.push(limitation.to_string());
    }
    if let Some(limitation) =
        crate::app::agent_status::focused_receipt_recovery_limitation(root, manifest)
    {
        limitations.push(limitation.to_string());
    }
    // Ordinary next-action displays bind the portable root, like the repair
    // card: presentation only, never execution authority (ADR 0022).
    // Trust-bound or store-qualified continuations keep the persisted
    // advanced spelling verbatim, exactly like the CLI renderer.
    limitations.push("ordinary next-action displays bind the portable root `.` and are presentation only; the host-local root path is intentionally not projected and a display is never execution authority; trust-bound or store-qualified continuations keep their persisted advanced spelling".to_string());
    // #8766: a restart the shared repair gate refuses is named as by-hand work.
    limitations.extend(selected.restart_withheld.clone());
    let mut document = json!({
        "schema_version": REPAIR_ATTEMPT_SCHEMA_VERSION,
        "attempt_id": manifest.repair_attempt_id.as_str(),
        "origin": "durable_store",
        "state": repair_attempt_state_label(&manifest.state),
        "baseline_ambiguous": selected.view.baseline.ambiguous(),
        "baseline_unavailable_reason": baseline_unavailable_note(&selected.view.baseline),
        "root_identity": root_identity,
        "repository_head": manifest.repository_head,
        "seam_id": manifest.seam_id,
        "producer_version": manifest.producer_version,
        "created_unix_ms": manifest.created_unix_ms,
        "artifacts": manifest.artifacts.iter().map(|artifact| json!({
            "role": artifact.role,
            "path": artifact.path,
            "sha256": artifact.sha256,
            "bytes": artifact.bytes,
        })).collect::<Vec<_>>(),
        "next_command": next_action.map(|action| &action.command),
        "after": after,
        "currentness": {
            "state": selected.currentness,
            "head_current": selected.view.head_current,
            "evidence_head": selected.view.evidence_head,
            "basis": "shared read-time HEAD applicability; awaiting attempts use after-phase lineage admission and terminal evidence requires its exact after HEAD",
        },
        "terminal_receipt": terminal_receipt,
        "command_routes": command_routes,
        "limitations": limitations,
        "non_claims": manifest.non_claims,
        "links": {
            "receipt": format!("ripr://receipt/{}", manifest.repair_attempt_id.as_str()),
        },
        "claim_boundary": "Read-only projection of one durable repair attempt from this session's root store, loaded and digest-validated by the shared repair-attempt authority on every read. MCP did not create it and executes nothing it names; the host-local root path is intentionally not projected.",
    });
    // Retained limitations, non-claims and routes are producer text that may
    // spell the checkout; `next_command` keeps its own portable-root contract.
    for field in ["limitations", "non_claims", "command_routes"] {
        if let Some(entry) = document.get_mut(field) {
            project_root_relative(entry, root);
        }
    }
    document
}

pub(crate) fn unknown_attempt_identity(attempt_id: &str, root_present: bool) -> AttemptFailure {
    let (detail, recovery) = if root_present {
        (
            format!(
                "no repair attempt or receipt `{}` is held by this server session, and no durable attempt manifest in this workspace root's store has that identity. Transactions created by ripr_prepare_repair live only in this server's memory (they are never written to the durable store), so one from an earlier server process or past the 64-entry superseded bound is gone",
                super::escape_echoed_argument(attempt_id)
            ),
            "if the id came from ripr_prepare_repair, call ripr_refresh and ripr_prepare_repair again to create a current transaction; durable attempts come from the CLI repair workflow and are listed by ripr_list_repair_attempts",
        )
    } else {
        (
            format!(
                "no repair attempt or receipt `{}` exists in this session, and the workspace root is unavailable so the durable store cannot be read",
                super::escape_echoed_argument(attempt_id)
            ),
            "restart the server with `ripr mcp --stdio --root <repository>` and retry",
        )
    };
    AttemptFailure::new(CODE_ATTEMPT_NOT_FOUND, detail, recovery)
}

/// Look up one durable attempt manifest by identity, validating it the same
/// way the after phase would. A manifest that fails canonical validation is
/// reported as `attempt_invalid`, never projected as if it were valid.
fn load_durable_attempt(
    root: &Path,
    attempt_id: &str,
) -> Result<crate::app::repair_attempt::RepairAttemptManifest, AttemptFailure> {
    let inventory = inventory_repair_attempts_from(root, None).map_err(|error| {
        AttemptFailure::new(
            CODE_ATTEMPT_INVALID,
            format!("the durable attempt store could not be inventoried: {error}"),
            "run `ripr agent status` in the repository for the full diagnostic",
        )
    })?;
    for entry in inventory {
        match entry {
            RepairAttemptInventoryEntry::Valid(manifest)
                if manifest.repair_attempt_id.as_str() == attempt_id =>
            {
                return Ok(*manifest);
            }
            RepairAttemptInventoryEntry::Invalid { directory, .. } if directory == attempt_id => {
                return Err(AttemptFailure::new(
                    CODE_ATTEMPT_INVALID,
                    format!(
                        "repair attempt `{}` failed canonical validation",
                        super::escape_echoed_argument(attempt_id)
                    ),
                    "read ripr_list_repair_attempts for the invalid directory identity; inspect `ripr agent status` for the full canonical validation diagnostic",
                ));
            }
            _other => {}
        }
    }
    Err(AttemptFailure::new(
        CODE_ATTEMPT_NOT_FOUND,
        format!(
            "no durable repair attempt manifest `{}` exists in this workspace root's store. Transactions created by ripr_prepare_repair are in-memory session state and never appear in the durable store",
            super::escape_echoed_argument(attempt_id)
        ),
        "discover durable attempt ids with ripr_list_repair_attempts, then retry the selected id; for an id from ripr_prepare_repair, call ripr_refresh and ripr_prepare_repair again",
    ))
}

fn session_receipt_document(transaction: &RepairTransaction) -> Value {
    json!({
        "schema_version": RECEIPT_STATUS_SCHEMA_VERSION,
        "receipt_id": transaction.attempt_id,
        "status": "awaiting_edit",
        "attempt": {
            "attempt_id": transaction.attempt_id,
            "state": "awaiting_edit",
            "snapshot_id": transaction.snapshot_id,
            "canonical_id": transaction.canonical_id,
            "root_identity": transaction.root_identity,
        },
        "receipt": Value::Null,
        "currentness": {
            "attempt_state": "awaiting_edit",
            "basis": "session transaction bound to its committed snapshot; a refresh supersedes the snapshot and with it every transaction prepared against it",
        },
        "limitations": [
            "RIPR performs no verification and issues no receipt: the external client owns the edit, the verification execution, and the receipt under its own authority",
            "static movement and focused runtime test execution remain separate evidence axes; this document reports static transaction state only",
        ],
        "non_claims": NON_CLAIMS,
        "claim_boundary": "Receipt state for one session repair transaction. Receipt issuance is external authority; this read-only projection can never upgrade a transaction it did not verify.",
        "links": {
            "repair_attempt": format!("ripr://repair-attempt/{}", transaction.attempt_id),
        },
    })
}

pub(super) fn durable_receipt_document(
    manifest: &crate::app::repair_attempt::RepairAttemptManifest,
    root: &Path,
    root_identity: Option<&str>,
) -> Value {
    let state_label = repair_attempt_state_label(&manifest.state);
    let attempt_id = manifest.repair_attempt_id.as_str().to_string();
    let current_head = crate::agent::artifact::current_git_head(root).ok();
    let head_reading = repair_attempt_head_reading(root, manifest, current_head.as_deref());
    let baseline = repair_attempt_baseline_reading(root, manifest);
    let mut test_run = None;
    let (status, receipt) = match &manifest.state {
        RepairAttemptState::Prepared | RepairAttemptState::AwaitingEdit
            if !baseline.permits_continuation() =>
        {
            let receipt = json!({
                "status": "not_issued",
                "note": baseline_projection_limitation(&baseline),
            });
            ("limited", receipt)
        }
        RepairAttemptState::Prepared | RepairAttemptState::AwaitingEdit => {
            let receipt = json!({
                "status": "not_issued",
                "note": "the attempt awaits the external focused-test edit; RIPR performs no verification",
            });
            ("awaiting_edit", receipt)
        }
        RepairAttemptState::Stale => {
            let receipt = json!({
                "status": "not_issued",
                "note": "the durable attempt is stale: its before evidence no longer compares against the current analysis input",
            });
            ("stale", receipt)
        }
        RepairAttemptState::Incomparable => {
            let receipt = json!({
                "status": "not_issued",
                "note": "the durable attempt is incomparable: its analysis inputs drifted, so no honest movement state exists",
            });
            ("limited", receipt)
        }
        RepairAttemptState::Failed => {
            let receipt = json!({
                "status": "not_issued",
                "note": "the durable attempt failed; no receipt state can be claimed",
            });
            ("invalid", receipt)
        }
        RepairAttemptState::ReadyToFinish => match load_attempt_terminal_receipt(root, manifest) {
            AttemptTerminalReceipt::NotRetained => {
                let note = if manifest
                    .after
                    .as_ref()
                    .is_some_and(|after| after.focused_result.is_some())
                {
                    "no focused terminal receipt is retained; inspect `ripr agent status --attempt <id>` and the original after-phase outcome before retrying or starting a new attempt"
                } else {
                    "the after phase finished but no digest-bound terminal receipt is retained; issue it with `ripr agent receipt --attempt <id>` in the repository"
                };
                let receipt = json!({ "status": "not_retained", "note": note });
                ("verification_pending", receipt)
            }
            AttemptTerminalReceipt::Unavailable { path, reason } => {
                let receipt = json!({
                    "status": "unavailable",
                    "path": path,
                    "reason": reason,
                });
                ("invalid", receipt)
            }
            AttemptTerminalReceipt::Issued { path, value } => {
                // Preserve the presence lifecycle and original producer
                // document, while the shared reading owns semantic strength.
                // #16251: the caller-reported run reads back as CLI status does.
                test_run =
                    crate::app::agent_status::test_run::issued_test_run_json(manifest, &value);
                let lifecycle_state = receipt_lifecycle_state_from_receipt_value(&value);
                let status = terminal_receipt_status(&value);
                let binding = find_terminal_artifact_by_role(
                    manifest,
                    crate::app::repair_attempt::TERMINAL_RECEIPT_ROLE,
                )
                .map(|artifact| {
                    json!({
                        "path": artifact.path,
                        "sha256": artifact.sha256,
                        "bytes": artifact.bytes,
                    })
                })
                .unwrap_or(Value::Null);
                let receipt = json!({
                    "status": "issued",
                    "path": path,
                    "binding": binding,
                    "lifecycle_state": lifecycle_state,
                    "document": value,
                });
                (status, receipt)
            }
        },
    };
    // Retained movement remains in the receipt; a historical or unknown HEAD
    // cannot make an actionable/current result out of recorded admission.
    // Invalid, stale and limited producer states retain their own refusal.
    let status = match (status, head_reading.head_current) {
        (
            "awaiting_edit"
            | "verification_pending"
            | "improved"
            | "closed"
            | "unchanged"
            | "regressed",
            Some(false),
        ) => "stale",
        (
            "awaiting_edit"
            | "verification_pending"
            | "improved"
            | "closed"
            | "unchanged"
            | "regressed",
            None,
        ) => "limited",
        _ => status,
    };
    let scope = if test_run.is_some() {
        "`status` reports static receipt state only; `test_run` relays the caller's own test report, which RIPR did not execute"
    } else {
        "this document reports static receipt state only"
    };
    let mut limitations = vec![
        format!("static movement and focused runtime test execution remain separate evidence axes; {scope}"),
        "RIPR executed nothing to produce this state and executes nothing in response to reading it".to_string(),
    ];
    if matches!(
        manifest.state,
        RepairAttemptState::Prepared | RepairAttemptState::AwaitingEdit
    ) && let Some(limitation) = baseline_projection_limitation(&baseline)
    {
        limitations.insert(0, limitation);
    }
    let mut projected = json!({
        "schema_version": RECEIPT_STATUS_SCHEMA_VERSION,
        "receipt_id": attempt_id,
        "status": status,
        "attempt": {
            "attempt_id": attempt_id,
            "state": state_label,
            "baseline_ambiguous": baseline.ambiguous(),
            "baseline_unavailable_reason": baseline_unavailable_note(&baseline),
            "root_identity": root_identity,
            "repository_head": manifest.repository_head,
            "seam_id": manifest.seam_id,
        },
        "receipt": receipt,
        "currentness": {
            "state": head_reading.currentness(),
            "head_current": head_reading.head_current,
            "evidence_head": head_reading.evidence_head,
            "attempt_state": state_label,
            "after_current": manifest.after.as_ref().map(|after| after.current),
            "basis": "shared read-time HEAD applicability; after_current records finish-time admission only and is not live freshness",
        },
        "limitations": limitations,
        "non_claims": NON_CLAIMS,
        "claim_boundary": "Receipt status for one durable repair attempt. The receipt binds exact before/after/verify bytes under the attempt identity; MCP re-validates those bindings on every read and projects the state without joining by mtime or latest-file convention.",
        "links": {
            "repair_attempt": format!("ripr://repair-attempt/{attempt_id}"),
        },
    });
    if let (Some(test_run), Some(document)) = (test_run, projected.as_object_mut()) {
        document.insert("test_run".to_string(), test_run);
    }
    // The embedded CLI receipt keeps host-absolute paths on disk; the MCP
    // projection never returns them (ADR 0022).
    project_root_relative(&mut projected, root);
    projected
}

/// Rewrite every string in `value` that spells the host-local repository root
/// into its root-relative form: `<root>/a/b` becomes `a/b`, a bare `<root>`
/// becomes `.`, and a bare root token before whitespace, end or punctuation
/// becomes `.` (so `--root <root> check` stays runnable from the root).
/// Both the spelling the server was given and its canonical form are matched,
/// because the CLI records the canonical root in receipts and manifests.
fn project_root_relative(value: &mut Value, root: &Path) {
    let mut spellings = vec![root.display().to_string()];
    if let Ok(canonical) = std::fs::canonicalize(root) {
        spellings.push(canonical.display().to_string());
    }
    project_root_relative_with(value, &root_spellings(&spellings));
}

/// Whether `spelling` is a Windows-form root: one that starts with a drive
/// letter and colon, a verbatim prefix (backslash-backslash-question-backslash
/// or `//?/`) or a UNC double-backslash prefix. Only these forms treat a
/// backslash as a separator; on any other root a backslash is a legal literal
/// name character (a Unix root may even end in one).
fn is_windows_root_form(spelling: &str) -> bool {
    let body = spelling
        .strip_prefix("\\\\?\\")
        .or_else(|| spelling.strip_prefix("//?/"))
        .unwrap_or(spelling);
    let bytes = body.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    drive || spelling.starts_with("\\\\") || spelling.starts_with("//?/")
}

/// One matchable spelling of the repository root. `windows` is classified
/// once from the raw spelling it was derived from, so a forward-slash twin of
/// a UNC or verbatim root (`//server/share`) still treats a backslash as a
/// separator, while a Unix root (even `//x/y`) never does.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RootSpelling {
    text: String,
    windows: bool,
}

/// Normalize root spellings: add the forward-slash form, trim trailing
/// separators, drop empty or filesystem-root spellings (rewriting those would
/// corrupt every path), dedupe, and order longest first. Backslashes are
/// trimmed and normalized only for Windows-form roots; a non-Windows root
/// keeps them literal.
fn root_spellings(raw: &[String]) -> Vec<RootSpelling> {
    let mut out: Vec<RootSpelling> = Vec::new();
    let mut push = |candidate: &str, windows: bool| {
        if !out.iter().any(|existing| existing.text == candidate) {
            out.push(RootSpelling {
                text: candidate.to_string(),
                windows,
            });
        }
    };
    for spelling in raw {
        let windows = is_windows_root_form(spelling);
        let separators: &[char] = if windows { &['/', '\\'] } else { &['/'] };
        // Windows verbatim roots also appear without their prefix; a verbatim
        // UNC root (`\\?\UNC\server\share`) appears as `\\server\share`.
        let mut forms = vec![spelling.clone()];
        if windows {
            for verbatim in ["\\\\?\\", "//?/"] {
                if let Some(stripped) = spelling.strip_prefix(verbatim) {
                    if let Some(share) = stripped
                        .strip_prefix("UNC\\")
                        .or_else(|| stripped.strip_prefix("UNC/"))
                    {
                        forms.push(format!("\\\\{share}"));
                    } else {
                        forms.push(stripped.to_string());
                    }
                }
            }
        }
        for form in forms {
            let mut candidates = vec![form.clone()];
            if windows {
                candidates.push(form.replace('\\', "/"));
            }
            for candidate in candidates {
                let trimmed = candidate.trim_end_matches(separators);
                let body = trimmed
                    .strip_prefix("\\\\?\\")
                    .or_else(|| trimmed.strip_prefix("//?/"))
                    .unwrap_or(trimmed);
                let bytes = body.as_bytes();
                let drive = windows
                    && bytes.len() > 2
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                    && matches!(bytes[2], b'/' | b'\\');
                let unc = windows && body.len() > 2 && body.starts_with("\\\\");
                // The verbatim UNC spelling itself (`\\?\UNC\server\share`).
                let verbatim_unc = windows
                    && body.len() < trimmed.len()
                    && body.len() > 4
                    && (body.starts_with("UNC\\") || body.starts_with("UNC/"));
                if !(body.starts_with('/') || drive || unc || verbatim_unc) || body.ends_with(':') {
                    continue;
                }
                push(trimmed, windows);
                if drive {
                    // Drive letters compare case-insensitively.
                    let mut swapped = trimmed.to_string();
                    let offset = trimmed.len() - body.len();
                    let letter = bytes[0] as char;
                    let other = if letter.is_ascii_uppercase() {
                        letter.to_ascii_lowercase()
                    } else {
                        letter.to_ascii_uppercase()
                    };
                    swapped.replace_range(offset..=offset, &other.to_string());
                    push(&swapped, windows);
                }
            }
        }
    }
    out.sort_by_key(|spelling| std::cmp::Reverse(spelling.text.len()));
    out
}

fn is_path_char(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '-' | '.' | '/' | '\\')
}

fn project_root_text(text: &str, root: &RootSpelling) -> String {
    let spelling = root.text.as_str();
    if text == spelling {
        return ".".to_string();
    }
    // A backslash separates components only after a Windows-form root.
    let windows = root.windows;
    let is_separator = |c: char| c == '/' || (windows && c == '\\');
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut previous: Option<char> = None;
    while let Some(index) = rest.find(spelling) {
        let (head, tail) = rest.split_at(index);
        out.push_str(head);
        let after_root = &tail[spelling.len()..];
        // A `file://` scheme or extra leading slashes sit before the root; they
        // are part of the same path token, not a preceding path component.
        let token_len = out.trim_end_matches('/').len();
        let slashes = out.len() - token_len;
        let token_start = &out[..token_len];
        let lead_char = token_start.chars().next_back();
        let scheme = slashes >= 2 && token_start.ends_with("file:");
        // `https:///root/x` keeps its scheme and slashes; only a bare leading
        // `//root` or a `file://` prefix is dropped.
        let keep_scheme_slashes = slashes >= 1 && !scheme && lead_char == Some(':');
        let leading = slashes >= 1
            && !scheme
            && !keep_scheme_slashes
            && lead_char.is_none_or(|c| !is_path_char(c));
        let before = if scheme {
            token_start.trim_end_matches("file:").chars().next_back()
        } else if leading || keep_scheme_slashes {
            lead_char
        } else {
            out.chars().next_back()
        }
        .or(previous);
        let start_ok = before.is_none_or(|c| !is_path_char(c));
        let next = after_root.chars().next();
        // A run of dots (sentence end or ellipsis) is punctuation, not a name.
        let trailing_dots = after_root.trim_start_matches('.');
        let sentence_dots = next == Some('.')
            && trailing_dots
                .chars()
                .next()
                .is_none_or(|c| !is_path_char(c));
        if !start_ok || next.is_some_and(|c| !is_separator(c) && is_path_char(c) && !sentence_dots)
        {
            // Not a whole-root occurrence (sibling prefix or longer path).
            out.push_str(spelling);
            previous = spelling.chars().next_back();
            rest = after_root;
            continue;
        }
        if keep_scheme_slashes && spelling.starts_with('/') {
            // The root's own leading slash completed the host-less `://`.
            out.push('/');
        }
        if scheme {
            out.truncate(token_len - "file:".len());
        } else if leading {
            out.truncate(token_len);
        }
        if next.is_some_and(is_separator) {
            // Skip the whole separator run: `<root>//x` names `x`, never the
            // absolute `/x`.
            rest = after_root.trim_start_matches(is_separator);
            previous = None;
            // A root that starts the string value makes the value a path, so
            // the remainder is a relative path kept verbatim, even a child name
            // that begins with whitespace or punctuation (` artifacts/x`,
            // `;x`, `,x`); only an empty remainder is the root itself, `.`.
            // Mid-string (prose or a command), `<root>/` names the root when
            // nothing path-like follows: end of string, whitespace, or a prose
            // punctuation character followed by whitespace or end. So
            // `--root <root>/ check` stays runnable as `--root . check`.
            let at_value_start = out.is_empty();
            let mut chars = rest.chars();
            let names_root = match chars.next() {
                None => true,
                Some(_) if at_value_start => false,
                Some(c) if c.is_whitespace() => true,
                Some(c) => {
                    matches!(c, ',' | ';' | ':' | ')' | '"' | '\'' | '`')
                        && chars.next().is_none_or(char::is_whitespace)
                }
            };
            if names_root {
                out.push('.');
            }
        } else {
            // A bare root token (followed by whitespace, end or punctuation)
            // stands for the repository root itself, which is `.`.
            out.push('.');
            rest = after_root;
            previous = Some('.');
        }
    }
    out.push_str(rest);
    out
}

fn project_root_string(text: &str, spellings: &[RootSpelling]) -> String {
    let mut text = text.to_string();
    for spelling in spellings {
        if text.contains(spelling.text.as_str()) {
            text = project_root_text(&text, spelling);
        }
    }
    text
}

/// Walk strings and object keys alike.
fn project_root_relative_with(value: &mut Value, spellings: &[RootSpelling]) {
    match value {
        Value::String(text) => *text = project_root_string(text, spellings),
        Value::Array(items) => {
            for item in items {
                project_root_relative_with(item, spellings);
            }
        }
        Value::Object(map) => {
            let entries = std::mem::take(map);
            for (key, mut item) in entries {
                project_root_relative_with(&mut item, spellings);
                map.insert(project_root_string(&key, spellings), item);
            }
        }
        _ => {}
    }
}

/// Command routes are rewritten with the root projected away, so they are only
/// runnable from the repository root.
fn route_projection_limitation(routes: &[Value]) -> Option<&'static str> {
    (!routes.is_empty()).then_some(
        "command_routes project the host-local root as `.` and repository-relative paths (the root path is not returned); run them from the repository root",
    )
}

/// How an agent re-checks its own test edit. ripr never runs the tests; the
/// re-check names `source: "worktree"` (audit finding 2) so it reads the saved
/// edit explicitly instead of relying on the default selection (#13096).
///
/// The re-check must analyse the same scope as the snapshot the agent read, so
/// it carries that snapshot's explicit base (#13196). A snapshot analysed
/// against the default branch has no base and keeps the base-less route. The
/// caller's own spelling is retained, as in `ripr_refresh`'s retry route; the
/// server already bounds it to `MAX_BASE_REVISION_BYTES`.
pub(super) fn verify_after_editing_tests(base: Option<&str>) -> Value {
    let mut arguments = json!({ "source": "worktree" });
    if let Some(base) = base {
        arguments["base"] = json!(base);
    }
    json!({
        "mcp": {
            "tool": "ripr_refresh",
            "arguments": arguments,
        },
        "note": "run the project's tests yourself (ripr executes nothing); the refresh is optional and reads your saved test edit",
    })
}

/// The one route a ready packet's agent follows to close the item: the card's
/// plain test goal (the packet's `discriminator` is the normalized causal
/// token), the worktree re-check on the snapshot's base, and the gap read that
/// judges the edit. Kept terse: the packet rides in every attempt read, and
/// the stop conditions already say the re-check supersedes this attempt.
fn ready_next(snapshot: &super::workspace::Snapshot, item: &GapItem) -> Value {
    let mut recheck = json!({ "source": "worktree" });
    if let Some(base) = snapshot.base.as_deref() {
        recheck["base"] = json!(base);
    }
    json!({
        "kind": "edit_focused_test",
        "test_goal": super::repair_card::prepared_test_goal(snapshot, item),
        "after_editing_tests": { "mcp": { "tool": "ripr_refresh", "arguments": recheck } },
        "close_out": {
            "mcp": { "tool": "ripr_get_gap", "arguments": { "canonical_id": item.address() } },
        },
    })
}

/// Recovery for a superseded session attempt or receipt. The refresh that
/// follows a test edit is the usual cause, so the edit is judged by reading
/// the item's gap, not by preparing again (which only opens a new attempt).
const SUPERSEDED_RECOVERY: &str = "if you refreshed after editing tests, read the item with ripr_get_gap on its canonical_id (data.next.close_out when present) to see whether the edit moved the gap; prepare a fresh transaction only to start another repair";

/// The one machine-readable next step for a refused `ripr_prepare_repair`,
/// derived from the same typed reason the shared gate produced. It adds no
/// verdict: a terminal refusal never becomes a route the gate refused.
fn refusal_next(
    reason: &str,
    class: &str,
    canonical_id: &str,
    stub_route: Option<&(String, usize, &'static str)>,
    stub_seam_id: Option<&str>,
    stub_route_was: Option<&str>,
    terminal_static_limit: Option<&Value>,
) -> Value {
    let gap_route = json!({
        "tool": "ripr_get_gap",
        "arguments": { "canonical_id": canonical_id },
    });
    let (kind, detail, mcp, verify) = match reason {
        "seam_already_gripped" if class == "exposed" => (
            "nothing_to_do",
            "nothing to do: existing tests already grip this seam, so the change is already pinned and no static gap remains to repair. This is the closed-gap success state; isError only means no repair transaction was created",
            Value::Null,
            Value::Null,
        ),
        "seam_already_gripped" | "seam_gate_refused" | "seam_ambiguous" | "seam_not_found" => (
            "write_test_by_hand",
            "ripr_prepare_repair has no repair route for this item; read `finding_guidance` (the item's `missing` and `recommended_next_step`), add or tighten the test yourself, and confirm it fails when you break the changed line",
            gap_route,
            verify_after_editing_tests(None),
        ),
        "seam_inventory_truncated" => (
            "change_policy",
            "the seam inventory is truncated by the seam limit, so the shared gate refuses every item; widen the seam budget (`ripr repair` names the setting) and re-run ripr_refresh",
            Value::Null,
            Value::Null,
        ),
        "worktree_source_not_committed" => (
            "commit_then_refresh",
            // Either source can carry this reason (#20514), so the sentence
            // names the shared cause; `ineligibility.detail` has the files.
            "this snapshot is not repair-ready because its findings and the seam inventory were not shown to have read the same Rust source; `ineligibility.detail` names the cause. Commit the uncommitted Rust source and test files, untracked ones included, then run ripr_refresh with source committed",
            json!({ "tool": "ripr_refresh", "arguments": { "source": "committed" } }),
            Value::Null,
        ),
        // A producer readiness fact is read from the committed source and
        // tests, so a refresh of unchanged input reproduces the same refusal
        // and is not offered as a recovery. The route is to read the gap's own
        // evidence; the fact changes only when the committed code or tests do.
        _ => (
            "await_producer_fact",
            "a producer readiness fact is not established; ripr_prepare_repair never guesses it. It is derived from the committed source and tests, so ripr_refresh on unchanged input returns the same refusal: read the gap evidence, and refresh only after the committed code or tests change",
            gap_route,
            Value::Null,
        ),
    };
    // #11622: an `infection_unknown` predicate item with a typed producer
    // static limit is terminal for this tool: the limit is a fact about the
    // finding, so "write a test, then re-check" and "refresh again" are both
    // false hopes. The marker replaces those routes with the limitation read.
    // The marker is scoped to the reasons whose route is an edit-and-recheck
    // or a producer-fact wait (`write_test_by_hand`, `await_producer_fact`).
    // `change_policy` (seam budget) and `commit_then_refresh` have real,
    // different routes the limit does not remove, and `nothing_to_do` is not a
    // dead end.
    if let Some(limit) = terminal_static_limit
        && matches!(kind, "write_test_by_hand" | "await_producer_fact")
    {
        return json!({
            "kind": "terminal_static_limit",
            "reason": reason,
            "detail": "ripr named a typed static limit on this predicate finding (`static_limit`); ripr_prepare_repair has no repair route for it and a refresh on unchanged input will not change it. Read the limitation, do not retry this tool",
            "static_limit": limit,
            "mcp": {
                "tool": "ripr_get_top_limitation",
                "arguments": { "canonical_id": canonical_id },
            },
            "after_editing_tests": Value::Null,
        });
    }
    let mut next = json!({
        "kind": kind,
        "reason": reason,
        "detail": detail,
        "mcp": mcp,
        "after_editing_tests": verify,
    });
    // #11622: a seam the repair gate could not bind (`seam_not_found`) or
    // could not choose (`seam_ambiguous`) still has the manual stub route
    // `ripr repair` names: the shared resolver derives the test skeleton from
    // the changed code. Guidance only: it grants no repair readiness. A path
    // that would need shell quoting names no command rather than a wrong one.
    // An unquotable seam id names no command either, never the `--at` form
    // that the id replaced because it refuses as ambiguous.
    let command = crate::app::FindingNavigation::legacy().agent_stub_refusal_command(
        stub_route,
        stub_seam_id,
        stub_route_was,
    );
    if (matches!(reason, "seam_not_found" | "seam_ambiguous")
        || reason == super::repair_admission::SEAM_GATE_REFUSED && stub_route_was.is_some())
        && let Some(command) = command
    {
        next["stub_route"] = json!({
            "command": command,
            "run_from": "the repository root",
            "note": "writes nothing without --write; derives a test skeleton from the changed code. Fill its todo!() values by hand, then run the test. This route does not make the item repair-ready.",
        });
    }
    next
}

/// #11978: says that the stub command is for another line's gap, as
/// `ripr agent stub`'s `at_target` does. Nothing is added when no command is
/// named or the command is for the finding's own gap.
fn mark_stub_target(
    mut next: Value,
    requested_line: Option<usize>,
    stub_seam_id: Option<&str>,
    stub_route: Option<&(String, usize, &'static str)>,
) -> Value {
    if let (Some(requested), None, Some((_, nearest, _))) =
        (requested_line, stub_seam_id, stub_route)
        && next.get("stub_route").is_some()
    {
        next["stub_route"]["at_target"] = json!({
            "requested_line": requested,
            "nearest_line": nearest,
        });
    }
    next
}

fn cli_gap_repair_next(route: &GapRepairRoute, address: &str) -> Value {
    json!({
        "kind": "run_cli_repair",
        "reason": super::repair_admission::SEAM_NOT_FOUND,
        "detail": "no MCP seam transaction was created; run the separate gap-bound CLI before phase from the repository root. The CLI rechecks the live workspace before starting an attempt",
        "cli_repair_route": {
            "command": FindingNavigation::legacy().gap_repair_command(route),
            "run_from": "the repository root",
            "gap_id": route.gap_id,
            "base": route.base,
            "phase": "before",
        },
        "mcp": { "tool": "ripr_get_gap", "arguments": { "canonical_id": address } },
        "after_editing_tests": Value::Null,
    })
}

fn cli_gap_repair_route(
    root: &Path,
    snapshot: &super::workspace::Snapshot,
    item: &GapItem,
) -> Option<GapRepairRoute> {
    if item.repair_readiness.ineligibility != Some(super::repair_admission::SEAM_NOT_FOUND) {
        return None;
    }
    let output = snapshot.gap_repair_output.as_ref()?;
    let finding = output
        .findings
        .iter()
        .find(|finding| finding.id == item.finding_id)?;
    let config = &snapshot.card_producers.as_ref()?.config;
    let revisions = output.analyzed_revisions.as_ref()?;
    let head_commit = revisions.head_commit.as_ref()?;
    let base_commit = revisions.base_commit.as_ref()?;
    if select_live_diff_source(
        root,
        DiffSourceRequest::Default,
        Some(crate::app::default_cli_git_timeout()),
    )
    .is_working_tree()
    {
        return None;
    }
    let route = crate::app::task_first::gap_bound_route(output, config, finding)
        .ok()
        .flatten()?;
    // Python items already use the CLI gap as their canonical id. A
    // TypeScript-family item currently keeps its probe id as the MCP canonical
    // id while the CLI start names the projected gap id. Project from the
    // finding id: the route was computed for that finding, while a canonical id
    // can later be shared or migrated.
    let gap_id_matches_item = route.gap_id == item.canonical_id
        || route.gap_id
            == crate::output::typescript_packet_projection::typescript_canonical_gap_id(
                &item.finding_id,
            );
    if !gap_id_matches_item
        || !route.uncommitted_files.is_empty()
        || crate::edit_cage::exact_git_top_level_above(root).is_some()
        || crate::agent::artifact::current_git_head(root).ok().as_ref() != Some(head_commit)
        || crate::agent::artifact::resolve_commit_rev(root, &route.base)
            .ok()
            .as_ref()
            != Some(base_commit)
    {
        return None;
    }
    Some(route)
}

/// The before-phase start that can give one ready item a durable receipt
/// (#20435), spelled by the shared gap-bound start owner with the portable
/// root `.` (#10009). `Err` says why no runnable command is projected, with
/// the next step. The CLI resolves the gap id itself, so the command is offered
/// only when that resolution reaches the seam this packet is bound to, over
/// the revisions the snapshot analyzed, and no shared start precondition
/// ([`seam_start_hold`]) holds it now. MCP runs nothing.
fn ready_cli_start(
    root: &Path,
    snapshot: &super::workspace::Snapshot,
    item: &GapItem,
    seam_id: &str,
) -> Result<Value, String> {
    const LIST_IDS: &str = "run `ripr pilot --root .` from the repository root to list repair IDs with their exact commands";
    // A hold that names its own way out (a commit, a refresh) carries no
    // pilot hint: the listed commands would be refused for the same reason
    // (#21582 item 8).
    let withheld = |reason: &str| format!("({reason}); {LIST_IDS}");
    let gap_id = item.canonical_id.as_str();
    if !gap_id.starts_with("gap:rust:") {
        return Err(withheld("this item has no Rust canonical gap id"));
    }
    let producers = snapshot
        .card_producers
        .as_ref()
        .ok_or_else(|| withheld("the snapshot carries no seam inventory"))?;
    let entry = match resolve_repair_subject_in(
        &producers.candidate_seams,
        AgentBriefPolicy::from_config(&producers.config),
        gap_id,
        RefusalRoot::implicit(None),
    ) {
        RepairSubjectOutcome::Seam(resolved) if resolved == seam_id => producers
            .candidate_seams
            .iter()
            .find(|entry| entry.seam.id().as_str() == seam_id),
        _other => None,
    }
    .ok_or_else(|| withheld("the gap id does not resolve to this item's one repair seam"))?;
    let revisions = snapshot
        .analyzed_revisions
        .as_ref()
        .ok_or_else(|| withheld("the snapshot records no analyzed base"))?;
    // The caller's own spelling when one was given, as the refresh route
    // does; otherwise the default base the loader resolved.
    let base = snapshot.base.as_deref().unwrap_or(&revisions.base_ref);
    let head = revisions.head_commit.as_ref();
    let base_commit = revisions.base_commit.as_ref();
    if head.is_none() || crate::agent::artifact::current_git_head(root).ok().as_ref() != head {
        return Err("(HEAD is not the commit this snapshot analyzed); run ripr_refresh, then call ripr_prepare_repair again".into());
    }
    if base_commit.is_none()
        || crate::agent::artifact::resolve_commit_rev(root, base)
            .ok()
            .as_ref()
            != base_commit
    {
        return Err("(the base no longer names the commit this snapshot analyzed); run ripr_refresh, then call ripr_prepare_repair again".into());
    }
    match seam_start_hold(root, &snapshot.findings, entry, &producers.candidate_seams) {
        None => {}
        Some(SeamStartHold::BelowGitTopLevel) => {
            return Err("(this server's root is below the Git top-level, where a repair attempt cannot start); restart the server with `ripr mcp --stdio --root <Git top-level>`, then run ripr_refresh".into());
        }
        Some(SeamStartHold::NoTestPath(reason)) => return Err(withheld(reason)),
        Some(SeamStartHold::NoTestFileRoute) => {
            return Err(withheld(
                "the before phase finds no test file it can confine the edit to",
            ));
        }
        Some(SeamStartHold::Uncommitted(files)) => {
            return Err(format!(
                "(the before phase refuses to start over uncommitted {}); commit or stash the change, then run ripr_refresh and call ripr_prepare_repair again",
                named_files(&files)
            ));
        }
        Some(SeamStartHold::UnreadableWorktree) => {
            return Err(withheld(
                "the tracked working-tree changes could not be read",
            ));
        }
        // The shared precondition's own text names the ignore rule to add.
        Some(SeamStartHold::BuildOutput(BuildOutputPreconditionError::NotIgnored(detail))) => {
            return Err(format!(
                "(the before phase refuses to start): {detail} After that, run ripr_prepare_repair again"
            ));
        }
        // Its inspection text carries host paths, so it is not copied here.
        Some(SeamStartHold::BuildOutput(BuildOutputPreconditionError::Inspection(_))) => {
            return Err("(Git could not say whether Cargo's build directory is ignored); check that `git check-ignore target` runs in the repository, then call ripr_prepare_repair again".into());
        }
        Some(SeamStartHold::BuildOutputMissing(output)) => {
            return Err(format!(
                "(the before phase checks the ignore rule of Cargo's default build directory `{output}/` under the root, wherever CARGO_TARGET_DIR points, and this read cannot check the rule while that directory does not exist); add `/{output}/` to .gitignore if it is missing there, create the directory `{output}/` under the root, then call ripr_prepare_repair again"
            ));
        }
    }
    let portable_root =
        crate::agent::loop_commands::root_display(crate::agent::command_specs::PORTABLE_ROOT);
    Ok(json!({
        "command": gap_bound_start_command(&portable_root, "", gap_id, base),
        "run_from": "the repository root",
        "gap_id": gap_id,
        "base": base,
        "phase": "before",
        "note": "for a durable receipt, run this before editing the test, then edit, run the `ripr continue` command it prints, and read ripr_get_receipt_status with its attempt id. The start rechecks the live workspace and can still refuse, for example while another repair phase runs or target/ripr cannot be written",
    }))
}

/// What a stored session packet says about command routes. The durable start
/// is not part of the transaction: [`with_cli_start`] reads it on every
/// prepare call.
const STORED_COMMAND_ROUTE_LIMITATION: &str = "`command_routes` is empty: this session executes nothing and issues no receipt. Call ripr_prepare_repair again for the current durable start command or the reason none is offered";

/// One ready packet as served now: the stored transaction plus this call's
/// reading of the durable start, so a replay never repeats a command the
/// workspace no longer accepts, or a refusal it has since lifted.
fn with_cli_start(packet: &Value, cli_start: Option<Result<Value, String>>) -> Value {
    let mut document = packet.clone();
    let limitation = match cli_start
        .unwrap_or_else(|| Err("(the workspace root is unavailable); restart the server with `ripr mcp --stdio --root <repository>`, then run ripr_refresh".into()))
    {
        Ok(route) => {
            document["next"]["cli_repair_route"] = route;
            "`command_routes` is empty: this session executes nothing, issues no receipt, and its attempt reads `superseded` after the refresh. For a durable receipt run `next.cli_repair_route.command` from the repository root before editing".to_string()
        }
        Err(why) => format!(
            "`command_routes` is empty: this session executes nothing and issues no receipt. No durable start command is projected {why}"
        ),
    };
    document["command_route_limitation"] = Value::String(limitation);
    document
}

/// The seam a ready item's durable attempt would be filed under. Fail closed
/// (#15244): an item that cannot be mapped to a seam refuses instead of
/// creating a session attempt that might be a rival the store would have
/// shown.
fn item_seam_id(
    snapshot: &super::workspace::Snapshot,
    item: &GapItem,
) -> Result<String, AttemptFailure> {
    let Some(producers) = &snapshot.card_producers else {
        return Err(AttemptFailure::new(
            super::workspace::CODE_NO_SNAPSHOT,
            "the current snapshot carries no repair-card producers, so the durable attempt store cannot be checked for this item's seam; no session attempt was created",
            "re-run ripr_refresh to commit a complete snapshot, then retry",
        ));
    };
    let Some(binding) = producers
        .bindings
        .iter()
        .find(|binding| binding.item_finding_id == item.finding_id)
    else {
        return Err(AttemptFailure::new(
            super::repair_card::CODE_SEAM_NOT_FOUND,
            format!(
                "canonical item {} is not bound to a seam, so the durable attempt store cannot be checked for it; no session attempt was created",
                item.canonical_id
            ),
            "read the item's evidence with ripr_get_gap, or run `ripr agent card` in the repository",
        ));
    };
    Ok(binding.seam.seam.id().as_str().to_string())
}

/// What a store-aware prepare must read from the workspace, taken from the
/// session under its lock: source custody, the durable attempt store, or an
/// advisory CLI gap route. Reading it ([`Self::read`]) hashes source files and
/// runs git and the filesystem inventory, so the server runs it on a blocking
/// worker without holding the session lock (#15244).
pub(crate) struct DurableLookup {
    /// The admitted snapshot, shared so custody can be read off the lock.
    snapshot: Arc<super::workspace::Snapshot>,
    canonical_id: String,
    /// `None` when the item is not repair-ready in the admitted snapshot, so
    /// no durable attempt can bear on the outcome.
    seam_id: Option<String>,
}

impl DurableLookup {
    pub(crate) fn read(self, root: &Path) -> Result<DurableCheck, AttemptFailure> {
        // Custody first: a stale or unverifiable source refuses before the
        // store is read, as it precedes every document on the session route.
        let item = self.snapshot.require_item(&self.canonical_id)?;
        let custody_notes = prepare_custody(Some(root), &self.snapshot, item)?;
        let reading = match &self.seam_id {
            None => DurableReading::NotNeeded,
            Some(seam_id) => DurableReading::Read(durable_attempt_for_seam(root, seam_id)?),
        };
        Ok(DurableCheck {
            snapshot_id: self.snapshot.snapshot_id.clone(),
            reading,
            custody_notes,
            cli_start: self
                .seam_id
                .as_deref()
                .map(|seam_id| ready_cli_start(root, &self.snapshot, item, seam_id)),
            cli_gap_route: cli_gap_repair_route(root, &self.snapshot, item)
                .map(|route| (self.snapshot, route)),
        })
    }
}

/// The workspace's answer for one admitted snapshot: the durable store's
/// reading and the custody check's disclosed limits. Prepare only uses it
/// when the session's current snapshot is still that snapshot.
pub(crate) struct DurableCheck {
    snapshot_id: String,
    reading: DurableReading,
    /// What [`prepare_custody`] could not establish for this snapshot's item;
    /// produced only by [`DurableLookup::read`] after custody passed.
    custody_notes: Vec<String>,
    /// The ready item's [`ready_cli_start`]; `None` when the item is not
    /// ready in the admitted snapshot.
    cli_start: Option<Result<Value, String>>,
    cli_gap_route: Option<(Arc<super::workspace::Snapshot>, GapRepairRoute)>,
}

enum DurableReading {
    NotNeeded,
    Read(Option<crate::app::task_first::ReusableAttempt>),
}

fn durable_attempt_for_seam(
    root: &Path,
    seam_id: &str,
) -> Result<Option<crate::app::task_first::ReusableAttempt>, AttemptFailure> {
    crate::app::task_first::checked_reusable_awaiting_attempt(root, seam_id).map_err(|error| {
        AttemptFailure::new(
            super::workspace::CODE_ANALYSIS_FAILED,
            format!(
                "no session attempt was created: the durable attempt store could not be fully read, so a live attempt for this seam cannot be ruled out: {error}"
            ),
            "run `ripr agent status` in the repository for the full diagnostic, then retry",
        )
    })
}

/// The item's own file and its fix-site file, in native spelling. Rendered
/// stable path text; the digests are keyed by native relative paths, so each
/// is converted without rewriting a Unix file-name byte (#15908).
fn item_edit_paths(item: &GapItem) -> Vec<PathBuf> {
    let mut paths = vec![super::repair_card::native_item_path(&item.file)];
    paths.extend(
        item.repair_readiness
            .fix_site
            .as_ref()
            .filter(|site| !site.file.is_empty())
            .map(|site| super::repair_card::native_item_path(&site.file)),
    );
    paths
}

/// The files of the item's related tests, in native spelling.
fn related_test_paths(
    root: &Path,
    snapshot: &super::workspace::Snapshot,
    item: &GapItem,
) -> Vec<PathBuf> {
    snapshot
        .findings
        .iter()
        .find(|finding| finding.id == item.finding_id)
        .into_iter()
        .flat_map(|finding| &finding.related_tests)
        .map(|test| {
            super::repair_card::native_item_path(
                &crate::output::path::repository_relative_path_text(root, &test.file),
            )
        })
        .collect()
}

/// Record, for each item, the first file an evidence read holds no digest to
/// compare with (#20432): the item file, the fix-site file and the files of
/// the related tests it lists (#21582). A committed refresh drops the digest
/// of a file that differs on disk, and a Rust item of a snapshot with no card
/// producers has none. A proposed new test file has nothing to compare yet.
/// Such an item reads `not_checked`; no read is refused for it.
pub(super) fn record_uncompared_sources(root: &Path, snapshot: &mut super::workspace::Snapshot) {
    let compared = |path: &Path| {
        snapshot.preview_sources.digest(path).is_some()
            || snapshot
                .card_producers
                .as_ref()
                .is_some_and(|producers| producers.consumed_sources.digest(path).is_some())
    };
    let uncompared = snapshot
        .items
        .iter()
        .filter_map(|item| {
            let mut paths = item_edit_paths(item);
            if item
                .repair_readiness
                .fix_site
                .as_ref()
                .is_some_and(|site| site.new_test_kind.is_some())
            {
                paths.truncate(1);
            }
            // Related tests in every language (#21582): a Rust item with no
            // bound seam is compared over these files and nothing else.
            paths.extend(related_test_paths(root, snapshot, item));
            let path = paths.into_iter().find(|path| !compared(path))?;
            Some((item.canonical_id.clone(), path))
        })
        .collect();
    snapshot.uncompared_sources = uncompared;
    // A finding keeps a bounded window of its related tests. An item bound to
    // no seam is compared over the files of the kept rows only, so a test
    // outside the window can change unseen (#21582). Keyed by finding: items
    // that share a canonical id are bound one by one (#20431).
    let unlisted = snapshot
        .items
        .iter()
        .filter_map(|item| {
            let bound = snapshot.card_producers.as_ref().is_some_and(|producers| {
                producers
                    .bindings
                    .iter()
                    .any(|binding| binding.item_finding_id == item.finding_id)
            });
            let finding = snapshot
                .findings
                .iter()
                .find(|finding| finding.id == item.finding_id)?;
            let rows = unlisted_related_rows(
                bound,
                finding.related_tests.len(),
                finding.related_tests_total(),
            )?;
            Some((item.finding_id.clone(), rows))
        })
        .collect();
    snapshot.unlisted_related_tests = unlisted;
}

/// The drift half of [`prepare_custody`], shared by the evidence reads
/// (`ripr_get_gap`, `ripr_get_top_limitation` and their resources): the item
/// file, its fix-site file, the files of the related tests the item lists
/// (#21582) and, for a bound seam, the seam's evidence files must still hash
/// to the bytes the snapshot captured. A changed file fails with the same typed `stale_snapshot` as the
/// card and prepare, so an agent that edited a test and skipped
/// `ripr_refresh` is not served the old "missing discriminator" evidence as
/// current (#17439). A Python or TypeScript item compares its own file, its
/// fix-site file and its related test files with the bytes its adapter read
/// (#20432). Only captured digests are compared, and nothing is refused for a
/// file without one: [`record_uncompared_sources`] marks that item
/// `not_checked`.
pub(super) fn verify_item_sources_unchanged(
    root: &Path,
    snapshot: &super::workspace::Snapshot,
    item: &GapItem,
    surface: &str,
) -> Result<(), AttemptFailure> {
    super::repair_card::refuse_source_moved_during_refresh(snapshot, item, surface)?;
    let paths = item_edit_paths(item);
    let mut preview_paths = paths.clone();
    preview_paths.extend(related_test_paths(root, snapshot, item));
    super::repair_card::verify_consumed_paths(
        root,
        snapshot,
        item,
        &snapshot.preview_sources,
        &preview_paths,
        surface,
    )?;
    let Some(producers) = &snapshot.card_producers else {
        return Ok(());
    };
    if let Some(binding) = producers
        .bindings
        .iter()
        .find(|binding| binding.item_finding_id == item.finding_id)
    {
        // Seam evidence paths are native already: passed unchanged.
        super::repair_card::verify_consumed_source_custody(
            root,
            snapshot,
            item,
            producers,
            &binding.seam,
            surface,
        )?;
    }
    // The related test files too (#21582): an item with no bound seam has
    // no seam evidence files, so nothing above compared them.
    super::repair_card::verify_consumed_paths(
        root,
        snapshot,
        item,
        &producers.consumed_sources,
        &preview_paths,
        surface,
    )
}

/// The limitation line an item with an uncompared file carries on
/// `ripr_prepare_repair` and `ripr_get_top_limitation` (#20432).
pub(super) fn uncompared_source_note(path: &Path) -> String {
    format!(
        "source custody is not checked for `{}`, so a later change to it is not detected; to compare it, commit your edits and run ripr_refresh, or run ripr_refresh with source: \"worktree\"",
        path.display()
    )
}

/// The (kept, matched) related-test rows of an item whose reads cannot
/// compare every related test (#21582): it is bound to no seam and its
/// finding matched more rows than it kept. A bound item is compared through
/// its seam's evidence files. A finding that lists no row at all dropped
/// them on purpose (an unowned literal), so its total says nothing here.
pub(super) fn unlisted_related_rows(
    bound: bool,
    kept: usize,
    matched: usize,
) -> Option<(usize, usize)> {
    (!bound && kept > 0 && matched > kept).then_some((kept, matched))
}

/// The limitation line of an item bound to no seam whose finding matched
/// more related-test rows than it kept (#21582). A refresh does not clear
/// it: the same finding keeps the same rows.
pub(super) fn unlisted_related_tests_note(kept: usize, matched: usize) -> String {
    format!(
        "source custody is not checked for the related tests this item does not list ({kept} of {matched} matched rows are kept; the rest may sit in other files), so a later change to one of them is not detected; after editing tests, commit your edits and run ripr_refresh, or run ripr_refresh with source: \"worktree\". This line stays while the item lists fewer rows than matched"
    )
}

/// #15240: never mint (or replay) a ready transaction over source that
/// changed after the snapshot captured it, as observed when this check
/// reads the files (a point-in-time check, like the card's; the server does
/// not lock the files, so an edit made after the check is caught only by a
/// later call). The card's own shared
/// consumed-source custody check decides, with the same typed
/// `stale_snapshot` refusal; the server does not watch the worktree.
/// The refusal precedes the ineligible (negative) documents too. An
/// item with no bound seam (admission can ready an unbound item) is
/// checked over its own file, its fix-site file and its listed related test
/// files instead of skipped.
/// Returns the facts the custody check could not establish, disclosed in
/// the ready packet's limitations instead of implied current. `root` is
/// `None` when the server has no workspace root: a snapshot that carries
/// custody then fails closed with `workspace_unavailable`.
fn prepare_custody(
    root: Option<&Path>,
    snapshot: &super::workspace::Snapshot,
    item: &GapItem,
) -> Result<Vec<String>, AttemptFailure> {
    let mut custody_notes: Vec<String> = Vec::new();
    super::repair_card::refuse_source_moved_during_refresh(snapshot, item, "repair preparation")?;
    let uncompared = snapshot.uncompared_source(item);
    custody_notes.extend(snapshot.custody_gap_note(item));
    // A workspace with no card producers still compares preview sources.
    if snapshot.card_producers.is_none()
        && let Some(root) = root
    {
        verify_item_sources_unchanged(root, snapshot, item, "repair preparation")?;
    }
    if let Some(producers) = &snapshot.card_producers {
        let Some(root) = root else {
            return Err(AttemptFailure::new(
                super::workspace::CODE_WORKSPACE_UNAVAILABLE,
                "the workspace root is unavailable, so the consumed source cannot be re-verified for this repair",
                "restart the server with `ripr mcp --stdio --root <repository>` and retry",
            ));
        };
        // The packet hands out the item's file and its fix site as the
        // edit surface, which a bound seam's evidence files need not
        // include (for example a fix-site test file that is not a related
        // test), so both are checked for every item, bound or not. They
        // are rendered stable path text; the digests are keyed by native
        // relative paths, so each is converted without rewriting a Unix
        // file-name byte (#15908).
        let item_file = super::repair_card::native_item_path(&item.file);
        let fix_site = item.repair_readiness.fix_site.as_ref();
        let fix_path = fix_site
            .filter(|site| !site.file.is_empty())
            .map(|site| super::repair_card::native_item_path(&site.file));
        verify_item_sources_unchanged(root, snapshot, item, "repair preparation")?;
        // `first_drift` skips a path with no captured digest, so an edit
        // surface that custody cannot vouch for must not ride a ready
        // packet silently: a ready Rust item file, or an existing test the
        // fix site extends, with no digest fails closed.
        let not_verifiable = |path: &Path, role: &str| {
            AttemptFailure::new(
                super::workspace::CODE_STALE_SNAPSHOT,
                format!(
                    "repair preparation for canonical item {} is refused: source custody cannot be verified for {role} `{}` because the snapshot holds no captured digest for it",
                    item.canonical_id,
                    path.display()
                ),
                "ripr_refresh will not clear this: the file is outside the captured Rust corpus or its capture was unavailable; read the item with ripr_get_gap, or run `ripr agent packet` in the repository",
            )
            .with_data(json!({
                "current_snapshot_id": snapshot.snapshot_id,
                "custody": "not_verifiable",
                "path": path.display().to_string(),
            }))
        };
        let is_rust = |path: &Path| path.extension().is_some_and(|ext| ext == "rs");
        if !is_rust(&item_file) {
            // Preview files are compared above, or noted as not checked.
        } else if item.repair_readiness.ready
            && producers.consumed_sources.digest(&item_file).is_none()
        {
            // The path cannot be captured at all (absolute, `..`,
            // unavailable or conflicting capture, empty custody): a
            // refresh cannot clear it, so say so and fail closed.
            return Err(not_verifiable(&item_file, "the item file"));
        }
        if let (Some(site), Some(fix_path)) = (fix_site, fix_path.as_ref())
            && producers.consumed_sources.digest(fix_path).is_none()
            && snapshot.preview_sources.digest(fix_path).is_none()
        {
            if item.repair_readiness.ready && site.new_test_kind.is_none() && is_rust(fix_path) {
                // An existing test the packet names as the fix site.
                return Err(not_verifiable(fix_path, "the fix-site file"));
            }
            if uncompared != Some(fix_path.as_path()) {
                custody_notes.push(format!(
                    "source custody is not checked for the fix-site file `{}`: the snapshot holds no captured digest for it (for example a proposed new test file)",
                    fix_path.display()
                ));
            }
        }
    }
    Ok(custody_notes)
}

/// The next step for a repair start held only by an uncommitted inline test
/// target (#11397): commit or stash that file, as `ripr repair` says, then
/// refresh. Refreshing the unchanged tree cannot lift the hold.
fn held_target_next(file: &str) -> Value {
    json!({
        "kind": "commit_then_refresh",
        "reason": super::repair_admission::SEAM_GATE_REFUSED,
        "detail": format!("the repair start is held because `{file}` has uncommitted changes; commit or stash `{file}`, then run ripr_refresh again. Re-running ripr_refresh on the unchanged tree returns the same refusal. A test written by hand from `finding_guidance` needs no commit"),
        "mcp": { "tool": "ripr_refresh", "arguments": {} },
        "after_editing_tests": Value::Null,
    })
}

/// A prepare response as served: the shared stale marker (#18296) is added
/// first and the bound is checked on the marked bytes, so the marker can never
/// carry a near-cap document over the response cap unchecked. Each route
/// returns this; only the returned copy is marked.
fn stale_marked_within_bound(
    mut document: Value,
    session: &WorkspaceSession,
) -> Result<Value, AttemptFailure> {
    super::workspace::mark_stale_after_failure(&mut document, session);
    bounded_document(document, RECOVERY_REPAIR_TOO_LARGE)
}

impl WorkspaceSession {
    /// The live session transaction for one canonical item of one committed
    /// snapshot, if prepare created one.
    pub(crate) fn live_repair_attempt(
        &self,
        snapshot_id: &str,
        canonical_id: &str,
    ) -> Option<&str> {
        self.repairs.values().find_map(|transaction| {
            (transaction.snapshot_id == snapshot_id && transaction.item_address == canonical_id)
                .then_some(transaction.attempt_id.as_str())
        })
    }

    /// `ripr_prepare_repair`: evaluate the committed item's producer
    /// repair-readiness facts and, only when every gate is established,
    /// create (or replay) one bounded session repair transaction. An
    /// ineligible item returns an honest negative document with
    /// `repair_packet_ready: false` and no attempt — never a fabricated
    /// field and never a misleading transaction.
    #[cfg(test)]
    pub(crate) fn prepare_repair(
        &mut self,
        canonical_id: &str,
        requested: Option<&str>,
        root_identity: Option<&str>,
        root: Option<&Path>,
    ) -> Result<Value, AttemptFailure> {
        // Custody over `root` without the durable store: the checked step
        // with a store answer of "no durable attempt" for the same snapshot,
        // so custody fixtures need not be git repositories or bind a seam.
        let durable = match root {
            Some(root) => {
                let snapshot = self.active_snapshot(requested)?;
                let item = snapshot.require_single_item(canonical_id)?;
                let custody_notes = prepare_custody(Some(root), snapshot, item)?;
                Some(DurableCheck {
                    snapshot_id: snapshot.snapshot_id.clone(),
                    reading: if item.repair_readiness.ready {
                        DurableReading::Read(None)
                    } else {
                        DurableReading::NotNeeded
                    },
                    custody_notes,
                    cli_start: None,
                    cli_gap_route: None,
                })
            }
            None => None,
        };
        self.prepare_repair_checked(canonical_id, requested, root_identity, durable)
    }

    /// `prepare_repair` plus the durable attempt store (#15170): when
    /// `store_root` names the workspace root and the CLI's own single-attempt
    /// rule (`reusable_awaiting_attempt`) finds a live durable attempt for the
    /// item's seam, no rival session transaction is created. The document
    /// discloses the durable attempt and routes to it instead, exactly as
    /// `ripr repair` refuses a second attempt. The server runs these same
    /// steps with the store read off the session lock.
    #[cfg(test)]
    pub(crate) fn prepare_repair_with_store(
        &mut self,
        canonical_id: &str,
        requested: Option<&str>,
        root_identity: Option<&str>,
        store_root: Option<&Path>,
    ) -> Result<Value, AttemptFailure> {
        let durable = match store_root {
            Some(root) => Some(
                self.prepare_repair_durable_lookup(canonical_id, requested)?
                    .read(root)?,
            ),
            None => None,
        };
        self.prepare_repair_checked(canonical_id, requested, root_identity, durable)
    }

    /// The first step of a store-aware prepare: what the durable store must be
    /// asked, for the snapshot this call admits. It reads only the session.
    pub(crate) fn prepare_repair_durable_lookup(
        &self,
        canonical_id: &str,
        requested: Option<&str>,
    ) -> Result<DurableLookup, AttemptFailure> {
        let snapshot = self.active_snapshot(requested)?;
        let item = snapshot.require_single_item(canonical_id)?;
        let seam_id = if item.repair_readiness.ready {
            Some(item_seam_id(snapshot, item)?)
        } else {
            None
        };
        Ok(DurableLookup {
            snapshot: Arc::clone(snapshot),
            canonical_id: canonical_id.to_string(),
            seam_id,
        })
    }

    /// The last step of prepare. `durable` is `None` only when there is no
    /// workspace root (so no store and no source to read); otherwise it is the
    /// workspace's answer (custody and store) for the snapshot
    /// [`Self::prepare_repair_durable_lookup`] admitted, which may have been
    /// read without the session lock. A snapshot that changed meanwhile
    /// refuses with `stale_snapshot` before anything is replayed or created.
    /// With `None`, custody runs here and fails closed when the snapshot
    /// carries consumed-source custody it cannot read (#15240).
    pub(crate) fn prepare_repair_checked(
        &mut self,
        canonical_id: &str,
        requested: Option<&str>,
        root_identity: Option<&str>,
        durable: Option<DurableCheck>,
    ) -> Result<Value, AttemptFailure> {
        let snapshot = self.active_snapshot(requested)?;
        let snapshot_id = snapshot.snapshot_id.clone();
        if let Some(check) = &durable
            && check.snapshot_id != snapshot_id
        {
            return Err(AttemptFailure::new(
                super::workspace::CODE_STALE_SNAPSHOT,
                format!(
                    "snapshot {} was replaced while the durable attempt store was read; no session attempt was created",
                    check.snapshot_id
                ),
                "retry ripr_prepare_repair against the current snapshot",
            )
            .with_data(json!({ "current_snapshot_id": snapshot_id })));
        }
        // #14138: a withheld owner opt-out id refuses with `owner_opt_out`.
        let item = snapshot.require_single_item(canonical_id)?;
        // #15240: the consumed-source custody check, read before readiness,
        // replay and creation on every route (see [`prepare_custody`]). A
        // store-aware prepare ran it off the session lock, for the snapshot
        // it admitted, which was revalidated above; the session-only route
        // has no workspace root to read, so it runs here (no IO) and fails
        // closed whenever the snapshot carries custody to verify.
        let custody_notes = match &durable {
            Some(check) => check.custody_notes.clone(),
            None => prepare_custody(None, snapshot, item)?,
        };
        let readiness = &item.repair_readiness;
        if !readiness.ready {
            let reason = readiness.ineligibility.unwrap_or("repair_not_established");
            let finding_guidance = super::gaps::finding_guidance(item);
            let cli_gap_route = durable
                .as_ref()
                .and_then(|check| check.cli_gap_route.as_ref())
                .filter(|(captured, _)| Arc::ptr_eq(captured, snapshot))
                .map(|(_, route)| route);
            let mut next = if let Some(route) = cli_gap_route {
                cli_gap_repair_next(route, item.address())
            } else {
                mark_stub_target(
                    refusal_next(
                        reason,
                        item.class(),
                        item.address(),
                        item.stub_route.as_ref(),
                        item.stub_seam_id.as_deref(),
                        item.stub_route_was.as_deref(),
                        item.terminal_static_limit().as_ref(),
                    ),
                    item.stub_requested_line,
                    item.stub_seam_id.as_deref(),
                    item.stub_route.as_ref(),
                )
            };
            // A seam held only by an uncommitted inline test target: a refresh
            // of the same tree reproduces the refusal, so the step is the
            // commit the CLI names, not an edit-and-recheck loop.
            if reason == super::repair_admission::SEAM_GATE_REFUSED
                && let Some(file) = readiness.held_file.as_deref()
            {
                next = held_target_next(file);
            }
            if next["after_editing_tests"].is_object() {
                next["after_editing_tests"] = verify_after_editing_tests(snapshot.base.as_deref());
            }
            let source_unsettled = reason == super::repair_admission::SEAM_WORKTREE_SOURCE;
            // The refresh follows this snapshot's base: without it the step
            // would silently return to the default branch.
            if source_unsettled && let Some(base) = snapshot.base.as_deref() {
                next["mcp"]["arguments"]["base"] = json!(base);
            }
            let terminal = next["kind"] == "terminal_static_limit";
            let document = json!({
                "schema_version": REPAIR_PACKET_SCHEMA_VERSION,
                "snapshot_id": snapshot_id,
                "requested_snapshot_id": requested,
                "item": {
                    "canonical_id": item.canonical_id,
                    "finding_id": item.finding_id,
                },
                "repair_packet_ready": false,
                "ineligibility": {
                    "reason": reason,
                    "detail": readiness.detail(),
                },
                "attempt": Value::Null,
                "finding_guidance": finding_guidance,
                "next": next,
                "recovery": if cli_gap_route.is_some() {
                    "use next.cli_repair_route outside MCP; it starts the gap-bound CLI flow, not an MCP transaction"
                } else if terminal {
                    "the producer named a typed static limit on this finding and ripr_prepare_repair does not override it; calling it again or refreshing on unchanged input changes nothing. Read `next.static_limit` and ripr_get_top_limitation instead of retrying"
                } else if source_unsettled {
                    "calling ripr_prepare_repair again on this snapshot returns the same refusal; take the step in `next`, then prepare against the new snapshot"
                } else if reason.starts_with("seam_") {
                    "the shared repair gate refused this seam and ripr_prepare_repair does not override it; calling it again or re-running ripr_refresh on an unchanged tree changes nothing. See `next` for the one route to take"
                } else {
                    "the missing producer fact is derived from the committed source and tests; ripr_prepare_repair never guesses a missing field and re-running ripr_refresh on an unchanged tree returns the same refusal. Read the gap evidence with ripr_get_gap, and refresh only after the committed code or tests change"
                },
                "limitations": ([
                    "a route that lacks a safe target, discriminator, fix site, or command stays a typed limitation",
                    "no attempt was created: the tool must not create a misleading transaction",
                ]
                .into_iter()
                .map(str::to_string)
                .chain(custody_notes)
                .collect::<Vec<String>>()),
                "claim_boundary": "Repair-packet evaluation for one canonical item. This negative document authorizes nothing and creates nothing.",
            });
            return stale_marked_within_bound(document, self);
        }

        let cli_start = durable.as_ref().and_then(|check| check.cli_start.clone());
        // A live durable attempt for this seam wins over a session one: the
        // CLI refuses a second attempt, and a session transaction would be
        // superseded by the very refresh the flow prescribes after editing
        // tests, while only a durable attempt can reach `improved`.
        let existing = match durable.map(|check| check.reading) {
            None => None,
            Some(DurableReading::Read(existing)) => existing,
            Some(DurableReading::NotNeeded) => {
                // The same snapshot admitted this item as not ready; a ready
                // reading now is a projection bug, never "no attempt".
                return Err(AttemptFailure::new(
                    CODE_ATTEMPT_INVALID,
                    "the durable attempt store was not checked for a ready item; no session attempt was created",
                    "re-run ripr_refresh and retry ripr_prepare_repair",
                ));
            }
        };
        if let Some(existing) = existing {
            let existing_id = existing.attempt_id;
            let document = json!({
                "schema_version": REPAIR_PACKET_SCHEMA_VERSION,
                "snapshot_id": snapshot_id,
                "requested_snapshot_id": requested,
                "item": {
                    "canonical_id": item.canonical_id,
                    "finding_id": item.finding_id,
                },
                "repair_packet_ready": false,
                "ineligibility": {
                    "reason": "durable_attempt_awaiting",
                    "detail": "a durable repair attempt for this seam is already awaiting its focused test edit at the current HEAD; no second attempt was started, as `ripr repair` also refuses one",
                },
                "attempt": Value::Null,
                "existing_attempt": {
                    "attempt_id": existing_id,
                    "state": "awaiting_edit",
                    "origin": "durable_cli",
                    "snapshot_id": snapshot_id,
                    "canonical_id": item.canonical_id,
                    "finding_id": item.finding_id,
                },
                "next": {
                    "kind": "resume_durable_attempt",
                    "reason": "durable_attempt_awaiting",
                    "detail": "read the existing durable attempt, edit the focused test it names, then re-check; only a durable attempt can reach `improved`, and a session transaction would be superseded by the refresh that follows the edit",
                    "mcp": {
                        "tool": "ripr_get_repair_attempt",
                        "arguments": { "attempt_id": existing_id },
                    },
                    "after_editing_tests": verify_after_editing_tests(snapshot.base.as_deref()),
                },
                "recovery": "do not retry ripr_prepare_repair for this item: it creates nothing while the durable attempt awaits its edit. Continue with ripr_get_repair_attempt",
                "limitations": ([
                    "no session transaction was created: the durable attempt is the one attempt for this seam",
                    "the durable attempt's liveness is the CLI's own awaiting-at-current-HEAD reading, taken when this tool ran",
                ]
                .into_iter()
                .map(str::to_string)
                .chain(custody_notes)
                .collect::<Vec<String>>()),
                "links": {
                    "gap": format!("ripr://gap/{}", item.address()),
                    "snapshot": format!("ripr://snapshot/{snapshot_id}"),
                    "repair_attempt": format!("ripr://repair-attempt/{existing_id}"),
                    "receipt": format!("ripr://receipt/{existing_id}"),
                },
                "claim_boundary": "Disclosure of an existing durable attempt for one canonical item. This document authorizes nothing and creates nothing.",
            });
            return stale_marked_within_bound(document, self);
        }

        // Ready: replay the identical transaction when one exists for this
        // snapshot, item, and root; otherwise create it once.
        let attempt_id = session_attempt_id(&snapshot_id, item.address(), root_identity)?;
        if let Some(transaction) = self.repairs.get(&attempt_id) {
            return stale_marked_within_bound(with_cli_start(&transaction.packet, cli_start), self);
        }
        let Some(fix_site) = readiness.fix_site.clone() else {
            // `ready` implies a fix site; keep the fail-closed shape instead
            // of unwrapping so a projection bug becomes a typed failure.
            return Err(AttemptFailure::new(
                CODE_ATTEMPT_INVALID,
                "the readiness projection reported ready without an established fix site",
                "re-run ripr_refresh and retry ripr_prepare_repair",
            ));
        };
        let created_unix_ms = current_unix_ms()?;
        let transaction = RepairTransaction {
            attempt_id: attempt_id.clone(),
            snapshot_id: snapshot_id.clone(),
            canonical_id: item.canonical_id.clone(),
            item_address: item.address().to_string(),
            root_identity: root_identity.map(str::to_string),
            created_unix_ms,
            packet: Value::Null,
        };
        let changed_behavior = item
            .evidence_core
            .pointer("/changed_behavior")
            .cloned()
            .unwrap_or(Value::Null);
        let next = ready_next(snapshot, item);
        let packet = json!({
            "schema_version": REPAIR_PACKET_SCHEMA_VERSION,
            "snapshot_id": snapshot_id,
            "requested_snapshot_id": requested,
            "repair_packet_ready": true,
            "attempt": {
                "attempt_id": attempt_id,
                "state": "awaiting_edit",
                "origin": "mcp_session",
                "root_identity": root_identity,
                "snapshot_id": snapshot_id,
                "canonical_id": item.canonical_id,
                "finding_id": item.finding_id,
                "created_unix_ms": created_unix_ms,
                "replay_resistant": "repeating prepare for the same current snapshot, item, and root returns this same transaction and never creates a second one; `next.cli_repair_route` and `command_route_limitation` are read again on each call",
            },
            "changed_behavior": changed_behavior,
            "discriminator": item.evidence_core.pointer("/causal_attribution/normalized_discriminator").cloned().unwrap_or(Value::Null),
            "fix_site": {
                "test_name": fix_site.test_name,
                "file": fix_site.file,
                "line": fix_site.line,
                "oracle": fix_site.oracle,
                "oracle_kind": fix_site.oracle_kind,
                "oracle_strength": fix_site.oracle_strength,
                "new_test_kind": fix_site.new_test_kind,
                "established_by": if fix_site.new_test_kind.is_some() {
                    "the producer-owned new-test proposal the shared repair gate admitted as this seam's one repair target (the same target `ripr agent repair --phase before` confines the edit to); no existing test is extended, so `test_name`, `line` and `oracle` are empty"
                } else {
                    existing_fix_site_established_by(&fix_site)
                },
            },
            "allowed_edit_surface": [fix_site_file(item)],
            "inline_test_module": inline_test_module_boundary(&fix_site),
            "must_not_change": must_not_change(&fix_site),
            "stop_conditions": [
                "stop if the focused test edit requires changing any file outside allowed_edit_surface",
                "stop if the repository moves away from the prepared snapshot other than by your test edit; next.close_out judges that edit",
            ],
            "before_evidence": {
                "snapshot_id": snapshot_id,
                "evidence_sha256": item.evidence_sha256,
            },
            "next": next,
            "command_routes": Value::Array(Vec::new()),
            "command_route_limitation": STORED_COMMAND_ROUTE_LIMITATION,
            "limitations": prepare_limitations(&fix_site)
                .into_iter()
                .map(str::to_string)
                .chain(custody_notes)
                .collect::<Vec<String>>(),
            "non_claims": NON_CLAIMS,
            "links": {
                "gap": format!("ripr://gap/{}", item.address()),
                "snapshot": format!("ripr://snapshot/{snapshot_id}"),
                "repair_attempt": format!("ripr://repair-attempt/{attempt_id}"),
                "receipt": format!("ripr://receipt/{attempt_id}"),
            },
            "claim_boundary": "One bounded repair transaction for one canonical item of one committed snapshot. RIPR prepared evidence only: it does not edit source, does not launch a process, and does not execute verification or mutation commands. The external client's approval and sandbox policy remains authoritative for every command.",
        });
        // #18296: the response (marked when the snapshot is retained after a
        // failed refresh) is bounded BEFORE the transaction is committed, so a
        // packet the marker pushes over the cap returns `result_too_large` and
        // creates nothing. The stored packet stays unmarked for replay.
        let response = stale_marked_within_bound(with_cli_start(&packet, cli_start), self)?;
        let transaction = RepairTransaction {
            packet,
            ..transaction
        };
        // Bound the in-memory map: transactions bound to an older snapshot can
        // never be served as live again, so evict them (one bounded packet
        // each, up to 128 KiB) and keep only an attempt_id -> snapshot_id
        // tombstone that preserves the typed `superseded` failure.
        //
        // Unwind-safe order (#11116): the tombstones are recorded BEFORE the
        // stale transactions are removed, and the new transaction is inserted
        // last. A panic at any point between these steps (contained at the
        // tool boundary, so the session outlives it) leaves every old attempt
        // reachable as `superseded`: either still in `repairs` under an older
        // snapshot (read as superseded by the snapshot comparison) or already
        // tombstoned. Removing first and tombstoning after would turn a
        // panic in between into `attempt_not_found`.
        let evicted: Vec<(String, String)> = self
            .repairs
            .iter()
            .filter(|(_, existing)| existing.snapshot_id != snapshot_id)
            .map(|(id, existing)| (id.clone(), existing.snapshot_id.clone()))
            .collect();
        for (id, old_snapshot) in evicted {
            self.insert_superseded_tombstone(id, old_snapshot);
        }
        #[cfg(test)]
        injected_prepare_panic::fire(root_identity, "after_tombstones");
        self.repairs
            .retain(|_, existing| existing.snapshot_id == snapshot_id);
        #[cfg(test)]
        injected_prepare_panic::fire(root_identity, "after_eviction");
        self.repairs.insert(attempt_id, transaction);
        Ok(response)
    }

    /// Records one superseded transaction's tombstone, keeping the map bounded
    /// so long sessions cannot grow it without limit (#5254 item 7).
    /// Eviction is oldest-first: the queue holds keys in insertion order,
    /// so a recent supersede is never the one dropped (#6291).
    fn insert_superseded_tombstone(&mut self, attempt_id: String, snapshot_id: String) {
        if self.superseded_attempts.contains_key(&attempt_id) {
            self.superseded_order.retain(|id| id != &attempt_id);
        }
        self.superseded_order.push_back(attempt_id.clone());
        self.superseded_attempts.insert(attempt_id, snapshot_id);
        while self.superseded_attempts.len() > MAX_SUPERSEDED_TOMBSTONES {
            let Some(oldest) = self.superseded_order.pop_front() else {
                break;
            };
            self.superseded_attempts.remove(&oldest);
        }
    }

    /// The machine-readable data of a `superseded` failure for a session
    /// transaction still held in memory (#11622). A refresh after editing
    /// tests commits a new snapshot, and a session transaction is bound to the
    /// snapshot it was prepared against, so the read cannot continue it. The
    /// data names the item and, when that item still exists in the current
    /// snapshot, the one route that gives a fresh transaction. It claims
    /// nothing about whether the edit helped: that is the receipt's job.
    fn superseded_data(&self, transaction: &RepairTransaction, current: Option<&str>) -> Value {
        // A source edit can renumber finding ids, so a shared-id address
        // that no longer resolves falls back to the canonical id (#20431).
        let target = self.last_good.as_ref().and_then(|snapshot| {
            [&transaction.item_address, &transaction.canonical_id]
                .into_iter()
                .find(|id| snapshot.item(id).is_some())
        });
        let in_current = target.is_some();
        let target = target.unwrap_or(&transaction.canonical_id);
        json!({
            "current_snapshot_id": current,
            "canonical_id": transaction.canonical_id,
            "item_in_current_snapshot": in_current,
            "next": if in_current {
                json!({
                    "kind": "prepare_again",
                    "detail": "the session transaction is bound to the snapshot it was prepared against and a refresh replaced that snapshot. To judge a test edit, read the gap (close_out); prepare a fresh transaction only to start another repair",
                    "mcp": {
                        "tool": "ripr_prepare_repair",
                        "arguments": { "canonical_id": target },
                    },
                    "close_out": {
                        "tool": "ripr_get_gap",
                        "arguments": { "canonical_id": target },
                    },
                })
            } else {
                json!({
                    "kind": "item_no_longer_listed",
                    "detail": "the item is not in the current snapshot; list the current items with ripr_list_gaps",
                    "mcp": { "tool": "ripr_list_gaps", "arguments": {} },
                })
            },
        })
    }

    /// `ripr_get_repair_attempt` / `ripr://repair-attempt/{attempt_id}`:
    /// session transactions first, then the durable store of this session's
    /// root, each fail-closed and replay-resistant.
    pub(crate) fn repair_attempt_document(
        &self,
        attempt_id: &str,
        root: Option<&Path>,
        root_identity: Option<&str>,
    ) -> Result<Value, AttemptFailure> {
        if self.in_flight {
            return Err(AttemptFailure::new(
                super::workspace::CODE_ANALYSIS_IN_FLIGHT,
                "an analysis attempt is running",
                "wait for the running attempt to finish (the stdio transport answers one request at a time, so a pipelined request is served after it), then retry",
            ));
        }
        if let Some(transaction) = self.repairs.get(attempt_id) {
            let current = self
                .last_good
                .as_ref()
                .map(|snapshot| snapshot.snapshot_id.as_str());
            if current != Some(transaction.snapshot_id.as_str()) {
                return Err(AttemptFailure::new(
                    "superseded",
                    format!(
                        "repair attempt `{attempt_id}` was prepared against snapshot `{}`, which is no longer the current completed snapshot",
                        transaction.snapshot_id
                    ),
                    SUPERSEDED_RECOVERY
                )
                .with_data(self.superseded_data(transaction, current)));
            }
            return bounded_document(
                session_attempt_document(transaction),
                RECOVERY_REPAIR_TOO_LARGE,
            );
        }
        if let Some(old_snapshot) = self.superseded_attempts.get(attempt_id) {
            let current = self
                .last_good
                .as_ref()
                .map(|snapshot| snapshot.snapshot_id.as_str());
            return Err(AttemptFailure::new(
                "superseded",
                format!(
                    "repair attempt `{attempt_id}` was prepared against snapshot `{old_snapshot}`, which is no longer the current completed snapshot"
                ),
                SUPERSEDED_RECOVERY
            )
            .with_data(json!({ "current_snapshot_id": current })));
        }
        let Some(root) = root else {
            return Err(unknown_attempt_identity(attempt_id, false));
        };
        let manifest = load_durable_attempt(root, attempt_id)?;
        bounded_document(
            durable_attempt_document(&manifest, root, root_identity),
            RECOVERY_REPAIR_TOO_LARGE,
        )
    }

    /// `ripr_get_receipt_status` / `ripr://receipt/{receipt_id}`: current
    /// receipt state for one attempt identity, without joining by mtime or
    /// latest-file convention and without executing anything.
    pub(crate) fn receipt_status_document(
        &self,
        receipt_id: &ReceiptId,
        root: Option<&Path>,
        root_identity: Option<&str>,
    ) -> Result<Value, AttemptFailure> {
        let receipt_id = receipt_id.as_str();
        if self.in_flight {
            return Err(AttemptFailure::new(
                super::workspace::CODE_ANALYSIS_IN_FLIGHT,
                "an analysis attempt is running",
                "wait for the running attempt to finish (the stdio transport answers one request at a time, so a pipelined request is served after it), then retry",
            ));
        }
        if let Some(transaction) = self.repairs.get(receipt_id) {
            let current = self
                .last_good
                .as_ref()
                .map(|snapshot| snapshot.snapshot_id.as_str());
            if current != Some(transaction.snapshot_id.as_str()) {
                return Err(AttemptFailure::new(
                    "superseded",
                    format!(
                        "receipt `{receipt_id}` was bound to snapshot `{}`, which is no longer the current completed snapshot",
                        transaction.snapshot_id
                    ),
                    SUPERSEDED_RECOVERY
                )
                .with_data(self.superseded_data(transaction, current)));
            }
            return bounded_document(
                session_receipt_document(transaction),
                RECOVERY_REPAIR_TOO_LARGE,
            );
        }
        if let Some(old_snapshot) = self.superseded_attempts.get(receipt_id) {
            let current = self
                .last_good
                .as_ref()
                .map(|snapshot| snapshot.snapshot_id.as_str());
            return Err(AttemptFailure::new(
                "superseded",
                format!(
                    "receipt `{receipt_id}` was bound to snapshot `{old_snapshot}`, which is no longer the current completed snapshot"
                ),
                SUPERSEDED_RECOVERY
            )
            .with_data(json!({ "current_snapshot_id": current })));
        }
        let Some(root) = root else {
            return Err(unknown_attempt_identity(receipt_id, false));
        };
        let manifest = load_durable_attempt(root, receipt_id)?;
        bounded_document(
            durable_receipt_document(&manifest, root, root_identity),
            RECOVERY_REPAIR_TOO_LARGE,
        )
    }
}

/// The packet's limitations. The target-admission caveat applies only to an
/// existing-test fix site; a proposal fix site is the shared gate's own
/// admitted target, whose file-exists, symlink and manifest preflight runs at
/// the CLI start (`ripr agent repair --phase before`), not here.
fn prepare_limitations(fix_site: &RepairFixSite) -> Vec<&'static str> {
    let mut limitations = vec![if fix_site.new_test_kind.is_none() {
        "the seam-pipeline target-admission authority has not run in this session; the fix site is the strongest producer test grip, not an admitted seam target"
    } else {
        "the fix site is the new-test proposal the shared repair gate admitted; the file-exists, symlink and owning-manifest preflight runs at the durable CLI before phase, not in this session"
    }];
    limitations.push("the transaction is in-memory: restarting the server drops it; durable attempts survive under the CLI repair workflow and are readable here with ripr_get_repair_attempt");
    limitations
}

/// Why an existing-test fix site was chosen and what the edit may do with
/// it. Every Rust repair target the CLI edit cage admits (an inline test
/// module, #5210, or an external test file, #8710) is a pure insertion of
/// new test functions: an existing test rewritten in place is refused as
/// `ExistingAuthorityRewritten`. So the named test is the model to read and
/// stays byte-identical, as the edit cage enforces; no wording here tells
/// the agent to extend it (#16979).
fn existing_fix_site_established_by(fix_site: &RepairFixSite) -> &'static str {
    if fix_site.oracle_strength != "strong" {
        "the high-confidence directly-related producer test that reaches the changed behavior without pinning the named missing discriminator; use it as the model and leave it unchanged: add a new test function beside it (inside `inline_test_module` when one is named) that pins the discriminator, because the edit cage admits only a pure insertion of new test functions and keeps existing tests byte-identical"
    } else if fix_site.inline_test_module.is_some() {
        "the strongest directly-related producer test grip (strong oracle, high-confidence direct relation), inside the seam's own governed inline test module that the shared repair gate admitted; leave it unchanged and add a new test function inside that module, because the edit cage admits only a pure insertion of new test functions"
    } else {
        "a directly-related producer test grip (strong oracle, high-confidence direct relation) on a shared test-surface path: the existing test the shared repair gate names when it names one, otherwise the strongest such test; leave it unchanged and add a new test function in this file, because the edit cage admits only a pure insertion of new test functions"
    }
}

/// The module confinement of an inline-test fix site (#5516), or null for a
/// test-surface fix site. New test functions go inside the governed module
/// only; the CLI before phase captures the same module and the after phase
/// rejects any other change to the file.
fn inline_test_module_boundary(fix_site: &RepairFixSite) -> Value {
    match &fix_site.inline_test_module {
        Some(module) => json!({
            "file": fix_site.file,
            "module": module,
            "boundary": "add new test functions inside this inline test module only; production code, the module declaration and existing tests stay unchanged",
        }),
        None => Value::Null,
    }
}

fn must_not_change(fix_site: &RepairFixSite) -> Vec<String> {
    let production = match &fix_site.inline_test_module {
        Some(module) => crate::output::agent_seam_packets::inline_test_module_edit_statement(
            &fix_site.file,
            module,
        ),
        None => crate::output::agent_seam_packets::EDIT_CAGE_PRODUCTION_STATEMENT.to_string(),
    };
    vec![
        production,
        crate::output::agent_seam_packets::EDIT_CAGE_TERMINALITY_WARNING.to_string(),
    ]
}

/// The allowed edit surface file of one ready item; the readiness gate
/// already established that the fix site is a shared test-surface path.
fn fix_site_file(item: &GapItem) -> String {
    item.repair_readiness
        .fix_site
        .as_ref()
        .map(|site| site.file.clone())
        .unwrap_or_default()
}

/// Test-only fault injection inside `prepare_repair`, keyed by root identity
/// and stage so concurrent tests never see each other's arming (#11116).
#[cfg(test)]
#[path = "repair/injected_prepare_panic_tests.rs"]
pub(super) mod injected_prepare_panic;

/// How many held files a withhold reason names before it counts the rest.
const NAMED_HELD_FILES: usize = 5;

/// The held files a withhold reason names: the first few, then a count. The
/// reason rides on a packet under the response byte bound, so a large dirty
/// tree must not grow it past that bound (#20435).
fn named_files(files: &[String]) -> String {
    let named = files
        .iter()
        .take(NAMED_HELD_FILES)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    match files.len().saturating_sub(NAMED_HELD_FILES) {
        0 => named,
        more => format!("{named} and {more} more"),
    }
}

#[cfg(test)]
pub(super) mod tests;
