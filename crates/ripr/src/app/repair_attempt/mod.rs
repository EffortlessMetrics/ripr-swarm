//! Durable repair-attempt identity, retained inputs, and finish authority.
//!
//! Repository-global artifacts under `target/ripr/workflow` remain compatibility
//! projections. The durable transaction is selected by `RepairAttemptId`, and
//! the after phase consumes the retained before snapshot and packet attached to
//! that exact attempt. Store location is owned by [`store`]: before, status,
//! and after resolve one store identity instead of joining a hardcoded path.

pub(crate) mod retained_run;
mod store;

use crate::agent::loop_commands::{bound_root, display_path, root_path_display, shell_arg};
use crate::analysis::is_test_surface_path;
use crate::edit_cage::{
    AttemptBaseline, EditCagePolicy, EditCageVerdict, HeadMovement,
    evaluate_repository_edit_cage_with_head_movement,
};
use ripr_contract::domain::repair_attempt_wire_is_valid;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) const REPAIR_ATTEMPT_SCHEMA_VERSION: &str = "0.1";
pub(crate) const REPAIR_ATTEMPT_DIRECTORY: &str = "target/ripr/repair-attempts";
const REPAIR_ATTEMPT_MANIFEST: &str = "attempt.json";
const REPAIR_ATTEMPT_COMMITMENT: &str = "before-commitment.sha256";
const REPAIR_ATTEMPT_ARTIFACTS_DIRECTORY: &str = "artifacts";
const REPAIR_ATTEMPT_ID_PREFIX: &str = "repair-attempt-";
const REPAIR_ATTEMPT_ID_HEX_LEN: usize = 24;
/// Role of the attempt-local agent receipt retained at finish. The
/// repository-global `target/ripr/reports/agent-receipt.json` file is a
/// one-slot compatibility projection of the latest finish, not the
/// authoritative copy.
pub(crate) const TERMINAL_RECEIPT_ROLE: &str = "agent_receipt";
/// Role of the verify document the after phase used to produce that receipt.
pub(crate) const TERMINAL_VERIFY_ROLE: &str = "agent_verify";
/// The exact gap producer snapshot used by the retained verify/receipt pair.
pub(crate) const TERMINAL_GAP_AFTER_ROLE: &str = "after_check_findings";
/// The validated caller-supplied focused test run (#13203 slice B).
pub(crate) const TERMINAL_FOCUSED_RUN_ROLE: &str = "focused_test_result";
/// Cargo's default build directory, relative to the workspace root.
const CARGO_DEFAULT_BUILD_OUTPUT_DIR: &str = "target";
/// The lockfile Cargo writes at the workspace root when it resolves
/// dependencies.
const CARGO_WORKSPACE_LOCKFILE: &str = "Cargo.lock";

pub(crate) use store::path_escapes_root;
pub(crate) use store::{
    RepairAttemptStoreAccess, RepairAttemptStoreCurrentness, RepairAttemptStoreIdentity,
    RepairAttemptStoreLocationClass, RepairAttemptStoreRef, quoted_store_flag,
    quoted_store_flag_from_identity, resolve_store,
};

static ATTEMPT_NONCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub(crate) struct RepairAttemptId(String);

impl RepairAttemptId {
    pub(crate) fn parse(value: impl Into<String>) -> Result<Self, String> {
        let value = value.into();
        let Some(_suffix) = value.strip_prefix(REPAIR_ATTEMPT_ID_PREFIX) else {
            return Err(format!(
                "repair attempt ID must start with `{REPAIR_ATTEMPT_ID_PREFIX}`; copy the ID that `ripr agent repair` printed or `ripr agent status` lists"
            ));
        };
        if !repair_attempt_wire_is_valid(&value) {
            return Err(format!(
                "repair attempt ID suffix must contain {REPAIR_ATTEMPT_ID_HEX_LEN} lowercase hexadecimal characters; copy the ID that `ripr agent repair` printed or `ripr agent status` lists"
            ));
        }
        Ok(Self(value))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RepairAttemptState {
    Prepared,
    AwaitingEdit,
    ReadyToFinish,
    Stale,
    Incomparable,
    Failed,
}

impl RepairAttemptState {
    /// The serialized spelling of the state, for surfaces that must use the
    /// same vocabulary the manifest serializes (the #6033 after-phase
    /// failure envelope). One owner beside the enum so the serde rename and
    /// this label cannot drift.
    pub(crate) fn as_label(&self) -> &'static str {
        match self {
            Self::Prepared => "prepared",
            Self::AwaitingEdit => "awaiting_edit",
            Self::ReadyToFinish => "ready_to_finish",
            Self::Stale => "stale",
            Self::Incomparable => "incomparable",
            Self::Failed => "failed",
        }
    }
}

/// The durable state a finished attempt carries for a given finish outcome.
/// One owner beside the finish transition, so the manifest write, `agent
/// status`, and the #6033 after-phase failure envelope cannot drift.
pub(crate) fn repair_attempt_state_for_finish(after: &RepairAttemptAfter) -> RepairAttemptState {
    if after.current {
        match after.verdict.status {
            crate::edit_cage::EditCageVerdictStatus::Compliant => RepairAttemptState::ReadyToFinish,
            crate::edit_cage::EditCageVerdictStatus::Violated => RepairAttemptState::Failed,
            crate::edit_cage::EditCageVerdictStatus::Incomparable => {
                RepairAttemptState::Incomparable
            }
        }
    } else {
        RepairAttemptState::Stale
    }
}

/// The additive marker of a gap-bound attempt (#9103, RIPR-SPEC-0311): the
/// manifest's `seam_id` slot holds the canonical TypeScript gap id and this
/// marker records the diff base the gap's findings were produced against,
/// which the later after phase must re-analyze. Absent on seam-bound
/// attempts, so their manifest bytes are unchanged and the schema version is
/// not bumped.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairAttemptGapBinding {
    /// The base as the caller spelled it (`--base`), shown in restart text.
    pub(crate) base: String,
    /// The full commit that spelling resolved to at the before phase. The
    /// after phase re-analyzes against this commit, never the spelling: a
    /// relative base such as `HEAD~1` names a different commit once the
    /// focused test is committed, which would shrink the diff and make the
    /// gap vanish.
    ///
    /// Absent on a marker written by the C2a build, which recorded only the
    /// symbolic spelling. That ref is never re-resolved as if it were the
    /// original immutable base: such an attempt's after phase refuses with a
    /// fresh-start recipe instead (see [`Self::is_legacy`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) base_commit: Option<String>,
}

impl RepairAttemptGapBinding {
    /// A C2a-era marker without the resolved base commit.
    pub(crate) fn is_legacy(&self) -> bool {
        self.base_commit.is_none()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairAttemptArtifact {
    pub(crate) role: String,
    pub(crate) path: String,
    pub(crate) sha256: String,
    pub(crate) bytes: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairAttemptManifest {
    pub(crate) schema_version: String,
    pub(crate) kind: String,
    pub(crate) repair_attempt_id: RepairAttemptId,
    pub(crate) state: RepairAttemptState,
    pub(crate) root: String,
    pub(crate) repository_head: String,
    pub(crate) producer_version: String,
    pub(crate) seam_id: String,
    /// Present only on a gap-bound attempt, where `seam_id` holds the
    /// canonical gap id (#9103). Part of the before commitment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) gap_binding: Option<RepairAttemptGapBinding>,
    pub(crate) created_unix_ms: u64,
    pub(crate) artifacts: Vec<RepairAttemptArtifact>,
    pub(crate) next_command: String,
    pub(crate) limitations: Vec<String>,
    pub(crate) non_claims: Vec<String>,
    #[serde(default)]
    pub(crate) after: Option<RepairAttemptAfter>,
    /// Durable receipt evaluation for a focused finish, excluded from the before commitment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) focused_receipt_evaluation: Option<FocusedReceiptEvaluation>,
    /// The refusal of this attempt's most recent after phase, when that phase
    /// refused after selecting the attempt. It is an observation, not a state:
    /// it never changes `state` or `after`, the before commitment excludes it,
    /// and the next after phase that reaches the durable finish clears it.
    /// Absent (not `null`) when no refusal is recorded, so manifests without
    /// one keep their exact bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_after_refusal: Option<RepairAttemptAfterRefusal>,
    /// How many after-phase refusals this attempt has recorded in total. It is
    /// monotonic and survives the history cap, so an attempt that already
    /// failed many edits cannot look fresh. Excluded from the before
    /// commitment; absent when zero.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub(crate) after_refusal_count: u32,
    /// The most recent after-phase refusals, oldest first, capped at
    /// `REPAIR_ATTEMPT_REFUSAL_HISTORY_MAX` (the oldest entries drop first;
    /// `after_refusal_count` keeps the true total). `last_after_refusal`
    /// overwrites; this history does not. Excluded from the before commitment;
    /// absent when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) after_refusal_history: Vec<RepairAttemptAfterRefusal>,
    /// Terminal static-result artifacts retained at finish (`agent_receipt`,
    /// and the `agent_verify` document it was built from). Absent or empty on
    /// legacy manifests. Excluded from the before commitment, so adding them
    /// cannot rewrite prepared inputs. Status prefers these over the
    /// one-slot compatibility receipt.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) terminal_artifacts: Vec<RepairAttemptArtifact>,
    /// Portable store identity. Absent on default-store and legacy manifests
    /// so ordinary before → after bytes stay compatible. Explicit stores
    /// record the locator; absolute checkout spelling is not identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) store: Option<RepairAttemptStoreIdentity>,
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

/// Most after-phase refusals retained in `after_refusal_history`.
pub(crate) const REPAIR_ATTEMPT_REFUSAL_HISTORY_MAX: usize = 8;

/// After-phase refusals one attempt may record before its after phase stops
/// retrying and requires a fresh attempt instead of looping.
pub(crate) const REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET: u32 = 5;

/// True once the attempt has recorded as many after-phase refusals as its
/// retry budget allows. The attempt authority owns this decision; callers
/// narrate it but do not recompute it.
pub(crate) fn after_refusal_budget_exhausted(manifest: &RepairAttemptManifest) -> bool {
    after_refusal_total(manifest) >= REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET
}

/// Total after-phase refusals the attempt recorded. A manifest written before
/// the count existed carries only `last_after_refusal`, which is one known
/// refusal, so the total never reads below that.
pub(crate) fn after_refusal_total(manifest: &RepairAttemptManifest) -> u32 {
    manifest
        .after_refusal_count
        .max(u32::from(manifest.last_after_refusal.is_some()))
}

/// Records one refusal: overwrites `last_after_refusal`, counts it, and
/// appends it to the capped history without losing earlier entries.
fn push_after_refusal(manifest: &mut RepairAttemptManifest, refusal: RepairAttemptAfterRefusal) {
    // A legacy manifest holds its one known refusal only in the single slot:
    // seed the count and history from it before the first append.
    if manifest.after_refusal_count == 0
        && manifest.after_refusal_history.is_empty()
        && let Some(legacy) = manifest.last_after_refusal.clone()
    {
        manifest.after_refusal_count = 1;
        manifest.after_refusal_history.push(legacy);
    }
    manifest.after_refusal_count = manifest.after_refusal_count.saturating_add(1);
    manifest.after_refusal_history.push(refusal.clone());
    let excess = manifest
        .after_refusal_history
        .len()
        .saturating_sub(REPAIR_ATTEMPT_REFUSAL_HISTORY_MAX);
    if excess > 0 {
        manifest.after_refusal_history.drain(..excess);
    }
    manifest.last_after_refusal = Some(refusal);
}

/// Why the last after phase of an attempt refused, recorded by the attempt
/// authority so `ripr agent status` can report the outcome instead of
/// repeating the refused command as if nothing had happened.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairAttemptAfterRefusal {
    /// The refusal message the after phase exited with, bounded to
    /// `REPAIR_ATTEMPT_REFUSAL_MAX_BYTES`.
    pub(crate) reason: String,
    /// The repository HEAD when the refusal was recorded, or `None` when it
    /// could not be read.
    pub(crate) repository_head: Option<String>,
    pub(crate) recorded_unix_ms: u64,
}

/// Custody for the one compatibility receipt replaced after the delta bind.
/// No arbitrary path or directory is accepted. The predecessor is resolved
/// only in this attempt's store and must retain a valid issued receipt pair.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReceiptProjectionPredecessor {
    pub(crate) attempt_id: RepairAttemptId,
    pub(crate) kind: crate::edit_cage::AttemptPathChangeKind,
    pub(crate) executable: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairAttemptAfter {
    pub(crate) attempt_id: RepairAttemptId,
    pub(crate) repository_head: String,
    pub(crate) delta_sha256: String,
    /// Version of the delta's post-change identity commitment. Older
    /// attempts did not bind the bytes of an already changed path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) delta_binding: Option<String>,
    /// An already-bound issued receipt that this producer replaces with its
    /// own receipt. Absent for legacy, unowned, or ineligible projections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) receipt_projection_predecessor: Option<ReceiptProjectionPredecessor>,
    pub(crate) packet_sha256: String,
    /// The validated caller claim committed with this finish, before any
    /// separately published terminal files can be recovered by another run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) focused_result: Option<PendingFocusedResult>,
    pub(crate) current: bool,
    pub(crate) verdict: EditCageVerdict,
    /// Paths whose only change was a git-invisible line-ending flip on a path
    /// Git normalizes (`core.autocrlf` or a `text` attribute), so the cage
    /// did not count them as edits (#7377, #13833). Recorded beside the
    /// verdict, not in it, so the receipt binding's verdict comparison is
    /// unchanged. Absent when there were none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) line_ending_only_paths: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PendingFocusedResult {
    pub(crate) record: String,
    pub(crate) custody: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) receipt_protocol: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum FocusedReceiptEvaluation {
    Started,
    Accepted {
        receipt_sha256: String,
        verify_sha256: String,
    },
}

fn open_attempt(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
) -> Result<(RepairAttemptStoreRef, PathBuf, RepairAttemptManifest), String> {
    let store = resolve_store(root, store, RepairAttemptStoreAccess::Open)?;
    let (path, manifest) = load_repair_attempt_by_id(&store, attempt_id)?;
    Ok((store, path, manifest))
}

/// Opens the attempt and returns the raw snapshot bytes the manifest was
/// decoded from, so committing writers can prove their base matches their
/// parse (see `load_repair_attempt_snapshot_by_id`).
fn open_attempt_with_bytes(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
) -> Result<
    (
        RepairAttemptStoreRef,
        PathBuf,
        Vec<u8>,
        RepairAttemptManifest,
    ),
    String,
> {
    let store = resolve_store(root, store, RepairAttemptStoreAccess::Open)?;
    let (path, raw, manifest) = load_repair_attempt_snapshot_by_id(&store, attempt_id)?;
    Ok((store, path, raw, manifest))
}

/// Resolves the retained packet an attempt-bound receipt must bind against.
/// The public `agent receipt --attempt <id>` route reads this attempt's
/// retained packet — the same authority the after phase consumes — instead
/// of the repository-global compatibility packet, which a later attempt for
/// any seam silently replaces (#4332).
pub(crate) fn retained_attempt_packet_path(
    root: &Path,
    seam_id: &str,
    attempt_id: &str,
) -> Result<PathBuf, String> {
    let store = resolve_store(root, None, RepairAttemptStoreAccess::Open)?;
    let attempt_id = RepairAttemptId::parse(attempt_id.to_string())?;
    let (_, manifest) = load_repair_attempt_by_id(&store, &attempt_id)?;
    if manifest.seam_id != seam_id {
        return Err(format!(
            "repair attempt {} belongs to seam `{}`, not `{seam_id}`",
            attempt_id.as_str(),
            manifest.seam_id
        ));
    }
    let packet = find_manifest_artifact(&manifest, "agent_packet")?;
    Ok(store.canonical_root().join(&packet.path))
}

/// The only attempt state that may authorize a receipt. This is deliberately
/// derived from the durable manifest and its immutable before artifacts rather
/// than from the workflow filenames, which are compatibility outputs.
pub(crate) fn receipt_binding_from(
    root: &Path,
    store: Option<&Path>,
    seam_id: &str,
    packet_path: &Path,
    attempt_id: Option<&str>,
) -> Result<serde_json::Value, ReceiptBindingError> {
    // Refusals name the root the caller typed, bound lexically against the
    // working directory so a pasted command runs from anywhere (#3999), never
    // the canonicalized verbatim path the store resolver hands back below
    // (#4332); the resolver owns the store identity and its canonicalization
    // (#4797).
    let root_display = bound_root(&root.to_string_lossy());
    let store = resolve_store(root, store, RepairAttemptStoreAccess::Open)?;
    let root = store.canonical_root().to_path_buf();
    let packet = crate::bounded_input::read_regular_bytes(packet_path).map_err(|error| {
        format!(
            "read repair packet {} failed: {error}",
            packet_path.display()
        )
    })?;
    let packet_sha256 = sha256_bytes(&packet);
    let (manifest_path, manifest) = if let Some(attempt_id) = attempt_id {
        let attempt_id = RepairAttemptId::parse(attempt_id.to_string())?;
        let loaded = load_repair_attempt_by_id(&store, &attempt_id)?;
        if loaded.1.seam_id != seam_id {
            return Err(ReceiptBindingError::Other(format!(
                "repair attempt {} belongs to seam `{}`, not `{seam_id}`",
                attempt_id.as_str(),
                loaded.1.seam_id
            )));
        }
        loaded
    } else {
        let mut matches = Vec::new();
        for entry in inventory_repair_attempts_in(&store)? {
            let RepairAttemptInventoryEntry::Valid(manifest) = entry else {
                continue;
            };
            if manifest.seam_id == seam_id {
                let path = store
                    .attempt_directory(&manifest.repair_attempt_id)
                    .join(REPAIR_ATTEMPT_MANIFEST);
                matches.push((path, *manifest));
            }
        }
        if matches.len() != 1 {
            // #4332: the message names the working next action in both
            // directions. Found zero: there is nothing to pick, so it names
            // the start command. Found many: it names the ids so the agent
            // can select one with the receipt's own `--attempt` flag instead
            // of rerunning to discover them.
            let restart = format!(
                "ripr agent repair --root {} --seam-id {} --phase before",
                shell_arg(&root_display),
                shell_arg(seam_id)
            );
            let ids = matches
                .iter()
                .map(|(_, manifest)| manifest.repair_attempt_id.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let detail = if matches.is_empty() {
                format!("no repair attempt exists for gap `{seam_id}`; start one with `{restart}`")
            } else {
                format!(
                    "found {}: {ids}; pass --attempt <id> to select the attempt the receipt binds to exactly",
                    matches.len()
                )
            };
            return Err(ReceiptBindingError::Other(format!(
                "receipt requires exactly one repair attempt for seam `{seam_id}`: {detail} (`ripr agent status` lists the attempts)"
            )));
        }
        matches.pop().ok_or_else(|| {
            "missing attempt; start one with `ripr agent repair`, then rerun".to_string()
        })?
    };
    let mut policy = edit_cage_policy_from_packet_in(
        &root,
        std::str::from_utf8(&packet)
            .map_err(|error| format!("repair packet is not UTF-8: {error}; pass the JSON packet that `ripr agent repair` wrote"))?,
        seam_id,
    )?;
    include_explicit_store_operational_write(
        &mut policy,
        store.canonical_root(),
        Some(Path::new(store.locator())),
        Some(&manifest.repair_attempt_id),
    )?;
    let after = manifest
        .after
        .as_ref()
        .ok_or_else(|| "repair attempt has no after-phase verdict; run `ripr agent repair --phase after` for this attempt first".to_string())?;
    if manifest.state != RepairAttemptState::ReadyToFinish
        || !after.current
        || after.verdict.status != crate::edit_cage::EditCageVerdictStatus::Compliant
    {
        // #4332: the refusal uses the vocabulary the serialized manifest and
        // the cage verdict use (`ready_to_finish`, `compliant`), not Debug
        // spellings the agent just read differently, and glosses `current`
        // because a bare `current false` does not say what moved.
        let current_gloss = if after.current {
            String::new()
        } else {
            " (repository HEAD moved since the after phase recorded its verdict; `ripr agent status` reads which head)".to_string()
        };
        return Err(ReceiptBindingError::Other(format!(
            "repair attempt {} is not receipt-ready: state `{}`, current {}{}, verdict `{}`; run `ripr agent status` to see why, then start a new attempt with `ripr agent repair`",
            manifest.repair_attempt_id.as_str(),
            repair_attempt_state_label(&manifest.state),
            after.current,
            current_gloss,
            after.verdict.status.as_label(),
        )));
    }
    // The receipt names the after head the finish recorded. That head is the
    // prepared head, or a descendant reached only by commits the edit cage
    // evaluated (a committed focused test); anything else is stale.
    let current_head = crate::agent::artifact::current_git_head(&root)?;
    if current_head != after.repository_head
        || (current_head != manifest.repository_head
            && !crate::agent::artifact::git_merge_base_is_ancestor(
                &root,
                &manifest.repository_head,
                &current_head,
            )?)
    {
        return Err(ReceiptBindingError::Other("repair attempt receipt is stale relative to repository HEAD; start a new attempt with `ripr agent repair` on the current HEAD".to_string()));
    }
    let packet_artifact = find_manifest_artifact(&manifest, "agent_packet")?;
    let packet_artifact_bytes = crate::bounded_input::read_regular_bytes(root.join(&packet_artifact.path))
        .map_err(|error| format!("read staged agent packet failed: {error}; restore the attempt's staged packet, or start a new attempt with `ripr agent repair`"))?;
    if sha256_bytes(&packet_artifact_bytes) != packet_artifact.sha256
        || packet_artifact.sha256 != packet_sha256
        || after.packet_sha256 != packet_sha256
    {
        return Err(ReceiptBindingError::Other(
            "repair attempt packet binding is tampered or replayed".to_string(),
        ));
    }
    let (verdict, binding_holds) = recompute_after_verdict_binding(&root, &manifest, after)?;
    if !binding_holds {
        // Name what is known and the route for each caller. The after phase
        // reaches this refusal after it recorded its verdict, so only a new
        // attempt recovers it; a receipt retry recovers by undoing the change.
        let store_flag = quoted_store_flag_from_identity(manifest.store.as_ref());
        let status = format!(
            "ripr agent status --root {}{store_flag}",
            shell_arg(&root_display)
        );
        let restart = crate::app::gap_bound_repair::repair_start_command(
            &root_display,
            &store_flag,
            &manifest.seam_id,
            manifest
                .gap_binding
                .as_ref()
                .map(|binding| binding.base.as_str()),
        );
        // A staging name an interrupted writer left beside a retained artifact
        // is the one cause with a one-step fix, so name it first.
        let residue = staged_residue_cause(&root, &manifest);
        return Err(ReceiptBindingError::Other(format!(
            "repair attempt after verdict binding is tampered or stale: the recorded binding no longer matches the attempt.\n\
             {residue}Causes: command output redirected into a repository file during the run (stdout or stderr, including under `target/ripr`), or a path outside `target/ripr` that changed after the after phase bound it.\n\
             Next: `{status}` reads the attempt's state.\n\
             From `ripr agent receipt`: remove the stray file or the later edit (keep a copy first, so you do not revert your bound repair edit) and rerun.\n\
             From the after phase: the verdict is already recorded, so a rerun reports the attempt as already finished and only a new attempt recovers it.\n\
             The restart refuses while your repair edit is present, because that edit already reads the gap as exposed.\n\
             To restart: 1. Copy your edited test file(s) outside the repository and check the copy is complete before overwriting anything.\n\
             2. Restore each file's pre-edit content yourself; a newly created test file has no pre-edit content, so move it aside or remove it. Restoring bytes can leave the repair staged, so unstage it if needed (`git restore --staged <file>`).\n\
             3. Run `{restart}`; if it fails, put your copy back.\n\
             4. Re-apply your edit and run the new --attempt command it prints.\n\
             Write command output outside the repository."
        )));
    }
    validate_trusted_head_surface(
        &root,
        &policy,
        &verdict.changed_paths,
        &manifest.repository_head,
    )?;
    let manifest_path = display_path(&manifest_path);
    let mut binding = serde_json::json!({
        "attempt_id": after.attempt_id.as_str(),
        "manifest": manifest_path,
        "seam_id": manifest.seam_id,
        "before_head": manifest.repository_head,
        "after_head": after.repository_head,
        "packet_sha256": after.packet_sha256,
        "delta_sha256": after.delta_sha256,
        "current": after.current,
        "edit_cage_verdict": after.verdict,
    });
    // A gap-bound attempt (#9103) records the diff base it was analyzed
    // against; seam-bound receipts omit the member, so their bytes are unchanged.
    if let (Some(gap), Some(object)) = (&manifest.gap_binding, binding.as_object_mut()) {
        object.insert(
            "gap_binding".to_string(),
            serde_json::json!({ "base": gap.base, "base_commit": gap.base_commit }),
        );
    }
    Ok(binding)
}

/// The recorded gap binding of the named attempt (#9103); `None` for a
/// seam-bound attempt.
pub(crate) fn attempt_gap_binding_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &str,
) -> Result<Option<RepairAttemptGapBinding>, String> {
    let attempt_id = RepairAttemptId::parse(attempt_id.to_string())?;
    let (_, _, manifest) = open_attempt(root, store, &attempt_id)?;
    Ok(manifest.gap_binding)
}

/// The canonical gap id a gap-bound attempt binds, if any.
pub(crate) fn manifest_focus_gap_id(manifest: &RepairAttemptManifest) -> Option<&str> {
    manifest
        .gap_binding
        .as_ref()
        .map(|_| manifest.seam_id.as_str())
}

/// Recompute the edit-cage delta from the live worktree under the admitting
/// rule and compare it with the after verdict the finish bound. Shared by
/// receipt issuance and the read-only currentness reading so `status` cannot
/// call an attempt current that `receipt` would refuse (#9501). The error is
/// an unreadable or tampered baseline; `false` is drift from the bound verdict.
/// The leading refusal line naming staged publication residue in the attempt's
/// artifacts directory, or nothing when there is none. The residue is what an
/// interrupted writer leaves between linking a retained artifact into place
/// and removing its staging name; removing the staging name restores
/// currentness without any other change to the attempt.
fn staged_residue_cause(root: &Path, manifest: &RepairAttemptManifest) -> String {
    let Some(artifacts) = root
        .join(manifest_relative_path(manifest))
        .parent()
        .map(|attempt| attempt.join("artifacts"))
    else {
        return String::new();
    };
    let names = crate::edit_cage::staged_publication_residue_names(&artifacts);
    if names.is_empty() {
        return String::new();
    }
    let listed = names
        .iter()
        .map(|name| format!("`{}`", artifacts.join(name).display()))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "Cause found: an interrupted publication left a staging file beside a retained artifact: {listed}. Remove it (it is the leftover of an interrupted publication, not part of the attempt's evidence) and rerun; no other change to the attempt is needed.\n"
    )
}

fn recompute_after_verdict_binding(
    root: &Path,
    manifest: &RepairAttemptManifest,
    after: &RepairAttemptAfter,
) -> Result<(crate::edit_cage::EditCageVerdict, bool), String> {
    let (verdict, holds) = recompute_after_verdict_binding_of_delta(root, manifest, after)?;
    // The edit cage accepts the staged publication pair an interrupted writer
    // leaves (#12791) so a later capture is not ambiguous, but a finished
    // attempt whose artifacts directory still holds such a staging name has a
    // partly retained publication: it is not current until the residue is gone.
    if holds {
        let artifacts = root
            .join(manifest_relative_path(manifest))
            .parent()
            .map(|attempt| attempt.join("artifacts"));
        if let Some(artifacts) = artifacts
            && crate::edit_cage::directory_has_staged_publication_residue(&artifacts)
        {
            return Ok((verdict, false));
        }
    }
    Ok((verdict, holds))
}

fn recompute_after_verdict_binding_of_delta(
    root: &Path,
    manifest: &RepairAttemptManifest,
    after: &RepairAttemptAfter,
) -> Result<(crate::edit_cage::EditCageVerdict, bool), String> {
    if after.delta_binding.as_deref() != Some("path-state-v1") {
        return Err("repair attempt has no post-change path identity binding; currentness cannot be established, so start a new attempt with `ripr agent repair`".to_string());
    }
    let baseline_artifact = find_manifest_artifact(manifest, "edit_cage_baseline")?;
    let baseline_bytes = crate::bounded_input::read_regular_bytes(root.join(&baseline_artifact.path))
        .map_err(|error| format!("read staged edit-cage baseline failed: {error}; restore the attempt's staged baseline file, or start a new attempt with `ripr agent repair`"))?;
    if sha256_bytes(&baseline_bytes) != baseline_artifact.sha256 {
        return Err("repair attempt edit-cage baseline binding is tampered".to_string());
    }
    let baseline: AttemptBaseline = serde_json::from_slice(&baseline_bytes)
        .map_err(|error| format!("decode edit-cage baseline failed: {error}; the staged baseline is damaged, so start a new attempt with `ripr agent repair`"))?;
    // Recomputed under the admitting rule: for an attempt whose head did not
    // move it is identical to the exact-head rule, and an attempt whose finish
    // required the exact head and saw it move is already refused as stale.
    let (mut delta, _) = evaluate_repository_edit_cage_with_head_movement(
        &baseline,
        HeadMovement::AdmitDescendantCommits,
    )?;
    crate::edit_cage::omit_attempt_manifest_identity(
        &mut delta,
        &baseline,
        &manifest_relative_path(manifest),
    )?;
    // The after phase, a rerun of `ripr agent receipt`, and `ripr agent
    // status` write command-owned files under `target/ripr` after the finish
    // bound its verdict. Those later operational writes are not part of the
    // attempt; any other movement still breaks the binding.
    let mut protected: Vec<&str> = if manifest.gap_binding.is_some() {
        GAP_WORKFLOW_PROJECTIONS.to_vec()
    } else {
        Vec::new()
    };
    // A finish since #15060 leaves the derived scan bundle out of its bound
    // delta, so a later re-check's rewrite of it is ignored here too. A staged
    // copy is kept and protected from the later-write filter, so it still
    // breaks the binding. A receipt whose bound verdict lists the bundle was
    // finished before that rule and keeps its original reading.
    let bundle = crate::edit_cage::derived_cache_bundle_path(&baseline)
        .filter(|path| !after.verdict.changed_paths.contains(path));
    if let Some(bundle) = &bundle {
        crate::edit_cage::omit_derived_cache_bundle(&mut delta, &baseline);
        protected.push(bundle.as_str());
    }
    let normalize = |delta: &crate::edit_cage::AttemptDelta| {
        crate::edit_cage::without_later_operational_writes_protecting(
            baseline.policy(),
            delta,
            &after.verdict.changed_paths,
            &protected,
        )
    };
    let matches = |delta: &crate::edit_cage::AttemptDelta| -> Result<_, String> {
        let verdict = crate::edit_cage::evaluate_edit_cage(baseline.policy(), delta);
        let delta_bytes = serde_json::to_vec(delta)
            .map_err(|error| format!("serialize repair delta failed: {error}; rerun, and report a repeat as a ripr bug with this message"))?;
        Ok((
            verdict.clone(),
            sha256_bytes(&delta_bytes) == after.delta_sha256 && verdict == after.verdict,
        ))
    };
    // A declared retained gap snapshot is terminal evidence on every
    // accepting route, including exact receipt replacement and missing
    // projections. An exact live delta must not bypass its validation.
    let validate_terminal = || -> Result<(), String> {
        if find_terminal_artifact_by_role(manifest, TERMINAL_GAP_AFTER_ROLE).is_some()
            && !matches!(
                load_attempt_terminal_receipt(root, manifest),
                AttemptTerminalReceipt::Issued { .. }
            )
        {
            return Err("retained gap terminal evidence is unavailable; restore the attempt's retained files, or start a new attempt with `ripr agent repair`".to_string());
        }
        Ok(())
    };
    let delta = normalize(&delta);
    let (verdict, holds) = matches(&delta)?;
    if holds {
        validate_terminal()?;
        return Ok((verdict, true));
    }
    // Historical custody does not require A to remain current and never
    // recurses into currentness. Load the pair once, not once per missing
    // projection's executable-bit candidate. Missing custody disables only
    // receipt reconstruction, not an otherwise exact projection match.
    let receipt_projection =
        after
            .receipt_projection_predecessor
            .as_ref()
            .and_then(|predecessor| {
                let locator = manifest
                    .store
                    .as_ref()
                    .map(|store| Path::new(&store.locator));
                let (_, _, prior) = open_attempt(root, locator, &predecessor.attempt_id).ok()?;
                Some((
                    issued_terminal_receipt_bytes(root, &prior).ok()?,
                    issued_terminal_receipt_bytes(root, manifest).ok()?,
                ))
            });
    let matches_with_receipt = |candidate: &crate::edit_cage::AttemptDelta| -> Result<_, String> {
        let (verdict, holds) = matches(candidate)?;
        if holds {
            validate_terminal()?;
            return Ok((verdict, true));
        }
        let (Some(predecessor), Some((prior, issued))) =
            (&after.receipt_projection_predecessor, &receipt_projection)
        else {
            return Ok((verdict, false));
        };
        let mut reconstructed = candidate.clone();
        if !crate::edit_cage::reconstruct_receipt_projection(
            &mut reconstructed,
            &baseline,
            predecessor.kind,
            predecessor.executable,
            prior,
            issued,
        ) {
            return Ok((verdict, false));
        }
        let (verdict, holds) = matches(&reconstructed)?;
        if holds {
            validate_terminal()?;
        }
        Ok((verdict, holds))
    };
    let (receipt_verdict, holds) = matches_with_receipt(&delta)?;
    if holds {
        return Ok((receipt_verdict, true));
    }
    let projections = match retained_missing_gap_projections(root, manifest) {
        Ok(projections) if !projections.is_empty() => projections,
        _ => return Ok((verdict, false)),
    };
    let mut matching = None;
    let mut count = 0u32;
    crate::edit_cage::visit_reconstructed_workflow_deltas(
        &baseline,
        HeadMovement::AdmitDescendantCommits,
        &projections,
        |mut candidate| {
            crate::edit_cage::omit_attempt_manifest_identity(
                &mut candidate,
                &baseline,
                &manifest_relative_path(manifest),
            )?;
            if bundle.is_some() {
                crate::edit_cage::omit_derived_cache_bundle(&mut candidate, &baseline);
            }
            let candidate = normalize(&candidate);
            // The absent gap projection and present A-to-B receipt slot
            // are disjoint identities; both may need reconstruction before
            // the one whole-delta comparison. Count this candidate once.
            let (candidate_verdict, holds) = matches_with_receipt(&candidate)?;
            if holds {
                count += 1;
                matching = Some(candidate_verdict);
            }
            Ok(())
        },
    )?;
    if count == 1 {
        return Ok((
            matching.ok_or("matching projection candidate disappeared")?,
            true,
        ));
    }
    Ok((verdict, false))
}

const GAP_WORKFLOW_PROJECTIONS: [&str; 6] = [
    "target/ripr/workflow/before.check-findings.json",
    "target/ripr/workflow/gap-repair-packet.json",
    "target/ripr/workflow/attempt-baseline.json",
    "target/ripr/workflow/after.check-findings.json",
    "target/ripr/workflow/agent-verify.json",
    "target/ripr/workflow/analysis-outcome.json",
];

/// Return only absent projections whose exact producer bytes are anchored in
/// this attempt. A legacy pair or incomplete retention supplies no custody.
fn retained_missing_gap_projections(
    root: &Path,
    manifest: &RepairAttemptManifest,
) -> Result<Vec<crate::edit_cage::MissingWorkflowProjection>, String> {
    if manifest.gap_binding.is_none() {
        return Ok(Vec::new());
    }
    let receipt = match load_attempt_terminal_receipt(root, manifest) {
        AttemptTerminalReceipt::Issued { value, .. } => value,
        _ => return Ok(Vec::new()),
    };
    let read_role = |role: &str, terminal: bool| -> Result<Vec<u8>, String> {
        let artifact = if terminal {
            find_terminal_artifact_by_role(manifest, role)
                .ok_or_else(|| format!("missing terminal role {role}; restore the attempt's retained files, or start a new attempt with `ripr agent repair`"))?
        } else {
            find_manifest_artifact(manifest, role)?
        };
        if artifact.bytes > crate::edit_cage::MAX_CAPTURE_FILE_BYTES {
            return Err(format!(
                "retained role {role} is too large; remove the oversized retained file and start a new attempt with `ripr agent repair`"
            ));
        }
        read_attempt_artifact_bytes_with_limit(
            root,
            manifest,
            artifact,
            crate::edit_cage::MAX_CAPTURE_FILE_BYTES,
        )
    };
    let verify = read_role(TERMINAL_VERIFY_ROLE, true)?;
    let after = read_role(TERMINAL_GAP_AFTER_ROLE, true)?;
    validate_retained_gap_after(
        root,
        manifest,
        &receipt,
        &verify,
        &after,
        RetainedGapAfterUse::CurrentEvidence,
    )?;
    let recorded_root = receipt
        .pointer("/provenance/repo_root")
        .and_then(serde_json::Value::as_str)
        .ok_or("retained receipt has no root; rerun `ripr agent receipt` for this attempt")?;
    // Three separate refusals, so a mismatch names the half of the binding
    // that failed instead of the whole conjunction.
    if !recorded_workflow_path_matches(
        root,
        recorded_root,
        receipt
            .pointer("/provenance/verify_artifact/path")
            .and_then(serde_json::Value::as_str),
        GAP_WORKFLOW_PROJECTIONS[4],
    )? {
        return Err("retained verify path is not the workflow projection; restore the retained verify file, or start a new attempt with `ripr agent repair`".to_string());
    }
    let before = read_role(
        crate::app::gap_bound_repair::GAP_BOUND_BEFORE_SNAPSHOT_ROLE,
        false,
    )?;
    let packet = read_role("agent_packet", false)?;
    let baseline = read_role("edit_cage_baseline", false)?;
    let sources = [before, packet, baseline, after.clone(), verify, after];
    let mut missing = Vec::new();
    let mut total = 0u64;
    for (path, bytes) in GAP_WORKFLOW_PROJECTIONS.iter().zip(sources) {
        match std::fs::symlink_metadata(root.join(path)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                total += bytes.len() as u64;
                if total > 64 * 1024 * 1024 {
                    return Err("missing projection custody exceeds the capture budget; recreate the missing workflow files or start a new attempt with `ripr agent repair`".to_string());
                }
                missing.push(crate::edit_cage::MissingWorkflowProjection {
                    path: PathBuf::from(*path),
                    bytes,
                });
            }
            Ok(_) => {}
            Err(error) => {
                return Err(format!(
                    "inspect workflow projection {path} failed: {error}; check the path is readable, then rerun"
                ));
            }
        }
    }
    Ok(missing)
}

/// The retained pair, not a JSON attempt id or canonical pathname, supplies
/// producer custody. Bound the reads before historical validation.
fn issued_terminal_receipt_bytes(
    root: &Path,
    manifest: &RepairAttemptManifest,
) -> Result<Vec<u8>, String> {
    for role in [TERMINAL_RECEIPT_ROLE, TERMINAL_VERIFY_ROLE] {
        let artifact = find_terminal_artifact_by_role(manifest, role)
            .ok_or("issued receipt pair is missing; rerun `ripr agent receipt` for this attempt")?;
        if artifact.bytes > crate::edit_cage::MAX_CAPTURE_FILE_BYTES {
            return Err("issued receipt pair exceeds capture limit; remove the oversized retained files and rerun `ripr agent receipt`".to_string());
        }
    }
    if !matches!(
        load_attempt_terminal_receipt(root, manifest),
        AttemptTerminalReceipt::Issued { .. }
    ) {
        return Err("receipt predecessor is not a validated issued pair; rerun `ripr agent verify` and `ripr agent receipt` for the earlier attempt first".to_string());
    }
    let artifact = find_terminal_artifact_by_role(manifest, TERMINAL_RECEIPT_ROLE)
        .ok_or("issued receipt disappeared")?;
    read_terminal_artifact_bytes(root, manifest, artifact)
}

fn receipt_projection_predecessor(
    root: &Path,
    manifest: &RepairAttemptManifest,
    baseline: &AttemptBaseline,
    delta: &crate::edit_cage::AttemptDelta,
) -> Option<ReceiptProjectionPredecessor> {
    use std::io::Read as _;
    let path = root.join(crate::agent::loop_commands::WORKFLOW_AGENT_RECEIPT_ARTIFACT);
    let file = crate::output::file_write::open_regular_read(&path).ok()?;
    let mut bytes = Vec::new();
    file.take(crate::edit_cage::MAX_CAPTURE_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let (kind, executable) =
        crate::edit_cage::receipt_projection_identity(delta, baseline, &bytes)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let attempt_id = RepairAttemptId::parse(
        value
            .pointer("/repair_attempt/attempt_id")?
            .as_str()?
            .to_string(),
    )
    .ok()?;
    if attempt_id == manifest.repair_attempt_id {
        return None;
    }
    let locator = manifest
        .store
        .as_ref()
        .map(|store| Path::new(&store.locator));
    let (_, _, prior) = open_attempt(root, locator, &attempt_id).ok()?;
    if issued_terminal_receipt_bytes(root, &prior).ok()? != bytes {
        return None;
    }
    Some(ReceiptProjectionPredecessor {
        attempt_id,
        kind,
        executable,
    })
}

fn manifest_relative_path(manifest: &RepairAttemptManifest) -> PathBuf {
    Path::new(
        manifest
            .store
            .as_ref()
            .map_or(REPAIR_ATTEMPT_DIRECTORY, |store| store.locator.as_str()),
    )
    .join(manifest.repair_attempt_id.as_str())
    .join(REPAIR_ATTEMPT_MANIFEST)
}

/// Resolve the retained before snapshot a verify document must name, and read
/// its bytes. Shared path binding for receipt issuance
/// ([`validate_verify_binding_from`]) and stored-receipt reads
/// ([`validate_verify_before_commitment_to_manifest`]); each caller keeps its
/// own content-digest check by design (full live validation at issuance,
/// commitment recomputation at read).
fn read_retained_before_snapshot(
    root: &Path,
    manifest: &RepairAttemptManifest,
    verify_before_path: &str,
) -> Result<String, String> {
    let attempt_id = manifest.repair_attempt_id.as_str();
    // A gap-bound attempt (#9103) retains a check-findings before snapshot
    // under its own role; a seam-bound attempt retains the repo-exposure one.
    let before_role = if manifest.gap_binding.is_some() {
        crate::app::gap_bound_repair::GAP_BOUND_BEFORE_SNAPSHOT_ROLE
    } else {
        "before_snapshot"
    };
    let expected = find_manifest_artifact(manifest, before_role)?;
    let expected_path = root
        .join(&expected.path)
        .canonicalize()
        .map_err(|error| format!("canonicalize retained before snapshot failed: {error}; restore the attempt's retained before snapshot, or start a new attempt with `ripr agent repair`"))?;
    let actual_path = root
        .join(verify_before_path)
        .canonicalize()
        .map_err(|error| format!("canonicalize verify before snapshot failed: {error}; pass an existing `--before` snapshot path to `ripr agent verify`"))?;
    if actual_path != expected_path {
        return Err(format!(
            "verify before snapshot {} is not the retained snapshot for attempt {}; pass that attempt's retained before snapshot as `--before` to `ripr agent verify`",
            crate::output::path::human_path(&actual_path),
            attempt_id
        ));
    }
    crate::bounded_input::read_regular_input(&expected_path).map_err(|error| {
        format!(
            "read retained before snapshot {} failed: {error}",
            crate::output::path::human_path(&expected_path)
        )
    })
}

/// Ensure a verify document consumed for an exact attempt names that attempt's
/// retained before snapshot and its committed content digest.
pub(crate) fn validate_verify_binding_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &str,
    verify_before_path: &str,
    verify_before_sha256: &str,
) -> Result<(), String> {
    let attempt_id = RepairAttemptId::parse(attempt_id.to_string())?;
    let (store, _, manifest) = open_attempt(root, store, &attempt_id)?;
    let root = store.canonical_root().to_path_buf();
    let before_snapshot = read_retained_before_snapshot(&root, &manifest, verify_before_path)?;
    // The retained snapshot's declared kind selects its validator, so a
    // gap-bound attempt's check-findings before snapshot is validated as the
    // findings artifact it is.
    let validated = crate::agent::artifact::validate_verify_snapshot(
        &root,
        &before_snapshot,
        crate::agent::artifact::RETAINED_BEFORE_SUBJECT,
        manifest_focus_gap_id(&manifest),
    )?;
    if verify_before_sha256 != validated.content_sha256 {
        return Err(format!(
            "verify before snapshot digest does not match attempt {}; rerun `ripr agent verify` with the attempt's retained before snapshot",
            attempt_id.as_str()
        ));
    }
    Ok(())
}

/// Bind a verify document's declared before content digest to the retained
/// before snapshot's recomputed commitment, for readers that already hold a
/// validated manifest. Unlike [`validate_verify_binding_from`] (receipt
/// issuance, which fully validates the evidence), this performs no
/// repository access beyond resolving the retained path: the retained bytes
/// are already commitment-anchored, and issued receipts must stay readable
/// at an unknown HEAD.
pub(crate) fn validate_verify_before_commitment_to_manifest(
    root: &Path,
    manifest: &RepairAttemptManifest,
    verify_before_path: &str,
    verify_before_sha256: &str,
) -> Result<(), String> {
    let attempt_id = manifest.repair_attempt_id.as_str();
    let before_snapshot = read_retained_before_snapshot(root, manifest, verify_before_path)?;
    let recomputed = crate::agent::artifact::recompute_content_commitment(&before_snapshot)?;
    if verify_before_sha256 != recomputed {
        return Err(format!(
            "verify before snapshot digest does not match attempt {attempt_id}; rerun `ripr agent verify` with the attempt's retained before snapshot"
        ));
    }
    Ok(())
}

/// Validate a stored receipt against the verify document it claims, binding
/// the verdict instead of trusting the receipt's verdict strings alone
/// (#5256). This is the one verdict-binding authority for the terminal
/// loader, the legacy compatibility read, and pending retention: every path
/// that can report `finished` re-validates the pair through it.
///
/// The checks, in order: the verify document carries the current
/// agent-verify schema; the receipt's recorded verify digest matches
/// `verify_bytes`; the receipt names this attempt's seam in both rendered
/// seam fields; the verify document names this attempt's retained before
/// snapshot with its committed content digest; the receipt's seam change,
/// movement, lifecycle state, and guidance kind equal the verdict the verify
/// document records for this seam; and the receipt's status equals what its
/// own recorded analysis-outcome projection renders. Anything else is a
/// binding failure, never an issued reading.
///
/// This is digest-plus-semantics validation over stored bytes, deliberately
/// not a canonical re-render: the named after snapshot may be superseded or
/// gone, so readers must not recompute the verify document here. Promotion
/// (pending retention) additionally runs the full canonical receipt-issuance
/// validation while the workflow files are fresh. No repository access beyond
/// path resolution happens here, so issued receipts stay readable at an
/// unknown HEAD; only the before commitment is recomputed from the retained
/// bytes, never re-validated as live evidence.
///
/// Passing this validator is necessary but not sufficient for an issued
/// reading: both read paths additionally run
/// [`canonically_admit_terminal_pair`], which refuses never-promoted and
/// jointly rewritten pairs whenever the named snapshots are still present.
pub(crate) fn validate_issued_receipt_evidence(
    root: &Path,
    manifest: &RepairAttemptManifest,
    receipt: &serde_json::Value,
    verify_bytes: &[u8],
) -> Result<(), String> {
    let verify: serde_json::Value = serde_json::from_slice(verify_bytes).map_err(|error| {
        // The attempt store keeps the verify document's exact bytes, so a
        // re-encoded copy (#15936) is refused here; say why instead of
        // reporting a JSON syntax error at column 1.
        if verify_bytes.starts_with(&[0xEF, 0xBB, 0xBF])
            || verify_bytes.starts_with(&[0xFF, 0xFE])
            || verify_bytes.starts_with(&[0xFE, 0xFF])
        {
            "repair attempt verify document starts with a byte-order mark, but a repair attempt binds the exact UTF-8 bytes `ripr agent verify --json` printed; write it without re-encoding (in Windows PowerShell 5.1, `cmd /c \"ripr agent verify ... --json > verify.json\"`)".to_string()
        } else {
            format!("repair attempt verify document is not JSON: {error}; regenerate it with `ripr agent verify --json`")
        }
    })?;
    let schema_version = verify
        .get("schema_version")
        .and_then(serde_json::Value::as_str);
    if schema_version != Some(crate::output::outcome::AGENT_VERIFY_SCHEMA_VERSION) {
        return Err(format!(
            "repair attempt verify document has unsupported schema version `{}`; expected `{}` from ripr agent verify; regenerate it with `ripr agent verify --json`",
            schema_version.unwrap_or("<missing>"),
            crate::output::outcome::AGENT_VERIFY_SCHEMA_VERSION
        ));
    }
    let recorded = receipt
        .pointer("/provenance/verify_artifact/sha256")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| {
            "repair attempt receipt does not record its verify artifact digest".to_string()
        })?;
    if recorded != sha256_bytes(verify_bytes) {
        return Err(
            "repair attempt receipt names a different verify document than the stored bytes"
                .to_string(),
        );
    }
    // The receipt must name the seam this attempt repaired, in both fields
    // the producer renders: a receipt minted for another seam — even one
    // with the same movement — is not this attempt's evidence.
    for pointer in ["/seam/seam_id", "/provenance/seam_id"] {
        let recorded_seam = receipt.pointer(pointer).and_then(serde_json::Value::as_str);
        if recorded_seam != Some(manifest.seam_id.as_str()) {
            return Err(format!(
                "repair attempt receipt {pointer} `{}` is not the attempt seam `{}`; use the receipt that `ripr agent receipt` issued for this attempt",
                recorded_seam.unwrap_or("<missing>"),
                manifest.seam_id
            ));
        }
    }
    // A gap-bound attempt's receipt is evidence only of the gap its verify
    // document closed (#9103).
    validate_gap_bound_receipt_closure(
        manifest.gap_binding.is_some(),
        &manifest.seam_id,
        &verify,
        receipt,
    )?;
    let input_paths =
        crate::output::agent_receipt::agent_receipt_input_paths_from_value(&verify)
            .map_err(|error| format!("repair attempt verify document is malformed: {error}; regenerate it with `ripr agent verify --json`"))?;
    let before_sha256 = verify
        .pointer("/inputs/before_content_sha256")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| {
            "repair attempt verify document is missing before_content_sha256".to_string()
        })?;
    validate_verify_before_commitment_to_manifest(
        root,
        manifest,
        &input_paths.before,
        before_sha256,
    )?;
    let expected =
        crate::output::agent_receipt::expected_receipt_verdict(&verify, &manifest.seam_id)
            .map_err(|error| {
                format!(
                    "repair attempt verify document names no verdict for gap `{}`: {error}",
                    manifest.seam_id
                )
            })?;
    let field = |pointer: &str| receipt.pointer(pointer).and_then(serde_json::Value::as_str);
    if field("/seam/change") != Some(expected.change.as_str()) {
        return Err(format!(
            "repair attempt receipt seam change `{}` does not match the verify verdict `{}` for seam `{}`; rerun `ripr agent verify` for this attempt, then `ripr agent receipt` again",
            field("/seam/change").unwrap_or("<missing>"),
            expected.change,
            manifest.seam_id
        ));
    }
    if field("/provenance/movement") != Some(expected.change.as_str()) {
        return Err(format!(
            "repair attempt receipt movement `{}` does not match the verify verdict `{}` for seam `{}`; rerun `ripr agent verify` for this attempt, then `ripr agent receipt` again",
            field("/provenance/movement").unwrap_or("<missing>"),
            expected.change,
            manifest.seam_id
        ));
    }
    let state = field("/summary/receipt_state")
        .map(crate::output::receipt_lifecycle::normalize_receipt_lifecycle_state)
        .unwrap_or_else(|| crate::output::receipt_lifecycle::RECEIPT_MISSING.to_string());
    if state != expected.receipt_state {
        return Err(format!(
            "repair attempt receipt state `{}` does not match the verify verdict state `{}` for seam `{}`; rerun `ripr agent verify` for this attempt, then `ripr agent receipt` again",
            field("/summary/receipt_state").unwrap_or("<missing>"),
            expected.receipt_state,
            manifest.seam_id
        ));
    }
    if field("/summary/next_action/kind") != Some(expected.guidance_kind.as_str()) {
        return Err(format!(
            "repair attempt receipt next-action kind `{}` does not match the verify verdict `{}` for seam `{}`; rerun `ripr agent verify` for this attempt, then `ripr agent receipt` again",
            field("/summary/next_action/kind").unwrap_or("<missing>"),
            expected.guidance_kind,
            manifest.seam_id
        ));
    }
    // The receipt status must equal what its own recorded analysis-outcome
    // projection renders: flipping `incomplete` to `advisory` while the
    // projection still says incomplete is a binding failure, never finished.
    let projection = receipt
        .pointer("/analysis_outcome_status")
        .and_then(serde_json::Value::as_str);
    let Some(expected_status) =
        crate::output::agent_receipt::expected_agent_receipt_status_for_projection(projection)
    else {
        return Err(format!(
            "repair attempt receipt records no usable analysis outcome status (got `{}`); rerun `ripr agent verify` for this attempt, then `ripr agent receipt` again",
            projection.unwrap_or("<missing>")
        ));
    };
    if field("/status") != Some(expected_status) {
        return Err(format!(
            "repair attempt receipt status `{}` does not match its recorded analysis outcome status `{}`; rerun `ripr agent verify` for this attempt, then `ripr agent receipt` again",
            field("/status").unwrap_or("<missing>"),
            projection.unwrap_or("<missing>")
        ));
    }
    Ok(())
}

/// Bind a retained gap snapshot to the same attempt-local verify and receipt.
/// This establishes origin at the recorded after head, not applicability at
/// the live HEAD. A later currentness check still evaluates the whole delta.
#[derive(Clone, Copy)]
enum RetainedGapAfterUse {
    CurrentEvidence,
    IssuedHistory,
}

fn validate_retained_gap_after(
    root: &Path,
    manifest: &RepairAttemptManifest,
    receipt: &serde_json::Value,
    verify_bytes: &[u8],
    after_bytes: &[u8],
    usage: RetainedGapAfterUse,
) -> Result<(), String> {
    let gap = manifest
        .gap_binding
        .as_ref()
        .ok_or("gap snapshot retained by a seam attempt")?;
    let base_commit = gap.base_commit.as_deref().ok_or(
        "gap snapshot has no immutable base commit; start a new attempt with `ripr agent repair`",
    )?;
    let after = manifest
        .after
        .as_ref()
        .ok_or("gap snapshot has no after verdict; run `ripr agent repair --phase after` for this attempt first")?;
    validate_issued_receipt_evidence(root, manifest, receipt, verify_bytes)?;
    fn field<'a>(value: &'a serde_json::Value, pointer: &str) -> Option<&'a str> {
        value.pointer(pointer).and_then(serde_json::Value::as_str)
    }
    for (pointer, expected) in [
        ("/repair_attempt/attempt_id", after.attempt_id.as_str()),
        ("/repair_attempt/after_head", after.repository_head.as_str()),
        ("/repair_attempt/delta_sha256", after.delta_sha256.as_str()),
        (
            "/repair_attempt/packet_sha256",
            after.packet_sha256.as_str(),
        ),
        ("/repair_attempt/gap_binding/base", gap.base.as_str()),
        ("/repair_attempt/gap_binding/base_commit", base_commit),
    ] {
        if field(receipt, pointer) != Some(expected) {
            return Err(format!(
                "retained gap receipt does not bind {pointer}; rerun `ripr agent receipt` for this attempt, or start a new attempt with `ripr agent repair`"
            ));
        }
    }
    let verify: serde_json::Value = serde_json::from_slice(verify_bytes)
        .map_err(|error| format!("decode retained verify failed: {error}; rerun `ripr agent verify --json` for this attempt"))?;
    let recorded_root = field(receipt, "/provenance/repo_root")
        .ok_or("retained receipt has no root; rerun `ripr agent receipt` for this attempt")?;
    if !recorded_workflow_path_matches(
        root,
        recorded_root,
        field(&verify, "/inputs/after"),
        GAP_WORKFLOW_PROJECTIONS[3],
    )? {
        return Err(
            "retained gap snapshot path or root recorded in the verify inputs is not bound to the receipt; re-run the verify phase for this attempt to retain a fresh gap snapshot"
                .to_string(),
        );
    }
    if !recorded_workflow_path_matches(
        root,
        recorded_root,
        field(receipt, "/provenance/after_artifact/path"),
        GAP_WORKFLOW_PROJECTIONS[3],
    )? {
        return Err(
            "retained gap snapshot path or root recorded for the receipt's after artifact is not bound to the receipt; re-run the verify phase for this attempt to retain a fresh gap snapshot"
                .to_string(),
        );
    }
    if field(receipt, "/provenance/after_artifact/sha256")
        != Some(sha256_bytes(after_bytes).as_str())
    {
        return Err("retained gap snapshot raw digest is not bound to the receipt; re-run the verify phase for this attempt to retain a fresh gap snapshot".to_string());
    }
    let raw = std::str::from_utf8(after_bytes)
        .map_err(|error| format!("retained gap snapshot is not UTF-8: {error}; restore the retained snapshot, or start a new attempt with `ripr agent repair`"))?;
    let focus_gap_id = manifest_focus_gap_id(manifest);
    let snapshot = match usage {
        RetainedGapAfterUse::CurrentEvidence => {
            let live = crate::agent::artifact::validate_check_findings_artifact(
                root,
                raw,
                "retained after",
                focus_gap_id,
            )?
            .artifact;
            crate::agent::artifact::IssuedCheckFindingsCommitment {
                repository_head: live.repository_head,
                base_revision: live.base_revision,
                content_sha256: live.content_sha256,
            }
        }
        RetainedGapAfterUse::IssuedHistory => {
            crate::agent::artifact::validate_issued_check_findings_commitment(
                root,
                raw,
                "retained after",
                &manifest.producer_version,
                focus_gap_id,
            )?
        }
    };
    if snapshot.repository_head != after.repository_head
        || snapshot.base_revision.as_deref() != Some(base_commit)
        || field(&verify, "/inputs/after_content_sha256") != Some(snapshot.content_sha256.as_str())
        || crate::agent::artifact::recompute_content_commitment(raw)? != snapshot.content_sha256
    {
        return Err(
            "retained gap snapshot does not match the verify, base or after head; rerun `ripr agent receipt` for this attempt, or start a new attempt with `ripr agent repair`".to_string(),
        );
    }
    Ok(())
}

/// Compare a producer-recorded path using the root spelling that producer
/// recorded. Relative roots are meaningful at the producer's invocation, not
/// necessarily at this reader's cwd; the independently validated snapshot
/// binds the canonical repository root. No missing projection is canonicalized.
fn recorded_workflow_path_matches(
    root: &Path,
    recorded_root: &str,
    actual: Option<&str>,
    relative: &str,
) -> Result<bool, String> {
    fn lexical(path: &Path) -> Option<PathBuf> {
        use std::path::Component;
        let mut normalized = PathBuf::new();
        for component in path.components() {
            match component {
                // A verbatim `\\?\D:` root (what `canonicalize` yields on
                // Windows) and a plain `D:` root name the same place; compare
                // them as one spelling, drive letter case folded.
                Component::Prefix(prefix) => match prefix.kind() {
                    std::path::Prefix::VerbatimDisk(letter) | std::path::Prefix::Disk(letter) => {
                        normalized.push(format!("{}:", char::from(letter.to_ascii_uppercase())))
                    }
                    _ => normalized.push(component.as_os_str()),
                },
                Component::CurDir => {}
                Component::ParentDir => match normalized.components().next_back() {
                    Some(Component::Normal(_)) => {
                        normalized.pop();
                    }
                    Some(Component::RootDir | Component::Prefix(_)) => return None,
                    _ => normalized.push(".."),
                },
                other => normalized.push(other.as_os_str()),
            }
        }
        Some(normalized)
    }
    if recorded_root.is_empty() {
        return Ok(false);
    }
    let recorded_root = Path::new(recorded_root);
    if recorded_root.is_absolute() {
        let canonical = match recorded_root.canonicalize() {
            Ok(path) => path,
            Err(_) => return Ok(false),
        };
        // `root` may be spelled plain or verbatim (`\\?\` prefix) depending
        // on how the caller derived it; both name one place, so compare them
        // with the same drive-prefix folding as the path match below.
        let same_root = canonical == root || {
            let reader = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
            matches!((lexical(&canonical), lexical(&reader)), (Some(a), Some(b)) if a == b)
        };
        if !same_root {
            return Ok(false);
        }
    }
    // Join `relative` one `/`-separated part at a time so the result is built
    // from the same components on every host and root spelling.
    let mut joined = recorded_root.to_path_buf();
    for part in relative.split('/') {
        joined.push(part);
    }
    let expected = lexical(&joined);
    let observed = actual.and_then(|path| lexical(Path::new(path)));
    Ok(expected.is_some() && expected == observed)
}

#[cfg(test)]
mod recorded_workflow_path_tests;

/// The closure half of a gap-bound attempt's receipt binding (#9103): the
/// verify document must carry `bound_gap` for the attempt's gap with
/// `closed: true`, and the receipt must repeat it exactly. A receipt over a
/// verify document with no closure evidence is a binding failure, never an
/// issued reading. A seam-bound attempt (`gap_bound == false`) is unaffected.
fn validate_gap_bound_receipt_closure(
    gap_bound: bool,
    seam_id: &str,
    verify: &serde_json::Value,
    receipt: &serde_json::Value,
) -> Result<(), String> {
    if !gap_bound {
        return Ok(());
    }
    let closure = crate::output::agent_receipt::bound_gap_for_seam(verify, seam_id).ok_or_else(
        || {
            format!(
                "repair attempt verify document carries no closed bound_gap for gap `{seam_id}`; a gap-bound receipt needs positive closure evidence"
            )
        },
    )?;
    if receipt.get("bound_gap") != Some(&closure) {
        return Err(format!(
            "repair attempt receipt bound_gap does not equal the verify document's closure of gap `{seam_id}`"
        ));
    }
    Ok(())
}

/// How a stored verify document compares to the canonical render of the
/// snapshots it names, for readers that already passed
/// [`validate_issued_receipt_evidence`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum CanonicalAdmission {
    /// The named snapshots are present and the verify document matches their
    /// canonical render: the pair reads as issued.
    Admitted,
    /// The named snapshots are present and the verify document is not their
    /// canonical render: never-promoted or jointly rewritten evidence.
    Refused { reason: String },
    /// Admission cannot be evaluated: a named snapshot is gone (historical),
    /// or the repository HEAD cannot be read (unknown). The caller keeps the
    /// validator-only reading instead of inventing a refusal.
    Unavailable { reason: String },
}

/// Opportunistically admit a stored verify document against the canonical
/// render of the snapshots it names (#5256 review). This defeats
/// never-promoted invalid pairs and post-promotion joint rewrites — a verify
/// document rewritten together with its receipt to a consistent but false
/// verdict is not the canonical render — whenever the snapshots are still
/// present to compare against.
///
/// The comparison is semantic modulo `artifact_currentness`: that label is a
/// read-time observation of HEAD and worktree state, so requiring byte
/// identity would un-issue every retained receipt at any later or dirty
/// HEAD, contradicting durable readability (#5399). Every verdict-relevant
/// field — the inputs binding, seams, and summary — must match exactly.
///
/// Residual: a fully consistent fabrication of a HISTORICAL pair, whose
/// snapshots are gone, is outside the file-local model: with nothing to
/// compare against, the validator-only reading stands.
pub(crate) fn canonically_admit_terminal_pair(
    root: &Path,
    verify_bytes: &[u8],
) -> CanonicalAdmission {
    let verify_value: serde_json::Value = match serde_json::from_slice(verify_bytes) {
        Ok(value) => value,
        Err(error) => {
            return CanonicalAdmission::Refused {
                reason: format!("repair attempt verify document is not JSON: {error}"),
            };
        }
    };
    let input_paths =
        match crate::output::agent_receipt::agent_receipt_input_paths_from_value(&verify_value) {
            Ok(paths) => paths,
            Err(error) => {
                return CanonicalAdmission::Refused {
                    reason: format!("repair attempt verify document is malformed: {error}"),
                };
            }
        };
    for candidate in [&input_paths.before, &input_paths.after] {
        let path = Path::new(candidate);
        let resolved = if path.is_absolute() {
            path.to_path_buf()
        } else {
            root.join(path)
        };
        if !resolved.is_file() {
            return CanonicalAdmission::Unavailable {
                reason: format!(
                    "repair attempt verify document names snapshot `{candidate}` whose bytes are no longer present, so canonical admission cannot be evaluated"
                ),
            };
        }
    }
    // Currentness and lineage are evaluated against the live repository HEAD;
    // without it the canonical render cannot be recomputed, so an unknown
    // HEAD keeps the validator-only reading (downstream currentness reports
    // the unknown HEAD instead of inventing a refusal).
    if crate::agent::artifact::current_git_head(root).is_err() {
        return CanonicalAdmission::Unavailable {
            reason:
                "the repository HEAD cannot be read, so canonical admission cannot be evaluated"
                    .to_string(),
        };
    }
    let verify_text = match std::str::from_utf8(verify_bytes) {
        Ok(text) => text,
        Err(error) => {
            return CanonicalAdmission::Refused {
                reason: format!("repair attempt verify document is not UTF-8: {error}"),
            };
        }
    };
    let canonical =
        match crate::app::agent_receipt::canonical_agent_receipt_verify_render(root, verify_text) {
            Ok(canonical) => canonical,
            Err(reason) => return CanonicalAdmission::Refused { reason },
        };
    let mut supplied = verify_value;
    let mut expected = canonical.verify;
    for document in [&mut supplied, &mut expected] {
        if let Some(object) = document.as_object_mut() {
            object.remove("artifact_currentness");
            // #3056: derived from the same read-time Historical
            // classification, so it is equally a HEAD observation.
            object.remove("before_produced_from_dirty");
            object.remove("after_produced_from_dirty");
        }
    }
    if supplied == expected {
        return CanonicalAdmission::Admitted;
    }
    CanonicalAdmission::Refused {
        reason: format!(
            "repair attempt verify document is not the canonical render of its named snapshots ({})",
            canonical_divergence_summary(&supplied, &expected)
        ),
    }
}

/// Name the top-level fields where a stored verify document diverges from the
/// canonical render, bounded for refusal messages.
fn canonical_divergence_summary(
    supplied: &serde_json::Value,
    expected: &serde_json::Value,
) -> String {
    let supplied_object = supplied.as_object();
    let expected_object = expected.as_object();
    let mut keys = BTreeSet::new();
    if let Some(object) = supplied_object {
        keys.extend(object.keys().cloned());
    }
    if let Some(object) = expected_object {
        keys.extend(object.keys().cloned());
    }
    let mut differing = Vec::new();
    for key in keys {
        let left = supplied_object.and_then(|object| object.get(&key));
        let right = expected_object.and_then(|object| object.get(&key));
        if left != right {
            differing.push(format!("`{key}`"));
            if differing.len() >= 4 {
                break;
            }
        }
    }
    if differing.is_empty() {
        return "the documents differ below the top level".to_string();
    }
    format!("differing fields: {}", differing.join(", "))
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct BeforeArtifactSource<'a> {
    pub(crate) role: &'a str,
    pub(crate) path: &'a Path,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BeginRepairAttemptResult {
    pub(crate) manifest: RepairAttemptManifest,
    pub(crate) manifest_path: PathBuf,
    /// Whether the staged `edit_cage_baseline` artifact itself records the
    /// ambiguity — the same staged-bytes read that decided the manifest's
    /// limitations entry (#7204). Narration renders from this value, so the
    /// CLI disclosure cannot drift from the artifact the attempt retains
    /// when the workflow-path capture is replaced between capture and
    /// staging.
    pub(crate) baseline_ambiguous: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ResolvedRepairAttempt {
    pub(crate) attempt_id: RepairAttemptId,
    pub(crate) seam_id: String,
    /// The repository HEAD the before phase prepared the attempt at.
    pub(crate) repository_head: String,
    pub(crate) manifest_path: PathBuf,
    pub(crate) before_snapshot_path: PathBuf,
    pub(crate) packet_path: PathBuf,
    /// The recorded diff base of a gap-bound attempt (#9103, RIPR-SPEC-0311);
    /// `None` for a seam-bound attempt. Its `before_snapshot_path` is then the
    /// check-findings snapshot, and `seam_id` holds the canonical gap id.
    pub(crate) gap_base: Option<String>,
    /// The full commit `gap_base` resolved to at the before phase (see
    /// [`RepairAttemptGapBinding::base_commit`]); `None` for a seam-bound
    /// attempt and for a legacy (C2a) gap-bound marker that never recorded it.
    pub(crate) gap_base_commit: Option<String>,
}

/// Inputs of one durable before-phase attempt publication.
///
/// `expected_repository_head` pins the repository head the caller verified
/// immediately before publication (for a trust-bound attempt, the binding's
/// head pin). The gate runs BEFORE anything is reserved or published, so a
/// HEAD move between preparation and publication refuses with a typed error
/// and no attempt record exists — a mismatched tree never strands an
/// `awaiting_edit` attempt.
///
/// `next_command_suffix` extends the published follow-up command. A
/// trust-bound attempt always re-verifies the explicit authorization at
/// apply time, so its follow-up must name the authorization pair with an
/// explicit placeholder identity; the driver never persists a granted
/// authorization.
#[derive(Clone, Copy)]
pub(crate) struct BeginRepairAttemptOptions<'a> {
    pub(crate) root: &'a Path,
    pub(crate) root_argument: &'a Path,
    pub(crate) seam_id: &'a str,
    pub(crate) sources: &'a [BeforeArtifactSource<'a>],
    pub(crate) expected_repository_head: Option<&'a str>,
    pub(crate) next_command_suffix: Option<&'a str>,
    /// Explicit store locator, resolved against `root`. `None` is the
    /// repository-local default and keeps next-command bytes compatible.
    pub(crate) store: Option<&'a Path>,
}

/// Private before-phase identity, allocated before the packet is rendered.
/// Allocation publishes nothing; the original transaction still owns
/// reservation, artifact commitments and final HEAD admission.
pub(crate) struct BeforeRepairAttemptIdentity {
    canonical_root: PathBuf,
    seam_id: String,
    repository_head: String,
    created_unix_ms: u64,
    repair_attempt_id: RepairAttemptId,
}

impl BeforeRepairAttemptIdentity {
    pub(crate) fn prepare(root: &Path, seam_id: &str) -> Result<Self, String> {
        if seam_id.trim().is_empty() {
            return Err("repair attempt requires a non-empty seam ID; pass --seam-id with an ID from `ripr agent status` or `ripr pilot --root .`".to_string());
        }
        let canonical_root = root
            .canonicalize()
            .map_err(|error| format!("canonicalize repair attempt root failed: {error}"))?;
        let repository_head = crate::agent::artifact::current_git_head(&canonical_root)
            .map_err(|error| concrete_head_refusal(&canonical_root, &error))?;
        let created_unix_ms = current_unix_ms()?;
        let nonce = ATTEMPT_NONCE.fetch_add(1, Ordering::Relaxed);
        let repair_attempt_id = repair_attempt_id_from_parts(
            &display_path(&canonical_root),
            seam_id,
            &repository_head,
            created_unix_ms,
            std::process::id(),
            nonce,
        )?;
        Ok(Self {
            canonical_root,
            seam_id: seam_id.to_owned(),
            repository_head,
            created_unix_ms,
            repair_attempt_id,
        })
    }

    pub(crate) fn attempt_id(&self) -> &str {
        self.repair_attempt_id.as_str()
    }
}

#[cfg(test)]
pub(crate) fn begin_repair_attempt_with(
    options: BeginRepairAttemptOptions<'_>,
) -> Result<BeginRepairAttemptResult, String> {
    if options.seam_id.trim().is_empty() {
        return Err("repair attempt requires a non-empty seam ID; pass --seam-id with an ID from `ripr agent status` or `ripr pilot --root .`".to_string());
    }
    if options.sources.is_empty() {
        return Err("repair attempt requires at least one before-phase artifact".to_string());
    }
    let identity = BeforeRepairAttemptIdentity::prepare(options.root, options.seam_id)?;
    begin_repair_attempt_with_identity(options, &identity)
}

pub(crate) fn begin_repair_attempt_with_identity(
    options: BeginRepairAttemptOptions<'_>,
    identity: &BeforeRepairAttemptIdentity,
) -> Result<BeginRepairAttemptResult, String> {
    begin_repair_attempt_inner(options, identity, None)
}

/// Publish a gap-bound attempt (#9103, RIPR-SPEC-0311): the same transaction
/// as [`begin_repair_attempt_with_identity`], with `options.seam_id` holding
/// the canonical gap id and the additive gap marker recorded in the manifest.
pub(crate) fn begin_gap_bound_repair_attempt_with_identity(
    options: BeginRepairAttemptOptions<'_>,
    identity: &BeforeRepairAttemptIdentity,
    gap_binding: RepairAttemptGapBinding,
) -> Result<BeginRepairAttemptResult, String> {
    begin_repair_attempt_inner(options, identity, Some(gap_binding))
}

fn begin_repair_attempt_inner(
    options: BeginRepairAttemptOptions<'_>,
    identity: &BeforeRepairAttemptIdentity,
    gap_binding: Option<RepairAttemptGapBinding>,
) -> Result<BeginRepairAttemptResult, String> {
    let BeginRepairAttemptOptions {
        root,
        root_argument,
        seam_id,
        sources,
        expected_repository_head,
        next_command_suffix,
        store,
    } = options;
    if seam_id.trim().is_empty() {
        return Err("repair attempt requires a non-empty seam ID; pass --seam-id with an ID from `ripr agent status` or `ripr pilot --root .`".to_string());
    }
    if sources.is_empty() {
        return Err("repair attempt requires at least one before-phase artifact".to_string());
    }

    let store = resolve_store(root, store, RepairAttemptStoreAccess::Prepare)?;
    let canonical_root = store.canonical_root();
    if canonical_root != identity.canonical_root.as_path() || seam_id != identity.seam_id {
        return Err(
            "prepared repair attempt identity does not match its root and seam".to_string(),
        );
    }
    // Head identity (not just HEAD) pins the publication: the finalize
    // path re-verifies after staging, and an A-B-A swap inside that window
    // is undetectable by commit comparison alone (#6822).
    let repository_identity = crate::agent::artifact::current_git_head_identity(canonical_root)
        .map_err(|error| concrete_head_refusal(canonical_root, &error))?;
    let repository_head = repository_identity.head.clone();
    // Pre-publication head gate: compare the caller's verified pin against
    // the repository HEAD this publication would record, before the attempt
    // directory is reserved. On mismatch nothing exists to clean up.
    if let Some(expected) = expected_repository_head
        && expected != repository_head
    {
        return Err(format!(
            "python repair-trust binding head moved during attempt publication; the binding pins head `{expected}` but the repository HEAD is now `{repository_head}`; re-run the before phase to prepare a fresh binding"
        ));
    }
    if repository_head != identity.repository_head {
        return Err(format!(
            "repository HEAD moved after repair attempt identity preparation; the packet pins head `{}` but the repository HEAD is now `{repository_head}`; re-run the before phase to prepare a fresh attempt",
            identity.repository_head,
        ));
    }
    let created_unix_ms = identity.created_unix_ms;
    let repair_attempt_id = identity.repair_attempt_id.clone();
    let attempt_directory = reserve_attempt_directory(&store, &repair_attempt_id)?;
    complete_repair_attempt(
        &store,
        &attempt_directory,
        AttemptPublication {
            root_argument,
            seam_id,
            repository_identity,
            expected_repository_head,
            created_unix_ms,
            repair_attempt_id,
            sources,
            next_command_suffix,
            gap_binding,
        },
    )
}

struct AttemptPublication<'a> {
    root_argument: &'a Path,
    seam_id: &'a str,
    /// The pre-staging pin the finalize path re-verifies: an identity, not
    /// a commit, so an A-B-A swap inside the staging window refuses (#6822).
    repository_identity: crate::agent::artifact::HeadIdentity,
    /// The caller's verified head pin, when the publication is trust-bound.
    /// Re-checked immediately before the durable manifest write, so the
    /// finalize path verifies rather than trusting the earlier read.
    expected_repository_head: Option<&'a str>,
    created_unix_ms: u64,
    repair_attempt_id: RepairAttemptId,
    sources: &'a [BeforeArtifactSource<'a>],
    next_command_suffix: Option<&'a str>,
    /// The additive gap marker of a gap-bound attempt (#9103).
    gap_binding: Option<RepairAttemptGapBinding>,
}

/// Stage artifacts and publish the manifest inside a reserved attempt
/// directory. Any failure removes the reserved directory, so a failed begin
/// leaves neither an orphan attempt nor a partial artifact set behind.
fn complete_repair_attempt(
    store: &RepairAttemptStoreRef,
    attempt_directory: &Path,
    publication: AttemptPublication<'_>,
) -> Result<BeginRepairAttemptResult, String> {
    let canonical_root = store.canonical_root();
    let result = stage_before_artifacts(canonical_root, attempt_directory, publication.sources)
        .and_then(|artifacts| {
            let store_flag = store.quoted_store_flag();
            // A gap-bound attempt (#9103) finishes through the same
            // `--phase after` command: the manifest carries the gap id and its
            // diff base, so the command needs no extra flag.
            let next_command = format!(
                "ripr agent repair --root {}{store_flag} --attempt {} --phase after{}",
                shell_arg(&bound_root(&publication.root_argument.to_string_lossy())),
                shell_arg(publication.repair_attempt_id.as_str()),
                publication.next_command_suffix.unwrap_or_default()
            );
            // Finalize-path head re-verification: the earlier pre-publication
            // gate pinned the head identity before the artifacts were staged;
            // the durable manifest is the authority, so the identity is
            // re-read immediately before it is written and any move in the
            // window aborts with the typed refusal instead of publishing a
            // mismatched attempt. Identity comparison (not just HEAD) keeps
            // an A-B-A swap inside the window from publishing (#6822).
            let final_identity =
                crate::agent::artifact::current_git_head_identity(canonical_root).map_err(
                    |error| {
                        format!("repair attempt finalize head verification failed: {error}")
                    },
                )?;
            if let Some(expected) = publication.expected_repository_head
                && expected != final_identity.head
            {
                return Err(format!(
                    "python repair-trust binding head moved during attempt publication; the binding pins head `{expected}` but the repository HEAD is now `{}`; re-run the before phase to prepare a fresh binding",
                    final_identity.head
                ));
            }
            if final_identity != publication.repository_identity {
                let pinned = publication.repository_identity.head.clone();
                if final_identity.head == pinned {
                    return Err(format!(
                        "repository HEAD moved during attempt publication; the attempt pins head `{pinned}` and the repository HEAD returned to the same commit after an intervening move; re-run the before phase to prepare a fresh attempt"
                    ));
                }
                return Err(format!(
                    "repository HEAD moved during attempt publication; the attempt pins head `{pinned}` but the repository HEAD is now `{}`; re-run the before phase to prepare a fresh attempt",
                    final_identity.head
                ));
            }
            // #7204: the staged baseline is the authority on whether this
            // attempt was born scorable. An ambiguous baseline can only end
            // in an Incomparable verdict, so the manifest discloses that at
            // before-time instead of leaving the fact inside the baseline
            // artifact while the command exits 0 "awaiting the edit". A
            // publication with no baseline artifact has nothing to disclose
            // (every production before phase stages one; an attempt without
            // a baseline refuses at its after phase regardless), but a
            // baseline that IS staged cannot silently dodge the read: these
            // bytes were just bound by digest, so a failure here is
            // publication trouble.
            let baseline_state = artifacts
                .iter()
                .find(|artifact| artifact.role == "edit_cage_baseline")
                .map(|artifact| {
                    let bytes = crate::bounded_input::read_regular_bytes(canonical_root.join(&artifact.path)).map_err(
                        |error| {
                            format!(
                                "read staged edit-cage baseline {} failed: {error}",
                                artifact.path
                            )
                        },
                    )?;
                    if u64::try_from(bytes.len()).map_err(|error| error.to_string())?
                        != artifact.bytes
                        || sha256_bytes(&bytes) != artifact.sha256
                    {
                        return Err("staged edit-cage baseline binding failed".to_string());
                    }
                    let baseline: crate::edit_cage::AttemptBaseline =
                        serde_json::from_slice(&bytes).map_err(|error| {
                            format!("decode staged edit-cage baseline failed: {error}")
                        })?;
                    let followed = baseline
                        .followed_new_test_proposal()
                        .map(|proposal| (proposal.kind, proposal.file.clone()));
                    Ok((baseline.is_ambiguous(), followed))
                })
                .transpose()?
                .unwrap_or((false, None));
            let (baseline_ambiguous, followed_proposal) = baseline_state;
            let mut limitations = vec![
                "after-phase verify and receipt outputs remain mirrored through target/ripr/workflow compatibility paths; those files are compatibility projections and not the sole surviving copy of an attempt result".to_string(),
            ];
            // #13205: a followed new-test proposal has no test yet. Say so, with
            // the owning package, instead of leaving a missing result to read
            // as an empty one; a target that no longer passes the preflight
            // fails the start closed.
            if let Some((kind, file)) = &followed_proposal {
                match crate::analysis::new_test_target::preflight_new_test_target(
                    canonical_root,
                    *kind,
                    file,
                ) {
                    crate::analysis::new_test_target::ProposedTargetPreflight::NoTestYet {
                        package,
                    } => limitations.push(match kind {
                        crate::analysis::new_test_target::NewTestKind::Integration => format!(
                            "target preflight: at the before phase, the proposed test file `{file}` (package `{package}`) had not yet been written, so no test result was available for it then"
                        ),
                        crate::analysis::new_test_target::NewTestKind::InlineUnit => format!(
                            "target preflight: at the before phase, the proposed test in the existing inline test module in `{file}` (package `{package}`) had not yet been written, so no test result was available for it then"
                        ),
                    }),
                    crate::analysis::new_test_target::ProposedTargetPreflight::Refused(reason) => {
                        return Err(reason);
                    }
                }
            }
            if baseline_ambiguous {
                limitations.push("the captured edit-cage baseline recorded `ambiguous: true`, so the cage cannot prove the exact worktree state this attempt measures: the after phase can refuse the attempt as Incomparable with an empty violations list even when the edit stays inside the allowed test surface. Resolve the workspace condition that made the baseline ambiguous (a stale target/ state is a common Windows trigger) and start a fresh attempt if a scorable result is needed".to_string());
            }
            let manifest = RepairAttemptManifest {
                schema_version: REPAIR_ATTEMPT_SCHEMA_VERSION.to_string(),
                kind: "repair_attempt".to_string(),
                repair_attempt_id: publication.repair_attempt_id,
                state: RepairAttemptState::AwaitingEdit,
                root: root_path_display(canonical_root),
                repository_head: publication.repository_identity.head.clone(),
                producer_version: env!("CARGO_PKG_VERSION").to_string(),
                seam_id: publication.seam_id.to_string(),
                gap_binding: publication.gap_binding.clone(),
                created_unix_ms: publication.created_unix_ms,
                artifacts,
                next_command,
                limitations,
                non_claims: vec![
                    "RIPR does not author or apply the focused test edit".to_string(),
                    "prepared evidence does not mean the gap is fixed or verified".to_string(),
                    "this manifest does not authorize mutation execution or merge".to_string(),
                ],
                after: None,
                focused_receipt_evaluation: None,
                last_after_refusal: None,
                after_refusal_count: 0,
                after_refusal_history: Vec::new(),
                terminal_artifacts: Vec::new(),
                store: store.manifest_identity(),
            };
            let manifest_path = write_repair_attempt_manifest(store, &manifest)?;
            Ok(BeginRepairAttemptResult {
                manifest,
                manifest_path,
                baseline_ambiguous,
            })
        });
    if result.is_err() {
        let _ = std::fs::remove_dir_all(attempt_directory);
    }
    result
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "default-store wrappers are the test and remaining-default caller surface; CLI explicit-store uses the _from authority"
    )
)]
pub(crate) fn repair_attempt_directory(root: &Path, attempt_id: &RepairAttemptId) -> PathBuf {
    root.join(REPAIR_ATTEMPT_DIRECTORY)
        .join(attempt_id.as_str())
}

/// Loads and fully validates one durable attempt manifest by identity,
/// including its before commitment and artifact digest bindings. Consumers
/// that extend the attempt (the Python repair-trust binding) read the
/// retained provenance through this authority instead of re-parsing files.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "default-store wrappers are the test and remaining-default caller surface; CLI explicit-store uses the _from authority"
    )
)]
pub(crate) fn load_repair_attempt_manifest(
    root: &Path,
    attempt_id: &RepairAttemptId,
) -> Result<RepairAttemptManifest, String> {
    load_repair_attempt_manifest_from(root, None, attempt_id)
}

pub(crate) fn load_repair_attempt_manifest_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
) -> Result<RepairAttemptManifest, String> {
    let store = resolve_store(root, store, RepairAttemptStoreAccess::Open)?;
    let (_, manifest) = load_repair_attempt_by_id(&store, attempt_id)?;
    Ok(manifest)
}

/// One entry of the read-only attempt inventory: a fully validated manifest,
/// or the directory name and the reason its manifest was refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum RepairAttemptInventoryEntry {
    Valid(Box<RepairAttemptManifest>),
    Invalid { directory: String, error: String },
}

/// Lists every attempt under `target/ripr/repair-attempts` without changing
/// any of them, ordered by directory name. Each manifest goes through the same
/// validation as the after phase, so a consumer never sees an attempt the
/// after phase would refuse. Ordering is by identity, not creation time:
/// consumers must not read "newest" into it (docs/REPAIR_ATTEMPT.md).
/// A missing attempts directory is an empty inventory.
/// Manifest-free reservations are excluded; a manifest-bearing directory whose
/// name is not UTF-8 refuses the inventory rather than aliasing another entry.
pub(crate) fn inventory_repair_attempts(
    root: &Path,
) -> Result<Vec<RepairAttemptInventoryEntry>, String> {
    inventory_repair_attempts_from(root, None)
}

pub(crate) fn inventory_repair_attempts_from(
    root: &Path,
    store: Option<&Path>,
) -> Result<Vec<RepairAttemptInventoryEntry>, String> {
    let store = resolve_store(root, store, RepairAttemptStoreAccess::Open)?;
    inventory_repair_attempts_in(&store)
}

fn inventory_repair_attempts_in(
    store: &RepairAttemptStoreRef,
) -> Result<Vec<RepairAttemptInventoryEntry>, String> {
    let manifests_root = store.resolved_path();
    if store.currentness() == RepairAttemptStoreCurrentness::Missing || !manifests_root.is_dir() {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(manifests_root)
        .map_err(|error| format!("read {} failed: {error}", manifests_root.display()))?
    {
        let entry = entry.map_err(|error| format!("read repair attempt entry failed: {error}"))?;
        let path = entry.path().join(REPAIR_ATTEMPT_MANIFEST);
        if !path.is_file() {
            continue;
        }
        // Lossy names can alias distinct filesystem entries, so inventory
        // consumers cannot safely identify or bind a continuation to them.
        let directory = entry.file_name().into_string().map_err(|_invalid_name| {
            "repair attempt directory name is not UTF-8; inventory cannot preserve its identity"
                .to_string()
        })?;
        entries.push(match read_repair_attempt_manifest_at(store, &path) {
            Ok(manifest) => RepairAttemptInventoryEntry::Valid(Box::new(manifest)),
            Err(error) => RepairAttemptInventoryEntry::Invalid { directory, error },
        });
    }
    entries.sort_by(|left, right| inventory_key(left).cmp(inventory_key(right)));
    Ok(entries)
}

fn inventory_key(entry: &RepairAttemptInventoryEntry) -> &str {
    match entry {
        RepairAttemptInventoryEntry::Valid(manifest) => manifest.repair_attempt_id.as_str(),
        RepairAttemptInventoryEntry::Invalid { directory, .. } => directory,
    }
}

/// Finds one staged artifact by role, if the attempt carries it.
pub(crate) fn find_manifest_artifact_by_role<'a>(
    manifest: &'a RepairAttemptManifest,
    role: &str,
) -> Option<&'a RepairAttemptArtifact> {
    manifest
        .artifacts
        .iter()
        .find(|artifact| artifact.role == role)
}

/// Finds one terminal static-result artifact by role, if the attempt retained it.
pub(crate) fn find_terminal_artifact_by_role<'a>(
    manifest: &'a RepairAttemptManifest,
    role: &str,
) -> Option<&'a RepairAttemptArtifact> {
    manifest
        .terminal_artifacts
        .iter()
        .find(|artifact| artifact.role == role)
}

/// How status and other exact-attempt readers load the retained terminal receipt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum AttemptTerminalReceipt {
    /// Legacy manifest: no terminal retention was declared. Callers may use a
    /// still-present exact matching compatibility receipt, but must not
    /// reconstruct an outcome from a superseded or unrelated global file.
    NotRetained,
    /// Digest-bound receipt under this attempt, matching its after verdict.
    Issued {
        path: String,
        value: serde_json::Value,
    },
    /// Terminal retention was declared but cannot be projected. Never fall
    /// back to another attempt's compatibility receipt.
    Unavailable {
        path: Option<String>,
        reason: String,
    },
}

/// Loads the attempt-local terminal receipt, validating path, digest, root,
/// and result binding. Missing, corrupt, escaped, or mis-bound files are
/// `Unavailable` — not a license to read `agent-receipt.json` for a different
/// attempt.
pub(crate) fn load_attempt_terminal_receipt(
    root: &Path,
    manifest: &RepairAttemptManifest,
) -> AttemptTerminalReceipt {
    if manifest.state != RepairAttemptState::ReadyToFinish {
        return AttemptTerminalReceipt::NotRetained;
    }
    let Some(receipt_artifact) = find_terminal_artifact_by_role(manifest, TERMINAL_RECEIPT_ROLE)
    else {
        return if manifest.terminal_artifacts.is_empty() {
            AttemptTerminalReceipt::NotRetained
        } else {
            AttemptTerminalReceipt::Unavailable {
                path: None,
                reason: "repair attempt declares terminal artifacts but no agent_receipt"
                    .to_string(),
            }
        };
    };
    // The retained verify artifact is part of the bound terminal evidence,
    // not decoration: a declared artifact that is missing or digest-mismatched
    // makes the whole terminal record unavailable, so status never reads
    // `finished_*` from a receipt whose verify half was deleted or replaced.
    // Non-legacy retention requires both roles: the before commitment
    // excludes `terminal_artifacts`, so a receipt without its verify
    // descriptor is unavailable, not issued.
    let Some(verify_artifact) = find_terminal_artifact_by_role(manifest, TERMINAL_VERIFY_ROLE)
    else {
        return AttemptTerminalReceipt::Unavailable {
            path: None,
            reason: "repair attempt declares terminal artifacts but no agent_verify".to_string(),
        };
    };
    let verify_bytes = match read_terminal_artifact_bytes(root, manifest, verify_artifact) {
        Ok(bytes) => bytes,
        Err(reason) => {
            return AttemptTerminalReceipt::Unavailable {
                path: Some(verify_artifact.path.clone()),
                reason,
            };
        }
    };
    match read_bound_terminal_receipt(root, manifest, receipt_artifact, &verify_bytes) {
        Ok((path, value)) => {
            if let Some(after_artifact) =
                find_terminal_artifact_by_role(manifest, TERMINAL_GAP_AFTER_ROLE)
            {
                let checked = read_attempt_artifact_bytes_with_limit(
                    root,
                    manifest,
                    after_artifact,
                    crate::edit_cage::MAX_CAPTURE_FILE_BYTES,
                )
                .and_then(|after| {
                    validate_retained_gap_after(
                        root,
                        manifest,
                        &value,
                        &verify_bytes,
                        &after,
                        RetainedGapAfterUse::IssuedHistory,
                    )
                });
                if let Err(reason) = checked {
                    return AttemptTerminalReceipt::Unavailable {
                        path: Some(after_artifact.path.clone()),
                        reason,
                    };
                }
            }
            AttemptTerminalReceipt::Issued { path, value }
        }
        Err(reason) => AttemptTerminalReceipt::Unavailable {
            path: Some(receipt_artifact.path.clone()),
            reason,
        },
    }
}

fn read_bound_terminal_receipt(
    root: &Path,
    manifest: &RepairAttemptManifest,
    artifact: &RepairAttemptArtifact,
    verify_bytes: &[u8],
) -> Result<(String, serde_json::Value), String> {
    let bytes = read_terminal_artifact_bytes(root, manifest, artifact)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| {
        format!(
            "repair attempt terminal receipt {} is not JSON: {error}",
            artifact.path
        )
    })?;
    let after = manifest.after.as_ref().ok_or_else(|| {
        "repair attempt is ready_to_finish but carries no after verdict".to_string()
    })?;
    let bound = |pointer: &str, expected: &str| {
        value.pointer(pointer).and_then(serde_json::Value::as_str) == Some(expected)
    };
    if !(bound("/repair_attempt/attempt_id", after.attempt_id.as_str())
        && bound("/repair_attempt/after_head", &after.repository_head)
        && bound("/repair_attempt/delta_sha256", &after.delta_sha256)
        && bound("/repair_attempt/packet_sha256", &after.packet_sha256))
    {
        return Err(format!(
            "repair attempt terminal receipt {} is not bound to this attempt's after verdict",
            artifact.path
        ));
    }
    // Attempt identity alone does not bind the verdict: the receipt's
    // movement, seam change, lifecycle state, and guidance kind must equal
    // what the retained verify document records for this seam (#5256).
    validate_issued_receipt_evidence(root, manifest, &value, verify_bytes).map_err(|error| {
        format!(
            "repair attempt terminal receipt {} fails verdict binding: {error}",
            artifact.path
        )
    })?;
    // No canonical admission here: a retained pair claims a historical
    // basis, while admission re-renders from the live shared snapshots,
    // which a later attempt legitimately advances. Comparing the two
    // false-refuses an honest earlier attempt after a later finish (the
    // live basis is no longer this pair's basis). Canonical admission is
    // enforced where the pair's basis is live by construction: pending
    // promotion and the never-promoted legacy fallback. A pair admitted
    // at promotion keeps its validator-only reading here, and retained
    // storage stays trusted under the manifest digest model (#5256).
    Ok((artifact.path.clone(), value))
}

pub(crate) fn read_terminal_artifact_bytes(
    root: &Path,
    manifest: &RepairAttemptManifest,
    artifact: &RepairAttemptArtifact,
) -> Result<Vec<u8>, String> {
    read_attempt_artifact_bytes_with_limit(
        root,
        manifest,
        artifact,
        crate::bounded_input::MAX_CLI_INPUT_BYTES,
    )
}

/// Most bytes [`read_attempt_artifact_by_role`] reads for a display-only
/// lookup such as the `ripr continue` selection listing (#15266).
pub(crate) const ATTEMPT_ARTIFACT_DISPLAY_READ_LIMIT: u64 = 1024 * 1024;

/// The retained artifact for `role`, read through the store's containment,
/// regular-file, size-cap and digest checks. `None` when the manifest has no
/// such artifact or any check refuses it.
pub(crate) fn read_attempt_artifact_by_role(
    root: &Path,
    manifest: &RepairAttemptManifest,
    role: &str,
    limit: u64,
) -> Option<Vec<u8>> {
    let artifact = find_manifest_artifact_by_role(manifest, role)?;
    read_attempt_artifact_bytes_with_limit(root, manifest, artifact, limit).ok()
}

fn read_attempt_artifact_bytes_with_limit(
    root: &Path,
    manifest: &RepairAttemptManifest,
    artifact: &RepairAttemptArtifact,
    limit: u64,
) -> Result<Vec<u8>, String> {
    if artifact.path.is_empty() || Path::new(&artifact.path).is_absolute() {
        return Err(format!(
            "repair attempt terminal artifact path is not a relative attempt path: {}",
            artifact.path
        ));
    }
    let locator = manifest
        .store
        .as_ref()
        .map(|identity| Path::new(identity.locator.as_str()));
    let store = resolve_store(root, locator, RepairAttemptStoreAccess::Open)?;
    store.matches_manifest(manifest.store.as_ref())?;
    let artifacts_root = store
        .attempt_directory(&manifest.repair_attempt_id)
        .join(REPAIR_ATTEMPT_ARTIFACTS_DIRECTORY);
    let artifacts_root = artifacts_root.canonicalize().map_err(|error| {
        format!(
            "canonicalize repair attempt artifacts directory {} failed: {error}",
            artifacts_root.display()
        )
    })?;
    let path = root.join(&artifact.path);
    let canonical = path.canonicalize().map_err(|error| {
        format!(
            "canonicalize repair attempt terminal artifact {} failed: {error}",
            artifact.path
        )
    })?;
    if !canonical.starts_with(&artifacts_root) {
        return Err(format!(
            "repair attempt terminal artifact escapes its attempt: {}",
            artifact.path
        ));
    }
    let file = crate::output::file_write::open_regular_read(&canonical)
        .map_err(|error| format!("open terminal artifact {} failed: {error}", artifact.path))?;
    let bytes = crate::bounded_input::read_reader_with_limit(file, limit)
        .map_err(|error| format!("read terminal artifact {} failed: {error}", artifact.path))?;
    if u64::try_from(bytes.len()).map_err(|error| error.to_string())? != artifact.bytes
        || sha256_bytes(&bytes) != artifact.sha256
    {
        return Err(format!(
            "repair attempt terminal artifact binding failed: {}",
            artifact.path
        ));
    }
    Ok(bytes)
}

/// Copies the after-phase verify/receipt bytes under the attempt directory
/// and records them on the manifest. Files are published first; the manifest
/// reference is updated only after those bytes are durable. Existing matching
/// files are reused; a different committed payload is refused rather than
/// replaced.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "default-store wrappers are the test and remaining-default caller surface; CLI explicit-store uses the _from authority"
    )
)]
pub(crate) fn retain_terminal_evidence(
    root: &Path,
    attempt_id: &RepairAttemptId,
    sources: &[BeforeArtifactSource<'_>],
) -> Result<Vec<RepairAttemptArtifact>, String> {
    retain_terminal_evidence_from(root, None, attempt_id, sources)
}

pub(crate) fn retain_terminal_evidence_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
    sources: &[BeforeArtifactSource<'_>],
) -> Result<Vec<RepairAttemptArtifact>, String> {
    retain_terminal_evidence_with_custody_from(root, store, attempt_id, sources, None)
        .map(|(artifacts, _)| artifacts)
}

/// Proof that this invocation, rather than an earlier retainer, committed
/// these exact terminal references. A reused existing result grants no proof.
pub(crate) struct TerminalRetentionCustody {
    attempt_id: RepairAttemptId,
    committed_manifest: Vec<u8>,
}

/// Run a read-and-publish recovery against the same terminal manifest while
/// its commit lock is held. The callback must not invoke a manifest writer.
pub(crate) fn with_locked_terminal_manifest_from<T>(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
    expected: &RepairAttemptManifest,
    action: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let (_, path, _, _) = open_attempt_with_bytes(root, store, attempt_id)?;
    let attempt_dir = path
        .parent()
        .ok_or("repair attempt manifest path has no parent")?;
    let _lock = lock_manifest_for_commit(attempt_dir, attempt_id)?;
    let (_, _, _, current) = open_attempt_with_bytes(root, store, attempt_id)?;
    if current != *expected {
        return Err(
            "repair attempt terminal evidence changed before apply-record recovery".to_string(),
        );
    }
    action()
}

pub(crate) fn retain_terminal_evidence_with_custody_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
    sources: &[BeforeArtifactSource<'_>],
    expected: Option<&RepairAttemptAfter>,
) -> Result<(Vec<RepairAttemptArtifact>, Option<TerminalRetentionCustody>), String> {
    if sources.is_empty() {
        return Err("terminal retention requires at least one after-phase artifact".to_string());
    }
    // Hold the commit lock while writing attempt-local files as well as while
    // committing their manifest. Otherwise a losing retainer can replace a
    // winner's files between the winner's commit and its own failed commit.
    let (_, manifest_path, _, _) = open_attempt_with_bytes(root, store, attempt_id)?;
    let attempt_dir = manifest_path
        .parent()
        .ok_or("repair attempt manifest path has no parent")?;
    let _lock = lock_manifest_for_commit(attempt_dir, attempt_id)?;
    let (store, manifest_path, base_bytes, mut manifest) =
        open_attempt_with_bytes(root, store, attempt_id)?;
    if expected.is_some_and(|expected| manifest.after.as_ref() != Some(expected)) {
        return Err(
            "focused finish custody changed before terminal retention; refusing to retain"
                .to_string(),
        );
    }
    let root = store.canonical_root().to_path_buf();
    if manifest.state != RepairAttemptState::ReadyToFinish {
        return Err(format!(
            "repair attempt {} is not ready_to_finish; terminal evidence is retained only after a compliant finish",
            attempt_id.as_str()
        ));
    }
    let destination_directory = store
        .attempt_directory(attempt_id)
        .join(REPAIR_ATTEMPT_ARTIFACTS_DIRECTORY);
    let pending_focused = manifest
        .after
        .as_ref()
        .and_then(|after| after.focused_result.as_ref());
    if pending_focused
        .is_some_and(|pending| pending.receipt_protocol.as_deref() == Some("durable-v1"))
        && !matches!(
            manifest.focused_receipt_evaluation,
            Some(FocusedReceiptEvaluation::Accepted { .. })
        )
    {
        return Err("focused receipt evaluation has no committed successful outcome".to_string());
    }
    let legacy_focused = manifest
        .terminal_artifacts
        .iter()
        .find(|artifact| artifact.role == TERMINAL_FOCUSED_RUN_ROLE);
    let supplied_focused = sources
        .iter()
        .any(|source| source.role == TERMINAL_FOCUSED_RUN_ROLE);
    if (pending_focused.is_some() && !supplied_focused)
        || (supplied_focused && pending_focused.is_none() && legacy_focused.is_none())
    {
        return Err(
            "terminal evidence must include exactly the focused result committed with the finish"
                .to_string(),
        );
    }
    let mut retained = Vec::with_capacity(sources.len());
    let mut roles = BTreeSet::new();
    let mut names = BTreeSet::new();
    for source in sources {
        if source.role.trim().is_empty() || !roles.insert(source.role) {
            return Err(format!(
                "repair attempt terminal artifact role is blank or duplicated: `{}`",
                source.role
            ));
        }
        if source.role != TERMINAL_RECEIPT_ROLE
            && source.role != TERMINAL_VERIFY_ROLE
            && source.role != TERMINAL_GAP_AFTER_ROLE
            && source.role != TERMINAL_FOCUSED_RUN_ROLE
        {
            return Err(format!(
                "repair attempt terminal artifact role `{}` is not a retained after-phase result",
                source.role
            ));
        }
        let source_path = source.path.canonicalize().map_err(|error| {
            format!(
                "canonicalize terminal source {} failed: {error}",
                source.path.display()
            )
        })?;
        if !source_path.starts_with(&root) {
            return Err(format!(
                "repair attempt terminal artifact escapes root: {}",
                source.path.display()
            ));
        }
        let file_name = source_path
            .file_name()
            .ok_or_else(|| {
                format!(
                    "repair attempt terminal artifact has no file name: {}",
                    crate::output::path::human_path(&source_path)
                )
            })?
            .to_owned();
        if !names.insert(file_name.clone()) {
            return Err(format!(
                "repair attempt terminal artifact file name is duplicated: {}",
                file_name.to_string_lossy()
            ));
        }
        let limit = if source.role == TERMINAL_GAP_AFTER_ROLE {
            crate::edit_cage::MAX_CAPTURE_FILE_BYTES
        } else {
            crate::bounded_input::MAX_CLI_INPUT_BYTES
        };
        let source_file =
            crate::output::file_write::open_regular_read(&source_path).map_err(|error| {
                format!(
                    "open {} failed: {error}",
                    crate::output::path::human_path(&source_path)
                )
            })?;
        let bytes =
            crate::bounded_input::read_reader_with_limit(source_file, limit).map_err(|error| {
                format!(
                    "read {} failed: {error}",
                    crate::output::path::human_path(&source_path)
                )
            })?;
        if source.role == TERMINAL_FOCUSED_RUN_ROLE
            && match pending_focused {
                Some(pending) => bytes != pending.record.as_bytes(),
                None => legacy_focused.is_none_or(|artifact| {
                    artifact.sha256 != sha256_bytes(&bytes) || artifact.bytes != bytes.len() as u64
                }),
            }
        {
            return Err(
                "focused test result changed after validation; refusing to retain foreign bytes"
                    .to_string(),
            );
        }
        let digest = sha256_bytes(&bytes);
        if let Some(FocusedReceiptEvaluation::Accepted {
            receipt_sha256,
            verify_sha256,
        }) = &manifest.focused_receipt_evaluation
        {
            let expected_digest = match source.role {
                TERMINAL_RECEIPT_ROLE => Some(receipt_sha256),
                TERMINAL_VERIFY_ROLE => Some(verify_sha256),
                _ => None,
            };
            if expected_digest.is_some_and(|expected| expected != &digest) {
                return Err(
                    "receipt evaluation evidence changed before retention; refusing foreign bytes"
                        .to_string(),
                );
            }
        }
        let size = u64::try_from(bytes.len()).map_err(|error| {
            format!("repair attempt terminal artifact size does not fit u64: {error}")
        })?;
        let destination = destination_directory.join(&file_name);
        if destination.exists() {
            let file = crate::output::file_write::open_regular_read(&destination)
                .map_err(|error| format!("open {} failed: {error}", destination.display()))?;
            let existing = crate::bounded_input::read_reader_with_limit(file, limit)
                .map_err(|error| format!("read {} failed: {error}", destination.display()))?;
            if sha256_bytes(&existing) != digest {
                if !manifest.terminal_artifacts.is_empty() {
                    return Err(format!(
                        "repair attempt destination is immutable and already exists: {}",
                        destination.display()
                    ));
                }
                // Restore and crash-before-manifest leave unpublished leftover
                // files. They are not a committed result; retry may replace them.
                replace_file_atomically(&destination, &bytes)?;
            }
        } else {
            write_bytes_atomic(&destination, &bytes)?;
        }
        let relative = destination.strip_prefix(&root).map_err(|error| {
            format!(
                "repair attempt destination {} is not under root {}: {error}",
                destination.display(),
                root.display()
            )
        })?;
        retained.push(RepairAttemptArtifact {
            role: source.role.to_string(),
            path: display_path(relative),
            sha256: digest,
            bytes: size,
        });
    }
    retained.sort_by(|left, right| left.role.cmp(&right.role));
    if retained
        .iter()
        .any(|artifact| artifact.role == TERMINAL_GAP_AFTER_ROLE)
    {
        let role = |name: &str| {
            retained
                .iter()
                .find(|artifact| artifact.role == name)
                .ok_or_else(|| format!("retained gap snapshot requires terminal role `{name}`"))
        };
        let receipt_bytes =
            read_terminal_artifact_bytes(&root, &manifest, role(TERMINAL_RECEIPT_ROLE)?)?;
        let verify_bytes =
            read_terminal_artifact_bytes(&root, &manifest, role(TERMINAL_VERIFY_ROLE)?)?;
        let after_bytes = read_attempt_artifact_bytes_with_limit(
            &root,
            &manifest,
            role(TERMINAL_GAP_AFTER_ROLE)?,
            crate::edit_cage::MAX_CAPTURE_FILE_BYTES,
        )?;
        let receipt: serde_json::Value = serde_json::from_slice(&receipt_bytes)
            .map_err(|error| format!("decode retained receipt failed: {error}"))?;
        validate_retained_gap_after(
            &root,
            &manifest,
            &receipt,
            &verify_bytes,
            &after_bytes,
            RetainedGapAfterUse::CurrentEvidence,
        )?;
    }
    if !manifest.terminal_artifacts.is_empty() && manifest.terminal_artifacts != retained {
        return Err(format!(
            "repair attempt {} already retained different terminal evidence; committed results are not replaced",
            attempt_id.as_str()
        ));
    }
    if manifest.terminal_artifacts == retained {
        return Ok((retained, None));
    }
    manifest.terminal_artifacts = retained.clone();
    validate_manifest(&manifest)?;
    let mut bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| format!("serialize repair attempt terminal retention failed: {error}"))?;
    bytes.push(b'\n');
    commit_manifest_with_held_lock(&manifest_path, attempt_id, &base_bytes, &bytes, |current| {
        if current.state != RepairAttemptState::ReadyToFinish {
            return Err(format!(
                "repair attempt {} is not ready_to_finish; terminal evidence is retained only after a compliant finish",
                attempt_id.as_str()
            ));
        }
        if !current.terminal_artifacts.is_empty() && current.terminal_artifacts != retained {
            return Err(format!(
                "repair attempt {} already retained different terminal evidence; committed results are not replaced",
                attempt_id.as_str()
            ));
        }
        Ok(())
    })?;
    read_repair_attempt_manifest_at(&store, &manifest_path)?;
    Ok((
        retained,
        Some(TerminalRetentionCustody {
            attempt_id: attempt_id.clone(),
            committed_manifest: bytes,
        }),
    ))
}

/// Completes terminal retention for a finished attempt whose after phase
/// wrote the compatibility receipt but did not yet record attempt-local
/// artifacts. No-op when the attempt is not finished, already retained, or
/// the compatibility projection does not qualify. Promotion validates the
/// verify document with the same canonical receipt-issuance checks the after
/// phase applies, plus the shared receipt/verdict binding, so planted files
/// are never laundered into terminal evidence (#5256). Does not rewrite
/// committed bytes.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "default-store wrappers are the test and remaining-default caller surface; CLI explicit-store uses the _from authority"
    )
)]
pub(crate) fn complete_pending_terminal_retention(
    root: &Path,
    attempt_id: &str,
) -> Result<bool, String> {
    complete_pending_terminal_retention_from(root, None, attempt_id)
}

pub(crate) fn complete_pending_terminal_retention_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &str,
) -> Result<bool, String> {
    complete_pending_terminal_retention_authorized_from(root, store, attempt_id, false)
}

/// Whether the compatibility receipt and verify files an accepted focused
/// receipt decision named are present with exactly the accepted digests: the
/// precondition pending retention needs to promote that decision. Status uses
/// it to offer the same-result retry only when that retry can recover.
pub(crate) fn focused_accepted_projection_present(
    root: &Path,
    manifest: &RepairAttemptManifest,
) -> bool {
    let Some(FocusedReceiptEvaluation::Accepted {
        receipt_sha256,
        verify_sha256,
    }) = &manifest.focused_receipt_evaluation
    else {
        return false;
    };
    let matches = |relative: &str, expected: &str| {
        crate::bounded_input::read(root.join(relative))
            .is_ok_and(|bytes| sha256_bytes(&bytes) == expected)
    };
    matches(
        crate::agent::loop_commands::WORKFLOW_AGENT_RECEIPT_ARTIFACT,
        receipt_sha256,
    ) && matches(
        crate::agent::loop_commands::WORKFLOW_AGENT_VERIFY_ARTIFACT,
        verify_sha256,
    )
}

/// Whether a trust-bound attempt's accepted focused finish is blocked from
/// recovery by the apply-record compatibility path: the after phase promotes
/// such a finish only while nothing exists at that path and its components
/// are safe, so any entry there (an earlier attempt's record included), an
/// unsafe component or an unreadable path leaves it unrecoverable. Attempts
/// without a trust binding are never blocked by it.
pub(crate) fn trust_apply_record_blocks_focused_recovery(
    root: &Path,
    manifest: &RepairAttemptManifest,
) -> bool {
    if find_manifest_artifact_by_role(
        manifest,
        crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE,
    )
    .is_none()
    {
        return false;
    }
    let relative = Path::new(crate::app::python_repair_binding::APPLY_RECORD_COMPAT_PATH);
    if !crate::edit_cage::workflow_path_components_are_safe(root, relative).unwrap_or(false) {
        return true;
    }
    !matches!(
        std::fs::symlink_metadata(root.join(relative)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound
    )
}

/// `focused_claim_rechecked` means the caller re-validated the same
/// caller-reported focused result (current HEAD, attempt and test file, and
/// record-equal to the pending claim) and, for a trust-bound attempt, its
/// authority and missing apply projection. Without it, no focused finish is
/// promoted.
pub(crate) fn complete_pending_terminal_retention_authorized_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &str,
    focused_claim_rechecked: bool,
) -> Result<bool, String> {
    let attempt_id = RepairAttemptId::parse(attempt_id.to_string())?;
    let locator = store;
    let Ok((store, _, manifest)) = open_attempt(root, locator, &attempt_id) else {
        return Ok(false);
    };
    let root = store.canonical_root().to_path_buf();
    if manifest.state != RepairAttemptState::ReadyToFinish
        || find_terminal_artifact_by_role(&manifest, TERMINAL_RECEIPT_ROLE).is_some()
    {
        return Ok(false);
    }
    // A focused finish is promoted only after the after command re-validated
    // the same caller-reported claim (and, for a trust-bound attempt, its
    // authority and missing apply projection). A receipt alone must not turn
    // an interrupted focused finish into a completed evidence set.
    if !focused_claim_rechecked
        && manifest
            .after
            .as_ref()
            .is_some_and(|after| after.focused_result.is_some())
    {
        return Ok(false);
    }
    let receipt_path = root.join(crate::agent::loop_commands::WORKFLOW_AGENT_RECEIPT_ARTIFACT);
    let verify_path = root.join(crate::agent::loop_commands::WORKFLOW_AGENT_VERIFY_ARTIFACT);
    if !receipt_path.is_file() || !verify_path.is_file() {
        return Ok(false);
    }
    let receipt_text = crate::bounded_input::read_regular_input(&receipt_path)
        .map_err(|error| format!("read {} failed: {error}", receipt_path.display()))?;
    let receipt: serde_json::Value = match serde_json::from_str(&receipt_text) {
        Ok(value) => value,
        Err(_) => return Ok(false),
    };
    let Some(after) = manifest.after.as_ref() else {
        return Ok(false);
    };
    if after.focused_result.is_some() {
        match &manifest.focused_receipt_evaluation {
            Some(FocusedReceiptEvaluation::Accepted { receipt_sha256, .. })
                if *receipt_sha256 == sha256_bytes(receipt_text.as_bytes()) => {}
            _ => return Ok(false),
        }
    }
    let bound = |pointer: &str, expected: &str| {
        receipt.pointer(pointer).and_then(serde_json::Value::as_str) == Some(expected)
    };
    if !(bound("/repair_attempt/attempt_id", after.attempt_id.as_str())
        && bound("/repair_attempt/after_head", &after.repository_head)
        && bound("/repair_attempt/delta_sha256", &after.delta_sha256)
        && bound("/repair_attempt/packet_sha256", &after.packet_sha256))
    {
        return Ok(false);
    }
    let verify_bytes = crate::bounded_input::read_regular_bytes(&verify_path)
        .map_err(|error| format!("read {} failed: {error}", verify_path.display()))?;
    if let Some(FocusedReceiptEvaluation::Accepted { verify_sha256, .. }) =
        &manifest.focused_receipt_evaluation
        && *verify_sha256 != sha256_bytes(&verify_bytes)
    {
        return Ok(false);
    }
    let Some(expected_verify) = receipt
        .pointer("/provenance/verify_artifact/sha256")
        .and_then(serde_json::Value::as_str)
    else {
        return Ok(false);
    };
    if expected_verify != sha256_bytes(&verify_bytes) {
        return Ok(false);
    }
    // Promotion is the explicit admission step for terminal evidence: the
    // verify document must pass the same canonical validation the after
    // phase's receipt issuance applies, and the receipt's verdict must bind
    // to it. A projection that fails either check is left unpromoted — a
    // no-op here, never a laundered promotion (#5256).
    let Ok(verify_text) = std::str::from_utf8(&verify_bytes) else {
        return Ok(false);
    };
    if crate::app::agent_receipt::validate_agent_receipt_verify_json(&root, verify_text).is_err() {
        return Ok(false);
    }
    if validate_issued_receipt_evidence(&root, &manifest, &receipt, &verify_bytes).is_err() {
        return Ok(false);
    }
    let gap_after_path = root
        .join("target/ripr/workflow")
        .join(crate::app::gap_bound_repair::GAP_BOUND_AFTER_SNAPSHOT_FILE);
    let mut sources = vec![
        BeforeArtifactSource {
            role: TERMINAL_RECEIPT_ROLE,
            path: &receipt_path,
        },
        BeforeArtifactSource {
            role: TERMINAL_VERIFY_ROLE,
            path: &verify_path,
        },
    ];
    if manifest.gap_binding.is_some() {
        sources.push(BeforeArtifactSource {
            role: TERMINAL_GAP_AFTER_ROLE,
            path: &gap_after_path,
        });
    }
    let focused_path = root
        .join("target/ripr/workflow/focused-results")
        .join(attempt_id.as_str())
        .join(crate::app::focused_run::FOCUSED_RUN_ARTIFACT_FILE);
    if let Some(pending) = after.focused_result.as_ref() {
        crate::output::file_write::write(&focused_path, pending.record.as_bytes())
            .map_err(|error| format!("publish {} failed: {error}", focused_path.display()))?;
        sources.push(BeforeArtifactSource {
            role: TERMINAL_FOCUSED_RUN_ROLE,
            path: &focused_path,
        });
    }
    retain_terminal_evidence_from(&root, locator, &attempt_id, &sources)?;
    Ok(true)
}

/// Loads the retained edit-cage policy of a durable attempt from its staged
/// baseline artifact, re-verifying the artifact digest first.
pub(crate) fn load_edit_cage_policy_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
) -> Result<crate::edit_cage::EditCagePolicy, String> {
    Ok(load_edit_cage_baseline_from(root, store, attempt_id)?
        .policy()
        .clone())
}

/// Loads the retained edit-cage baseline of a durable attempt from its staged
/// artifact, re-verifying the artifact digest first.
pub(crate) fn load_edit_cage_baseline_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
) -> Result<crate::edit_cage::AttemptBaseline, String> {
    let (store, _, manifest) = open_attempt(root, store, attempt_id)?;
    load_retained_edit_cage_baseline(store.canonical_root(), &manifest)
}

/// Read the before artifact of an already validated manifest without reopening
/// its store inventory. The bounded artifact reader rechecks containment and
/// digest binding at use time; compatibility workflow files are never consulted.
fn load_retained_edit_cage_baseline(
    root: &Path,
    manifest: &RepairAttemptManifest,
) -> Result<crate::edit_cage::AttemptBaseline, String> {
    let artifact = find_manifest_artifact(manifest, "edit_cage_baseline")?;
    let bytes = read_attempt_artifact_bytes_with_limit(
        root,
        manifest,
        artifact,
        crate::bounded_input::MAX_CLI_INPUT_BYTES,
    )
    .map_err(|error| format!("repair attempt edit-cage baseline unavailable: {error}"))?;
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("decode edit-cage baseline failed: {error}"))
}

/// The retained before capture's readiness fact (#13216), separate from the
/// manifest's operational state and from any eventual edit-cage verdict.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum RepairAttemptBaselineReading {
    Unambiguous,
    Ambiguous,
    Unavailable { reason: String },
}

impl RepairAttemptBaselineReading {
    pub(crate) fn ambiguous(&self) -> Option<bool> {
        match self {
            Self::Unambiguous => Some(false),
            Self::Ambiguous => Some(true),
            Self::Unavailable { .. } => None,
        }
    }

    pub(crate) fn unavailable_reason(&self) -> Option<&str> {
        match self {
            Self::Unavailable { reason } => Some(reason),
            _ => None,
        }
    }

    pub(crate) fn permits_continuation(&self) -> bool {
        matches!(self, Self::Unambiguous)
    }

    /// Evidence disclosure only: the caller owns whether a new before command
    /// is currently admitted. This text never embeds an unchecked restart.
    pub(crate) fn limitation(&self) -> Option<String> {
        match self {
            Self::Unambiguous => None,
            Self::Ambiguous => Some("the retained before baseline is ambiguous: it cannot establish the exact workspace state this attempt measures, so its after phase cannot produce a comparable result. Resolve the workspace condition before another baseline is captured".to_string()),
            Self::Unavailable { reason } => Some(format!(
                "the retained before baseline is unavailable: {reason}. Its ambiguity is unknown, so this attempt is not offered as an edit or after continuation; inspect the retained evidence"
            )),
        }
    }
}

/// Shared readiness reading for status, ordinary continuation and MCP. A
/// missing/legacy/malformed artifact stays unavailable, never false. The
/// advanced after phase retains its own finish authority and may truthfully
/// record an Incomparable result when explicitly invoked.
pub(crate) fn repair_attempt_baseline_reading(
    root: &Path,
    manifest: &RepairAttemptManifest,
) -> RepairAttemptBaselineReading {
    match load_retained_edit_cage_baseline(root, manifest) {
        Ok(baseline) if baseline.is_ambiguous() => RepairAttemptBaselineReading::Ambiguous,
        Ok(_) => RepairAttemptBaselineReading::Unambiguous,
        Err(reason) => RepairAttemptBaselineReading::Unavailable { reason },
    }
}

/// Reserve the attempt transaction exclusively. Creating the directory with
/// `create_dir` (not check-then-act) fails closed when the attempt identity is
/// already taken, so an existing attempt is never reused or overwritten.
fn reserve_attempt_directory(
    store: &RepairAttemptStoreRef,
    attempt_id: &RepairAttemptId,
) -> Result<PathBuf, String> {
    let attempts_root = store.resolved_path();
    std::fs::create_dir_all(attempts_root)
        .map_err(|error| format!("create {} failed: {error}", attempts_root.display()))?;
    let attempt_directory = store.attempt_directory(attempt_id);
    std::fs::create_dir(&attempt_directory).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            return format!(
                "repair attempt directory already exists: {}",
                attempt_directory.display()
            );
        }
        format!("create {} failed: {error}", attempt_directory.display())
    })?;
    Ok(attempt_directory)
}

pub(crate) fn write_repair_attempt_manifest(
    store: &RepairAttemptStoreRef,
    manifest: &RepairAttemptManifest,
) -> Result<PathBuf, String> {
    validate_manifest(manifest)?;
    let path = store
        .attempt_directory(&manifest.repair_attempt_id)
        .join(REPAIR_ATTEMPT_MANIFEST);
    let mut rendered = serde_json::to_vec_pretty(manifest)
        .map_err(|error| format!("serialize repair attempt manifest failed: {error}"))?;
    rendered.push(b'\n');
    // #20775: the commitment goes down before the manifest. The inventory
    // skips a directory with no manifest, so a process stopped between the
    // two writes leaves a reservation every reader ignores; written the
    // other way round it left a manifest without its commitment, a row
    // that made every later `ripr continue` refuse.
    if manifest.state == RepairAttemptState::AwaitingEdit {
        let commitment_path = store
            .attempt_directory(&manifest.repair_attempt_id)
            .join(REPAIR_ATTEMPT_COMMITMENT);
        let commitment = sha256_bytes(&manifest_before_bytes(manifest)?);
        if commitment_path.exists() {
            let existing = crate::bounded_input::read_regular_input(&commitment_path)
                .map_err(|error| format!("read {} failed: {error}", commitment_path.display()))?;
            if existing.trim() != commitment {
                return Err("repair attempt before commitment mismatch".to_string());
            }
        } else {
            write_bytes_atomic(&commitment_path, commitment.as_bytes())?;
        }
    }
    write_bytes_atomic(&path, &rendered)?;
    Ok(path)
}

fn manifest_before_bytes(manifest: &RepairAttemptManifest) -> Result<Vec<u8>, String> {
    let mut before = manifest.clone();
    before.state = RepairAttemptState::AwaitingEdit;
    before.after = None;
    before.focused_receipt_evaluation = None;
    before.last_after_refusal = None;
    before.after_refusal_count = 0;
    before.after_refusal_history.clear();
    before.terminal_artifacts.clear();
    serde_json::to_vec_pretty(&before)
        .map_err(|error| format!("serialize repair attempt commitment failed: {error}"))
}

/// Text of the test-surface requirement, matching exactly what
/// [`crate::analysis::is_test_surface_path`] accepts in this build.
/// A Rust-only binary does not compile the TypeScript conventions, so it
/// must not tell the user those paths are accepted.
fn test_surface_requirement() -> &'static str {
    #[cfg(feature = "lang-typescript")]
    {
        "a `tests` or `test` path component, or a `test_*.py`/`*_test.py`/`*_tests.py`/`*_test.rs`/`*_tests.rs` file-name convention, or a TypeScript/JavaScript test path such as `*.test.ts`, `*.spec.*`, `*.cy.*`, or `__tests__`, is required"
    }
    #[cfg(not(feature = "lang-typescript"))]
    {
        "a `tests` or `test` path component, or a `test_*.py`/`*_test.py`/`*_tests.py`/`*_test.rs`/`*_tests.rs` file-name convention, is required"
    }
}

/// Constructs the edit-cage policy from a repair packet, refusing any packet
/// whose selected edit target (the first `allowed_edit_surface` path, or the
/// `recommended_test.file` when the packet names one instead) is not a
/// recognized test surface. The positive test-surface gate runs on the raw
/// packet text BEFORE any `CagePathRule` is constructed, so a production file
/// can never become the authored edit target: a non-test selected target
/// fails closed with a named diagnostic and no cage policy exists. The
/// recognition itself is the producer-owned typed fact
/// (`analysis::workspace::is_test_surface_path`); this layer owns only the
/// policy decision and its diagnostic.
#[cfg(test)]
pub(crate) fn edit_cage_policy_from_packet(
    packet: &str,
    seam_id: &str,
) -> Result<EditCagePolicy, String> {
    edit_cage_policy_from_packet_with(packet, seam_id, &|_| false)
}

/// [`edit_cage_policy_from_packet`] with the workspace's manifest authority
/// (#15910): the selected target may also be the entry file of a Cargo
/// `[[test]]` target the package manifest declares outside the test layouts
/// (`crate::analysis::is_declared_cargo_test_surface`). The manifest is read
/// here, at the gate, so the packet's own text never widens the surface; the
/// policy records the answer (`declared_cargo_test_target`) and the baseline
/// capture asks the manifest again.
pub(crate) fn edit_cage_policy_from_packet_in(
    root: &Path,
    packet: &str,
    seam_id: &str,
) -> Result<EditCagePolicy, String> {
    edit_cage_policy_from_packet_with(packet, seam_id, &|path| {
        crate::analysis::is_declared_cargo_test_surface(root, path)
    })
}

pub(crate) fn edit_cage_policy_from_packet_with(
    packet: &str,
    seam_id: &str,
    declared_test_target: &dyn Fn(&str) -> bool,
) -> Result<EditCagePolicy, String> {
    // A path-shaped test surface, or a manifest-declared `[[test]]` entry.
    let is_test_surface = |path: &str| is_test_surface_path(path) || declared_test_target(path);
    let value: serde_json::Value = serde_json::from_str(packet).map_err(|error| {
        format!("decode repair packet for the allowed-files check failed: {error}")
    })?;
    if value.get("packets").is_none()
        && value.get("seam_id").and_then(serde_json::Value::as_str) != Some(seam_id)
    {
        return Err(format!(
            "repair packet seam does not match requested seam `{seam_id}`"
        ));
    }
    let ledger_envelope = is_gap_ledger_packet(&value);
    // `agent packet` emits a repo packet containing a `packets` list, while
    // language adapters may emit a single packet. Select the only actionable
    // packet without treating the report envelope as edit-cage authority.
    let value = value
        .get("packets")
        .and_then(serde_json::Value::as_array)
        .map(|packets| {
            packets
                .iter()
                .filter(|packet| {
                    packet.get("seam_id").and_then(serde_json::Value::as_str) == Some(seam_id)
                })
                .collect::<Vec<_>>()
        })
        .map(|matches| {
            if matches.len() != 1 {
                return Err(format!(
                    "repair packet must contain exactly one packet for gap `{seam_id}`, found {}",
                    matches.len()
                ));
            }
            Ok(matches[0])
        })
        .transpose()?
        .unwrap_or(&value);
    let value =
        if value.get("allowed_edit_surface").is_none() && value.get("recommended_test").is_none() {
            let packets = value
                .get("packets")
                .and_then(serde_json::Value::as_array)
                .ok_or_else(|| "repair packet is missing allowed_edit_surface".to_string())?;
            packets
                .first()
                .ok_or_else(|| "repair packet contains no actionable packet".to_string())?
        } else {
            value
        };
    // Positive test-surface gate on the selected edit target, checked on the
    // raw packet text before any cage rule is constructed: path-shaped
    // allowed values can name production files (`src/...`), and the
    // denied-surface denylist only refuses generated/vendor/environment
    // prefixes, so without this gate a production file could become the
    // authored edit target of a bound attempt.
    let selected_target_text = match value.get("allowed_edit_surface") {
        Some(_) => value
            .get("allowed_edit_surface")
            .and_then(serde_json::Value::as_array)
            .and_then(|paths| paths.first())
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "repair packet has no selected edit target".to_string())?,
        None => value
            .get("recommended_test")
            .and_then(|test| test.get("file"))
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "repair packet is missing allowed edit target".to_string())?,
    };
    // Seam packets spell paths as stable path text. A gap-ledger packet
    // keeps its record's spelling: native for TypeScript and Python (read as
    // written), stable path text for a Rust record (decoded).
    let stable_paths = !(ledger_envelope || is_gap_ledger_packet(value))
        || value.get("language").and_then(serde_json::Value::as_str) == Some("rust");
    let packet_path = |text: &str| packet_path_text(text, stable_paths);
    let selected_target_text = packet_path(selected_target_text)?;
    let selected_target_text = selected_target_text.as_str();
    // The one exception (#5210): a production Rust file may be the selected
    // target only as its one governed inline `#[cfg(test)]` module. The
    // policy then confines the edit to that module; the baseline capture
    // refuses a file without exactly one such module, and the after-phase
    // verdict admits only a pure insertion of test functions into it.
    let inline_test_module_target = !is_test_surface(selected_target_text)
        && is_inline_test_module_candidate(selected_target_text);
    let external_test_file_target = is_test_surface(selected_target_text)
        && Path::new(selected_target_text).extension() == Some(std::ffi::OsStr::new("rs"));
    let declared_cargo_test_target =
        external_test_file_target && !is_test_surface_path(selected_target_text);
    if !is_test_surface(selected_target_text) && !inline_test_module_target {
        return Err(format!(
            "repair packet selected edit target `{selected_target_text}` is not a test surface ({}); a source file is never the test to edit, so no allowed-files list is built",
            test_surface_requirement()
        ));
    }
    let paths = |name: &str| -> Result<Vec<crate::edit_cage::CagePathRule>, String> {
        let values = value
            .get(name)
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| format!("repair packet is missing {name}"))?;
        values
            .iter()
            .map(|path| {
                path.as_str()
                    .ok_or_else(|| format!("repair packet {name} contains a non-string path"))
                    .and_then(|text| forbidden_packet_path_text(text, stable_paths))
                    .and_then(crate::edit_cage::CagePathRule::exact)
            })
            .collect()
    };
    let allowed = match value.get("allowed_edit_surface") {
        Some(surface) => {
            let entries = surface
                .as_array()
                .ok_or_else(|| "repair packet allowed_edit_surface must be an array".to_string())?;
            let mut allowed = Vec::new();
            for (index, entry) in entries.iter().enumerate() {
                let path = packet_path(entry.as_str().ok_or_else(|| {
                    "repair packet allowed_edit_surface contains a non-string path".to_string()
                })?)?;
                let path = path.as_str();
                // Only the selected target itself may be the confined inline
                // module file; every other allowed path is a test surface.
                let confined_selected_target = index == 0 && inline_test_module_target;
                if !is_test_surface(path) && !confined_selected_target {
                    return Err(format!(
                        "repair packet allowed edit surface `{path}` is not a test surface; a production file is never an allowed edit path"
                    ));
                }
                allowed.push(crate::edit_cage::CagePathRule::exact(path)?);
            }
            allowed
        }
        None => {
            let file = value
                .get("recommended_test")
                .and_then(|test| test.get("file"))
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| "repair packet is missing allowed edit target".to_string())?;
            let file = packet_path(file)?;
            let file = file.as_str();
            if !is_test_surface(file) && !inline_test_module_target {
                return Err(format!(
                    "repair packet recommended test `{file}` is not a test surface"
                ));
            }
            vec![crate::edit_cage::CagePathRule::exact(file)?]
        }
    };
    let selected_target = allowed
        .first()
        .cloned()
        .ok_or_else(|| "repair packet has no selected edit target".to_string())?;
    // A Rust repair's focused test is built and run with Cargo, whose default
    // build directory is `target/` at the workspace root this attempt is bound
    // to. The documented loop runs the project tests between the phases, so
    // the git-ignored contents of that directory are expected build output,
    // not edits. The cage still observes tracked and untracked-not-ignored
    // paths there, every rule path named here (including `target/ripr`), and
    // every other ignored path. Other languages keep observing every ignored
    // path: the trust-bound Python verify phase executes tests and retains
    // its ignored-path guard. A Python repair only exempts untracked or
    // ignored interpreter and test-runner caches (`EditCagePolicy::
    // expects_python_tool_caches`, #10699), never a tracked path.
    let ignored_build_output =
        if Path::new(selected_target.path()).extension() == Some(std::ffi::OsStr::new("rs")) {
            Some(crate::edit_cage::CagePathRule::subtree(
                CARGO_DEFAULT_BUILD_OUTPUT_DIR,
            )?)
        } else {
            None
        };
    // The same Rust repair runs Cargo, which writes the workspace-root
    // `Cargo.lock` when the project does not commit one (the first
    // `cargo test` of a library crate). While Git does not track it, it is
    // build state, and the analysis input identity does not count it either.
    let untracked_build_lockfile = if ignored_build_output.is_some() {
        Some(crate::edit_cage::CagePathRule::exact(
            CARGO_WORKSPACE_LOCKFILE,
        )?)
    } else {
        None
    };
    // #13203: a packet that names a producer-owned new-test proposal binds
    // the attempt to it. The proposal's file must be the selected target, so
    // the attempt cannot follow one proposal while the cage confines another.
    let new_test_proposal = match value
        .get("recommended_test")
        .and_then(|test| test.get("target_kind"))
        .and_then(serde_json::Value::as_str)
    {
        None => None,
        Some(label) => {
            let kind =
                crate::analysis::new_test_target::NewTestKind::from_packet_target_kind(label)
                    .ok_or_else(|| {
                        format!("repair packet names an unknown new-test proposal kind `{label}`")
                    })?;
            let proposed_file = value
                .get("recommended_test")
                .and_then(|test| test.get("file"))
                .and_then(serde_json::Value::as_str)
                .map(packet_path)
                .transpose()?;
            if proposed_file.as_deref() != Some(selected_target.path()) {
                return Err(format!(
                    "repair packet new-test proposal file {proposed_file:?} does not match the selected edit target `{}`",
                    selected_target.path()
                ));
            }
            Some(crate::edit_cage::FollowedNewTestProposal {
                kind,
                file: selected_target.path().to_string(),
            })
        }
    };
    Ok(EditCagePolicy {
        selected_target,
        allowed_edit_surface: allowed,
        forbidden_paths: value
            .get("forbidden_files")
            .map(|_| paths("forbidden_files"))
            .transpose()?
            .unwrap_or_default(),
        expected_operational_writes: vec![crate::edit_cage::CagePathRule::subtree("target/ripr")?],
        ignored_build_output,
        untracked_build_lockfile,
        inline_test_module_target,
        external_test_file_target,
        declared_cargo_test_target,
        new_test_proposal,
    })
}

/// A packet's path text in its native spelling. Seam packets render every
/// file through the shared stable-path encoder, which escapes a literal `%` as
/// `%25` so the text stays lossless; the edit cage compares rules with the
/// paths Git reports and the baseline capture opens the file, so both need
/// the decoded name. Without this, `src/a%b.rs` became the rule
/// `src/a%25b.rs`, a file that does not exist.
///
/// A decoded backslash refuses: on Unix it is a literal file-name byte
/// (`%5C`), and the test-surface classifier reads it as a separator, so
/// `tests/a%5Cb.rs` would be admitted as if it were a different file,
/// `tests/a/b.rs`.
fn packet_path_text(text: &str, stable_path_text: bool) -> Result<String, String> {
    if !stable_path_text {
        return Ok(text.to_string());
    }
    let decoded = crate::analysis::decode_stable_path_text(text);
    let decoded = decoded
        .to_str()
        .ok_or_else(|| {
            format!(
                "repair packet path `{text}` does not name a UTF-8 path; rename the file to a UTF-8 name, then regenerate the packet"
            )
        })?;
    if decoded.contains('\\') && !text.contains('\\') {
        return Err(format!(
            "repair packet path `{text}` names a file with a backslash in its name, which the edit cage cannot confine; rename the file to remove the backslash, then regenerate the packet"
        ));
    }
    Ok(decoded.to_string())
}

/// A forbidden packet path in its native spelling. Unlike an allowed path, a
/// literal Unix backslash (`%5C`) is accepted here (#15908): the cage compares
/// the rule with the path Git reports, byte for byte on Unix, so the rule for
/// `src/a%5Cb.rs` forbids exactly `src/a\b.rs`. The refusal above stays for
/// paths that may be edited, because the test-surface classifier still reads
/// a backslash as a separator. A production file with such a name no longer
/// refuses the whole attempt.
fn forbidden_packet_path_text(text: &str, stable_path_text: bool) -> Result<String, String> {
    if !stable_path_text {
        return Ok(text.to_string());
    }
    crate::analysis::decode_stable_path_text(text)
        .to_str()
        .map(str::to_string)
        .ok_or_else(|| {
            format!(
                "repair packet path `{text}` does not name a UTF-8 path; rename the file to a UTF-8 name, then regenerate the packet"
            )
        })
}

/// A packet the gap decision ledger rendered. Its paths come from the
/// record's own spelling: the TypeScript and Python adapters write native
/// paths, while Rust records carry stable path text from their evidence.
fn is_gap_ledger_packet(value: &serde_json::Value) -> bool {
    value.get("source").and_then(serde_json::Value::as_str) == Some("gap_decision_ledger")
}

/// A non-test-surface selected target that may still be routed as its inline
/// test module: a Rust source file. Whether it has exactly one governed inline
/// `#[cfg(test)]` module is decided by the edit cage's baseline capture, which
/// reads the file; this predicate only keeps every other production path
/// (any non-Rust file) refused here.
fn is_inline_test_module_candidate(path: &str) -> bool {
    Path::new(path).extension() == Some(std::ffi::OsStr::new("rs"))
}

/// Adds an explicit store outside `target/ripr` to the cage's operational
/// writes so before-phase baseline capture does not treat attempt publication
/// as an authored edit. Stores already under `target/ripr` stay covered by
/// that subtree and are not duplicated.
pub(crate) fn include_explicit_store_operational_write(
    policy: &mut EditCagePolicy,
    root: &Path,
    store: Option<&Path>,
    attempt_id: Option<&RepairAttemptId>,
) -> Result<(), String> {
    let Some(locator) = explicit_store_locator(root, store, attempt_id)? else {
        return Ok(());
    };
    if policy
        .expected_operational_writes
        .iter()
        .any(|rule| rule.matches(locator.path()))
    {
        return Ok(());
    }
    policy.expected_operational_writes.push(locator);
    Ok(())
}

/// Adds the explicit-store operational write using the resolver's canonical
/// root and portable locator (#4981 items 2–3).
pub(crate) fn include_resolved_explicit_store_operational_write(
    policy: &mut EditCagePolicy,
    root: &Path,
    store: Option<&Path>,
    attempt_id: Option<&RepairAttemptId>,
    _access: RepairAttemptStoreAccess,
) -> Result<(), String> {
    let (canonical_root, locator) = match resolve_store(root, store, RepairAttemptStoreAccess::Open)
    {
        Ok(resolved) => (
            resolved.canonical_root().to_path_buf(),
            resolved.locator().to_string(),
        ),
        Err(_) if store.is_some() => {
            let store = store.ok_or_else(|| {
                "explicit repair attempt store path missing after guard; report this as a ripr bug"
                    .to_string()
            })?;
            let canonical_root = root.canonicalize().map_err(|error| {
                format!(
                    "canonicalize repair attempt repository root {} failed: {error}",
                    root.display()
                )
            })?;
            let locator = store.to_string_lossy().replace('\\', "/");
            (canonical_root, locator)
        }
        Err(error) => return Err(error),
    };
    include_explicit_store_operational_write(
        policy,
        &canonical_root,
        Some(Path::new(&locator)),
        attempt_id,
    )
}

/// The explicit store's operational-write locator, shared by the policy
/// constructor above and the dirty-premise preflight
/// (`conservative_dirty_premise_violations`) so the two cannot disagree on
/// which subtree the store covers (#11458). `None` means the
/// repository-local default, which stays covered by the `target/ripr`
/// subtree without a second rule.
fn explicit_store_locator(
    root: &Path,
    store: Option<&Path>,
    attempt_id: Option<&RepairAttemptId>,
) -> Result<Option<crate::edit_cage::CagePathRule>, String> {
    let Some(store) = store else {
        return Ok(None);
    };
    let relative = if store.is_absolute() {
        store
            .strip_prefix(root)
            .map_err(|_prefix| {
                format!(
                    "repair attempt store {} is not contained in repository root {}",
                    display_path(store),
                    display_path(root)
                )
            })?
            .to_path_buf()
    } else {
        store.to_path_buf()
    };
    let relative = relative.to_string_lossy().replace('\\', "/");
    if relative.is_empty() || relative == "target/ripr" || relative.starts_with("target/ripr/") {
        return Ok(None);
    }
    let Some(attempt_id) = attempt_id else {
        return Ok(None);
    };
    let scoped = format!("{relative}/{}", attempt_id.as_str());
    let rule = crate::edit_cage::CagePathRule::subtree(&scoped).map_err(|reason| {
        format!(
            "--store {} is refused: {reason}; pass --store naming a directory inside --root, for example `--store target/ripr/repair-attempts`",
            display_path(Path::new(&relative))
        )
    })?;
    Ok(Some(rule))
}

/// Captures the edit-cage baseline and writes it to a workflow compatibility
/// path. Unlike the immutable attempt destinations, this copy is refreshed on
/// every before phase (the durable authority is the baseline staged inside
/// the attempt), so an existing projection is replaced. The captured baseline
/// is dropped before the replacement so its Windows write authorities cannot
/// block the removal of the file it just probed. The staged artifact — not
/// this in-flight copy — is the disclosure authority: attempt publication
/// re-derives the ambiguity from the staged bytes and returns it on
/// `BeginRepairAttemptResult` (#7204).
pub(crate) fn write_edit_cage_baseline(
    root: &Path,
    path: &Path,
    policy: &EditCagePolicy,
) -> Result<(), String> {
    let capture_started = Instant::now();
    let baseline = crate::edit_cage::capture_attempt_baseline(root, policy)?;
    crate::edit_cage::trace_persist_latency("baseline_capture", capture_started.elapsed());
    let serialize_started = Instant::now();
    let bytes = serde_json::to_vec_pretty(&baseline)
        .map_err(|error| format!("serialize edit-cage baseline failed: {error}"))?;
    crate::edit_cage::trace_persist_latency("baseline_serialize", serialize_started.elapsed());
    // The pretty bytes stay; the baseline map drops before the file write,
    // as before: only one copy is resident during the write.
    drop(baseline);
    if path.exists() {
        std::fs::remove_file(path)
            .map_err(|error| format!("replace {} failed: {error}", path.display()))?;
    }
    let write_started = Instant::now();
    write_bytes_atomic(path, &bytes)?;
    crate::edit_cage::trace_persist_latency("baseline_write", write_started.elapsed());
    Ok(())
}

/// Resolve the durable before inputs for one after-phase invocation. Attempt ID
/// is the ordinary authority; seam selection remains a compatibility route and
/// fails closed when more than one awaiting attempt shares that seam.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "default-store wrappers are the test and remaining-default caller surface; CLI explicit-store uses the _from authority"
    )
)]
pub(crate) fn resolve_awaiting_repair_attempt(
    root: &Path,
    attempt_id: Option<&str>,
    seam_id: Option<&str>,
) -> Result<ResolvedRepairAttempt, String> {
    resolve_awaiting_repair_attempt_from(root, None, attempt_id, seam_id)
}

pub(crate) fn resolve_awaiting_repair_attempt_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: Option<&str>,
    seam_id: Option<&str>,
) -> Result<ResolvedRepairAttempt, String> {
    let root_argument = root;
    let store = resolve_store(root, store, RepairAttemptStoreAccess::Open)?;
    let canonical_root = store.canonical_root();
    let (manifest_path, manifest) = match (attempt_id, seam_id) {
        (Some(attempt_id), None) => {
            let attempt_id = RepairAttemptId::parse(attempt_id.to_string())?;
            load_repair_attempt_by_id(&store, &attempt_id)?
        }
        (None, Some(seam_id)) => select_awaiting_repair_attempt_by_seam(
            &store,
            &bound_root(&root_argument.to_string_lossy()),
            seam_id,
        )?,
        (Some(_), Some(_)) => {
            return Err(
                "repair after selection accepts either attempt ID or seam ID, not both".to_string(),
            );
        }
        (None, None) => {
            return Err("repair after selection requires an attempt ID or seam ID; pass --attempt ID, or --seam-id ID to select the one repair awaiting that gap".to_string());
        }
    };
    if manifest.state != RepairAttemptState::AwaitingEdit {
        return Err(after_phase_not_awaiting_error(
            &bound_root(&root_argument.to_string_lossy()),
            &manifest,
        ));
    }
    // #9103 (RIPR-SPEC-0311): a gap-bound attempt retains the check-findings
    // before snapshot under its own role, so the after phase compares like
    // kinds; a seam-bound attempt keeps the repo-exposure snapshot.
    let gap_base = manifest
        .gap_binding
        .as_ref()
        .map(|binding| binding.base.clone());
    let gap_base_commit = manifest
        .gap_binding
        .as_ref()
        .and_then(|binding| binding.base_commit.clone());
    let before_role = if gap_base.is_some() {
        crate::app::gap_bound_repair::GAP_BOUND_BEFORE_SNAPSHOT_ROLE
    } else {
        "before_snapshot"
    };
    let before_snapshot_path =
        canonical_root.join(&find_manifest_artifact(&manifest, before_role)?.path);
    let packet_path = canonical_root.join(&find_manifest_artifact(&manifest, "agent_packet")?.path);
    Ok(ResolvedRepairAttempt {
        attempt_id: manifest.repair_attempt_id,
        seam_id: manifest.seam_id,
        repository_head: manifest.repository_head,
        manifest_path,
        before_snapshot_path,
        packet_path,
        gap_base,
        gap_base_commit,
    })
}

/// Restores a finished attempt to `awaiting_edit` so a failed apply-record
/// publication stays retryable. `finish_repair_attempt` commits the terminal
/// after state before the compatibility apply record is rendered, so a record
/// write failure would otherwise strand the attempt: the identical retry is
/// rejected (the attempt reads as already finished) and the record can never
/// be recreated. The restore is the inverse transition owned by this
/// authority: it requires the committed after state and rewrites exactly
/// `state = awaiting_edit, after = None`, which the immutable before
/// commitment re-verifies on the next load — any other drift fails closed.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "default-store wrappers are the test and remaining-default caller surface; CLI explicit-store uses the _from authority"
    )
)]
pub(crate) fn restore_repair_attempt_to_awaiting_edit(
    root: &Path,
    attempt_id: &RepairAttemptId,
) -> Result<(), String> {
    restore_repair_attempt_to_awaiting_edit_from(root, None, attempt_id)
}

pub(crate) fn restore_repair_attempt_to_awaiting_edit_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
) -> Result<(), String> {
    let (_store, manifest_path, base_bytes, mut manifest) =
        open_attempt_with_bytes(root, store, attempt_id)?;
    if manifest.state == RepairAttemptState::AwaitingEdit {
        return Err(format!(
            "repair attempt {} is already awaiting_edit; no restore is needed",
            attempt_id.as_str()
        ));
    }
    if manifest.after.is_none() {
        return Err(format!(
            "repair attempt {} carries no after verdict; only a finished attempt can be restored for a retry",
            attempt_id.as_str()
        ));
    }
    manifest.state = RepairAttemptState::AwaitingEdit;
    manifest.after = None;
    manifest.focused_receipt_evaluation = None;
    // Terminal files stay on disk. They are not before-phase inputs; clearing
    // the manifest field keeps the restored awaiting_edit record from claiming
    // a finished result. A retry reuses them when the bytes still match, and
    // may replace unpublished leftovers when a later finish produces a new
    // timestamped receipt.
    manifest.terminal_artifacts.clear();
    validate_manifest(&manifest)?;
    let mut bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| format!("serialize restored repair attempt failed: {error}"))?;
    bytes.push(b'\n');
    commit_manifest_locked(&manifest_path, attempt_id, &base_bytes, &bytes, |current| {
        if current.state == RepairAttemptState::AwaitingEdit {
            return Err(format!(
                "repair attempt {} is already awaiting_edit; no restore is needed",
                attempt_id.as_str()
            ));
        }
        if current.after.is_none() {
            return Err(format!(
                "repair attempt {} carries no after verdict; only a finished attempt can be restored for a retry",
                attempt_id.as_str()
            ));
        }
        Ok(())
    })?;
    Ok(())
}

pub(crate) struct FocusedEvaluationCustody {
    committed_manifest: Vec<u8>,
}

/// Commit the evaluation boundary before any receipt decision is made.
pub(crate) fn start_focused_receipt_evaluation_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
    expected: &RepairAttemptAfter,
) -> Result<FocusedEvaluationCustody, String> {
    let (_, path, base, mut manifest) = open_attempt_with_bytes(root, store, attempt_id)?;
    if manifest.after.as_ref() != Some(expected)
        || !manifest.terminal_artifacts.is_empty()
        || manifest.focused_receipt_evaluation.is_some()
        || expected
            .focused_result
            .as_ref()
            .is_none_or(|pending| pending.receipt_protocol.as_deref() != Some("durable-v1"))
    {
        return Err(
            "focused receipt evaluation custody changed; inspect the attempt before retrying"
                .to_string(),
        );
    }
    manifest.focused_receipt_evaluation = Some(FocusedReceiptEvaluation::Started);
    validate_manifest(&manifest)?;
    let mut bytes = serde_json::to_vec_pretty(&manifest).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    commit_manifest_locked(&path, attempt_id, &base, &bytes, |current| {
        if current.after.as_ref() != Some(expected)
            || !current.terminal_artifacts.is_empty()
            || current.focused_receipt_evaluation.is_some()
        {
            return Err("focused receipt evaluation custody changed".to_string());
        }
        Ok(())
    })?;
    Ok(FocusedEvaluationCustody {
        committed_manifest: bytes,
    })
}

/// Record the successful decision and exact in-memory result before publishing it.
pub(crate) fn accept_focused_receipt_evaluation_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
    expected: &RepairAttemptAfter,
    receipt: &[u8],
    verify: &[u8],
    custody: &mut FocusedEvaluationCustody,
) -> Result<(), String> {
    let (_, path, base, mut manifest) = open_attempt_with_bytes(root, store, attempt_id)?;
    if base != custody.committed_manifest
        || manifest.after.as_ref() != Some(expected)
        || !manifest.terminal_artifacts.is_empty()
        || manifest.focused_receipt_evaluation != Some(FocusedReceiptEvaluation::Started)
    {
        return Err("focused receipt evaluation custody changed before acceptance".to_string());
    }
    let receipt_value: serde_json::Value = serde_json::from_slice(receipt)
        .map_err(|error| format!("decode focused receipt before acceptance failed: {error}"))?;
    if receipt_value
        .pointer("/provenance/verify_artifact/sha256")
        .and_then(serde_json::Value::as_str)
        != Some(sha256_bytes(verify).as_str())
    {
        return Err("focused receipt verify bytes changed during evaluation".to_string());
    }
    validate_issued_receipt_evidence(root, &manifest, &receipt_value, verify)?;
    manifest.focused_receipt_evaluation = Some(FocusedReceiptEvaluation::Accepted {
        receipt_sha256: sha256_bytes(receipt),
        verify_sha256: sha256_bytes(verify),
    });
    validate_manifest(&manifest)?;
    let mut bytes = serde_json::to_vec_pretty(&manifest).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    commit_manifest_locked(&path, attempt_id, &base, &bytes, |current| {
        if current.after.as_ref() != Some(expected)
            || !current.terminal_artifacts.is_empty()
            || current.focused_receipt_evaluation != Some(FocusedReceiptEvaluation::Started)
        {
            return Err("focused receipt evaluation custody changed before acceptance".to_string());
        }
        Ok(())
    })?;
    custody.committed_manifest = bytes;
    Ok(())
}

/// Restore only the exact evaluation snapshot this invocation committed.
pub(crate) fn restore_owned_focused_evaluation_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
    expected: &RepairAttemptAfter,
    custody: FocusedEvaluationCustody,
) -> Result<(), String> {
    let (_, path, base, mut manifest) = open_attempt_with_bytes(root, store, attempt_id)?;
    if base != custody.committed_manifest
        || manifest.after.as_ref() != Some(expected)
        || !manifest.terminal_artifacts.is_empty()
    {
        return Err("focused receipt evaluation custody changed; refusing to restore".to_string());
    }
    manifest.state = RepairAttemptState::AwaitingEdit;
    manifest.after = None;
    manifest.focused_receipt_evaluation = None;
    validate_manifest(&manifest)?;
    let mut bytes = serde_json::to_vec_pretty(&manifest).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    commit_manifest_locked(&path, attempt_id, &base, &bytes, |current| {
        if current.after.as_ref() != Some(expected) || !current.terminal_artifacts.is_empty() {
            return Err(
                "focused receipt evaluation custody changed; refusing to restore".to_string(),
            );
        }
        Ok(())
    })
}

/// Roll back only the focused finish owned by this caller, before any other
/// process has committed terminal evidence for it.
pub(crate) fn restore_focused_finish_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
    expected: &RepairAttemptAfter,
) -> Result<(), String> {
    if expected.focused_result.is_none() {
        return Err("focused finish custody is missing".to_string());
    }
    let (_store, manifest_path, base_bytes, mut manifest) =
        open_attempt_with_bytes(root, store, attempt_id)?;
    let check = |current: &RepairAttemptManifest| {
        if current.after.as_ref() != Some(expected)
            || !current.terminal_artifacts.is_empty()
            || current.focused_receipt_evaluation.is_some()
        {
            return Err("focused finish custody changed or terminal evidence is already retained; refusing to restore".to_string());
        }
        Ok(())
    };
    check(&manifest)?;
    manifest.state = RepairAttemptState::AwaitingEdit;
    manifest.after = None;
    manifest.focused_receipt_evaluation = None;
    validate_manifest(&manifest)?;
    let mut bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| format!("serialize restored repair attempt failed: {error}"))?;
    bytes.push(b'\n');
    commit_manifest_locked(&manifest_path, attempt_id, &base_bytes, &bytes, check)
}

/// Revert a focused finish and terminal retention only while the exact
/// manifest committed by this invocation still stands. A retainer that found
/// an existing result receives no custody and cannot roll it back.
pub(crate) fn restore_owned_focused_retention_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
    expected: &RepairAttemptAfter,
    custody: TerminalRetentionCustody,
) -> Result<(), String> {
    if custody.attempt_id != *attempt_id || expected.focused_result.is_none() {
        return Err("focused terminal retention custody does not match the attempt".to_string());
    }
    let (_store, manifest_path, base_bytes, mut manifest) =
        open_attempt_with_bytes(root, store, attempt_id)?;
    if base_bytes != custody.committed_manifest
        || manifest.after.as_ref() != Some(expected)
        || manifest.terminal_artifacts.is_empty()
    {
        return Err("focused terminal retention custody changed; refusing to restore".to_string());
    }
    manifest.state = RepairAttemptState::AwaitingEdit;
    manifest.after = None;
    manifest.focused_receipt_evaluation = None;
    manifest.terminal_artifacts.clear();
    validate_manifest(&manifest)?;
    let mut bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| format!("serialize restored repair attempt failed: {error}"))?;
    bytes.push(b'\n');
    commit_manifest_locked(&manifest_path, attempt_id, &base_bytes, &bytes, |current| {
        if current.after.as_ref() != Some(expected) || current.terminal_artifacts.is_empty() {
            return Err(
                "focused terminal retention custody changed; refusing to restore".to_string(),
            );
        }
        Ok(())
    })
}

/// Records the after-phase verdict. `movement` states whether commits made
/// on top of the prepared head belong to the attempt: the ordinary repair
/// transaction admits them (the cage evaluates every committed path), while
/// a trust-bound attempt, whose selection pins the head, requires the exact
/// prepared head. Any other head movement records `stale`.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "default-store wrappers are the test and remaining-default caller surface; CLI explicit-store uses the _from authority"
    )
)]
pub(crate) fn finish_repair_attempt(
    root: &Path,
    attempt_id: &RepairAttemptId,
    packet_path: &Path,
    movement: HeadMovement,
) -> Result<RepairAttemptAfter, String> {
    finish_repair_attempt_from(root, None, attempt_id, packet_path, movement)
}

/// After-phase currentness for an evaluation window bracketed by
/// `before` (#5930): the window is current only when HEAD did not move
/// during evaluation (identity comparison, so an A-B-A swap still shows)
/// and the bracketing head is admitted against the manifest head. It
/// returns the verdict with the head to record. `finish_repair_attempt_from`
/// is the only caller; the signature keeps the decision testable without
/// injecting movement mid-evaluation.
fn after_phase_window_is_current(
    root: &Path,
    before: &crate::agent::artifact::HeadIdentity,
    manifest_head: &str,
    movement: HeadMovement,
) -> Result<(bool, String), String> {
    let current_head = before.head.clone();
    let current = *before == crate::agent::artifact::current_git_head_identity(root)?
        && (current_head == manifest_head
            || (movement == HeadMovement::AdmitDescendantCommits
                && crate::agent::artifact::git_merge_base_is_ancestor(
                    root,
                    manifest_head,
                    &current_head,
                )?));
    Ok((current, current_head))
}

pub(crate) fn finish_repair_attempt_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
    packet_path: &Path,
    movement: HeadMovement,
) -> Result<RepairAttemptAfter, String> {
    finish_repair_attempt_with_workflow_backups_from(
        root,
        store,
        attempt_id,
        packet_path,
        movement,
        &[],
        None,
    )
}

/// Identity of the source bytes used to validate a caller's focused result.
/// The cage capture, not a later filesystem read, must confirm this identity.
pub(crate) struct FocusedResultIdentity {
    pub(crate) head: String,
    pub(crate) file: String,
    pub(crate) worktree_digest: String,
    pub(crate) record: String,
}

pub(crate) fn finish_repair_attempt_with_workflow_backups_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
    packet_path: &Path,
    movement: HeadMovement,
    backups: &[(PathBuf, String, bool)],
    focused: Option<&FocusedResultIdentity>,
) -> Result<RepairAttemptAfter, String> {
    let root_argument = root;
    let (store, manifest_path, base_bytes, mut manifest) =
        open_attempt_with_bytes(root, store, attempt_id)?;
    let root = store.canonical_root().to_path_buf();
    if manifest.state != RepairAttemptState::AwaitingEdit {
        return Err(after_phase_not_awaiting_error(
            &bound_root(&root_argument.to_string_lossy()),
            &manifest,
        ));
    }
    let packet_artifact = find_manifest_artifact(&manifest, "agent_packet")?;
    let retained_packet_path = root.join(&packet_artifact.path);
    let supplied_packet_path = packet_path
        .canonicalize()
        .map_err(|error| format!("canonicalize repair packet failed: {error}"))?;
    let retained_packet_path = retained_packet_path
        .canonicalize()
        .map_err(|error| format!("canonicalize retained repair packet failed: {error}"))?;
    if supplied_packet_path != retained_packet_path {
        return Err(format!(
            "repair attempt {} must finish with its retained agent_packet artifact",
            attempt_id.as_str()
        ));
    }
    let packet =
        crate::bounded_input::read_regular_bytes(&retained_packet_path).map_err(|error| {
            format!(
                "read repair packet {} failed: {error}",
                crate::output::path::human_path(&retained_packet_path)
            )
        })?;
    let packet_sha256 = sha256_bytes(&packet);
    if u64::try_from(packet.len()).map_err(|error| error.to_string())? != packet_artifact.bytes
        || packet_sha256 != packet_artifact.sha256
    {
        return Err("repair attempt packet binding failed".to_string());
    }
    let baseline_artifact = find_manifest_artifact(&manifest, "edit_cage_baseline")?;
    let baseline_path = root.join(&baseline_artifact.path);
    let baseline_bytes = crate::bounded_input::read_regular_bytes(&baseline_path)
        .map_err(|error| format!("read {} failed: {error}", baseline_path.display()))?;
    if u64::try_from(baseline_bytes.len()).map_err(|error| error.to_string())?
        != baseline_artifact.bytes
        || sha256_bytes(&baseline_bytes) != baseline_artifact.sha256
    {
        return Err("repair attempt edit-cage baseline binding failed".to_string());
    }
    let baseline: AttemptBaseline = serde_json::from_slice(&baseline_bytes)
        .map_err(|error| format!("decode edit-cage baseline failed: {error}; the staged baseline is damaged, so start a new attempt with `ripr agent repair`"))?;
    if baseline.root() != root {
        return Err("edit-cage baseline root does not match selected repository; run from the repository the attempt was started in, or select that repository as the root".to_string());
    }
    // Head identity (not just HEAD) brackets the evaluation: an A-B-A
    // swap inside the window is undetectable by commit comparison alone,
    // so the reflog fingerprint makes `current` robust to it (#5930).
    let before = crate::agent::artifact::current_git_head_identity(&root)?;
    let (mut delta, _, captured_digest, line_ending_only_paths) =
        crate::edit_cage::evaluate_repository_edit_cage_with_captured_digest(
            &baseline,
            movement,
            focused.map(|result| result.file.as_str()),
        )?;
    crate::edit_cage::omit_attempt_manifest_identity(
        &mut delta,
        &baseline,
        &manifest_relative_path(&manifest),
    )?;
    crate::edit_cage::omit_owned_workflow_backups(&mut delta, &baseline, backups)?;
    // The derived module-tree scan bundle is rewritten by every check; it is
    // not attempt evidence, so the finish does not bind its bytes (#15060).
    crate::edit_cage::omit_derived_cache_bundle(&mut delta, &baseline);
    let mut verdict = crate::edit_cage::evaluate_edit_cage(baseline.policy(), &delta);
    let (current, current_head) =
        after_phase_window_is_current(&root, &before, &manifest.repository_head, movement)?;
    if current
        && verdict.status == crate::edit_cage::EditCageVerdictStatus::Compliant
        && let Some(focused) = focused
        && (current_head != focused.head
            || captured_digest.as_deref() != Some(focused.worktree_digest.as_str()))
    {
        return Err(format!(
            "repair attempt {} {REPAIR_ATTEMPT_FOCUSED_IDENTITY_TAIL}",
            attempt_id.as_str()
        ));
    }
    // #13203 slice C at the finish authority: the after-phase gate skips a
    // proposal whose file is absent, leaving it to the cage. If the file
    // appears after that check, the cage evaluated here can be compliant
    // with no focused run, so refuse from this same evaluated state.
    // The same holds for a result whose file the gate did not see: the
    // gate's passing-run check is skipped with it, so the finish re-applies
    // that check to the record it would retain (#15033).
    if verdict.status == crate::edit_cage::EditCageVerdictStatus::Compliant
        && let Some(proposal) = &baseline.policy().new_test_proposal
    {
        let Some(focused) = focused else {
            return Err(format!(
                "repair attempt {} {REPAIR_ATTEMPT_PROPOSAL_FOCUSED_REQUIRED_TAIL}",
                attempt_id.as_str()
            ));
        };
        let inline_baseline = if proposal.kind
            == crate::analysis::new_test_target::NewTestKind::InlineUnit
        {
            let source = baseline.inline_test_region_source().ok_or_else(|| {
                    format!(
                        "attempt `{}` follows an inline proposal but retains no baseline text of `{}`; start a new attempt",
                        attempt_id.as_str(),
                        proposal.file
                    )
                })?;
            Some(crate::app::focused_run::baseline_test_names(
                &proposal.file,
                source,
            )?)
        } else {
            None
        };
        crate::app::focused_run::require_passing_recorded_run(
            &focused.record,
            attempt_id.as_str(),
            inline_baseline.as_ref(),
        )
        .map_err(|error| {
            format!(
                "repair attempt {} {REPAIR_ATTEMPT_PROPOSAL_RUN_REFUSED_PREFIX}{error}",
                attempt_id.as_str()
            )
        })?;
    }
    if !current {
        verdict.status = crate::edit_cage::EditCageVerdictStatus::Incomparable;
    }
    let delta_bytes = serde_json::to_vec(&delta)
        .map_err(|error| format!("serialize repair delta failed: {error}; rerun, and report a repeat as a ripr bug with this message"))?;
    let receipt_projection_predecessor =
        receipt_projection_predecessor(&root, &manifest, &baseline, &delta);
    let pending_focused =
        if current && verdict.status == crate::edit_cage::EditCageVerdictStatus::Compliant {
            focused
                .map(|focused| -> Result<_, String> {
                    Ok(PendingFocusedResult {
                        record: focused.record.clone(),
                        receipt_protocol: Some("durable-v1".to_string()),
                        custody: format!(
                            "{}-{}-{}",
                            current_unix_ms()?,
                            std::process::id(),
                            ATTEMPT_NONCE.fetch_add(1, Ordering::Relaxed)
                        ),
                    })
                })
                .transpose()?
        } else {
            None
        };
    let after = RepairAttemptAfter {
        attempt_id: manifest.repair_attempt_id.clone(),
        repository_head: current_head,
        delta_sha256: sha256_bytes(&delta_bytes),
        delta_binding: Some("path-state-v1".to_string()),
        receipt_projection_predecessor,
        packet_sha256,
        focused_result: pending_focused,
        current,
        verdict,
        line_ending_only_paths,
    };
    manifest.after = Some(after.clone());
    // This after phase reached the durable finish, so an earlier refusal no
    // longer describes the attempt's last after phase.
    manifest.last_after_refusal = None;
    manifest.state = repair_attempt_state_for_finish(&after);
    let mut bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| format!("serialize completed repair attempt failed: {error}"))?;
    bytes.push(b'\n');
    let root_display = bound_root(&root_argument.to_string_lossy());
    commit_manifest_locked(&manifest_path, attempt_id, &base_bytes, &bytes, |current| {
        if current.state != RepairAttemptState::AwaitingEdit {
            return Err(after_phase_not_awaiting_error(&root_display, current));
        }
        Ok(())
    })?;
    Ok(after)
}

/// Records why the most recent after phase of an attempt refused. The attempt
/// authority owns the write: the manifest is re-validated (before commitment
/// and artifact digests) before and after the field changes, and only
/// `last_after_refusal` moves, so the refusal can never alter the attempt's
/// state, its after verdict, or its receipt binding. A later after phase that
/// reaches `finish_repair_attempt` clears it.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "default-store wrappers are the test and remaining-default caller surface; CLI explicit-store uses the _from authority"
    )
)]
pub(crate) fn record_repair_attempt_after_refusal(
    root: &Path,
    attempt_id: &RepairAttemptId,
    reason: &str,
) -> Result<(), String> {
    record_repair_attempt_after_refusal_from(root, None, attempt_id, reason)
}

pub(crate) fn record_repair_attempt_after_refusal_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
    reason: &str,
) -> Result<(), String> {
    let (store, manifest_path, base_bytes, mut manifest) =
        open_attempt_with_bytes(root, store, attempt_id)?;
    let root = store.canonical_root().to_path_buf();
    let reason = bounded_refusal_reason(reason);
    if reason.is_empty() {
        return Err("an after-phase refusal needs a non-empty reason".to_string());
    }
    let refusal = RepairAttemptAfterRefusal {
        reason,
        repository_head: crate::agent::artifact::current_git_head(&root).ok(),
        recorded_unix_ms: current_unix_ms()?,
    };
    push_after_refusal(&mut manifest, refusal);
    validate_manifest(&manifest)?;
    let mut bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| format!("serialize repair attempt refusal failed: {error}"))?;
    bytes.push(b'\n');
    // A refusal moves no state, but it must not land beside a committed
    // after verdict: the check runs under the commit lock against the
    // current manifest, so it refuses both an attempt that finished before
    // this write opened and one that finished while it ran. The byte
    // comparison alone cannot see the first case (base already carries the
    // verdict), and that terminal verdict supersedes the refusal observation.
    commit_manifest_locked(&manifest_path, attempt_id, &base_bytes, &bytes, |current| {
        if current.after.is_some() {
            return Err(format!(
                "repair attempt {} {AFTER_VERDICT_RESUMABLE_REFUSAL_TAIL}; a refusal is recorded only while the attempt is resumable",
                attempt_id.as_str()
            ));
        }
        Ok(())
    })?;
    read_repair_attempt_manifest_at(&store, &manifest_path).map(|_| ())
}

/// Refusal tail the resumable authority raises once an attempt carries a
/// committed after verdict. The after-phase refusal recorder matches it to
/// route the narration to the terminal authority instead of dropping it
/// (#7378): a terminal cage or incomparable failure commits the verdict
/// before the refusal records, so this tail is the expected shape there,
/// not a second failure.
pub(crate) const AFTER_VERDICT_RESUMABLE_REFUSAL_TAIL: &str = "already has an after verdict";

/// Records why the receipt of an already finished attempt refused, beside the
/// committed after verdict (#5262). The after phase's trusted-surface refusal
/// fires only after `finish_repair_attempt` has committed the verdict, so the
/// resumable authority above refuses the write by design; the narration the
/// after phase printed must still reach `agent status`, which reads this
/// record for a finished attempt whose receipt is missing. The caller asserts
/// the refusal was observed after this attempt's durable finish, and the
/// locked commit keeps that assertion honest: the write is refused when the
/// attempt carries no after verdict (that observation belongs to the
/// resumable authority) and when the after verdict moved between the read and
/// the locked commit (a concurrent finish would supersede the observation
/// this refusal describes). Only `last_after_refusal` moves; state, verdict,
/// and bindings are re-validated and byte-preserved.
pub(crate) fn record_repair_attempt_terminal_receipt_refusal_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
    reason: &str,
) -> Result<(), String> {
    record_terminal_after_refusal_beside_verdict(root, store, attempt_id, reason)
}

/// Records why the after phase of an already finished attempt refused, beside
/// the committed after verdict (#7378). A terminal failure — the edit cage
/// refusing the delta, or an incomparable finish — commits the after verdict
/// before the refusal narration records, so the resumable authority refuses
/// the write with [`AFTER_VERDICT_RESUMABLE_REFUSAL_TAIL`] by design; without
/// this sibling record the refusal reason (the refused paths, the rule, the
/// recovery) lived only in the original run's stderr and `agent status`
/// could not say why the attempt ended, even though its own rerun refusal
/// message promises that it does. The guard contract is the receipt
/// authority's: the write is refused when the attempt carries no after
/// verdict and when the verdict moved between the read and the locked
/// commit. Only `last_after_refusal` moves; state, verdict, and bindings
/// are re-validated and byte-preserved.
pub(crate) fn record_repair_attempt_terminal_after_refusal_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
    reason: &str,
) -> Result<(), String> {
    record_terminal_after_refusal_beside_verdict(root, store, attempt_id, reason)
}

/// Shared locked write behind both terminal authorities: record
/// `last_after_refusal` beside an existing, unchanged after verdict. The
/// caller asserts the refusal was observed after this attempt's durable
/// finish, and the locked commit keeps that assertion honest: the write is
/// refused when the attempt carries no after verdict (that observation
/// belongs to the resumable authority) and when the after verdict moved
/// between the read and the locked commit (a concurrent finish would
/// supersede the observation this refusal describes). Only
/// `last_after_refusal` moves; state, verdict, and bindings are re-validated
/// and byte-preserved.
fn record_terminal_after_refusal_beside_verdict(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
    reason: &str,
) -> Result<(), String> {
    let (store, manifest_path, base_bytes, base_manifest) =
        open_attempt_with_bytes(root, store, attempt_id)?;
    let root = store.canonical_root().to_path_buf();
    let after = base_manifest.after.clone().ok_or_else(|| {
        format!(
            "repair attempt {} has no after verdict; record the refusal with the resumable authority instead",
            attempt_id.as_str()
        )
    })?;
    let reason = bounded_refusal_reason(reason);
    if reason.is_empty() {
        return Err("an after-phase refusal needs a non-empty reason".to_string());
    }
    let mut manifest = base_manifest;
    let refusal = RepairAttemptAfterRefusal {
        reason,
        repository_head: crate::agent::artifact::current_git_head(&root).ok(),
        recorded_unix_ms: current_unix_ms()?,
    };
    push_after_refusal(&mut manifest, refusal);
    validate_manifest(&manifest)?;
    let mut bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| format!("serialize repair attempt refusal failed: {error}"))?;
    bytes.push(b'\n');
    commit_manifest_locked(&manifest_path, attempt_id, &base_bytes, &bytes, |current| {
        if current.after.as_ref() != Some(&after) {
            return Err(format!(
                "repair attempt {} moved while its terminal after-phase refusal was recorded",
                attempt_id.as_str()
            ));
        }
        Ok(())
    })?;
    read_repair_attempt_manifest_at(&store, &manifest_path).map(|_| ())
}

/// Upper bound on a recorded after-phase refusal message.
const REPAIR_ATTEMPT_REFUSAL_MAX_BYTES: usize = 4096;

fn bounded_refusal_reason(reason: &str) -> String {
    let reason = reason.trim();
    if reason.len() <= REPAIR_ATTEMPT_REFUSAL_MAX_BYTES {
        return reason.to_string();
    }
    let mut end = REPAIR_ATTEMPT_REFUSAL_MAX_BYTES;
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    format!("{} [truncated]", &reason[..end])
}

/// Where the repository HEAD stands relative to an attempt's prepared head.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum AttemptHeadLineage {
    /// HEAD is the prepared head.
    Prepared,
    /// HEAD moved only forward, by commits on top of the prepared head.
    Descendant { current_head: String },
    /// HEAD moved to a commit that does not descend from the prepared head
    /// (an amend, rebase, reset, or checkout).
    Diverged { current_head: String },
}

pub(crate) fn attempt_head_lineage(
    root: &Path,
    prepared_head: &str,
) -> Result<AttemptHeadLineage, String> {
    let current_head = crate::agent::artifact::current_git_head(root)?;
    if current_head == prepared_head {
        return Ok(AttemptHeadLineage::Prepared);
    }
    if crate::agent::artifact::git_merge_base_is_ancestor(root, prepared_head, &current_head)? {
        Ok(AttemptHeadLineage::Descendant { current_head })
    } else {
        Ok(AttemptHeadLineage::Diverged { current_head })
    }
}

/// How an after phase would treat the current repository HEAD for one
/// attempt. The after phase and `ripr agent status` both read it, so status
/// resumes exactly the attempts whose after phase would evaluate the current
/// HEAD, and reports the same refusal and recovery for the rest.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum AfterPhaseHeadAdmission {
    /// The after phase evaluates the current HEAD as the attempt's with
    /// `movement`: the prepared head, or, for an ordinary attempt, a commit
    /// that descends from it (a committed focused test).
    Current { movement: HeadMovement },
    /// A trust-bound attempt whose HEAD is no longer its prepared head: the
    /// after phase still runs, but the finish records the attempt `stale`.
    FinishesStale { current_head: String },
    /// An ordinary attempt whose HEAD does not descend from its prepared head
    /// (an amend, rebase, reset, or checkout): the after phase refuses before
    /// finishing, so the attempt keeps awaiting the edit and restoring the
    /// prepared head makes it usable again.
    RefusedDiverged { current_head: String },
}

/// The head movement an attempt's after phase applies. A trust-bound attempt
/// (one that retains a Python repair-trust binding) pins its selection to the
/// exact prepared head; an ordinary attempt admits commits made on top of it.
pub(crate) fn after_phase_head_movement(manifest: &RepairAttemptManifest) -> HeadMovement {
    if find_manifest_artifact_by_role(
        manifest,
        crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE,
    )
    .is_some()
    {
        HeadMovement::RequireBaselineHead
    } else {
        HeadMovement::AdmitDescendantCommits
    }
}

/// The after phase's head rule for one attempt at the current HEAD. The
/// lineage is asked of Git only for an ordinary attempt: a trust-bound
/// attempt compares the exact head.
pub(crate) fn after_phase_head_admission(
    root: &Path,
    manifest: &RepairAttemptManifest,
) -> Result<AfterPhaseHeadAdmission, String> {
    let movement = after_phase_head_movement(manifest);
    if movement == HeadMovement::RequireBaselineHead {
        let current_head = crate::agent::artifact::current_git_head(root)?;
        return Ok(if current_head == manifest.repository_head {
            AfterPhaseHeadAdmission::Current { movement }
        } else {
            AfterPhaseHeadAdmission::FinishesStale { current_head }
        });
    }
    Ok(
        match attempt_head_lineage(root, &manifest.repository_head)? {
            AttemptHeadLineage::Prepared | AttemptHeadLineage::Descendant { .. } => {
                AfterPhaseHeadAdmission::Current { movement }
            }
            AttemptHeadLineage::Diverged { current_head } => {
                AfterPhaseHeadAdmission::RefusedDiverged { current_head }
            }
        },
    )
}

/// Read-time HEAD applicability, separate from the admission recorded at finish.
/// CLI and MCP use this same reading: an awaiting ordinary attempt admits a
/// descendant, while terminal evidence applies only at its exact after HEAD.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RepairAttemptHeadReading {
    pub(crate) evidence_head: String,
    pub(crate) head_current: Option<bool>,
    pub(crate) after_admission: Option<AfterPhaseHeadAdmission>,
}

impl RepairAttemptHeadReading {
    pub(crate) fn currentness(&self) -> &'static str {
        match self.head_current {
            Some(true) => "current",
            Some(false) => "historical",
            None => "unknown",
        }
    }
}

pub(crate) fn repair_attempt_head_reading(
    root: &Path,
    manifest: &RepairAttemptManifest,
    current_head: Option<&str>,
) -> RepairAttemptHeadReading {
    let evidence_head = manifest.after.as_ref().map_or_else(
        || manifest.repository_head.clone(),
        |after| after.repository_head.clone(),
    );
    let after_admission =
        if manifest.state == RepairAttemptState::AwaitingEdit && current_head.is_some() {
            after_phase_head_admission(root, manifest).ok()
        } else {
            None
        };
    let head_current = if manifest.state == RepairAttemptState::AwaitingEdit {
        after_admission
            .as_ref()
            .map(|admission| matches!(admission, AfterPhaseHeadAdmission::Current { .. }))
    } else {
        current_head.map(|head| head == evidence_head)
    };
    // #9501: HEAD alone cannot call a finished attempt current. `agent receipt`
    // recomputes the delta from the worktree and refuses drift (an uncommitted
    // edit after the verdict), so the reading applies the same binding where a
    // receipt could otherwise be issued; unreadable evidence is `unknown`.
    let head_current = match (head_current, manifest.after.as_ref()) {
        (Some(true), Some(after))
            if manifest.state == RepairAttemptState::ReadyToFinish && after.current =>
        {
            match recompute_after_verdict_binding(root, manifest, after) {
                Ok((_, true)) => Some(true),
                Ok((_, false)) => Some(false),
                Err(_) => None,
            }
        }
        (reading, _) => reading,
    };
    RepairAttemptHeadReading {
        evidence_head,
        head_current,
        after_admission,
    }
}

/// [`after_phase_head_admission`] for an attempt selected by identity.
pub(crate) fn after_phase_head_admission_by_id_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
) -> Result<AfterPhaseHeadAdmission, String> {
    let manifest = load_repair_attempt_manifest_from(root, store, attempt_id)?;
    after_phase_head_admission(root, &manifest)
}

/// Recovery for an ordinary attempt whose HEAD no longer descends from its
/// prepared head. The after phase prints it when it refuses, and `ripr agent
/// status` repeats it for the same state, so both name the same cause and the
/// same two routes: restore the prepared head, or prepare a new attempt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DivergedHeadRecovery {
    /// Which HEAD moved where, and which history changes are accepted.
    pub(crate) cause: String,
    /// Restore the prepared head, then rerun the attempt's after phase.
    pub(crate) reset: String,
    /// Prepare a new attempt at the current HEAD instead.
    pub(crate) restart: String,
}

impl DivergedHeadRecovery {
    /// The after phase's narration, in order.
    pub(crate) fn lines(&self) -> Vec<String> {
        vec![
            self.cause.clone(),
            "the attempt was not finished and is still waiting for your test.".to_string(),
            self.reset.clone(),
            self.restart.clone(),
        ]
    }
}

#[cfg(test)]
pub(crate) fn diverged_head_recovery(
    root_display: &str,
    attempt_id: &str,
    seam_id: &str,
    prepared_head: &str,
    current_head: &str,
    store_flag: &str,
) -> DivergedHeadRecovery {
    diverged_head_recovery_for_subject(
        root_display,
        attempt_id,
        seam_id,
        prepared_head,
        current_head,
        store_flag,
        None,
    )
}

/// [`diverged_head_recovery`] for an attempt that may be gap-bound (#9103):
/// `gap_base` is the recorded diff base of a gap-bound attempt, whose restart
/// names `--gap-id`/`--base` instead of `--seam-id`.
pub(crate) fn diverged_head_recovery_for_subject(
    root_display: &str,
    attempt_id: &str,
    seam_id: &str,
    prepared_head: &str,
    current_head: &str,
    store_flag: &str,
    gap_base: Option<&str>,
) -> DivergedHeadRecovery {
    let root_arg = shell_arg(root_display);
    let attempt_arg = shell_arg(attempt_id);
    let start = crate::app::gap_bound_repair::repair_start_command(
        root_display,
        store_flag,
        seam_id,
        gap_base,
    );
    DivergedHeadRecovery {
        cause: format!(
            "HEAD {} does not descend from {}, the head attempt `{attempt_id}` was prepared at (for example after `git commit --amend`, a rebase, a reset, or a checkout); commits made on top of that head are accepted, other history changes are not.",
            short_head(current_head),
            short_head(prepared_head),
        ),
        // The gap-bound after phase takes the same `--attempt ... --phase
        // after` rerun as the seam branch (#9103 C2b); `start` above is the
        // gap-aware restart.
        reset: format!(
            "to recover when only your own test commit was rewritten: `git reset --soft {prepared_head}` restores the prepared head and keeps your edit staged; then rerun `ripr agent repair --root {root_arg}{store_flag} --attempt {attempt_arg} --phase after`."
        ),
        restart: format!(
            "otherwise, prepare a new attempt at the current HEAD: set your test edit aside, run `{start}` while the gap still exists, restore the edit, then run the new --attempt command it prints."
        ),
    }
}

fn short_head(head: &str) -> &str {
    head.get(..12).unwrap_or(head)
}

/// The refusal an after phase gives for an attempt that is no longer awaiting
/// its edit. It names the state in its documented spelling, says whether the
/// attempt already finished, where its receipt was written, and what to run
/// next, instead of a bare state name.
fn after_phase_not_awaiting_error(root_display: &str, manifest: &RepairAttemptManifest) -> String {
    let root_arg = shell_arg(root_display);
    let attempt_id = manifest.repair_attempt_id.as_str();
    let seam_id = &manifest.seam_id;
    let store_flag = quoted_store_flag_from_identity(manifest.store.as_ref());
    let status = format!("ripr agent status --root {root_arg}{store_flag}");
    let restart = crate::app::gap_bound_repair::repair_start_command(
        root_display,
        &store_flag,
        seam_id,
        manifest
            .gap_binding
            .as_ref()
            .map(|binding| binding.base.as_str()),
    );
    let after_head = manifest
        .after
        .as_ref()
        .map_or("an unrecorded HEAD", |after| {
            short_head(&after.repository_head)
        });
    let retained_receipt_directory = match manifest.store.as_ref() {
        Some(store) => format!("`{}/{}`", store.locator, attempt_id),
        None => format!("`{REPAIR_ATTEMPT_DIRECTORY}/{attempt_id}/`"),
    };
    match manifest.state {
        RepairAttemptState::ReadyToFinish => format!(
            "repair attempt {attempt_id} (seam `{seam_id}`) already finished: its after phase ran at HEAD {after_head} and the edit cage admitted the edit (state `ready_to_finish`), so there is no after phase left to run. Its retained receipt stays under {retained_receipt_directory}; `{receipt}` is only a compatibility projection of the latest finish — the workflow keeps one receipt file, and a later attempt's after phase replaces it, so verify the file's `repair_attempt.attempt_id` names this attempt before relying on it. Next: `{status}` reads the attempt's outcome; if the receipt leaves the gap open, start a new attempt with `{restart}`",
            receipt = crate::agent::loop_commands::WORKFLOW_AGENT_RECEIPT_ARTIFACT,
        ),
        RepairAttemptState::Stale
        | RepairAttemptState::Incomparable
        | RepairAttemptState::Failed => format!(
            "repair attempt {attempt_id} (seam `{seam_id}`) already ended `{state}` at its after phase (HEAD {after_head}); an ended attempt cannot run again or produce a receipt. Next: `{status}` says why it ended; while the gap is still open, start a new attempt with `{restart}`",
            state = repair_attempt_state_label(&manifest.state),
        ),
        RepairAttemptState::Prepared => format!(
            "repair attempt {attempt_id} (seam `{seam_id}`) was prepared but never published, so it has no after phase to run. Next: start a new attempt with `{restart}`"
        ),
        RepairAttemptState::AwaitingEdit => {
            format!("repair attempt {attempt_id} (seam `{seam_id}`) is awaiting its edit")
        }
    }
}

/// The documented (serialized) spelling of an attempt state.
pub(crate) fn repair_attempt_state_label(state: &RepairAttemptState) -> &'static str {
    match state {
        RepairAttemptState::Prepared => "prepared",
        RepairAttemptState::AwaitingEdit => "awaiting_edit",
        RepairAttemptState::ReadyToFinish => "ready_to_finish",
        RepairAttemptState::Stale => "stale",
        RepairAttemptState::Incomparable => "incomparable",
        RepairAttemptState::Failed => "failed",
    }
}

/// Repository paths that feed the repo-exposure analysis input identity and
/// changed since the attempt's before phase: Cargo manifests, Git-tracked
/// Cargo lockfiles, and the root `ripr.toml`. Read-only: it evaluates the
/// retained edit-cage baseline (committed changes included) without
/// finishing the attempt, so an after phase refused for incomparable
/// analysis inputs can name what moved.
pub(crate) fn analysis_input_changes_from(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
) -> Result<Vec<String>, String> {
    let (store, _, manifest) = open_attempt(root, store, attempt_id)?;
    let root = store.canonical_root().to_path_buf();
    let baseline_artifact = find_manifest_artifact(&manifest, "edit_cage_baseline")?;
    let baseline_bytes = crate::bounded_input::read_regular_bytes(root.join(&baseline_artifact.path))
        .map_err(|error| format!("read staged edit-cage baseline failed: {error}; restore the attempt's staged baseline file, or start a new attempt with `ripr agent repair`"))?;
    if sha256_bytes(&baseline_bytes) != baseline_artifact.sha256 {
        return Err("repair attempt edit-cage baseline binding failed".to_string());
    }
    let baseline: AttemptBaseline = serde_json::from_slice(&baseline_bytes)
        .map_err(|error| format!("decode edit-cage baseline failed: {error}; the staged baseline is damaged, so start a new attempt with `ripr agent repair`"))?;
    let (_, verdict) = evaluate_repository_edit_cage_with_head_movement(
        &baseline,
        HeadMovement::AdmitDescendantCommits,
    )?;
    Ok(verdict
        .changed_paths
        .into_iter()
        .filter(|path| is_analysis_input_path(path))
        .collect())
}

fn is_analysis_input_path(path: &str) -> bool {
    path == crate::config::CONFIG_FILE_NAME
        || matches!(
            path.rsplit('/').next(),
            Some("Cargo.toml" | CARGO_WORKSPACE_LOCKFILE)
        )
}

fn select_awaiting_repair_attempt_by_seam(
    store: &RepairAttemptStoreRef,
    root_display: &str,
    seam_id: &str,
) -> Result<(PathBuf, RepairAttemptManifest), String> {
    if seam_id.trim().is_empty() {
        return Err("repair after selection requires a non-empty seam ID; pass the gap's --seam-id, or select the attempt with --attempt ID".to_string());
    }
    let manifests_root = store.resolved_path();
    let mut matches = Vec::new();
    // A fresh workspace has no attempts directory at all: that is zero
    // matches, not an operational error (#4332), so the refusal still names
    // the start command.
    let mut entries: Vec<std::fs::DirEntry> = match std::fs::read_dir(manifests_root) {
        Ok(entries) => {
            // A failed directory entry is an operational error, not a silent
            // skip: a partial listing must never masquerade as a complete one
            // and misselect the sole awaiting attempt or advise a false
            // found-zero start (review finding on #4332).
            let mut collected = Vec::new();
            for entry in entries {
                collected.push(entry.map_err(|error| {
                    format!("read {} failed: {error}", manifests_root.display())
                })?);
            }
            collected
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(format!("read {} failed: {error}", manifests_root.display())),
    };
    // `read_dir` order is filesystem-defined. Visit attempts in directory-name
    // order so the same store always names the same ids in the same order,
    // and always reports the same unreadable manifest first.
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path().join(REPAIR_ATTEMPT_MANIFEST);
        if !path.is_file() {
            continue;
        }
        let manifest = read_repair_attempt_manifest_at(store, &path)?;
        if manifest.seam_id == seam_id && manifest.state == RepairAttemptState::AwaitingEdit {
            matches.push((path, manifest));
        }
    }
    if matches.len() != 1 {
        // #4332: found zero has no id to pass — the working action is the
        // start command; found many names the ids so the agent can pick one
        // with `--attempt` without rerunning to discover them.
        let restart = format!(
            "ripr agent repair --root {} --seam-id {} --phase before",
            shell_arg(root_display),
            shell_arg(seam_id)
        );
        let ids = matches
            .iter()
            .map(|(_, manifest)| manifest.repair_attempt_id.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let detail = if matches.is_empty() {
            format!("no repair is in progress for this gap; start one with `{restart}`")
        } else {
            format!(
                "found {}: {ids}; pass --attempt <id> to select the prepared work exactly",
                matches.len()
            )
        };
        return Err(format!(
            "expected exactly one repair in progress for gap `{seam_id}`: {detail}"
        ));
    }
    matches.pop().ok_or_else(|| "missing attempt".to_string())
}

/// A missing manifest names what to check. The CLI selection boundary
/// (`repair_attempt_input_error`) appends the read-only status command bound to
/// the same `--root` and `--store`; naming an unscoped command here would
/// suppress that follow-up and list a different store (#16345 review).
fn missing_manifest_refusal(attempt_id: &RepairAttemptId, path: &Path) -> String {
    format!(
        "repair attempt manifest not found for {} at {}; check the --attempt ID and --store",
        attempt_id.as_str(),
        crate::output::path::human_path(path)
    )
}

/// First-commit advice only when Git establishes an unborn HEAD; a committed
/// checkout whose HEAD ripr cannot use (for example a SHA-256 object ID) keeps
/// the underlying diagnosis without being told to commit again (#16345 review).
/// The unborn case is already diagnosed, so it states that in plain words and
/// leaves out the failed `git rev-parse` invocation and Git's own `fatal:`
/// text, which name nothing the user can act on.
fn concrete_head_refusal(root: &Path, error: &str) -> String {
    match crate::analysis::probe_head_ref_state(root, None) {
        crate::analysis::HeadRefState::Unborn => "a repair attempt needs a committed base, and this repository has no commits yet; commit once, then rerun".to_string(),
        _ => format!(
            "repair attempt requires a concrete repository HEAD: {error}; fix the Git problem it names, then rerun"
        ),
    }
}

fn load_repair_attempt_by_id(
    store: &RepairAttemptStoreRef,
    attempt_id: &RepairAttemptId,
) -> Result<(PathBuf, RepairAttemptManifest), String> {
    let path = store
        .attempt_directory(attempt_id)
        .join(REPAIR_ATTEMPT_MANIFEST);
    if !path.is_file() {
        return Err(missing_manifest_refusal(attempt_id, &path));
    }
    let manifest = read_repair_attempt_manifest_at(store, &path)?;
    if manifest.repair_attempt_id != *attempt_id {
        return Err("repair attempt manifest identity does not match its selector".to_string());
    }
    Ok((path, manifest))
}

/// Loads the manifest and the exact raw bytes it was decoded from in one
/// read. Writers that commit through `commit_manifest_locked` must take
/// their base from this snapshot: a second read after the parse could
/// already contain a concurrent commit, and the commit check would then
/// accept bytes derived from the stale parse (#5406 review).
fn load_repair_attempt_snapshot_by_id(
    store: &RepairAttemptStoreRef,
    attempt_id: &RepairAttemptId,
) -> Result<(PathBuf, Vec<u8>, RepairAttemptManifest), String> {
    let path = store
        .attempt_directory(attempt_id)
        .join(REPAIR_ATTEMPT_MANIFEST);
    if !path.is_file() {
        return Err(missing_manifest_refusal(attempt_id, &path));
    }
    let raw = crate::bounded_input::read_regular_bytes(&path)
        .map_err(|error| format!("read {} failed: {error}", path.display()))?;
    let manifest = decode_and_validate_repair_attempt_manifest(store, &path, &raw)?;
    if manifest.repair_attempt_id != *attempt_id {
        return Err("repair attempt manifest identity does not match its selector".to_string());
    }
    Ok((path, raw, manifest))
}

fn read_repair_attempt_manifest_at(
    store: &RepairAttemptStoreRef,
    path: &Path,
) -> Result<RepairAttemptManifest, String> {
    let raw = crate::bounded_input::read_regular_input(path)
        .map_err(|error| format!("read {} failed: {error}", path.display()))?;
    decode_and_validate_repair_attempt_manifest(store, path, raw.as_bytes())
}

fn decode_and_validate_repair_attempt_manifest(
    store: &RepairAttemptStoreRef,
    path: &Path,
    raw: &[u8],
) -> Result<RepairAttemptManifest, String> {
    let manifest: RepairAttemptManifest = serde_json::from_slice(raw)
        .map_err(|error| format!("decode {} failed: {error}", path.display()))?;
    validate_manifest_at(store, path, &manifest)?;
    Ok(manifest)
}

fn find_manifest_artifact<'a>(
    manifest: &'a RepairAttemptManifest,
    role: &str,
) -> Result<&'a RepairAttemptArtifact, String> {
    manifest
        .artifacts
        .iter()
        .find(|artifact| artifact.role == role)
        .ok_or_else(|| format!("repair attempt is missing {role} artifact"))
}

fn replace_manifest_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    replace_file_atomically(path, bytes)
}

/// Name of the attempt-directory file whose OS advisory lock serializes
/// after-phase manifest commits (#5287). The file carries no data; its lock
/// is the mutual exclusion. The OS releases the lock on process exit or
/// crash, so a dead holder never wedges the attempt.
const REPAIR_ATTEMPT_COMMIT_LOCK: &str = "after.lock";

/// Win32 `ERROR_LOCK_VIOLATION`, returned by `LockFileEx` with
/// `LOCKFILE_FAIL_IMMEDIATE` when another handle holds the range. fs2
/// surfaces it unmapped, so contention detection matches it alongside
/// `ErrorKind::WouldBlock` (the Unix `EWOULDBLOCK` path).
const WINDOWS_ERROR_LOCK_VIOLATION: i32 = 33;

/// Fixed tail of the commit-contention refusal: another after phase holds
/// the attempt lock, so this phase must retry after it completes.
pub(crate) const REPAIR_ATTEMPT_CONTENTION_TAIL: &str =
    "is being finished by another process; retry after it completes";

/// Fixed tail of the changed-underfoot refusal: a concurrent writer
/// committed between this phase's snapshot and its commit.
pub(crate) const REPAIR_ATTEMPT_CHANGED_UNDERFOOT_TAIL: &str =
    "changed while the after phase ran; retry the after phase";

/// The result was checked against another HEAD or test-file snapshot than the
/// one the cage captured. No after verdict has been committed.
pub(crate) const REPAIR_ATTEMPT_FOCUSED_IDENTITY_TAIL: &str = "focused test result no longer matches the captured HEAD or test file; rerun the focused test and retry the after phase with --test-result FILE";

/// The finish authority's own refusal for an attempt that follows a new-test
/// proposal but reached the finish without a focused result (#13203 slice C).
/// No after verdict has been committed.
pub(crate) const REPAIR_ATTEMPT_PROPOSAL_FOCUSED_REQUIRED_TAIL: &str = "follows a new-test proposal, so it cannot finish without a focused test result; rerun the after phase with `--test-result FILE`";

/// The finish authority's refusal of a proposal attempt's focused result that
/// is not a counted passing run of a new test (#15033). The checked reason
/// follows this prefix. No after verdict has been committed.
pub(crate) const REPAIR_ATTEMPT_PROPOSAL_RUN_REFUSED_PREFIX: &str =
    "cannot finish its new-test proposal: ";

pub(crate) fn repair_attempt_proposal_focused_required_is_refusal(error: &str) -> bool {
    let Some((id, tail)) = error
        .strip_prefix("repair attempt ")
        .and_then(|sentence| sentence.split_once(' '))
    else {
        return false;
    };
    RepairAttemptId::parse(id).is_ok()
        && (tail == REPAIR_ATTEMPT_PROPOSAL_FOCUSED_REQUIRED_TAIL
            || tail
                .strip_prefix(REPAIR_ATTEMPT_PROPOSAL_RUN_REFUSED_PREFIX)
                .is_some_and(|reason| !reason.is_empty()))
}

pub(crate) fn repair_attempt_focused_identity_is_retry_refusal(error: &str) -> bool {
    let Some((id, tail)) = error
        .strip_prefix("repair attempt ")
        .and_then(|sentence| sentence.split_once(' '))
    else {
        return false;
    };
    RepairAttemptId::parse(id).is_ok() && tail == REPAIR_ATTEMPT_FOCUSED_IDENTITY_TAIL
}

/// True when a manifest-commit error is a retryable named refusal (lock
/// contention or a concurrent commit underfoot) rather than an operational
/// failure. Match the complete product sentence and validate its attempt ID:
/// operational errors can contain the same text in a user-supplied path.
/// The CLI boundary maps only these sentences to typed-refusal exit code 3.
pub(crate) fn repair_attempt_commit_error_is_retry_refusal(error: &str) -> bool {
    let Some((id, tail)) = error
        .strip_prefix("repair attempt ")
        .and_then(|sentence| sentence.split_once(' '))
    else {
        return false;
    };
    RepairAttemptId::parse(id).is_ok()
        && matches!(
            tail,
            REPAIR_ATTEMPT_CONTENTION_TAIL | REPAIR_ATTEMPT_CHANGED_UNDERFOOT_TAIL
        )
}

/// Short-held exclusive OS lock over one manifest commit. Released on drop.
struct ManifestCommitLock {
    file: std::fs::File,
}

impl Drop for ManifestCommitLock {
    fn drop(&mut self) {
        let _ = fs2::FileExt::unlock(&self.file);
    }
}

fn lock_manifest_for_commit(
    attempt_dir: &Path,
    attempt_id: &RepairAttemptId,
) -> Result<ManifestCommitLock, String> {
    let lock_path = attempt_dir.join(REPAIR_ATTEMPT_COMMIT_LOCK);
    let file = crate::output::file_write::open_lock(&lock_path)
        .map_err(|error| format!("open {} failed: {error}", lock_path.display()))?;
    if let Err(error) = fs2::FileExt::try_lock_exclusive(&file) {
        if error.kind() == std::io::ErrorKind::WouldBlock
            || error.raw_os_error() == Some(WINDOWS_ERROR_LOCK_VIOLATION)
        {
            return Err(format!(
                "repair attempt {} {REPAIR_ATTEMPT_CONTENTION_TAIL}",
                attempt_id.as_str()
            ));
        }
        return Err(format!("lock {} failed: {error}", lock_path.display()));
    }
    Ok(ManifestCommitLock { file })
}

/// Commits replacement manifest bytes only when the attempt is unchanged
/// since the caller loaded `base_bytes`: the commit lock is held across a
/// re-read, the caller's state check against the fresh manifest, and the
/// replace, so two concurrent after phases cannot both derive from one base
/// and lose a verdict (#5287). The state check runs before the byte
/// comparison so a loser behind a finished winner gets the informative
/// already-ended refusal rather than the changed-underfoot one.
fn commit_manifest_locked(
    manifest_path: &Path,
    attempt_id: &RepairAttemptId,
    base_bytes: &[u8],
    bytes: &[u8],
    check: impl FnOnce(&RepairAttemptManifest) -> Result<(), String>,
) -> Result<(), String> {
    let attempt_dir = manifest_path
        .parent()
        .ok_or_else(|| "repair attempt manifest path has no parent".to_string())?;
    let _lock = lock_manifest_for_commit(attempt_dir, attempt_id)?;
    commit_manifest_with_held_lock(manifest_path, attempt_id, base_bytes, bytes, check)
}

fn commit_manifest_with_held_lock(
    manifest_path: &Path,
    attempt_id: &RepairAttemptId,
    base_bytes: &[u8],
    bytes: &[u8],
    check: impl FnOnce(&RepairAttemptManifest) -> Result<(), String>,
) -> Result<(), String> {
    let current_bytes = crate::bounded_input::read_regular_bytes(manifest_path)
        .map_err(|error| format!("read {} failed: {error}", manifest_path.display()))?;
    let current: RepairAttemptManifest = serde_json::from_slice(&current_bytes)
        .map_err(|error| format!("decode {} failed: {error}", manifest_path.display()))?;
    check(&current)?;
    if current_bytes != base_bytes {
        return Err(format!(
            "repair attempt {} {REPAIR_ATTEMPT_CHANGED_UNDERFOOT_TAIL}",
            attempt_id.as_str()
        ));
    }
    replace_manifest_bytes(manifest_path, bytes)?;
    Ok(())
}

/// Replaces a shared compatibility file through the staged atomic-rename
/// pattern: the bytes are written and synced to a temporary file, then moved
/// onto the destination. A concurrent reader never observes partial bytes and
/// never observes the destination missing: `std::fs::rename` replaces an
/// existing destination on every supported platform (POSIX semantics on Unix;
/// `MoveFileExW`/POSIX-rename semantics on Windows), so no delete step runs
/// before the rename — a failed replacement leaves the previous content in
/// place. Unlike the exclusive `write_bytes_atomic` this replaces an existing
/// destination, so it is only for files that are refreshed in place (attempt
/// destinations stay immutable).
pub(crate) fn replace_file_atomically(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let nonce = ATTEMPT_NONCE.fetch_add(1, Ordering::Relaxed);
    let temporary = path.with_extension(format!("tmp-{}-{nonce}", std::process::id()));
    let write_result = (|| -> Result<(), String> {
        // An interrupted run can leave this name behind (pids and the counter
        // repeat across processes); removing a planted link removes only it.
        let _ = std::fs::remove_file(&temporary);
        let mut file = crate::output::file_write::create_exclusive(&temporary)
            .map_err(|error| format!("create {} failed: {error}", temporary.display()))?;
        file.write_all(bytes)
            .map_err(|error| format!("write {} failed: {error}", temporary.display()))?;
        file.sync_all()
            .map_err(|error| format!("sync {} failed: {error}", temporary.display()))?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    if let Err(error) = crate::atomic_file::replace_retry::rename_replacing(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        let error = crate::atomic_file::replace_retry::with_holder_hint(path, error);
        return Err(format!(
            "replace {} failed: {error}",
            crate::output::path::human_path_text(&path.to_string_lossy(), cfg!(windows))
        ));
    }
    Ok(())
}

fn stage_before_artifacts(
    root: &Path,
    attempt_directory: &Path,
    sources: &[BeforeArtifactSource<'_>],
) -> Result<Vec<RepairAttemptArtifact>, String> {
    let destination_directory = attempt_directory.join(REPAIR_ATTEMPT_ARTIFACTS_DIRECTORY);
    let nonce = ATTEMPT_NONCE.fetch_add(1, Ordering::Relaxed);
    let staging_directory = attempt_directory.join(format!(
        ".{REPAIR_ATTEMPT_ARTIFACTS_DIRECTORY}.tmp-{}-{nonce}",
        std::process::id()
    ));
    let stage_started = Instant::now();
    let artifacts = match stage_sources(root, &staging_directory, &destination_directory, sources) {
        Ok(artifacts) => artifacts,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging_directory);
            return Err(error);
        }
    };
    if let Err(error) = std::fs::rename(&staging_directory, &destination_directory) {
        let _ = std::fs::remove_dir_all(&staging_directory);
        return Err(format!(
            "publish {} failed: {error}",
            destination_directory.display()
        ));
    }
    crate::edit_cage::trace_persist_latency("attempt_stage_artifacts", stage_started.elapsed());
    Ok(artifacts)
}

fn stage_sources(
    root: &Path,
    staging_directory: &Path,
    destination_directory: &Path,
    sources: &[BeforeArtifactSource<'_>],
) -> Result<Vec<RepairAttemptArtifact>, String> {
    let mut roles = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut artifacts = Vec::with_capacity(sources.len());
    // One trace-switch read per staging: the per-source span names
    // allocate, so they are built only when tracing is on (#6917).
    let trace_spans = crate::edit_cage::persist_latency_trace_enabled();

    for source in sources {
        if source.role.trim().is_empty() || !roles.insert(source.role) {
            return Err(format!(
                "repair attempt artifact role is blank or duplicated: `{}`",
                source.role
            ));
        }
        let source_path = source
            .path
            .canonicalize()
            .map_err(|error| format!("canonicalize {} failed: {error}", source.path.display()))?;
        if !source_path.starts_with(root) {
            return Err(format!(
                "repair attempt artifact escapes root: {}",
                source.path.display()
            ));
        }
        let file_name = source_path
            .file_name()
            .ok_or_else(|| {
                format!(
                    "repair attempt artifact has no file name: {}",
                    crate::output::path::human_path(&source_path)
                )
            })?
            .to_owned();
        if !names.insert(file_name.clone()) {
            return Err(format!(
                "repair attempt artifact file name is duplicated: {}",
                file_name.to_string_lossy()
            ));
        }
        let read_started = Instant::now();
        let bytes = crate::bounded_input::read_regular_bytes(&source_path).map_err(|error| {
            format!(
                "read {} failed: {error}",
                crate::output::path::human_path(&source_path)
            )
        })?;
        if trace_spans {
            crate::edit_cage::trace_persist_latency(
                &format!("attempt_stage_source_read:{}", source.role),
                read_started.elapsed(),
            );
        }
        let staged = staging_directory.join(&file_name);
        let write_started = Instant::now();
        write_bytes_atomic(&staged, &bytes)?;
        if trace_spans {
            crate::edit_cage::trace_persist_latency(
                &format!("attempt_stage_source_write:{}", source.role),
                write_started.elapsed(),
            );
        }
        let destination = destination_directory.join(&file_name);
        let relative = destination.strip_prefix(root).map_err(|error| {
            format!(
                "repair attempt destination {} is not under root {}: {error}",
                destination.display(),
                root.display()
            )
        })?;
        let digest_started = Instant::now();
        let sha256 = sha256_bytes(&bytes);
        if trace_spans {
            crate::edit_cage::trace_persist_latency(
                &format!("attempt_stage_source_digest:{}", source.role),
                digest_started.elapsed(),
            );
        }
        artifacts.push(RepairAttemptArtifact {
            role: source.role.to_string(),
            path: display_path(relative),
            sha256,
            bytes: u64::try_from(bytes.len()).map_err(|error| {
                format!("repair attempt artifact size does not fit u64: {error}")
            })?,
        });
    }

    artifacts.sort_by(|left, right| left.role.cmp(&right.role));
    Ok(artifacts)
}

fn validate_manifest(manifest: &RepairAttemptManifest) -> Result<(), String> {
    if manifest.schema_version != REPAIR_ATTEMPT_SCHEMA_VERSION {
        return Err(format!(
            "repair attempt schema must be {REPAIR_ATTEMPT_SCHEMA_VERSION}, got {}",
            manifest.schema_version
        ));
    }
    RepairAttemptId::parse(manifest.repair_attempt_id.as_str())?;
    if manifest.kind != "repair_attempt"
        || manifest.root.is_empty()
        || manifest.repository_head.len() != 40
        || !manifest
            .repository_head
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || manifest.producer_version.is_empty()
        || manifest.seam_id.is_empty()
        || manifest.artifacts.is_empty()
        || manifest.next_command.is_empty()
        || manifest
            .limitations
            .iter()
            .any(|limitation| limitation.is_empty())
        || manifest.non_claims.is_empty()
        || manifest
            .non_claims
            .iter()
            .any(|non_claim| non_claim.is_empty())
    {
        return Err("repair attempt manifest is incomplete or malformed".to_string());
    }
    if let Some(binding) = &manifest.gap_binding {
        if binding.base.trim().is_empty() {
            return Err("repair attempt gap binding base is empty".to_string());
        }
        // An absent `base_commit` is a legacy C2a marker and stays readable;
        // a present one must be a full lowercase commit id.
        if binding.base_commit.as_deref().is_some_and(|commit| {
            commit.len() != 40
                || !commit
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        }) {
            return Err(
                "repair attempt gap binding base_commit is not a 40-character lowercase hex commit id"
                    .to_string(),
            );
        }
    }
    if let Some(store) = &manifest.store {
        if store.schema_version != store::REPAIR_ATTEMPT_STORE_SCHEMA_VERSION {
            return Err(format!(
                "repair attempt store schema must be {}, got {}",
                store::REPAIR_ATTEMPT_STORE_SCHEMA_VERSION,
                store.schema_version
            ));
        }
        if store.locator.trim().is_empty() {
            return Err("repair attempt store locator is empty".to_string());
        }
    }
    let has_after = manifest.after.is_some();
    let state_requires_after = matches!(
        manifest.state,
        RepairAttemptState::ReadyToFinish
            | RepairAttemptState::Stale
            | RepairAttemptState::Incomparable
            | RepairAttemptState::Failed
    );
    if has_after != state_requires_after {
        return Err("repair attempt state/after boundary is inconsistent".to_string());
    }
    if manifest
        .after
        .as_ref()
        .and_then(|after| after.delta_binding.as_deref())
        .is_some_and(|binding| binding != "path-state-v1")
    {
        return Err("repair attempt delta binding version is not recognized".to_string());
    }
    if let Some(after) = &manifest.after
        && let Some(pending) = &after.focused_result
        && (!after.current
            || after.verdict.status != crate::edit_cage::EditCageVerdictStatus::Compliant
            || pending.record.is_empty()
            || pending.custody.is_empty())
    {
        return Err(
            "repair attempt pending focused result is inconsistent with its finish".to_string(),
        );
    }
    if let Some(pending) = manifest
        .after
        .as_ref()
        .and_then(|after| after.focused_result.as_ref())
        && pending
            .receipt_protocol
            .as_deref()
            .is_some_and(|protocol| protocol != "durable-v1")
    {
        return Err("focused receipt recovery protocol is unsupported".to_string());
    }
    if let Some(FocusedReceiptEvaluation::Accepted {
        receipt_sha256,
        verify_sha256,
    }) = &manifest.focused_receipt_evaluation
        && (!is_sha256_digest(receipt_sha256) || !is_sha256_digest(verify_sha256))
    {
        return Err("focused receipt evaluation has invalid evidence digests".to_string());
    }
    if manifest.focused_receipt_evaluation.is_some()
        && manifest
            .after
            .as_ref()
            .and_then(|after| after.focused_result.as_ref())
            .is_none_or(|pending| pending.receipt_protocol.as_deref() != Some("durable-v1"))
    {
        return Err("focused receipt evaluation lacks its durable finish protocol".to_string());
    }
    if !manifest.terminal_artifacts.is_empty()
        && manifest
            .after
            .as_ref()
            .and_then(|after| after.focused_result.as_ref())
            .is_some_and(|pending| pending.receipt_protocol.as_deref() == Some("durable-v1"))
        && !matches!(
            manifest.focused_receipt_evaluation,
            Some(FocusedReceiptEvaluation::Accepted { .. })
        )
    {
        return Err("focused terminal evidence lacks a committed receipt outcome".to_string());
    }
    if let Some(after) = &manifest.after
        && let Some(predecessor) = &after.receipt_projection_predecessor
    {
        RepairAttemptId::parse(predecessor.attempt_id.as_str().to_string())?;
        if predecessor.attempt_id == manifest.repair_attempt_id
            || !after
                .verdict
                .changed_paths
                .iter()
                .any(|path| path == crate::agent::loop_commands::WORKFLOW_AGENT_RECEIPT_ARTIFACT)
            || after.delta_binding.as_deref() != Some("path-state-v1")
            || !matches!(
                predecessor.kind,
                crate::edit_cage::AttemptPathChangeKind::Added
                    | crate::edit_cage::AttemptPathChangeKind::Modified
            )
        {
            return Err("repair receipt projection predecessor is invalid".to_string());
        }
    }
    if manifest
        .last_after_refusal
        .as_ref()
        .is_some_and(|refusal| refusal.reason.trim().is_empty())
    {
        return Err("repair attempt after-phase refusal has an empty reason".to_string());
    }
    if manifest.after_refusal_history.len() > REPAIR_ATTEMPT_REFUSAL_HISTORY_MAX
        || (manifest.after_refusal_history.len() as u64) > u64::from(manifest.after_refusal_count)
        || manifest
            .after_refusal_history
            .iter()
            .any(|refusal| refusal.reason.trim().is_empty())
    {
        return Err("repair attempt after-phase refusal history is inconsistent".to_string());
    }
    if manifest.artifacts.iter().any(|artifact| {
        artifact.role.is_empty() || artifact.path.is_empty() || !is_sha256_digest(&artifact.sha256)
    }) {
        return Err("repair attempt manifest contains an invalid artifact".to_string());
    }
    let mut roles = BTreeSet::new();
    let mut paths = BTreeSet::new();
    if manifest
        .artifacts
        .iter()
        .any(|artifact| !roles.insert(&artifact.role) || !paths.insert(&artifact.path))
    {
        return Err("repair attempt manifest contains duplicate artifact identity".to_string());
    }
    if manifest.terminal_artifacts.iter().any(|artifact| {
        artifact.role.is_empty() || artifact.path.is_empty() || !is_sha256_digest(&artifact.sha256)
    }) {
        return Err("repair attempt manifest contains an invalid terminal artifact".to_string());
    }
    let mut terminal_roles = BTreeSet::new();
    let mut terminal_paths = BTreeSet::new();
    if manifest.terminal_artifacts.iter().any(|artifact| {
        !terminal_roles.insert(&artifact.role)
            || !terminal_paths.insert(&artifact.path)
            || paths.contains(&artifact.path)
    }) {
        return Err(
            "repair attempt manifest contains duplicate or colliding terminal artifact identity"
                .to_string(),
        );
    }
    let has_terminal_role = |role: &str| {
        manifest
            .terminal_artifacts
            .iter()
            .any(|artifact| artifact.role == role)
    };
    if let Some(pending) = manifest
        .after
        .as_ref()
        .and_then(|after| after.focused_result.as_ref())
        && !manifest.terminal_artifacts.is_empty()
        && manifest
            .terminal_artifacts
            .iter()
            .find(|artifact| artifact.role == TERMINAL_FOCUSED_RUN_ROLE)
            .is_none_or(|artifact| {
                artifact.sha256 != sha256_bytes(pending.record.as_bytes())
                    || artifact.bytes != pending.record.len() as u64
            })
    {
        return Err("retained focused result does not match the focused finish".to_string());
    }
    if manifest.terminal_artifacts.iter().any(|artifact| {
        ![
            TERMINAL_RECEIPT_ROLE,
            TERMINAL_VERIFY_ROLE,
            TERMINAL_GAP_AFTER_ROLE,
            TERMINAL_FOCUSED_RUN_ROLE,
        ]
        .contains(&artifact.role.as_str())
    }) {
        return Err(
            "repair attempt manifest contains an unknown terminal artifact role".to_string(),
        );
    }
    // The optional caller-reported focused result is a fourth role beside
    // the three required gap roles; it never stands in for one of them.
    let required_terminal_roles = terminal_roles
        .iter()
        .filter(|role| role.as_str() != TERMINAL_FOCUSED_RUN_ROLE)
        .count();
    if has_terminal_role(TERMINAL_GAP_AFTER_ROLE)
        && (manifest.gap_binding.is_none()
            || required_terminal_roles != 3
            || !has_terminal_role(TERMINAL_RECEIPT_ROLE)
            || !has_terminal_role(TERMINAL_VERIFY_ROLE))
    {
        return Err(
            "gap after retention requires the gap snapshot, receipt and verify roles, plus at most one focused test result"
                .to_string(),
        );
    }
    Ok(())
}

/// Whether the recorded follow-up is exactly what [`complete_repair_attempt`]
/// writes for this root, store and attempt. Only the root's spelling and the
/// two fixed suffixes may vary.
fn next_command_is_canonical(
    root: &Path,
    store_flag: &str,
    manifest: &RepairAttemptManifest,
) -> bool {
    let after = format!(
        "{store_flag} --attempt {} --phase after",
        shell_arg(manifest.repair_attempt_id.as_str())
    );
    let command = manifest.next_command.as_str();
    let command = command
        .strip_suffix(crate::app::focused_run::PROPOSAL_FOCUSED_RESULT_FLAG)
        .unwrap_or(command);
    let command = command
        .strip_suffix(crate::agent::PYTHON_REPAIR_AUTHORIZATION_SUFFIX)
        .unwrap_or(command);
    let Some(root_argument) = command
        .strip_prefix("ripr agent repair --root ")
        .and_then(|rest| rest.strip_suffix(after.as_str()))
    else {
        return false;
    };
    // The recorded root itself needs no decoding; another spelling of it,
    // such as a linked directory, must name the same place.
    root_argument == shell_arg(&manifest.root)
        || crate::agent::command_specs::rendered_shell_arg(root_argument).is_some_and(|spelled| {
            let spelled = Path::new(&spelled);
            spelled.is_absolute() && spelled.canonicalize().is_ok_and(|spelled| spelled == root)
        })
}

fn validate_manifest_at(
    store: &RepairAttemptStoreRef,
    manifest_path: &Path,
    manifest: &RepairAttemptManifest,
) -> Result<(), String> {
    validate_manifest(manifest)?;
    store.matches_manifest(manifest.store.as_ref())?;
    let root = store.canonical_root();
    let declared_root = PathBuf::from(&manifest.root);
    // The before phase always records the absolute root.
    if !declared_root.is_absolute() {
        return Err("repair attempt manifest root is not an absolute path; start the repair again with `ripr repair`".to_string());
    }
    let declared_root = declared_root
        .canonicalize()
        .map_err(|error| format!("canonicalize declared manifest root failed: {error}"))?;
    if declared_root != root {
        return Err("repair attempt manifest root does not match selected repository; run from the repository the attempt was started in, or select that repository as the root".to_string());
    }
    if !next_command_is_canonical(root, &store.quoted_store_flag(), manifest) {
        return Err(
            "repair attempt next command differs from the one its before phase writes; start the repair again with `ripr repair`".to_string(),
        );
    }
    let expected_manifest = store
        .attempt_directory(&manifest.repair_attempt_id)
        .canonicalize()
        .map_err(|error| format!("canonicalize expected attempt directory failed: {error}"))?
        .join(REPAIR_ATTEMPT_MANIFEST);
    if manifest_path
        .canonicalize()
        .map_err(|error| format!("canonicalize manifest path failed: {error}"))?
        != expected_manifest
    {
        return Err("repair attempt manifest path is not bound to its identity".to_string());
    }
    let commitment_path = store
        .attempt_directory(&manifest.repair_attempt_id)
        .join(REPAIR_ATTEMPT_COMMITMENT);
    let commitment = crate::bounded_input::read_regular_input(&commitment_path)
        .map_err(|error| format!("read before commitment failed: {error}"))?;
    if commitment.trim() != sha256_bytes(&manifest_before_bytes(manifest)?) {
        return Err("repair attempt before commitment failed".to_string());
    }
    let artifacts_root = store
        .attempt_directory(&manifest.repair_attempt_id)
        .join(REPAIR_ATTEMPT_ARTIFACTS_DIRECTORY);
    for artifact in &manifest.artifacts {
        let path = root.join(&artifact.path);
        let canonical = path
            .canonicalize()
            .map_err(|error| format!("canonicalize artifact {} failed: {error}", artifact.path))?;
        if !canonical.starts_with(&artifacts_root) {
            return Err(format!(
                "repair attempt artifact escapes its attempt: {}",
                artifact.path
            ));
        }
        let bytes = crate::bounded_input::read_regular_bytes(&canonical)
            .map_err(|error| format!("read artifact {} failed: {error}", artifact.path))?;
        if u64::try_from(bytes.len()).map_err(|error| error.to_string())? != artifact.bytes
            || sha256_bytes(&bytes) != artifact.sha256
        {
            return Err(format!(
                "repair attempt artifact binding failed: {}",
                artifact.path
            ));
        }
    }
    Ok(())
}

/// Refuses receipt admission when the repository differs from the trusted
/// surface.
///
/// Tracked content is compared in full with the head the attempt was
/// prepared at (`before_head`): that covers uncommitted edits and every commit
/// made on top of it, so any tracked difference outside the trusted surface,
/// pre-existing or not, committed or not, blocks admission. An untracked path belongs to no
/// commit; it blocks admission only when the attempt observably wrote it,
/// which is exactly the edit cage's baseline-relative delta
/// (`observed_changes`, built from exact content digests of untracked files).
/// A pre-existing untracked file whose bytes are unchanged since the before
/// phase (for example a `Cargo.lock` an earlier build generated) is not an
/// attempt write, and the cage's compliant verdict already reported it as
/// unchanged, so refusing it here would contradict the cage's own delta.
/// Typed refusal class for repair-receipt admission (#12102): which record
/// authority a refusal narrates into, whether the focused evaluation restores,
/// and whether the refusal maps to the decision exit code are all read from
/// this type at the call sites, never re-derived from message text. The
/// rendered messages stay byte-identical to the historical strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReceiptBindingError {
    /// The repository differs from the attempt's trusted edit surface
    /// (#5262); carries the first refusing path. This is the deliberate named
    /// refusal: the attempt is terminal and the recovery is to commit or
    /// remove the observed change first.
    TrustedSurfaceUntrusted {
        /// The repository-relative path outside the allowed edit surface.
        path: String,
    },
    /// Every other admission refusal (stale or tampered binding, wrong seam,
    /// not receipt-ready, ambiguous attempt selection). The message text is
    /// the full contract for these.
    Other(String),
}

impl ReceiptBindingError {
    /// The refusal message exactly as the historical `String` errors rendered
    /// it, so consumers that log or persist the text see unchanged bytes.
    pub(crate) fn message(&self) -> String {
        self.to_string()
    }
}

impl std::fmt::Display for ReceiptBindingError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TrustedSurfaceUntrusted { path } => write!(
                formatter,
                "repair receipt observed repository path {TRUSTED_SURFACE_REFUSAL_TAIL}: {path}"
            ),
            Self::Other(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for ReceiptBindingError {}

impl From<String> for ReceiptBindingError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

fn validate_trusted_head_surface(
    root: &Path,
    policy: &EditCagePolicy,
    observed_changes: &[String],
    before_head: &str,
) -> Result<(), ReceiptBindingError> {
    match trusted_head_surface_violations(root, policy, observed_changes, before_head)?.as_slice() {
        [] => Ok(()),
        [path, ..] => Err(ReceiptBindingError::TrustedSurfaceUntrusted { path: path.clone() }),
    }
}

/// The stable tail of the receipt's trusted-surface admission refusal. The
/// after phase's narration names this same vocabulary (through
/// [`ReceiptBindingError::message`]) when the refusal still fires mid-loop, so
/// the shared vocabulary cannot drift between the refusing validator and its
/// narration (#5262).
pub(crate) const TRUSTED_SURFACE_REFUSAL_TAIL: &str = "outside trusted edit surface";

/// The repository paths a receipt would refuse for this head: tracked paths
/// that differ from `head` and untracked paths the attempt observably wrote,
/// filtered to the paths outside the attempt's allowed edit surface. An empty
/// list means the surface is trusted; the list is evidence for the caller's
/// refusal, not a failure by itself. The receipt admits only when the list is
/// empty, and the before phase runs the same inventory over the freshly read
/// HEAD to refuse a dirty production premise before any attempt exists
/// (#5262), where a dirty allowed-surface test file stays allowed because the
/// loop expects the focused test edit.
fn tracked_dirty_paths(root: &Path, head: &str) -> Result<Vec<String>, String> {
    let repo_top_paths = git_paths(
        root,
        &[
            "diff",
            "--no-renames",
            "--no-ext-diff",
            // A user's `diff.relative=true` would otherwise spell paths from
            // the working directory and drop changes outside it.
            "--no-relative",
            "--name-only",
            "-z",
            head,
            "--",
        ],
    )?;
    // `git diff --name-only` spells paths from the repository top, while every
    // rule they meet (packet surface, operational subtrees) and the untracked
    // inventory are relative to `root` (#13947). Translate once here.
    let prefix = git_paths_prefix(root)?;
    Ok(repo_top_paths
        .into_iter()
        .map(|path| root_relative_dirty_path(&prefix, &path))
        .collect())
}

/// `git rev-parse --show-prefix`: the root's own path below the repository
/// top, with a trailing `/`, or empty when the root is the repository top.
fn git_paths_prefix(root: &Path) -> Result<String, String> {
    let args = ["rev-parse", "--show-prefix"];
    let output = crate::git::run_git_output_with_deadline(root, &args, Some(GIT_PATHS_DEADLINE))
        .map_err(|error| format!("run git {} failed: {error}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let text = String::from_utf8(output.stdout)
        .map_err(|_error| "git rev-parse --show-prefix output is not valid UTF-8".to_string())?;
    Ok(text.trim_end_matches(['\n', '\r']).to_string())
}

/// Respells one repository-top path relative to the root. A path below the
/// root loses the prefix; a path outside the root climbs out with `../`, so no
/// root-relative rule can match a namesake and the refusal pathspec still
/// resolves from inside the root.
fn root_relative_dirty_path(prefix: &str, repo_top_path: &str) -> String {
    if prefix.is_empty() {
        return repo_top_path.to_string();
    }
    if let Some(inside) = repo_top_path.strip_prefix(prefix) {
        return inside.to_string();
    }
    let depth = prefix.split('/').filter(|part| !part.is_empty()).count();
    format!("{}{repo_top_path}", "../".repeat(depth))
}

/// Policy-free early subset of [`trusted_head_surface_violations`] (#11458):
/// tracked dirty paths that cannot be any seam's repair target, so the before
/// phase can refuse a dirty production premise before the classified-seam
/// inventory. The subset property is anchored on the policy's own
/// authorities: every packet-allowed edit path satisfies
/// `is_test_surface_path` or is the confined #5210 target
/// (`edit_cage_policy_from_packet`), and every operational write lives under
/// `target/ripr` or the explicit store subtree. Anything outside all of those
/// (modulo the unreadable/oversized fall-through below) is refused late by
/// the exact check too. Conservative extras: preview test-support naming
/// (`conftest.*`) that a future packet could target, and files containing an
/// inline `#[cfg(test)]` module.
pub(crate) fn conservative_dirty_premise_violations(
    root: &Path,
    head: &str,
    store: Option<&Path>,
    attempt_id: Option<&RepairAttemptId>,
) -> Result<Vec<String>, String> {
    dirty_premise_paths(root, head, store, attempt_id, |path| {
        dirty_path_cannot_be_repair_target(root, path)
    })
}

/// Tracked dirty paths at `head`, outside the operational write subtrees,
/// that `keep` holds: the one inventory both the before phase's early
/// preflight and the printed-start premise read.
fn dirty_premise_paths(
    root: &Path,
    head: &str,
    store: Option<&Path>,
    attempt_id: Option<&RepairAttemptId>,
    keep: impl Fn(&str) -> bool,
) -> Result<Vec<String>, String> {
    dirty_premise_paths_in(
        root,
        &tracked_dirty_paths(root, head)?,
        store,
        attempt_id,
        keep,
    )
}

/// [`dirty_premise_paths`] over an inventory the caller already read with
/// [`tracked_dirty_paths`].
fn dirty_premise_paths_in(
    root: &Path,
    tracked: &[String],
    store: Option<&Path>,
    attempt_id: Option<&RepairAttemptId>,
    keep: impl Fn(&str) -> bool,
) -> Result<Vec<String>, String> {
    let operational = operational_write_rules(root, store, attempt_id)?;
    Ok(tracked
        .iter()
        .filter(|path| !operational.iter().any(|rule| rule.matches(path)) && keep(path))
        .cloned()
        .collect())
}

/// The dirty production premise a seam start refuses over right now
/// (#13636, #16408), for a surface that prints a commit step before the
/// start (`ripr check`, `ripr pilot`, the editor): the same tracked inventory
/// and operational subtrees as [`conservative_dirty_premise_violations`] at
/// the current HEAD with the default store, plus two kinds of path that
/// preflight defers to the exact check so it never pre-empts that check's
/// more specific refusal:
///
/// - a deleted tracked file outside the test surface: no confined target can
///   be absent, so the exact check refuses it as a dirty premise;
/// - a dirty file carrying an inline `#[cfg(test)]` module, other than
///   `held_target`. Only the seam's own confined target may pass the exact
///   check, and a dirty confined target is refused as well
///   (`require_inline_target_at_head`), so every such file must be committed
///   before the start begins. The caller passes its seam's held inline
///   target, which it reports and merges into the commit itself; `None`
///   counts every such file, which only widens the commit step.
///
/// Symlinks, other non-regular entries, oversized and unreadable files still
/// defer. Paths are relative to `root` (outside it as `../...`, #13962). A
/// non-empty answer means the start refuses; an empty one does not promise
/// it starts (a dirty test file outside the packet's surface can still
/// refuse; [`seam_start_refused_files`] adds those files, #16519).
///
/// `tracked` is [`seam_start_tracked_dirty_paths`] for `root`.
fn seam_start_dirty_premise(
    root: &Path,
    held_target: Option<&str>,
    tracked: &[String],
) -> Result<Vec<String>, String> {
    refuse_line_break_paths(dirty_premise_paths_in(root, tracked, None, None, |path| {
        match dirty_path_sniff(root, path) {
            DirtyPathSniff::Production | DirtyPathSniff::Deleted => true,
            DirtyPathSniff::InlineTestModule => held_target != Some(path),
            DirtyPathSniff::MayBeTestSurface | DirtyPathSniff::Deferred => false,
        }
    })?)
}

/// Every file a seam start of `entry` refuses over until it is committed,
/// for a surface that prints a commit step before the start (`ripr check`,
/// `ripr pilot`): the dirty production premise
/// ([`seam_start_dirty_premise`]), then the exact surface check's own files
/// ([`seam_start_surface_refusals`]) that the premise does not already name
/// (#16519). Empty means neither check names a file. An error from either
/// check is returned, so no start is offered on a premise that was only half
/// read.
pub(crate) fn seam_start_refused_files(
    root: &Path,
    held_target: Option<&str>,
    entry: &crate::analysis::ClassifiedSeam,
) -> Result<Vec<String>, String> {
    let tracked = seam_start_tracked_dirty_paths(root)?;
    let mut files = seam_start_dirty_premise(root, held_target, &tracked)?;
    for file in seam_start_surface_refusals(root, entry, &tracked)? {
        if !files.contains(&file) {
            files.push(file);
        }
    }
    Ok(files)
}

/// The files to commit before a start whose edit target is `target`, for
/// `ripr agent stub`, which names the start without the classified seam
/// (#20912): the dirty production premise and the target itself. A dirty test
/// file elsewhere can still refuse the start ([`seam_start_refused_files`]).
pub(crate) fn start_files_to_commit(root: &Path, target: &str) -> Result<Vec<String>, String> {
    let tracked = seam_start_tracked_dirty_paths(root)?;
    let mut files = seam_start_dirty_premise(root, None, &tracked)?;
    if tracked.iter().any(|path| path == target) && !files.iter().any(|file| file == target) {
        files.push(target.to_string());
    }
    Ok(files)
}

/// Tracked paths that differ from the current HEAD, read once for both
/// checks of [`seam_start_refused_files`]: one HEAD read and one inventory
/// instead of two of each, and both checks see the same snapshot.
fn seam_start_tracked_dirty_paths(root: &Path) -> Result<Vec<String>, String> {
    let head = crate::agent::artifact::current_git_head(root)?;
    tracked_dirty_paths(root, &head)
}

/// The edit-cage policy a default-store start of `entry` would run under, from
/// the seam's own packet.
pub(crate) fn seam_start_edit_cage_policy(
    root: &Path,
    entry: &crate::analysis::ClassifiedSeam,
) -> Result<EditCagePolicy, String> {
    let packet = crate::output::agent_seam_packets::render_agent_seam_packet_json_with_context(
        entry,
        crate::output::agent_seam_packets::PacketCommandContext::Portable,
    );
    let mut policy = edit_cage_policy_from_packet_in(root, &packet, entry.seam.id().as_str())?;
    include_resolved_explicit_store_operational_write(
        &mut policy,
        root,
        None,
        None,
        RepairAttemptStoreAccess::Open,
    )?;
    Ok(policy)
}

/// The files the before phase's exact surface check refuses a start of
/// `entry` over (#16519), which [`seam_start_dirty_premise`] defers so it
/// never pre-empts that check. These are the same calls, in the same order,
/// that `ripr agent repair --phase before` makes after it renders the packet:
///
/// - the selected external test file when it differs from HEAD
///   (`held_external_test_start_file`, "The test file ... has uncommitted
///   changes");
/// - every tracked path that differs from HEAD and that the packet's own
///   edit-cage policy does not allow (`trusted_head_surface_violations` over
///   `edit_cage_policy_from_packet_in` with the default store). These are
///   dirty test files outside the packet's surface, symlinks, and oversized
///   or unreadable files ("Uncommitted: ...").
///
/// A commit of the named files clears both refusals, so a surface that
/// prints a start folds them into its commit step. An error means the check
/// could not run (no head, a packet with no edit target, a git failure, a
/// line-breaking name), and callers then offer no start.
///
/// `tracked` is [`seam_start_tracked_dirty_paths`] for `root`.
fn seam_start_surface_refusals(
    root: &Path,
    entry: &crate::analysis::ClassifiedSeam,
    tracked: &[String],
) -> Result<Vec<String>, String> {
    let seam_id = entry.seam.id().as_str();
    let mut files = Vec::new();
    if let Some(file) = crate::app::task_first::held_external_test_start_file(
        root,
        seam_id,
        std::slice::from_ref(entry),
    ) {
        files.push(file);
    }
    let policy = seam_start_edit_cage_policy(root, entry)?;
    for path in trusted_head_surface_violations_in(root, &policy, &[], tracked.to_vec())? {
        if !files.contains(&path) {
            files.push(path);
        }
    }
    refuse_line_break_paths(files)
}

/// A dirty-premise answer a screen can print a commit step from: an error
/// when any path holds a line break (#16381). The shell quoting keeps a
/// newline literal, so a commit naming such a path would span lines and could
/// close a Markdown command fence, presenting the rest of the name as a
/// separate command; a carriage return ends a Markdown line the same way.
/// Callers treat the error as an unreadable premise and withhold the start,
/// so no surface offers a start that would refuse without its commit.
pub(crate) fn refuse_line_break_paths(paths: Vec<String>) -> Result<Vec<String>, String> {
    if paths.iter().any(|path| breaks_line(path)) {
        return Err(LINE_BREAK_PREMISE.to_string());
    }
    Ok(paths)
}

/// The error [`refuse_line_break_paths`] returns, so a caller that can show
/// an inert start (the editor) tells it from an unreadable premise.
pub(crate) const LINE_BREAK_PREMISE: &str =
    "a dirty file name holds a line break, so no commit step can be printed";

/// Whether a path would split a printed line (#16381): a newline, which the
/// shell quoting keeps literal, or a carriage return, which ends a Markdown
/// line.
pub(crate) fn breaks_line(path: &str) -> bool {
    path.contains(['\n', '\r'])
}

/// The before-phase refusal for a dirty production premise (#5262), for a
/// seam-bound start: names the paths, states the production-vs-test boundary,
/// and gives the commit-first route. Called by the CLI before phase
/// (`ripr repair` / `ripr agent repair --phase before`), which has written
/// nothing yet, so the tail says so. A start through the `ripr repair <item>`
/// façade is told to rerun that command, not the advanced `ripr agent repair`
/// route it never typed (#14394).
pub(crate) fn seam_dirty_premise_refusal(
    seam_id: &str,
    root: &Path,
    store: Option<&Path>,
    facade_start: bool,
    violations: &[String],
) -> String {
    let restart = seam_start_command(seam_id, root, store, facade_start);
    dirty_premise_refusal(root, &restart, violations)
}

/// The command a not-started seam refusal tells the user to rerun: the
/// `ripr repair <item>` façade keeps its short spelling, and an advanced
/// start or one with an explicit `--store` keeps that store, so the retried
/// attempt lands where the original command would have put it (#15265).
pub(crate) fn seam_start_command(
    seam_id: &str,
    root: &Path,
    store: Option<&Path>,
    facade_start: bool,
) -> String {
    let root_arg = shell_arg(&bound_root(&root.to_string_lossy()));
    let seam_arg = shell_arg(seam_id);
    let store_flag = quoted_store_flag(store);
    if facade_start && store.is_none() {
        format!("ripr repair {seam_arg} --root {root_arg}")
    } else {
        format!(
            "ripr agent repair --root {root_arg}{store_flag} --seam-id {seam_arg} --phase before"
        )
    }
}

/// [`seam_dirty_premise_refusal`] for any start spelling: the seam and
/// gap-bound (#9103) starts differ only in the command they name. A direct
/// start can bypass Check/Pilot/editor guidance, so it must use the same
/// path-commit hazard owner before suggesting a commit (#16518).
pub(crate) fn dirty_premise_refusal(root: &Path, restart: &str, violations: &[String]) -> String {
    // The refusal is one line per sentence, whatever a file is called (#17514).
    let named = violations
        .iter()
        .map(|file| crate::output::path::prose_path_text(file))
        .collect::<Vec<_>>()
        .join(", ");
    let hazards = crate::edit_cage::path_commit_hazards(root, violations);
    if !hazards.is_empty() {
        let root_display = bound_root(&root.to_string_lossy());
        let unsafe_commit = crate::app::path_commit_unsafe(&root_display, &hazards);
        return format!(
            "ripr repair needs your source changes committed first, so it can tell your new test apart from them. Uncommitted: {}. No commit ripr can print records your files as they are: {}. Inspect them with `{}`, then {} before retrying this repair. Nothing was started.",
            named, unsafe_commit.reasons, unsafe_commit.inspect, unsafe_commit.remedy,
        );
    }
    let first = violations.first().map(String::as_str).unwrap_or_default();
    // Only a name that would split the line is quoted; others print as before.
    let first = if breaks_line(first) {
        shell_arg(first)
    } else {
        first.to_string()
    };
    format!(
        "ripr repair needs your source changes committed first, so it can tell your new test apart from them. Uncommitted: {}. Commit them (for example `git commit -- {first}`) or restore them, then rerun `{restart}`. A test file you are still editing is fine. Nothing was started.",
        named,
    )
}

/// The tracked subtrees the exact policy check always allows as operational
/// writes: the default `target/ripr` subtree plus the explicit store
/// subtree when one is configured outside it. Built with the same rules the
/// policy constructor uses (see `explicit_store_locator`), so the preflight
/// cannot refuse early what the exact check would allow late.
fn operational_write_rules(
    root: &Path,
    store: Option<&Path>,
    attempt_id: Option<&RepairAttemptId>,
) -> Result<Vec<crate::edit_cage::CagePathRule>, String> {
    // Mirrors `edit_cage_policy_from_packet`: command-declared generated or
    // receipt writes that may occur alongside the authored test edit.
    let mut rules = vec![crate::edit_cage::CagePathRule::subtree("target/ripr")?];
    if let Some(locator) = explicit_store_locator(root, store, attempt_id)?
        && !rules.iter().any(|rule| rule.matches(locator.path()))
    {
        rules.push(locator);
    }
    Ok(rules)
}

/// Whether file content carries the governed inline `#[cfg(test)]` module
/// marker. The preflight must treat multiline attribute spellings the same as
/// one-line gates (#11808); the cfg owner already parses both when given the
/// full attribute text.
fn file_content_contains_plain_test_gate(content: &str) -> bool {
    if content
        .lines()
        .any(|line| crate::analysis::attribute_is_plain_test_gate(line.trim()))
    {
        return true;
    }
    let mut index = 0usize;
    while index < content.len() {
        let Some(relative) = content[index..].find("#[") else {
            break;
        };
        index += relative;
        let Some(end) = crate::analysis::outer_attribute_end(&content[index..]) else {
            // Ambiguous text must fall through to the exact policy; do not
            // rescan each nested opener in an unterminated attribute.
            return true;
        };
        let attribute = content[index..index + end].trim();
        if crate::analysis::attribute_is_plain_test_gate(attribute) {
            return true;
        }
        // An apparent opener can itself be inside a literal or comment. If
        // its extent contains another opener, it may have swallowed a real
        // gate; defer rather than refusing or rescanning overlapping suffixes.
        if attribute[2..].contains("#[") {
            return true;
        }
        index += end;
    }
    false
}

fn dirty_path_cannot_be_repair_target(root: &Path, path: &str) -> bool {
    dirty_path_sniff(root, path) == DirtyPathSniff::Production
}

/// What the dirty-premise content sniff learned about one dirty path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DirtyPathSniff {
    /// Test-surface or test-routing naming: a packet may target it.
    MayBeTestSurface,
    /// Absent from the working tree: a deleted tracked file (#16408).
    Deleted,
    /// Carries the governed inline `#[cfg(test)]` marker, or text too
    /// ambiguous to rule it out: it may be a seam's confined target.
    InlineTestModule,
    /// A symlink or other non-regular entry, an oversized or unreadable
    /// file, or a name that is not UTF-8: left to the exact check.
    Deferred,
    /// A readable production file no repair can target.
    Production,
}

fn dirty_path_sniff(root: &Path, path: &str) -> DirtyPathSniff {
    // Canonical test-surface recognition first: the policy constructor
    // admits only `is_test_surface_path` targets (or the confined #5210
    // target below), so anything the analyzer calls test surface can be a
    // repair target. This also carries every TypeScript adapter convention
    // (`*.test.*`, `*.spec.*`, `test-*`, `*.test-d.*`, `*.cy.*`, `__tests__`)
    // without forking that taxonomy here.
    if crate::analysis::is_test_surface(root, path) {
        return DirtyPathSniff::MayBeTestSurface;
    }
    let candidate = Path::new(path);
    if candidate.components().any(|part| {
        matches!(
            part.as_os_str().to_str(),
            Some("tests" | "test" | "__tests__")
        )
    }) {
        return DirtyPathSniff::MayBeTestSurface;
    }
    let Some(name) = candidate.file_name().and_then(|name| name.to_str()) else {
        return DirtyPathSniff::Deferred;
    };
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or(&lower);
    if stem == "conftest" {
        // pytest fixture support is test routing, never a production seam
        // target; matching the stem keeps every `conftest.*` spelling on the
        // same fall-through path.
        return DirtyPathSniff::MayBeTestSurface;
    }
    // #5210 confined target: a production Rust file carrying the governed
    // inline test module is the allowed edit region, so any file containing
    // the marker falls through for the exact check to admit or refuse.
    let candidate_path = root.join(candidate);
    // A symlink or other non-regular entry is not content this sniff may
    // follow: defer it to the later checks, which can name the more specific
    // cause (for example unavailable analysis context) instead of reporting
    // it as a dirty production edit. `symlink_metadata` does not follow links.
    // An absent tracked path is a deleted file (#16408); any other metadata
    // error defers.
    match std::fs::symlink_metadata(&candidate_path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return DirtyPathSniff::Deleted;
        }
        Err(_) => return DirtyPathSniff::Deferred,
        Ok(metadata)
            if !metadata.file_type().is_file()
                || metadata.len() > DIRTY_PREMISE_PREFLIGHT_MAX_SNIFF_BYTES =>
        {
            return DirtyPathSniff::Deferred;
        }
        Ok(_) => {}
    }
    match crate::bounded_input::read_regular_input(&candidate_path) {
        Ok(content) if file_content_contains_plain_test_gate(&content) => {
            DirtyPathSniff::InlineTestModule
        }
        Ok(_) => DirtyPathSniff::Production,
        Err(_) => DirtyPathSniff::Deferred,
    }
}

/// Upper bound for the preflight's content sniff above: the marker search
/// must not load an arbitrarily large dirty file into memory. An oversized
/// candidate falls through to the exact policy check, which never reads
/// file content, so the bound only costs earliness, never correctness.
const DIRTY_PREMISE_PREFLIGHT_MAX_SNIFF_BYTES: u64 = 256 * 1024;

pub(crate) fn trusted_head_surface_violations(
    root: &Path,
    policy: &EditCagePolicy,
    observed_changes: &[String],
    head: &str,
) -> Result<Vec<String>, String> {
    trusted_head_surface_violations_in(
        root,
        policy,
        observed_changes,
        tracked_dirty_paths(root, head)?,
    )
}

/// [`trusted_head_surface_violations`] over `tracked`, an inventory the
/// caller already read with [`tracked_dirty_paths`].
fn trusted_head_surface_violations_in(
    root: &Path,
    policy: &EditCagePolicy,
    observed_changes: &[String],
    tracked: Vec<String>,
) -> Result<Vec<String>, String> {
    let untracked = git_paths(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let observed = observed_changes
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let written_untracked = untracked
        .into_iter()
        .filter(|path| observed.contains(path.as_str()));
    Ok(tracked
        .into_iter()
        .chain(written_untracked)
        .filter(|path| !policy.allows_path(path))
        .collect())
}

/// Cooperative deadline for the trusted-surface git inventory (#2303, #4363).
/// Receipt admission is a bounded repair flow: a hung git must not block it
/// past the deadline. `diff --name-only` and `ls-files` are near-instant on
/// any real repository; one minute matches the `GIT_DEADLINE` family used by
/// the other bounded git consumers.
const GIT_PATHS_DEADLINE: Duration = Duration::from_mins(1);

fn git_paths(root: &Path, args: &[&str]) -> Result<Vec<String>, String> {
    git_paths_with_deadline(root, args, Some(GIT_PATHS_DEADLINE))
}

/// The one-parameter production wrapper binds the fixed one-minute ceiling;
/// tests inject a deadline through `git_paths_with_deadline` to prove the
/// caller-supplied bound is plumbed into the shared authority rather than
/// dropped on the way (#4363 review).
fn git_paths_with_deadline(
    root: &Path,
    args: &[&str],
    deadline: Option<Duration>,
) -> Result<Vec<String>, String> {
    // Callers pass `-z` output, which is never C-quoted; decoding rules
    // come from the shared NUL path-record authority (#4006). Strict:
    // non-UTF-8 or empty records fail loudly instead of collapsing through
    // lossy conversion, which refuses admission in the trusted-surface
    // validator rather than admitting a rewritten path.
    let output = crate::git::run_git_output_with_deadline(root, args, deadline)
        .map_err(|error| format!("run git {} failed: {error}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    decode_git_paths(&output.stdout, &args.join(" "))
}

/// Decode raw `-z` path-inventory bytes through the shared NUL path-record
/// authority (#4006). Strict: non-UTF-8 or empty records fail loudly.
fn decode_git_paths(output: &[u8], argv: &str) -> Result<Vec<String>, String> {
    crate::analysis::parse_git_path_records(output)
        .map_err(|err| format!("git {argv} path inventory: {err}"))
        .and_then(|paths| {
            paths
                .iter()
                .map(|path| {
                    path.to_str().map(str::to_string).ok_or_else(|| {
                        format!(
                            "git {argv} path inventory: decoded path {} is not valid UTF-8",
                            path.display()
                        )
                    })
                })
                .collect()
        })
}

/// Schema 0.1 artifact digest shape: `sha256:` plus 64 lowercase hex digits.
fn is_sha256_digest(value: &str) -> bool {
    let Some(digest) = value.strip_prefix("sha256:") else {
        return false;
    };
    digest.len() == 64
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn repair_attempt_id_from_parts(
    root: &str,
    seam_id: &str,
    repository_head: &str,
    created_unix_ms: u64,
    process_id: u32,
    nonce: u64,
) -> Result<RepairAttemptId, String> {
    let mut hasher = Sha256::new();
    for value in [root, seam_id, repository_head] {
        hasher.update(value.as_bytes());
        hasher.update([0]);
    }
    hasher.update(created_unix_ms.to_le_bytes());
    hasher.update(process_id.to_le_bytes());
    hasher.update(nonce.to_le_bytes());
    let digest = hasher.finalize();
    let mut suffix = String::with_capacity(REPAIR_ATTEMPT_ID_HEX_LEN);
    for byte in digest.iter().take(REPAIR_ATTEMPT_ID_HEX_LEN / 2) {
        suffix.push_str(&format!("{byte:02x}"));
    }
    RepairAttemptId::parse(format!("{REPAIR_ATTEMPT_ID_PREFIX}{suffix}"))
}

fn current_unix_ms() -> Result<u64, String> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("system clock is before the Unix epoch: {error}"))?;
    u64::try_from(duration.as_millis())
        .map_err(|error| format!("current Unix timestamp does not fit u64: {error}"))
}

fn sha256_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut rendered = String::from("sha256:");
    for byte in digest {
        rendered.push_str(&format!("{byte:02x}"));
    }
    rendered
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {} failed: {error}", parent.display()))?;
    }
    let nonce = ATTEMPT_NONCE.fetch_add(1, Ordering::Relaxed);
    let temporary = path.with_extension(format!("tmp-{}-{nonce}", std::process::id()));
    let write_result = (|| -> Result<(), String> {
        // An interrupted run can leave this name behind (pids and the counter
        // repeat across processes); removing a planted link removes only it.
        let _ = std::fs::remove_file(&temporary);
        let mut file = crate::output::file_write::create_exclusive(&temporary)
            .map_err(|error| format!("create {} failed: {error}", temporary.display()))?;
        file.write_all(bytes)
            .map_err(|error| format!("write {} failed: {error}", temporary.display()))?;
        file.sync_all()
            .map_err(|error| format!("sync {} failed: {error}", temporary.display()))?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }

    // Publish exclusively: attempt destinations are immutable, so linking the
    // temporary file into place fails closed instead of deleting or
    // overwriting an existing destination (which also removes the Windows
    // delete-before-rename crash gap).
    if let Err(error) = std::fs::hard_link(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            return Err(format!(
                "repair attempt destination is immutable and already exists: {}",
                path.display()
            ));
        }
        return Err(format!("publish {} failed: {error}", path.display()));
    }
    let _ = std::fs::remove_file(&temporary);
    Ok(())
}

#[cfg(test)]
mod tests;
