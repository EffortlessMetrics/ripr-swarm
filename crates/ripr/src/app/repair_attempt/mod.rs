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
        let Some(suffix) = value.strip_prefix(REPAIR_ATTEMPT_ID_PREFIX) else {
            return Err(format!(
                "repair attempt ID must start with `{REPAIR_ATTEMPT_ID_PREFIX}`; copy the ID that `ripr agent repair` printed or `ripr agent status` lists"
            ));
        };
        if suffix.len() != REPAIR_ATTEMPT_ID_HEX_LEN
            || !suffix
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        {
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
    let packet = std::fs::read(packet_path).map_err(|error| {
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
    let packet_artifact_bytes = std::fs::read(root.join(&packet_artifact.path))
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
    let baseline_bytes = std::fs::read(root.join(&baseline_artifact.path))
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
    std::fs::read_to_string(&expected_path).map_err(|error| {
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
    let snapshot = match usage {
        RetainedGapAfterUse::CurrentEvidence => {
            let live = crate::agent::artifact::validate_check_findings_artifact(
                root,
                raw,
                "retained after",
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
mod recorded_workflow_path_tests {
    use super::recorded_workflow_path_matches;

    #[test]
    fn producer_root_spellings_and_escape_decoys_are_distinct() -> Result<(), String> {
        let root = std::env::current_dir()
            .and_then(|path| path.canonicalize())
            .map_err(|error| error.to_string())?;
        let relative = "target/ripr/workflow/after.check-findings.json";
        for (recorded, actual) in [
            (".", relative),
            (
                "./project",
                "project/target/ripr/workflow/after.check-findings.json",
            ),
            (
                "../project",
                "../project/target/ripr/workflow/after.check-findings.json",
            ),
        ] {
            if !recorded_workflow_path_matches(&root, recorded, Some(actual), relative)? {
                return Err(format!("valid spelling {recorded} was refused"));
            }
        }
        let absolute = root.join(relative);
        let root_text = root.to_str().ok_or("root is not UTF-8")?;
        let actual = absolute.to_str().ok_or("path is not UTF-8")?;
        let other_root = root.parent().ok_or("root has no parent")?;
        let other_text = other_root.to_str().ok_or("other root is not UTF-8")?;
        let other_path = other_root.join(relative);
        let other_path = other_path.to_str().ok_or("other path is not UTF-8")?;
        if !recorded_workflow_path_matches(&root, root_text, Some(actual), relative)?
            || recorded_workflow_path_matches(
                &root,
                ".",
                Some("../target/ripr/workflow/after.check-findings.json"),
                relative,
            )?
            || recorded_workflow_path_matches(
                &root,
                ".",
                Some("target/ripr/workflow/other.json"),
                relative,
            )?
            || recorded_workflow_path_matches(&root, other_text, Some(other_path), relative)?
        {
            return Err("root or escape decoy compared incorrectly".to_string());
        }
        Ok(())
    }

    /// #11444: the canonical root is a verbatim `\\?\D:\..` path on Windows,
    /// while the producer records the invoked spelling (a drive-letter path, either
    /// separator). Both name one place and must bind.
    #[cfg(windows)]
    #[test]
    fn verbatim_and_plain_windows_spellings_bind_the_same_path() -> Result<(), String> {
        let root = std::env::current_dir()
            .and_then(|path| path.canonicalize())
            .map_err(|error| error.to_string())?;
        let verbatim = root.to_str().ok_or("root is not UTF-8")?.to_string();
        let plain = verbatim.trim_start_matches(r"\\?\").to_string();
        assert!(verbatim.starts_with(r"\\?\"), "{verbatim}");
        let relative = "target/ripr/workflow/after.check-findings.json";
        let slashed = plain.replace('\\', "/");
        for (recorded, observed) in [
            (&verbatim, format!("{slashed}/{relative}")),
            (&plain, format!("{slashed}/{relative}")),
            (
                &slashed,
                format!("{plain}\\target\\ripr\\workflow\\after.check-findings.json"),
            ),
            (
                &verbatim,
                format!("{verbatim}\\target\\ripr\\workflow\\after.check-findings.json"),
            ),
        ] {
            if !recorded_workflow_path_matches(&root, recorded, Some(&observed), relative)? {
                return Err(format!("{recorded} did not bind {observed}"));
            }
        }
        if recorded_workflow_path_matches(
            &root,
            &verbatim,
            Some(&format!("{slashed}/target/ripr/workflow/other.json")),
            relative,
        )? {
            return Err("a different file bound".to_string());
        }
        Ok(())
    }
}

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
                    let bytes = std::fs::read(canonical_root.join(&artifact.path)).map_err(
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
    let receipt_text = std::fs::read_to_string(&receipt_path)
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
    let verify_bytes = std::fs::read(&verify_path)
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
    write_bytes_atomic(&path, &rendered)?;
    if manifest.state == RepairAttemptState::AwaitingEdit {
        let commitment_path = store
            .attempt_directory(&manifest.repair_attempt_id)
            .join(REPAIR_ATTEMPT_COMMITMENT);
        let commitment = sha256_bytes(&manifest_before_bytes(manifest)?);
        if commitment_path.exists() {
            let existing = std::fs::read_to_string(&commitment_path)
                .map_err(|error| format!("read {} failed: {error}", commitment_path.display()))?;
            if existing.trim() != commitment {
                return Err("repair attempt before commitment mismatch".to_string());
            }
        } else {
            write_bytes_atomic(&commitment_path, commitment.as_bytes())?;
        }
    }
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
    let packet = std::fs::read(&retained_packet_path).map_err(|error| {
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
    let baseline_bytes = std::fs::read(&baseline_path)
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
    let baseline_bytes = std::fs::read(root.join(&baseline_artifact.path))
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
fn concrete_head_refusal(root: &Path, error: &str) -> String {
    match crate::analysis::probe_head_ref_state(root, None) {
        crate::analysis::HeadRefState::Unborn => format!(
            "repair attempt requires a concrete repository HEAD: {error}; commit the repository at least once, then rerun"
        ),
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
    let raw =
        std::fs::read(&path).map_err(|error| format!("read {} failed: {error}", path.display()))?;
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
    let raw = std::fs::read_to_string(path)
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
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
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
    let current_bytes = std::fs::read(manifest_path)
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
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("replace {} failed: {error}", path.display()));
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
        let bytes = std::fs::read(&source_path).map_err(|error| {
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

fn validate_manifest_at(
    store: &RepairAttemptStoreRef,
    manifest_path: &Path,
    manifest: &RepairAttemptManifest,
) -> Result<(), String> {
    validate_manifest(manifest)?;
    store.matches_manifest(manifest.store.as_ref())?;
    let root = store.canonical_root();
    let declared_root = PathBuf::from(&manifest.root)
        .canonicalize()
        .map_err(|error| format!("canonicalize declared manifest root failed: {error}"))?;
    if declared_root != root {
        return Err("repair attempt manifest root does not match selected repository; run from the repository the attempt was started in, or select that repository as the root".to_string());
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
    let commitment = std::fs::read_to_string(&commitment_path)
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
        let bytes = std::fs::read(&canonical)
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
    let operational = operational_write_rules(root, store, attempt_id)?;
    Ok(tracked_dirty_paths(root, head)?
        .into_iter()
        .filter(|path| !operational.iter().any(|rule| rule.matches(path)) && keep(path))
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
pub(crate) fn seam_start_dirty_premise(
    root: &Path,
    held_target: Option<&str>,
) -> Result<Vec<String>, String> {
    let head = crate::agent::artifact::current_git_head(root)?;
    refuse_line_break_paths(dirty_premise_paths(root, &head, None, None, |path| {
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
    let mut files = seam_start_dirty_premise(root, held_target)?;
    for file in seam_start_surface_refusals(root, entry)? {
        if !files.contains(&file) {
            files.push(file);
        }
    }
    Ok(files)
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
pub(crate) fn seam_start_surface_refusals(
    root: &Path,
    entry: &crate::analysis::ClassifiedSeam,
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
    let packet = crate::output::agent_seam_packets::render_agent_seam_packet_json_with_context(
        entry,
        crate::output::agent_seam_packets::PacketCommandContext::Portable,
    );
    let mut policy = edit_cage_policy_from_packet_in(root, &packet, seam_id)?;
    include_resolved_explicit_store_operational_write(
        &mut policy,
        root,
        None,
        None,
        RepairAttemptStoreAccess::Open,
    )?;
    let head = crate::agent::artifact::current_git_head(root)?;
    for path in trusted_head_surface_violations(root, &policy, &[], &head)? {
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
    let hazards = crate::edit_cage::path_commit_hazards(root, violations);
    if !hazards.is_empty() {
        let root_display = bound_root(&root.to_string_lossy());
        let unsafe_commit = crate::app::path_commit_unsafe(&root_display, &hazards);
        return format!(
            "ripr repair needs your source changes committed first, so it can tell your new test apart from them. Uncommitted: {}. No commit ripr can print records your files as they are: {}. Inspect them with `{}`, then {} before retrying this repair. Nothing was started.",
            violations.join(", "),
            unsafe_commit.reasons,
            unsafe_commit.inspect,
            unsafe_commit.remedy,
        );
    }
    let first = violations.first().map(String::as_str).unwrap_or_default();
    format!(
        "ripr repair needs your source changes committed first, so it can tell your new test apart from them. Uncommitted: {}. Commit them (for example `git commit -- {first}`) or restore them, then rerun `{restart}`. A test file you are still editing is fine. Nothing was started.",
        violations.join(", "),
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
    match std::fs::read_to_string(&candidate_path) {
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
    let tracked = tracked_dirty_paths(root, head)?;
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
mod tests {
    use super::*;

    #[test]
    fn explicit_store_traversal_refusal_names_the_flag() -> Result<(), String> {
        let id = RepairAttemptId::parse("repair-attempt-aaaaaaaaaaaaaaaaaaaaaaaa".to_string())?;
        let refused = explicit_store_locator(Path::new("."), Some(Path::new("../x")), Some(&id));
        let Err(message) = refused else {
            return Err("a traversing --store must be refused".to_string());
        };
        assert!(message.contains("--store ../x is refused"), "{message}");
        assert!(message.contains("pass --store naming"), "{message}");
        Ok(())
    }
    use crate::testing::fixture_git::fixture_git_ok as run_git;
    use crate::testing::verify_fixture::{mint_bound_receipt, mint_bound_receipt_pair};

    fn test_root(label: &str) -> Result<PathBuf, String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("test clock failed: {error}"))?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ripr-repair-attempt-{label}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root)
            .map_err(|error| format!("create {} failed: {error}", root.display()))?;
        root.canonicalize()
            .map_err(|error| format!("canonicalize {} failed: {error}", root.display()))
    }

    fn sample_manifest(root: &Path) -> Result<RepairAttemptManifest, String> {
        let attempt_id = repair_attempt_id_from_parts(
            &display_path(root),
            "seam:sample",
            "0123456789abcdef0123456789abcdef01234567",
            1,
            2,
            3,
        )?;
        let next_command = format!(
            "ripr agent repair --root . --attempt {} --phase after",
            attempt_id.as_str()
        );
        Ok(RepairAttemptManifest {
            schema_version: REPAIR_ATTEMPT_SCHEMA_VERSION.to_string(),
            kind: "repair_attempt".to_string(),
            repair_attempt_id: attempt_id,
            state: RepairAttemptState::AwaitingEdit,
            root: display_path(root),
            repository_head: "0123456789abcdef0123456789abcdef01234567".to_string(),
            producer_version: env!("CARGO_PKG_VERSION").to_string(),
            seam_id: "seam:sample".to_string(),
            gap_binding: None,
            created_unix_ms: 1,
            artifacts: vec![RepairAttemptArtifact {
                role: "before_snapshot".to_string(),
                path: "target/ripr/repair-attempts/sample/artifacts/before.json".to_string(),
                sha256: "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                    .to_string(),
                bytes: 2,
            }],
            next_command,
            limitations: Vec::new(),
            non_claims: vec!["not merge authority".to_string()],
            after: None,
            focused_receipt_evaluation: None,
            last_after_refusal: None,
            after_refusal_count: 0,
            after_refusal_history: Vec::new(),
            terminal_artifacts: Vec::new(),
            store: None,
        })
    }

    fn prepared_store(root: &Path) -> Result<RepairAttemptStoreRef, String> {
        resolve_store(root, None, RepairAttemptStoreAccess::Prepare)
    }

    /// #8726: a manifest written before the count existed carries one refusal
    /// only in `last_after_refusal`. The count and history seed from it before
    /// the first append, so the budget does not undercount by one.
    #[test]
    fn legacy_manifest_refusal_seeds_count_and_history_before_the_first_append()
    -> Result<(), String> {
        let root = test_root("legacy-refusal-seed")?;
        let manifest = sample_manifest(&root)?;
        let mut json = serde_json::to_value(&manifest).map_err(|error| error.to_string())?;
        let object = json.as_object_mut().ok_or("manifest is not an object")?;
        object.insert(
            "last_after_refusal".to_string(),
            serde_json::json!({"reason": "legacy refusal", "repository_head": null, "recorded_unix_ms": 7}),
        );
        for field in ["after_refusal_count", "after_refusal_history"] {
            if object.remove(field).is_some() {
                return Err(format!("a fresh manifest should omit `{field}`"));
            }
        }
        let mut legacy: RepairAttemptManifest =
            serde_json::from_value(json).map_err(|error| error.to_string())?;
        if after_refusal_total(&legacy) != 1 || after_refusal_budget_exhausted(&legacy) {
            return Err("a legacy manifest holds exactly one known refusal".to_string());
        }
        push_after_refusal(
            &mut legacy,
            RepairAttemptAfterRefusal {
                reason: "second".to_string(),
                repository_head: None,
                recorded_unix_ms: 8,
            },
        );
        let reasons = legacy
            .after_refusal_history
            .iter()
            .map(|refusal| refusal.reason.as_str())
            .collect::<Vec<_>>();
        if legacy.after_refusal_count != 2 || reasons != ["legacy refusal", "second"] {
            return Err(format!(
                "legacy refusal was not seeded: {} {reasons:?}",
                legacy.after_refusal_count
            ));
        }
        validate_manifest(&legacy)?;
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn repair_attempt_id_has_a_closed_shape() -> Result<(), String> {
        let id = repair_attempt_id_from_parts(
            "/repo",
            "seam:sample",
            "0123456789abcdef0123456789abcdef01234567",
            1,
            2,
            3,
        )?;
        if id.as_str().len() != REPAIR_ATTEMPT_ID_PREFIX.len() + REPAIR_ATTEMPT_ID_HEX_LEN {
            return Err(format!("unexpected repair attempt ID: {}", id.as_str()));
        }
        if RepairAttemptId::parse("attempt-not-valid").is_ok() {
            return Err("invalid repair attempt ID was accepted".to_string());
        }
        Ok(())
    }

    #[test]
    fn packet_policy_selects_exact_seam_and_rejects_wrong_selection() -> Result<(), String> {
        let packet = serde_json::json!({
            "packets": [
                {"seam_id": "other", "allowed_edit_surface": ["tests/other.rs"], "forbidden_files": []},
                {"seam_id": "seam:sample", "allowed_edit_surface": ["tests/target.rs"], "forbidden_files": []}
            ]
        });
        let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
        let selected = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
        let selected = serde_json::to_value(selected).map_err(|error| error.to_string())?;
        if !selected.to_string().contains("tests/target.rs") {
            return Err("packet policy selected the wrong seam".to_string());
        }
        if edit_cage_policy_from_packet(&rendered, "missing-seam").is_ok() {
            return Err("packet policy accepted a missing seam".to_string());
        }
        Ok(())
    }

    const TS_GAP: &str = "gap:typescript:typescript_preview:1a2b3c4d";

    fn typescript_gap_packet(edit_target: &str) -> Result<String, String> {
        serde_json::to_string(&serde_json::json!({
            "packets": [{
                "seam_id": TS_GAP,
                "allowed_edit_surface": [edit_target],
                "forbidden_files": ["src/pricing.ts"],
                "recommended_test": {"file": edit_target, "name": "test/pricing.test.ts::discounts"}
            }]
        }))
        .map_err(|error| error.to_string())
    }

    /// #9103: a gap-bound TypeScript packet names the canonical gap as its
    /// seam id; the cage binds to exactly that packet and its test file.
    #[test]
    fn cage_policy_binds_a_typescript_gap_packet_to_its_test_file() -> Result<(), String> {
        // The `.spec.ts` file-name convention is a test surface only when
        // the TypeScript adapter is compiled in.
        let mut targets = vec!["test/pricing.test.ts"];
        #[cfg(feature = "lang-typescript")]
        targets.push("src/pricing.spec.ts");
        for target in targets {
            let policy = edit_cage_policy_from_packet(&typescript_gap_packet(target)?, TS_GAP)?;
            if policy.selected_target.path() != target || policy.inline_test_module_target {
                return Err(format!("cage did not bind {target}: {policy:?}"));
            }
        }
        // A different gap id selects no packet.
        if edit_cage_policy_from_packet(
            &typescript_gap_packet("test/pricing.test.ts")?,
            "gap:typescript:typescript_preview:ffffffff",
        )
        .is_ok()
        {
            return Err("a foreign gap id selected the packet".to_string());
        }
        Ok(())
    }

    #[test]
    fn cage_policy_refuses_typescript_gap_packets_aimed_at_production_or_non_test_files()
    -> Result<(), String> {
        for target in ["src/pricing.ts", "docs/pricing.md", "package.json"] {
            let error = match edit_cage_policy_from_packet(&typescript_gap_packet(target)?, TS_GAP)
            {
                Err(error) => error,
                Ok(_) => return Err(format!("{target} constructed a cage policy")),
            };
            if !error.contains("is not a test surface") {
                return Err(format!("{target}: unexpected refusal: {error}"));
            }
        }
        Ok(())
    }

    /// #9103: the gap marker is additive. A seam-bound manifest keeps its
    /// exact bytes (no `gap_binding` key); a gap-bound one round-trips it.
    #[test]
    fn gap_binding_is_additive_and_round_trips_in_the_manifest() -> Result<(), String> {
        let root = test_repo_root("gap-binding-round-trip")?;
        let seam_bound = sample_manifest(&root)?;
        let seam_json =
            serde_json::to_string_pretty(&seam_bound).map_err(|error| error.to_string())?;
        if seam_json.contains("gap_binding") {
            return Err(format!(
                "a seam-bound manifest grew a gap marker:\n{seam_json}"
            ));
        }
        let reread: RepairAttemptManifest =
            serde_json::from_str(&seam_json).map_err(|error| error.to_string())?;
        if reread != seam_bound {
            return Err("seam-bound manifest did not round-trip".to_string());
        }

        let mut gap_bound = seam_bound.clone();
        gap_bound.seam_id = TS_GAP.to_string();
        gap_bound.gap_binding = Some(RepairAttemptGapBinding {
            base: "HEAD~1".to_string(),
            base_commit: Some("a".repeat(40)),
        });
        let gap_json =
            serde_json::to_string_pretty(&gap_bound).map_err(|error| error.to_string())?;
        if !gap_json.contains("\"gap_binding\": {\n    \"base\": \"HEAD~1\",\n    \"base_commit\": \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n  }") {
            return Err(format!("gap marker not serialized:\n{gap_json}"));
        }
        let reread: RepairAttemptManifest =
            serde_json::from_str(&gap_json).map_err(|error| error.to_string())?;
        if reread != gap_bound {
            return Err("gap-bound manifest did not round-trip".to_string());
        }
        // The marker is part of the immutable before commitment.
        if manifest_before_bytes(&seam_bound)? == manifest_before_bytes(&gap_bound)? {
            return Err("the before commitment ignores the gap marker".to_string());
        }
        // Unknown marker fields stay refused.
        let forged = gap_json.replace("\"base\"", "\"base\": \"HEAD~1\", \"extra\"");
        if serde_json::from_str::<RepairAttemptManifest>(&forged).is_ok() {
            return Err("an unknown gap marker field was accepted".to_string());
        }
        Ok(())
    }

    /// #9103 review: a gap marker needs a non-empty base and, when present, a
    /// full lowercase `base_commit`; an absent one stays valid (legacy C2a).
    #[test]
    fn gap_binding_validation_refuses_malformed_base_and_commit() -> Result<(), String> {
        let root = test_repo_root("gap-binding-validation")?;
        let mut manifest = sample_manifest(&root)?;
        manifest.seam_id = TS_GAP.to_string();
        let check = |manifest: &mut RepairAttemptManifest, base: &str, commit: Option<&str>| {
            manifest.gap_binding = Some(RepairAttemptGapBinding {
                base: base.to_string(),
                base_commit: commit.map(str::to_string),
            });
            validate_manifest(manifest).is_ok()
        };
        if !check(&mut manifest, "HEAD~1", Some(&"a".repeat(40))) {
            return Err("a well-formed gap binding was refused".to_string());
        }
        if !check(&mut manifest, "HEAD~1", None) {
            return Err("a legacy gap binding without base_commit was refused".to_string());
        }
        for (base, commit) in [
            ("", Some("a".repeat(40))),
            ("  ", None),
            ("HEAD~1", Some("a".repeat(39))),
            ("HEAD~1", Some("A".repeat(40))),
            ("HEAD~1", Some("g".repeat(40))),
            ("HEAD~1", Some(String::new())),
        ] {
            if check(&mut manifest, base, commit.as_deref()) {
                return Err(format!(
                    "malformed gap binding accepted: {base:?} {commit:?}"
                ));
            }
        }
        Ok(())
    }

    /// #9103: recovery narration for a gap-bound attempt names `--gap-id` and
    /// `--base`, never a `--seam-id` the Rust inventory cannot resolve.
    #[test]
    fn gap_bound_recovery_text_names_the_gap_start_not_a_seam() -> Result<(), String> {
        let recovery = diverged_head_recovery_for_subject(
            ".",
            "attempt-1",
            TS_GAP,
            "aaaa",
            "bbbb",
            "",
            Some("HEAD~1"),
        );
        let text = recovery.lines().join("\n");
        if text.contains("--seam-id")
            || !text.contains(&format!(
                "--gap-id {TS_GAP} --base {} --root",
                shell_arg("HEAD~1")
            ))
        {
            return Err(format!("recovery is not gap-bound: {text}"));
        }
        // The gap-bound reset reruns the real after phase; the stale "not
        // available yet" manual-verify wording is gone.
        if text.contains("not available yet")
            || text.contains("ripr agent verify --gap-id")
            || !text.contains("--attempt attempt-1 --phase after")
            || text.contains("--store")
        {
            return Err(format!("gap-bound reset is not the real rerun: {text}"));
        }
        // Seam-bound recovery is unchanged.
        let seam = diverged_head_recovery(".", "attempt-1", "seam-1", "aaaa", "bbbb", "");
        if !seam.restart.contains("--seam-id seam-1") || seam.restart.contains("--gap-id") {
            return Err(format!("seam recovery changed: {}", seam.restart));
        }
        Ok(())
    }

    #[test]
    fn cage_policy_refuses_a_non_test_selected_edit_target_before_any_cage() -> Result<(), String> {
        // A gap route's path-shaped `target_file` (`src/...`) can arrive as
        // the packet's allowed surface; the positive test-surface gate must
        // refuse a non-Rust production file with a named diagnostic before
        // any cage policy exists. A production Rust file is the one exception
        // (#5210), and only as an inline-module-confined target (below).
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "allowed_edit_surface": ["src/production.py"],
            "forbidden_files": []
        });
        let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
        let error = match edit_cage_policy_from_packet(&rendered, "seam:sample") {
            Err(error) => error,
            Ok(_) => {
                return Err(
                    "a production selected edit target constructed a cage policy".to_string(),
                );
            }
        };
        for needle in [
            "src/production.py",
            "is not a test surface",
            "no allowed-files list is built",
        ] {
            if !error.contains(needle) {
                return Err(format!("refusal did not name `{needle}`: {error}"));
            }
        }
        // The recommended-test construction route is gated identically.
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "recommended_test": { "file": "src/production.py" }
        });
        let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
        if edit_cage_policy_from_packet(&rendered, "seam:sample").is_ok() {
            return Err("a production recommended test constructed a cage policy".to_string());
        }
        Ok(())
    }

    /// A forbidden production file named `a\b.rs` on Unix no longer refuses
    /// the whole policy: its rule is the path Git reports for that file. A
    /// path that may be edited keeps refusing (#15908).
    #[cfg(unix)]
    #[test]
    fn cage_policy_forbids_a_backslash_named_file_by_its_own_path() -> Result<(), String> {
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "allowed_edit_surface": ["tests/pricing.rs"],
            "forbidden_files": ["src/a%5Cb.rs"]
        });
        let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
        let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
        let forbidden = policy.forbidden_paths.first().map(|rule| rule.path());
        if forbidden != Some("src/a\\b.rs") {
            return Err(format!("forbidden rule names another file: {forbidden:?}"));
        }
        let rule = policy
            .forbidden_paths
            .first()
            .ok_or_else(|| "no forbidden rule".to_string())?;
        if !rule.matches("src/a\\b.rs") || rule.matches("src/a/b.rs") {
            return Err("the rule must match its own file only".to_string());
        }
        Ok(())
    }

    /// A packet spells paths in stable path text, so a literal `%` in a file
    /// name arrives as `%25`. The cage rules and the baseline capture need
    /// the native name: `src/a%25b.rs` names no file on disk.
    #[test]
    fn cage_policy_decodes_a_percent_escaped_packet_path() -> Result<(), String> {
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "allowed_edit_surface": ["src/a%25b.rs"],
            "forbidden_files": ["src/c%25d.rs"],
            "recommended_test": { "file": "src/a%25b.rs", "target_kind": "new_inline_test_module" }
        });
        let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
        let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
        if policy.selected_target.path() != "src/a%b.rs"
            || !policy.inline_test_module_target
            || policy.allowed_edit_surface.first().map(|rule| rule.path()) != Some("src/a%b.rs")
            || policy.forbidden_paths.first().map(|rule| rule.path()) != Some("src/c%d.rs")
            || policy
                .new_test_proposal
                .as_ref()
                .map(|proposal| proposal.file.as_str())
                != Some("src/a%b.rs")
        {
            return Err(format!("packet path was not decoded: {policy:?}"));
        }
        // An escaped backslash is a literal file-name byte, not a separator:
        // it refuses instead of naming `tests/a/b.rs`.
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "allowed_edit_surface": ["tests/a%5Cb.rs"],
            "forbidden_files": []
        });
        let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
        match edit_cage_policy_from_packet(&rendered, "seam:sample") {
            Err(error)
                if error.contains("backslash")
                    && error.contains(
                        "rename the file to remove the backslash, then regenerate the packet",
                    ) => {}
            other => return Err(format!("escaped backslash was not refused: {other:?}")),
        }
        // A name that is not UTF-8 (only Unix can spell one) refuses with the
        // same recovery: rename, then regenerate the packet.
        #[cfg(unix)]
        {
            let packet = serde_json::json!({
                "seam_id": "seam:sample",
                "allowed_edit_surface": ["tests/a%FFb.rs"],
                "forbidden_files": []
            });
            let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
            match edit_cage_policy_from_packet(&rendered, "seam:sample") {
                Err(error)
                    if error.contains("does not name a UTF-8 path")
                        && error.contains(
                            "rename the file to a UTF-8 name, then regenerate the packet",
                        ) => {}
                other => return Err(format!("non-UTF-8 packet path was not refused: {other:?}")),
            }
        }
        // A gap-ledger packet (TypeScript, Python) carries native spellings:
        // a literal `%25` in its test file name stays as written.
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "source": "gap_decision_ledger",
            "allowed_edit_surface": ["tests/a%25.test.ts"],
            "forbidden_files": []
        });
        let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
        let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
        if policy.selected_target.path() != "tests/a%25.test.ts" {
            return Err(format!("gap-ledger packet path was decoded: {policy:?}"));
        }
        // The envelope's marker alone keeps the inner packet's spelling.
        let inner = serde_json::json!({
            "seam_id": "seam:sample",
            "allowed_edit_surface": ["tests/a%25.test.ts"],
            "forbidden_files": []
        });
        let envelope = serde_json::json!({
            "source": "gap_decision_ledger",
            "packets": [inner],
        });
        let rendered = serde_json::to_string(&envelope).map_err(|error| error.to_string())?;
        let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
        if policy.selected_target.path() != "tests/a%25.test.ts" {
            return Err(format!("gap-ledger envelope path was decoded: {policy:?}"));
        }
        // A Rust gap-ledger record carries stable path text, so it decodes.
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "source": "gap_decision_ledger",
            "language": "rust",
            "allowed_edit_surface": ["tests/100%25.rs"],
            "forbidden_files": []
        });
        let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
        let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
        if policy.selected_target.path() != "tests/100%.rs" {
            return Err(format!(
                "Rust gap-ledger packet path was not decoded: {policy:?}"
            ));
        }
        // A test-surface path in the recommended-test form decodes too.
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "recommended_test": { "file": "tests/100%25.rs" }
        });
        let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
        let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
        if policy.selected_target.path() != "tests/100%.rs" || policy.inline_test_module_target {
            return Err(format!("recommended test path was not decoded: {policy:?}"));
        }
        Ok(())
    }

    /// #5210: a production Rust file may be the selected target only as an
    /// inline-module-confined target, which the baseline capture and the
    /// after-phase region validator then enforce. It never widens to a second
    /// allowed path, and a test-surface target is never confined.
    #[test]
    fn cage_policy_confines_a_production_rust_target_to_its_inline_test_module()
    -> Result<(), String> {
        for packet in [
            serde_json::json!({
                "seam_id": "seam:sample",
                "allowed_edit_surface": ["src/lib.rs"],
                "forbidden_files": []
            }),
            serde_json::json!({
                "seam_id": "seam:sample",
                "recommended_test": { "file": "src/lib.rs" }
            }),
        ] {
            let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
            let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
            if !policy.inline_test_module_target || policy.selected_target.path() != "src/lib.rs" {
                return Err(format!(
                    "production Rust target was not confined: {policy:?}"
                ));
            }
        }
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "allowed_edit_surface": ["tests/pricing.rs"],
            "forbidden_files": []
        });
        let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
        if edit_cage_policy_from_packet(&rendered, "seam:sample")?.inline_test_module_target {
            return Err("a test-surface target must not be inline-confined".to_string());
        }
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "allowed_edit_surface": ["src/lib.rs", "src/other.rs"],
            "forbidden_files": []
        });
        let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
        match edit_cage_policy_from_packet(&rendered, "seam:sample") {
            Err(error) if error.contains("src/other.rs") => Ok(()),
            other => Err(format!(
                "a second production path must stay refused, got {other:?}"
            )),
        }
    }

    #[test]
    fn cage_policy_proceeds_for_test_surface_selected_edit_targets() -> Result<(), String> {
        // A focused test file under `tests/` proceeds, and so does a
        // test-surface helper: the `tests` path component is the positive
        // signal, independent of the file-name convention. TypeScript
        // conventions are accepted only when that adapter is compiled.
        let mut targets = vec!["tests/pricing.rs", "tests/helpers/mod.rs", "test/smoke.py"];
        #[cfg(feature = "lang-typescript")]
        {
            targets.push("src/cart.test.ts");
            targets.push("src/__tests__/Header.tsx");
        }
        for target in targets {
            let packet = serde_json::json!({
                "seam_id": "seam:sample",
                "allowed_edit_surface": [target],
                "forbidden_files": []
            });
            let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
            let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")
                .map_err(|error| format!("test target `{target}` was refused: {error}"))?;
            if policy.selected_target.path() != target {
                return Err(format!(
                    "selected target `{}` does not match `{target}`",
                    policy.selected_target.path()
                ));
            }
            // A Rust repair runs Cargo: its build directory and the
            // workspace-root lockfile it may generate are declared build
            // state. A Python repair declares neither.
            let rust = target.ends_with(".rs");
            let expected_lockfile = if rust {
                Some(crate::edit_cage::CagePathRule::exact(
                    CARGO_WORKSPACE_LOCKFILE,
                )?)
            } else {
                None
            };
            if policy.untracked_build_lockfile != expected_lockfile
                || policy.ignored_build_output.is_some() != rust
            {
                return Err(format!(
                    "`{target}` declared build state {:?} / {:?}",
                    policy.untracked_build_lockfile, policy.ignored_build_output
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn cage_policy_includes_explicit_store_outside_target_ripr() -> Result<(), String> {
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "allowed_edit_surface": ["tests/target.rs"],
            "forbidden_files": []
        });
        let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
        let mut covered = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
        include_explicit_store_operational_write(
            &mut covered,
            Path::new("/repo"),
            Some(Path::new("target/ripr/alt-attempts")),
            None,
        )?;
        if covered.expected_operational_writes.len() != 1
            || covered.expected_operational_writes[0].path() != "target/ripr"
        {
            return Err(format!(
                "store under target/ripr must stay covered by the existing subtree: {:?}",
                covered
                    .expected_operational_writes
                    .iter()
                    .map(crate::edit_cage::CagePathRule::path)
                    .collect::<Vec<_>>()
            ));
        }

        let attempt = RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567")?;
        let mut outside = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
        include_explicit_store_operational_write(
            &mut outside,
            Path::new("/repo"),
            Some(Path::new(".ripr/attempts")),
            Some(&attempt),
        )?;
        let scoped = format!(".ripr/attempts/{}", attempt.as_str());
        let paths = outside
            .expected_operational_writes
            .iter()
            .map(crate::edit_cage::CagePathRule::path)
            .collect::<Vec<_>>();
        if !paths.contains(&"target/ripr") || !paths.contains(&scoped.as_str()) {
            return Err(format!(
                "explicit store outside target/ripr must be an operational write: {paths:?}"
            ));
        }
        if !outside.allows_path(&format!("{scoped}/attempt.json")) {
            return Err(
                "explicit store attempt path was not admitted as an operational write".to_string(),
            );
        }
        if outside.allows_path(".ripr/attempts/other-attempt/attempt.json") {
            return Err(
                "explicit store operational write covered the whole store subtree".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn diverged_head_recovery_repeats_explicit_store_on_follow_up_commands() -> Result<(), String> {
        let recovery = diverged_head_recovery(
            ".",
            "repair-attempt-0123456789abcdef01234567",
            "seam:sample",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            " --store .ripr/attempts",
        );
        for line in recovery.lines() {
            if line.contains("ripr agent repair") && !line.contains("--store .ripr/attempts") {
                return Err(format!("recovery command lost --store: {line}"));
            }
        }
        if !recovery.reset.contains("--phase after")
            || !recovery.restart.contains("--phase before")
            || !recovery.reset.contains("--store .ripr/attempts")
            || !recovery.restart.contains("--store .ripr/attempts")
        {
            return Err(format!(
                "diverged recovery lost store identity: reset={} restart={}",
                recovery.reset, recovery.restart
            ));
        }
        Ok(())
    }

    #[test]
    fn after_phase_not_awaiting_error_names_explicit_store() -> Result<(), String> {
        let root = test_root("after-store")?;
        let mut manifest = sample_manifest(&root)?;
        manifest.state = RepairAttemptState::ReadyToFinish;
        manifest.after = Some(RepairAttemptAfter {
            attempt_id: manifest.repair_attempt_id.clone(),
            repository_head: manifest.repository_head.clone(),
            delta_sha256: "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                .to_string(),
            delta_binding: None,
            receipt_projection_predecessor: None,
            focused_result: None,
            packet_sha256:
                "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                    .to_string(),
            line_ending_only_paths: Vec::new(),
            current: true,
            verdict: crate::edit_cage::EditCageVerdict {
                status: crate::edit_cage::EditCageVerdictStatus::Compliant,
                changed_paths: Vec::new(),
                violations: Vec::new(),
            },
        });
        manifest.store = Some(RepairAttemptStoreIdentity {
            schema_version: store::REPAIR_ATTEMPT_STORE_SCHEMA_VERSION.to_string(),
            location_class: store::RepairAttemptStoreLocationClass::ExplicitRepository,
            locator: ".ripr/attempts".to_string(),
        });
        let error = after_phase_not_awaiting_error(".", &manifest);
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        if !error.contains("--store") || !error.contains(".ripr/attempts") {
            return Err(format!("finished-attempt recovery lost --store: {error}"));
        }
        let expected_receipt = format!(".ripr/attempts/{}", manifest.repair_attempt_id.as_str());
        if !error.contains(&expected_receipt) {
            return Err(format!(
                "finished-attempt recovery named the wrong retained receipt directory: {error}"
            ));
        }
        if !error.contains("ripr agent status") || !error.contains("--phase before") {
            return Err(format!(
                "finished-attempt recovery lost follow-up commands: {error}"
            ));
        }
        Ok(())
    }

    #[test]
    fn repair_attempt_schema_carries_terminal_after_contract() -> Result<(), String> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../schemas/ripr/repair-attempt.schema.json");
        let schema: serde_json::Value = serde_json::from_slice(
            &std::fs::read(&path).map_err(|error| format!("read schema failed: {error}"))?,
        )
        .map_err(|error| format!("decode schema failed: {error}"))?;
        let states = schema["properties"]["state"]["enum"]
            .as_array()
            .ok_or_else(|| "schema state enum missing".to_string())?;
        for state in [
            "awaiting_edit",
            "ready_to_finish",
            "stale",
            "incomparable",
            "failed",
        ] {
            if !states.iter().any(|value| value == state) {
                return Err(format!("schema omitted state {state}"));
            }
        }
        if schema["$defs"]["after"].is_null() {
            return Err("schema omitted terminal after definition".to_string());
        }
        let required = schema["$defs"]["after"]["required"]
            .as_array()
            .ok_or_else(|| "schema after required list missing".to_string())?;
        if !required.iter().any(|value| value == "attempt_id") {
            return Err("schema after omitted durable attempt_id".to_string());
        }
        let versions = schema["$defs"]["after"]["properties"]["delta_binding"]["enum"]
            .as_array()
            .ok_or_else(|| "schema delta binding enum missing".to_string())?;
        if !versions.iter().any(|value| value == "path-state-v1")
            || !versions.iter().any(serde_json::Value::is_null)
        {
            return Err("schema does not admit the current and legacy binding forms".to_string());
        }
        let witness =
            &schema["$defs"]["after"]["properties"]["receipt_projection_predecessor"]["anyOf"][1];
        if witness["additionalProperties"] != false
            || witness["properties"]["kind"]["enum"] != serde_json::json!(["added", "modified"])
            || witness["required"] != serde_json::json!(["attempt_id", "kind", "executable"])
            || required
                .iter()
                .any(|value| value == "receipt_projection_predecessor")
        {
            return Err(
                "schema must carry the optional exact receipt predecessor contract".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn manifest_write_is_atomic_and_round_trips() -> Result<(), String> {
        let root = test_root("manifest")?;
        let manifest = sample_manifest(&root)?;
        let path = write_repair_attempt_manifest(&prepared_store(&root)?, &manifest)?;
        let raw = std::fs::read_to_string(&path)
            .map_err(|error| format!("read {} failed: {error}", path.display()))?;
        let decoded: RepairAttemptManifest = serde_json::from_str(&raw)
            .map_err(|error| format!("decode repair attempt manifest failed: {error}"))?;
        if decoded != manifest {
            return Err("repair attempt manifest changed during round trip".to_string());
        }
        let mut unknown_top_level = serde_json::to_value(&manifest)
            .map_err(|error| format!("encode manifest for unknown-field test failed: {error}"))?;
        unknown_top_level["unexpected"] = serde_json::Value::Bool(true);
        if serde_json::from_value::<RepairAttemptManifest>(unknown_top_level).is_ok() {
            return Err("manifest decoder accepted an unknown top-level field".to_string());
        }
        let mut unknown_artifact = serde_json::to_value(&manifest)
            .map_err(|error| format!("encode artifact for unknown-field test failed: {error}"))?;
        unknown_artifact["artifacts"][0]["unexpected"] = serde_json::Value::Bool(true);
        if serde_json::from_value::<RepairAttemptManifest>(unknown_artifact).is_ok() {
            return Err("manifest decoder accepted an unknown artifact field".to_string());
        }
        let leftovers = std::fs::read_dir(
            path.parent()
                .ok_or_else(|| "repair attempt manifest has no parent directory".to_string())?,
        )
        .map_err(|error| format!("read manifest directory failed: {error}"))?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains("tmp-"))
        .count();
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        if leftovers != 0 {
            return Err(format!(
                "atomic manifest write left {leftovers} temporary files"
            ));
        }
        Ok(())
    }

    #[test]
    fn staged_artifacts_are_isolated_and_digest_bound() -> Result<(), String> {
        let root = test_root("artifacts")?;
        let source = root.join("before.json");
        std::fs::write(&source, b"{}")
            .map_err(|error| format!("write {} failed: {error}", source.display()))?;
        let manifest = sample_manifest(&root)?;
        let attempt_directory = repair_attempt_directory(&root, &manifest.repair_attempt_id);
        let artifacts = stage_before_artifacts(
            &root,
            &attempt_directory,
            &[BeforeArtifactSource {
                role: "before_snapshot",
                path: &source,
            }],
        )?;
        if artifacts.len() != 1
            || artifacts[0].bytes != 2
            || artifacts[0].sha256 != sha256_bytes(b"{}")
            || !root.join(&artifacts[0].path).is_file()
        {
            return Err(format!("unexpected staged artifact: {artifacts:?}"));
        }
        let staging_leftovers = std::fs::read_dir(&attempt_directory)
            .map_err(|error| format!("read attempt directory failed: {error}"))?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains("tmp-"))
            .count();
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        if staging_leftovers != 0 {
            return Err(format!(
                "staging left {staging_leftovers} temporary entries in the attempt directory"
            ));
        }
        Ok(())
    }

    #[test]
    fn repair_attempt_id_rejects_uppercase_and_preserves_value() -> Result<(), String> {
        let canonical = "repair-attempt-0123456789abcdef01234567";
        let parsed = RepairAttemptId::parse(canonical)?;
        if parsed.as_str() != canonical {
            return Err(format!(
                "repair attempt ID was rewritten during parse: {}",
                parsed.as_str()
            ));
        }
        if RepairAttemptId::parse("repair-attempt-0123456789ABCDEF01234567").is_ok() {
            return Err("uppercase repair attempt ID was accepted".to_string());
        }
        if RepairAttemptId::parse("repair-attempt-0123456789abcdef0123456").is_ok() {
            return Err("short repair attempt ID was accepted".to_string());
        }
        Ok(())
    }

    type ManifestMutation = (&'static str, fn(&mut RepairAttemptManifest));

    #[test]
    fn validate_manifest_accepts_sample_and_rejects_each_schema_invariant() -> Result<(), String> {
        let root = test_root("validate")?;
        validate_manifest(&sample_manifest(&root)?)
            .map_err(|error| format!("sample manifest was rejected: {error}"))?;
        let cases: Vec<ManifestMutation> = vec![
            ("schema_version is not 0.1", |manifest| {
                manifest.schema_version = "9.9".to_string();
            }),
            ("kind is not repair_attempt", |manifest| {
                manifest.kind = "repair_attempts".to_string();
            }),
            ("repair_attempt_id has uppercase hex", |manifest| {
                manifest.repair_attempt_id =
                    RepairAttemptId("repair-attempt-0123456789ABCDEF01234567".to_string());
            }),
            ("repair_attempt_id has wrong length", |manifest| {
                manifest.repair_attempt_id = RepairAttemptId("repair-attempt-0123".to_string());
            }),
            ("terminal state is missing after", |manifest| {
                manifest.state = RepairAttemptState::ReadyToFinish;
            }),
            ("root is empty", |manifest| {
                manifest.root.clear();
            }),
            ("repository_head is not 40 characters", |manifest| {
                manifest.repository_head = "0123".to_string();
            }),
            ("repository_head is not hexadecimal", |manifest| {
                manifest.repository_head = "g".repeat(40);
            }),
            ("producer_version is empty", |manifest| {
                manifest.producer_version.clear();
            }),
            ("seam_id is empty", |manifest| {
                manifest.seam_id.clear();
            }),
            ("artifacts is empty", |manifest| {
                manifest.artifacts.clear();
            }),
            ("next_command is empty", |manifest| {
                manifest.next_command.clear();
            }),
            ("artifact role is blank", |manifest| {
                manifest.artifacts[0].role.clear();
            }),
            ("artifact path is blank", |manifest| {
                manifest.artifacts[0].path.clear();
            }),
            ("artifact role is duplicated", |manifest| {
                let mut duplicate = manifest.artifacts[0].clone();
                duplicate.path =
                    "target/ripr/repair-attempts/sample/artifacts/other.json".to_string();
                manifest.artifacts.push(duplicate);
            }),
            ("artifact path is duplicated", |manifest| {
                let mut duplicate = manifest.artifacts[0].clone();
                duplicate.role = "other_snapshot".to_string();
                manifest.artifacts.push(duplicate);
            }),
            ("artifact sha256 is missing the prefix", |manifest| {
                manifest.artifacts[0].sha256 =
                    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string();
            }),
            ("artifact sha256 has the wrong length", |manifest| {
                manifest.artifacts[0].sha256 = "sha256:0123".to_string();
            }),
            ("artifact sha256 has uppercase hex", |manifest| {
                manifest.artifacts[0].sha256 = format!("sha256:{}", "A".repeat(64));
            }),
            ("limitations entry is empty", |manifest| {
                manifest.limitations = vec![String::new()];
            }),
            ("non_claims is empty", |manifest| {
                manifest.non_claims.clear();
            }),
            ("non_claims entry is empty", |manifest| {
                manifest.non_claims = vec![String::new()];
            }),
            ("nested store schema_version is not 0.1", |manifest| {
                manifest.store = Some(RepairAttemptStoreIdentity {
                    schema_version: "9.9".to_string(),
                    location_class: store::RepairAttemptStoreLocationClass::ExplicitRepository,
                    locator: "target/ripr/alt-attempts".to_string(),
                });
            }),
        ];
        for (name, mutate) in cases {
            let mut manifest = sample_manifest(&root)?;
            mutate(&mut manifest);
            if validate_manifest(&manifest).is_ok() {
                std::fs::remove_dir_all(&root)
                    .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
                return Err(format!("validate_manifest accepted invalid case: {name}"));
            }
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    fn terminal_artifact(role: &str) -> RepairAttemptArtifact {
        RepairAttemptArtifact {
            role: role.to_string(),
            path: format!("target/ripr/repair-attempts/sample/artifacts/{role}.json"),
            sha256: "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                .to_string(),
            bytes: 2,
        }
    }

    #[test]
    fn a_gap_attempt_accepts_one_optional_focused_result_but_no_other_extra_role()
    -> Result<(), String> {
        let root = test_root("terminal-roles")?;
        let gap_roles = [
            TERMINAL_RECEIPT_ROLE,
            TERMINAL_VERIFY_ROLE,
            TERMINAL_GAP_AFTER_ROLE,
        ];
        let build = |roles: &[&str]| -> Result<RepairAttemptManifest, String> {
            let mut manifest = sample_manifest(&root)?;
            manifest.gap_binding = Some(RepairAttemptGapBinding {
                base: "HEAD~1".to_string(),
                base_commit: Some("0123456789abcdef0123456789abcdef01234567".to_string()),
            });
            manifest.terminal_artifacts = roles.iter().map(|r| terminal_artifact(r)).collect();
            Ok(manifest)
        };
        let mut with_focused = gap_roles.to_vec();
        with_focused.push(TERMINAL_FOCUSED_RUN_ROLE);
        let mut with_foreign = gap_roles.to_vec();
        with_foreign.push("foreign_role");
        let outcome = (|| {
            validate_manifest(&build(&gap_roles)?)
                .map_err(|e| format!("three gap roles refused: {e}"))?;
            validate_manifest(&build(&with_focused)?)
                .map_err(|e| format!("gap roles plus focused result refused: {e}"))?;
            if validate_manifest(&build(&with_foreign)?).is_ok() {
                return Err("a foreign terminal role was accepted".to_string());
            }
            if validate_manifest(&build(&[
                TERMINAL_GAP_AFTER_ROLE,
                TERMINAL_FOCUSED_RUN_ROLE,
            ])?)
            .is_ok()
            {
                return Err("the focused result stood in for a required gap role".to_string());
            }
            Ok(())
        })();
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        outcome
    }

    #[test]
    fn focused_restore_refuses_another_finish_or_committed_evidence() -> Result<(), String> {
        let root = test_repo_root("focused-restore-custody")?;
        let outcome = (|| -> Result<(), String> {
            let prepared = prepare_sample_attempt(&root, "seam:sample", "focused-restore")?;
            let attempt_id = prepared.manifest.repair_attempt_id.clone();
            let resolved = resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;
            let source = "#[test]\nfn focused() {}\n";
            std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
            std::fs::write(root.join("tests/target.rs"), source)
                .map_err(|error| error.to_string())?;
            let focused = FocusedResultIdentity {
                head: crate::agent::artifact::current_git_head(&root)?,
                file: "tests/target.rs".to_string(),
                worktree_digest: crate::edit_cage::inline_test_region::digest_bytes(
                    source.as_bytes(),
                ),
                record: "validated focused record\n".to_string(),
            };
            let after = finish_repair_attempt_with_workflow_backups_from(
                &root,
                None,
                &attempt_id,
                &resolved.packet_path,
                HeadMovement::AdmitDescendantCommits,
                &[],
                Some(&focused),
            )?;
            let mut other = after.clone();
            other
                .focused_result
                .as_mut()
                .ok_or("missing focused custody")?
                .custody
                .push_str("-other");
            if restore_focused_finish_from(&root, None, &attempt_id, &other).is_ok() {
                return Err("restored a different finish".to_string());
            }
            let receipt = root.join("agent-receipt.json");
            let verify = root.join("agent-verify.json");
            let result = root.join("focused-test-result.json");
            std::fs::write(&receipt, b"receipt").map_err(|error| error.to_string())?;
            std::fs::write(&verify, b"verify").map_err(|error| error.to_string())?;
            std::fs::write(&result, focused.record.as_bytes())
                .map_err(|error| error.to_string())?;
            // This isolated custody unit supplies synthetic receipt bytes; seed an
            // accepted outcome solely to exercise retention ownership independently
            // of the real receipt producer's validation.
            let (_, path, mut staged) = open_attempt(&root, None, &attempt_id)?;
            staged.focused_receipt_evaluation = Some(FocusedReceiptEvaluation::Accepted {
                receipt_sha256: sha256_bytes(b"receipt"),
                verify_sha256: sha256_bytes(b"verify"),
            });
            let mut staged_bytes =
                serde_json::to_vec_pretty(&staged).map_err(|error| error.to_string())?;
            staged_bytes.push(b'\n');
            replace_manifest_bytes(&path, &staged_bytes)?;
            let sources = [
                BeforeArtifactSource {
                    role: TERMINAL_RECEIPT_ROLE,
                    path: &receipt,
                },
                BeforeArtifactSource {
                    role: TERMINAL_VERIFY_ROLE,
                    path: &verify,
                },
                BeforeArtifactSource {
                    role: TERMINAL_FOCUSED_RUN_ROLE,
                    path: &result,
                },
            ];
            let (_, first_custody) = retain_terminal_evidence_with_custody_from(
                &root,
                None,
                &attempt_id,
                &sources,
                Some(&after),
            )?;
            let first_custody = first_custody.ok_or("first retention granted no custody")?;
            let (_, reused_custody) = retain_terminal_evidence_with_custody_from(
                &root,
                None,
                &attempt_id,
                &sources,
                Some(&after),
            )?;
            if reused_custody.is_some() {
                return Err("an idempotent second retainer acquired rollback custody".to_string());
            }
            let before = open_attempt(&root, None, &attempt_id)?.2;
            if restore_focused_finish_from(&root, None, &attempt_id, &after).is_ok() {
                return Err("restored over committed terminal evidence".to_string());
            }
            let actual = open_attempt(&root, None, &attempt_id)?.2;
            if actual != before {
                return Err("restore altered the winner's manifest".to_string());
            }
            // Even the original writer loses rollback custody if any other
            // manifest commit lands after its terminal retention.
            let mut changed = actual.clone();
            changed.after_refusal_count = changed.after_refusal_count.saturating_add(1);
            let (_, path, _) = open_attempt(&root, None, &attempt_id)?;
            let mut bytes =
                serde_json::to_vec_pretty(&changed).map_err(|error| error.to_string())?;
            bytes.push(b'\n');
            replace_manifest_bytes(&path, &bytes)?;
            if restore_owned_focused_retention_from(&root, None, &attempt_id, &after, first_custody)
                .is_ok()
            {
                return Err("restored a changed terminal manifest".to_string());
            }
            if open_attempt(&root, None, &attempt_id)?.2 != changed {
                return Err("changed terminal evidence was overwritten".to_string());
            }
            // A finish retained by an older producer has no pending field. Its
            // committed focused artifact remains idempotent, but different bytes
            // must not be substituted on that legacy route either.
            let mut legacy = changed;
            legacy.focused_receipt_evaluation = None;
            legacy
                .after
                .as_mut()
                .ok_or("missing finish")?
                .focused_result = None;
            let (_, path, _) = open_attempt(&root, None, &attempt_id)?;
            let mut bytes =
                serde_json::to_vec_pretty(&legacy).map_err(|error| error.to_string())?;
            bytes.push(b'\n');
            replace_manifest_bytes(&path, &bytes)?;
            let sources = [
                BeforeArtifactSource {
                    role: TERMINAL_RECEIPT_ROLE,
                    path: &receipt,
                },
                BeforeArtifactSource {
                    role: TERMINAL_VERIFY_ROLE,
                    path: &verify,
                },
                BeforeArtifactSource {
                    role: TERMINAL_FOCUSED_RUN_ROLE,
                    path: &result,
                },
            ];
            retain_terminal_evidence_from(&root, None, &attempt_id, &sources)?;
            std::fs::write(&result, "foreign bytes\n").map_err(|error| error.to_string())?;
            if retain_terminal_evidence_from(&root, None, &attempt_id, &sources).is_ok() {
                return Err("legacy re-retention accepted different focused bytes".to_string());
            }
            Ok(())
        })();
        let removed = std::fs::remove_dir_all(&root).map_err(|error| error.to_string());
        outcome?;
        removed
    }

    #[test]
    fn attempt_directory_reservation_is_exclusive() -> Result<(), String> {
        let root = test_root("reserve")?;
        let attempt_id = RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567")?;
        let store = prepared_store(&root)?;
        reserve_attempt_directory(&store, &attempt_id)?;
        let second = reserve_attempt_directory(&store, &attempt_id);
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        match second {
            Err(error) if error.contains("already exists") => Ok(()),
            other => Err(format!(
                "second reservation of the same attempt was not rejected: {other:?}"
            )),
        }
    }

    #[test]
    fn write_bytes_atomic_refuses_to_overwrite_a_destination() -> Result<(), String> {
        let root = test_root("immutable")?;
        let path = root.join("attempt.json");
        write_bytes_atomic(&path, b"first")?;
        let second = write_bytes_atomic(&path, b"second");
        let contents = std::fs::read(&path)
            .map_err(|error| format!("read {} failed: {error}", path.display()))?;
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        if second.is_ok() {
            return Err("immutable repair attempt destination was overwritten".to_string());
        }
        if contents != b"first" {
            return Err("immutable repair attempt destination bytes changed".to_string());
        }
        Ok(())
    }

    #[test]
    fn replace_file_atomically_swaps_in_place_and_fails_without_destroying() -> Result<(), String> {
        let root = test_root("replace")?;
        // An existing destination is replaced in place by the rename itself:
        // no delete step runs, so a reader never observes the path missing
        // and a failed replacement leaves the previous content in place.
        let path = root.join("projection.json");
        replace_file_atomically(&path, b"first")?;
        replace_file_atomically(&path, b"second")?;
        let contents = std::fs::read(&path)
            .map_err(|error| format!("read {} failed: {error}", path.display()))?;
        if contents != b"second" {
            return Err("replace_file_atomically did not swap the destination bytes".to_string());
        }
        // No staging residue: every temporary sibling is cleaned up.
        let residue = std::fs::read_dir(&root)
            .map_err(|error| format!("read {} failed: {error}", root.display()))?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
            .count();
        if residue != 0 {
            return Err(format!("replace_file_atomically left {residue} temp files"));
        }
        // A failed replacement (the destination is a directory, so the rename
        // cannot land) returns an error and does not destroy the destination.
        let blocked = root.join("blocked.json");
        std::fs::create_dir(&blocked)
            .map_err(|error| format!("create blocking directory failed: {error}"))?;
        let result = replace_file_atomically(&blocked, b"unlandable");
        let blocked_still_there = blocked.is_dir();
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        if result.is_ok() {
            return Err("a rename onto a directory destination succeeded".to_string());
        }
        if !blocked_still_there {
            return Err("a failed replacement destroyed the pre-existing destination".to_string());
        }
        Ok(())
    }

    #[test]
    fn failed_begin_leaves_no_orphan_attempt_directory() -> Result<(), String> {
        let root = test_repo_root("orphan")?;
        let missing = root.join("missing-before.json");
        let result = begin_repair_attempt_with(BeginRepairAttemptOptions {
            root: &root,
            root_argument: &root,
            seam_id: "seam:sample",
            sources: &[BeforeArtifactSource {
                role: "before_snapshot",
                path: &missing,
            }],
            expected_repository_head: None,
            next_command_suffix: None,
            store: None,
        });
        if result.is_ok() {
            return Err("begin_repair_attempt accepted a missing artifact source".to_string());
        }
        let attempts_root = root.join(REPAIR_ATTEMPT_DIRECTORY);
        let orphans = std::fs::read_dir(&attempts_root)
            .map_err(|error| format!("read {} failed: {error}", attempts_root.display()))?
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(REPAIR_ATTEMPT_ID_PREFIX)
            })
            .count();
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        if orphans != 0 {
            return Err(format!(
                "failed begin_repair_attempt left {orphans} orphan attempt directories"
            ));
        }
        Ok(())
    }

    #[test]
    fn failed_manifest_write_removes_staged_attempt_and_artifacts() -> Result<(), String> {
        // A real repository: the finalize-path head re-verification must pass
        // so the occupied manifest path is what actually forces the publish
        // failure.
        let root = test_repo_root("publish")?;
        let pinned = crate::agent::artifact::current_git_head_identity(&root)?;
        let attempt_id = RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567")?;
        let store = prepared_store(&root)?;
        let attempt_directory = reserve_attempt_directory(&store, &attempt_id)?;
        let source = root.join("before.json");
        std::fs::write(&source, b"{}")
            .map_err(|error| format!("write {} failed: {error}", source.display()))?;
        // Force the manifest publish to fail after staging succeeds: the
        // manifest destination already exists as a directory, so the
        // exclusive link in write_bytes_atomic fails closed.
        std::fs::create_dir(attempt_directory.join(REPAIR_ATTEMPT_MANIFEST))
            .map_err(|error| format!("create occupied manifest path failed: {error}"))?;
        let result = complete_repair_attempt(
            &store,
            &attempt_directory,
            AttemptPublication {
                root_argument: &root,
                seam_id: "seam:sample",
                repository_identity: pinned,
                expected_repository_head: None,
                created_unix_ms: 1,
                repair_attempt_id: attempt_id,
                sources: &[BeforeArtifactSource {
                    role: "before_snapshot",
                    path: &source,
                }],
                next_command_suffix: None,
                gap_binding: None,
            },
        );
        let attempt_remaining = attempt_directory.exists();
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        if result.is_ok() {
            return Err(
                "complete_repair_attempt published over an occupied manifest path".to_string(),
            );
        }
        if attempt_remaining {
            return Err(
                "failed manifest write left the attempt directory and staged artifacts behind"
                    .to_string(),
            );
        }
        Ok(())
    }

    /// The begin path re-verifies the pinned head identity after staging
    /// (#6822): a pin that predates an A-B-A swap refuses publication even
    /// though the commit comparison alone would pass. The stale pin is
    /// exactly what the pre-staging read passes after a mid-window swap;
    /// movement cannot be injected mid-staging deterministically, so the
    /// test drives the real `complete_repair_attempt` (real staging, real
    /// finalize re-read) with that stale pin.
    #[test]
    fn begin_finalize_refuses_a_stale_pin_after_an_a_b_a_swap() -> Result<(), String> {
        let root = test_repo_root("begin-aba")?;
        let pinned = crate::agent::artifact::current_git_head_identity(&root)?;
        let head = pinned.head.clone();
        // A -> B -> A between the pin read and the finalize re-read.
        run_git(
            &root,
            &[
                "commit",
                "--no-gpg-sign",
                "--allow-empty",
                "-qm",
                "interleaved",
            ],
        )?;
        run_git(&root, &["reset", "-q", "--soft", &head])?;
        if crate::agent::artifact::current_git_head(&root)? != head {
            return Err("the swap setup must return HEAD to the same commit".to_string());
        }
        let attempt_id = RepairAttemptId::parse("repair-attempt-0123456789abcdef01234568")?;
        let store = prepared_store(&root)?;
        let attempt_directory = reserve_attempt_directory(&store, &attempt_id)?;
        let source = root.join("before.json");
        std::fs::write(&source, b"{}")
            .map_err(|error| format!("write {} failed: {error}", source.display()))?;
        let result = complete_repair_attempt(
            &store,
            &attempt_directory,
            AttemptPublication {
                root_argument: &root,
                seam_id: "seam:sample",
                repository_identity: pinned,
                expected_repository_head: None,
                created_unix_ms: 1,
                repair_attempt_id: attempt_id,
                sources: &[BeforeArtifactSource {
                    role: "before_snapshot",
                    path: &source,
                }],
                next_command_suffix: None,
                gap_binding: None,
            },
        );
        let attempt_remaining = attempt_directory.exists();
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        match result {
            Err(error) if error.contains("moved during attempt publication") => {}
            Err(error) => {
                return Err(format!(
                    "stale pin refused with unexpected error: {error:?}"
                ));
            }
            Ok(_) => {
                return Err(
                    "complete_repair_attempt published over a stale pin after an A-B-A swap"
                        .to_string(),
                );
            }
        }
        if attempt_remaining {
            return Err("a refused publish left its attempt directory behind".to_string());
        }
        Ok(())
    }

    #[test]
    fn exact_attempt_selection_survives_same_seam_concurrency() -> Result<(), String> {
        let root = test_repo_root("exact-selection")?;
        let first = prepare_sample_attempt(&root, "seam:sample", "first")?;
        let second = prepare_sample_attempt(&root, "seam:sample", "second")?;

        let exact = resolve_awaiting_repair_attempt(
            &root,
            Some(first.manifest.repair_attempt_id.as_str()),
            None,
        )?;
        if exact.attempt_id != first.manifest.repair_attempt_id
            || exact.seam_id != "seam:sample"
            || !exact
                .before_snapshot_path
                .starts_with(repair_attempt_directory(
                    &root,
                    &first.manifest.repair_attempt_id,
                ))
            || !exact.packet_path.starts_with(repair_attempt_directory(
                &root,
                &first.manifest.repair_attempt_id,
            ))
        {
            return Err(format!(
                "exact attempt resolved the wrong inputs: {exact:?}"
            ));
        }

        let ambiguous = resolve_awaiting_repair_attempt(&root, None, Some("seam:sample"));
        match ambiguous {
            Err(error) if error.contains("found 2") && error.contains("--attempt") => {}
            other => {
                return Err(format!(
                    "same-seam compatibility selection was not rejected: {other:?}"
                ));
            }
        }

        let second_exact = resolve_awaiting_repair_attempt(
            &root,
            Some(second.manifest.repair_attempt_id.as_str()),
            None,
        )?;
        let wrong_packet = finish_repair_attempt(
            &root,
            &first.manifest.repair_attempt_id,
            &second_exact.packet_path,
            HeadMovement::AdmitDescendantCommits,
        );
        match wrong_packet {
            Err(error) if error.contains("retained agent_packet") => {}
            other => {
                return Err(format!(
                    "finish accepted another attempt's retained packet: {other:?}"
                ));
            }
        }

        let test_path = root.join("tests/target.rs");
        let test_parent = test_path
            .parent()
            .ok_or_else(|| "test path has no parent".to_string())?;
        std::fs::create_dir_all(test_parent)
            .map_err(|error| format!("create {} failed: {error}", test_parent.display()))?;
        std::fs::write(&test_path, "#[test]\nfn focused() {}\n")
            .map_err(|error| format!("write {} failed: {error}", test_path.display()))?;

        let after = finish_repair_attempt(
            &root,
            &first.manifest.repair_attempt_id,
            &exact.packet_path,
            HeadMovement::AdmitDescendantCommits,
        )?;
        if after.attempt_id != first.manifest.repair_attempt_id
            || !after.current
            || after.verdict.status != crate::edit_cage::EditCageVerdictStatus::Compliant
        {
            return Err(format!("unexpected exact finish result: {after:?}"));
        }
        let (_, _, first_manifest) = open_attempt(&root, None, &first.manifest.repair_attempt_id)?;
        let (_, _, second_manifest) =
            open_attempt(&root, None, &second.manifest.repair_attempt_id)?;
        if first_manifest.state != RepairAttemptState::ReadyToFinish
            || second_manifest.state != RepairAttemptState::AwaitingEdit
        {
            return Err(format!(
                "exact finish changed the wrong attempt states: first={:?}, second={:?}",
                first_manifest.state, second_manifest.state
            ));
        }

        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    #[test]
    fn expected_head_mismatch_refuses_before_any_attempt_is_published() -> Result<(), String> {
        let root = test_repo_root("head-gate")?;
        let actual_head = crate::agent::artifact::current_git_head(&root)?;
        let source = root.join("before.json");
        std::fs::write(&source, b"{}")
            .map_err(|error| format!("write {} failed: {error}", source.display()))?;

        // The binding's head pin no longer matches the repository HEAD (HEAD
        // moved after the binding was read): the publication refuses with a
        // typed error BEFORE the attempt directory is reserved, so no
        // awaiting_edit attempt from a mismatched tree can survive.
        let drifted_pin = "1111111111111111111111111111111111111111";
        let mismatch = begin_repair_attempt_with(BeginRepairAttemptOptions {
            root: &root,
            root_argument: &root,
            seam_id: "seam:sample",
            sources: &[BeforeArtifactSource {
                role: "before_snapshot",
                path: &source,
            }],
            expected_repository_head: Some(drifted_pin),
            next_command_suffix: None,
            store: None,
        });
        match mismatch {
            Err(error) if error.contains("head moved") => {}
            other => {
                return Err(format!(
                    "a drifted head pin was not refused before publication: {other:?}"
                ));
            }
        }
        let attempts_root = root.join(REPAIR_ATTEMPT_DIRECTORY);
        let survivors = if attempts_root.is_dir() {
            std::fs::read_dir(&attempts_root)
                .map_err(|error| format!("read {} failed: {error}", attempts_root.display()))?
                .filter_map(Result::ok)
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with(REPAIR_ATTEMPT_ID_PREFIX)
                })
                .count()
        } else {
            0
        };
        if survivors != 0 {
            return Err(format!(
                "a head-mismatch refusal left {survivors} attempt directories behind"
            ));
        }

        // The matching pin publishes, and the trust-bound suffix rides in the
        // published follow-up command.
        let published = begin_repair_attempt_with(BeginRepairAttemptOptions {
            root: &root,
            root_argument: &root,
            seam_id: "seam:sample",
            sources: &[BeforeArtifactSource {
                role: "before_snapshot",
                path: &source,
            }],
            expected_repository_head: Some(&actual_head),
            next_command_suffix: Some(
                " --edit-authorized --edit-authority <operator-or-agent-identity>",
            ),
            store: None,
        })?;
        for fragment in ["--edit-authorized", "--edit-authority"] {
            if !published.manifest.next_command.contains(fragment) {
                return Err(format!(
                    "the trust-bound follow-up command does not name `{fragment}`: {}",
                    published.manifest.next_command
                ));
            }
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// #11458: the pre-inventory preflight names only plain production
    /// paths. Canonical test surfaces, the `tests`/`test`/`__tests__`
    /// layout, `conftest.*`, an inline `#[cfg(test)]` module, and any
    /// unreadable or oversized path fall through to the exact policy check,
    /// so the preflight can only refuse early what that check would refuse
    /// late.
    #[test]
    fn dirty_premise_preflight_only_names_plain_production_paths() -> Result<(), String> {
        let root = test_repo_root("dirty-preflight")?;
        let result = (|| -> Result<(), String> {
            for (name, content) in [
                ("src/lib.rs", "pub fn f() {}\n"),
                ("src/main.py", "def f():\n    return 1\n"),
                ("src/pricing.ts", "export function f() { return 1; }\n"),
            ] {
                let path = root.join(name);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(&path, content).map_err(|e| e.to_string())?;
                if !dirty_path_cannot_be_repair_target(&root, name) {
                    return Err(format!("preflight must name {name}"));
                }
            }
            for name in [
                "src/inline.rs",
                "tests/pricing.rs",
                "src/lib_test.rs",
                "conftest.py",
                "conftest.pyc",
                "src/missing.rs",
            ] {
                if dirty_path_cannot_be_repair_target(&root, name) {
                    return Err(format!("preflight must not name {name}"));
                }
            }
            // An oversized production-shaped file falls through instead of
            // being sniffed: the bound only costs earliness, never correctness.
            let big = root.join("src/big.rs");
            std::fs::write(&big, "x\n".repeat(300 * 1024)).map_err(|e| e.to_string())?;
            if dirty_path_cannot_be_repair_target(&root, "src/big.rs") {
                return Err("preflight must not name src/big.rs".to_string());
            }
            // A symlinked production path is not followed by the sniff: the
            // later checks name the more specific cause (decision recorded
            // on #11734).
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(root.join("src/main.py"), root.join("src/linked.py"))
                    .map_err(|e| e.to_string())?;
                if dirty_path_cannot_be_repair_target(&root, "src/linked.py") {
                    return Err("preflight must not name symlinked src/linked.py".to_string());
                }
            }
            // The inline `#[cfg(test)]` module reads as a test target even
            // though the file itself is production-shaped (#5210).
            std::fs::write(root.join("src/inline.rs"), "#[cfg(test)]\nmod t {}\n")
                .map_err(|e| e.to_string())?;
            if dirty_path_cannot_be_repair_target(&root, "src/inline.rs") {
                return Err("preflight must not name src/inline.rs".to_string());
            }
            // Multiline `#[cfg(test)]` must defer the same way (#11808).
            std::fs::write(
                root.join("src/multiline_inline.rs"),
                "#[cfg(\n    test\n)]\nmod t {}\n",
            )
            .map_err(|e| e.to_string())?;
            if dirty_path_cannot_be_repair_target(&root, "src/multiline_inline.rs") {
                return Err("preflight must not name src/multiline_inline.rs".to_string());
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    #[test]
    fn file_content_plain_test_gate_recognises_multiline_cfg_test() {
        assert!(file_content_contains_plain_test_gate(
            "#[cfg(test)]\nmod t {}\n"
        ));
        assert!(file_content_contains_plain_test_gate(
            "#[cfg(\n    test\n)]\nmod t {}\n"
        ));
        assert!(!file_content_contains_plain_test_gate(
            "#[cfg(\n    feature = \"slow\"\n)]\nmod t {}\n"
        ));
    }

    #[test]
    fn multiline_gate_ignores_brackets_in_comments_and_literals() {
        for source in [
            "#[cfg(/* ] */\n test)]\nmod tests {}",
            "#[cfg(/* [ /* ] */ ] */\n test)]\nmod tests {}",
            "#[doc = r#\"[ ]\"#]\n#[cfg(\n test)]\nmod tests {}",
            "é\n#[cfg(// ]\n test)]\nmod tests {}",
        ] {
            assert!(file_content_contains_plain_test_gate(source), "{source}");
        }
        assert!(!file_content_contains_plain_test_gate(
            "#[cfg(\nfeature = \"slow]\"\n)]"
        ));
        assert!(file_content_contains_plain_test_gate("#[cfg(\n test"));
        assert!(file_content_contains_plain_test_gate(
            "const X: &str = \"#[\";\n#[cfg(\n test)]\nmod tests {}\nconst Y: &str = \"]\";"
        ));
    }

    /// #11458: TypeScript adapter test conventions (`*.spec.*`, `test-*`,
    /// `*.test-d.*`, `*.cy.*`) defer to the canonical `is_test_surface_path`
    /// taxonomy rather than a second local list. Gated on the adapter
    /// feature: without it these names are production-shaped in that build,
    /// matching what its policy gate would refuse.
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn dirty_premise_preflight_defers_to_adapter_test_conventions() -> Result<(), String> {
        let root = test_repo_root("dirty-preflight-ts")?;
        let result = (|| -> Result<(), String> {
            for name in [
                "src/pricing.spec.ts",
                "src/test-cart.ts",
                "src/cart.test-d.ts",
                "src/cart.cy.ts",
            ] {
                let path = root.join(name);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(&path, "export function f() { return 1; }\n")
                    .map_err(|e| e.to_string())?;
                if dirty_path_cannot_be_repair_target(&root, name) {
                    return Err(format!("preflight must not name {name}"));
                }
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// #11458: tracked dirt under the default `target/ripr` operational
    /// subtree or the configured explicit store subtree defers to the exact
    /// policy check, which allows both. The store contrast pins the
    /// exemption to the parameter: with no store the same tracked store
    /// file is named.
    #[test]
    fn dirty_premise_preflight_defers_to_operational_write_subtrees() -> Result<(), String> {
        use crate::testing::fixture_git::fixture_git_ok;
        let attempt = RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567")?;
        let attempt_dir = format!(".ripr/attempts/{}", attempt.as_str());
        let attempt_manifest = format!("{attempt_dir}/attempt.json");
        let root = test_repo_root("dirty-preflight-ops")?;
        let result = (|| -> Result<(), String> {
            for (name, content) in [
                ("src/lib.rs", "pub fn f() {}\n"),
                (attempt_manifest.as_str(), "{}\n"),
                ("target/ripr/workflow/snap.json", "{}\n"),
            ] {
                let path = root.join(name);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(&path, content).map_err(|e| e.to_string())?;
            }
            fixture_git_ok(&root, &["add", "-A"])?;
            fixture_git_ok(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
            std::fs::write(root.join("src/lib.rs"), "pub fn f() {}\npub fn g() {}\n")
                .map_err(|e| e.to_string())?;
            std::fs::write(root.join(&attempt_manifest), "{\"a\":1}\n")
                .map_err(|e| e.to_string())?;
            std::fs::write(root.join("target/ripr/workflow/snap.json"), "{\"b\":2}\n")
                .map_err(|e| e.to_string())?;
            let head = crate::agent::artifact::current_git_head(&root)?;
            let plain = conservative_dirty_premise_violations(
                &root,
                &head,
                Some(Path::new(".ripr/attempts")),
                Some(&attempt),
            )?;
            if !plain.contains(&"src/lib.rs".to_string())
                || plain.iter().any(|path| path != "src/lib.rs")
            {
                return Err(format!("only the production path may be named: {plain:?}"));
            }
            let unstored = conservative_dirty_premise_violations(&root, &head, None, None)?;
            if !unstored.contains(&"src/lib.rs".to_string())
                || !unstored.contains(&attempt_manifest)
                || unstored
                    .iter()
                    .any(|path| path != "src/lib.rs" && path != attempt_manifest.as_str())
            {
                return Err(format!(
                    "without the store the store file is named: {unstored:?}"
                ));
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// The receipt's tracked-surface check compares with the prepared head,
    /// so a production change the attempt committed on top of it is refused
    /// even though it is no longer a difference from the current HEAD.
    #[test]
    fn trusted_surface_includes_changes_committed_after_the_prepared_head() -> Result<(), String> {
        let root = test_repo_root("trusted-surface-commits")?;
        let result = (|| -> Result<(), String> {
            let packet = serde_json::json!({
                "seam_id": "seam:sample",
                "allowed_edit_surface": ["tests/target.rs"],
                "forbidden_files": []
            });
            let policy = edit_cage_policy_from_packet(
                &serde_json::to_string(&packet).map_err(|error| error.to_string())?,
                "seam:sample",
            )?;
            let prepared_head = crate::agent::artifact::current_git_head(&root)?;
            std::fs::create_dir_all(root.join("tests"))
                .map_err(|error| format!("create tests: {error}"))?;
            std::fs::write(root.join("tests/target.rs"), "#[test]\nfn focused() {}\n")
                .map_err(|error| format!("write test: {error}"))?;
            run_git(&root, &["add", "tests/target.rs"])?;
            run_git(&root, &["commit", "--no-gpg-sign", "-qm", "focused test"])?;
            validate_trusted_head_surface(&root, &policy, &[], &prepared_head)
                .map_err(|error| error.message())?;

            std::fs::write(root.join("src.rs"), "pub fn moved() {}\n")
                .map_err(|error| format!("write production file: {error}"))?;
            run_git(&root, &["add", "src.rs"])?;
            run_git(&root, &["commit", "--no-gpg-sign", "-qm", "production"])?;
            // Precondition: the production change is not a difference from
            // the current HEAD, only from the prepared head.
            if !git_paths(&root, &["diff", "--name-only", "-z", "HEAD"])?.is_empty() {
                return Err("the production change must be committed".to_string());
            }
            match validate_trusted_head_surface(&root, &policy, &[], &prepared_head) {
                Err(ReceiptBindingError::TrustedSurfaceUntrusted { path }) if path == "src.rs" => {
                    Ok(())
                }
                other => Err(format!(
                    "a committed production change must block the receipt: {other:?}"
                )),
            }
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// The surface inventory's boundary is the allowed edit surface, not
    /// worktree cleanliness (#5262): a dirty focused test file inside the
    /// allowed surface is the loop's expected mid-loop edit and is not a
    /// violation, while the same inventory refuses dirty production content
    /// outside it. The before-phase premise gate shares this function, so the
    /// production-vs-test boundary is pinned at the shared owner.
    #[test]
    fn trusted_surface_violations_allow_a_dirty_test_file_and_name_production_only()
    -> Result<(), String> {
        let root = test_repo_root("trusted-surface-boundary")?;
        let result = (|| -> Result<(), String> {
            std::fs::create_dir_all(root.join("tests"))
                .map_err(|error| format!("create tests dir: {error}"))?;
            std::fs::write(root.join("tests/target.rs"), "#[test]\nfn focused() {}\n")
                .map_err(|error| format!("write test: {error}"))?;
            run_git(&root, &["add", "tests/target.rs"])?;
            run_git(&root, &["commit", "--no-gpg-sign", "-qm", "focused test"])?;
            let packet = serde_json::json!({
                "seam_id": "seam:sample",
                "allowed_edit_surface": ["tests/target.rs"],
                "forbidden_files": []
            });
            let policy = edit_cage_policy_from_packet(
                &serde_json::to_string(&packet).map_err(|error| error.to_string())?,
                "seam:sample",
            )?;
            let head = crate::agent::artifact::current_git_head(&root)?;

            // A tracked, committed, then dirtied allowed-surface test file is
            // a tracked difference from HEAD that the surface allows.
            std::fs::write(root.join("tests/target.rs"), "#[test]\nfn stronger() {}\n")
                .map_err(|error| format!("edit test: {error}"))?;
            let violations = trusted_head_surface_violations(&root, &policy, &[], &head)?;
            if !violations.is_empty() {
                return Err(format!(
                    "a dirty allowed-surface test file must not violate the surface: {violations:?}"
                ));
            }

            // The same dirty test edit plus a tracked, worktree-modified
            // production file violates exactly the production path: the
            // issue's premise is a committed file modified but not
            // recommitted, which untracked content alone would not exercise.
            std::fs::write(root.join("src.rs"), "pub fn base() {}\n")
                .map_err(|error| format!("write production file: {error}"))?;
            run_git(&root, &["add", "src.rs"])?;
            run_git(&root, &["commit", "--no-gpg-sign", "-qm", "production"])?;
            std::fs::write(root.join("src.rs"), "pub fn drift() {}\n")
                .map_err(|error| format!("modify production file: {error}"))?;
            let head = crate::agent::artifact::current_git_head(&root)?;
            let violations = trusted_head_surface_violations(&root, &policy, &[], &head)?;
            if violations != vec!["src.rs".to_string()] {
                return Err(format!(
                    "dirty production content must be the only violation: {violations:?}"
                ));
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// Builds a repository whose `--root` is the `crate/` subdirectory, with a
    /// committed production file at both `crate/src/plain.rs` and the
    /// repository-level `src/plain.rs`, then dirties both and one operational
    /// file under `crate/target/ripr`.
    fn subdir_root_fixture(name: &str) -> Result<(PathBuf, PathBuf), String> {
        let top = test_repo_root(name)?;
        let sub = top.join("crate");
        for file in [
            "crate/src/plain.rs",
            "src/plain.rs",
            "crate/target/ripr/workflow/snap.json",
        ] {
            let path = top.join(file);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&path, "pub fn f() {}\n").map_err(|e| e.to_string())?;
        }
        run_git(&top, &["add", "-A"])?;
        run_git(&top, &["commit", "--no-gpg-sign", "-qm", "subdir"])?;
        for file in [
            "crate/src/plain.rs",
            "src/plain.rs",
            "crate/target/ripr/workflow/snap.json",
        ] {
            std::fs::write(top.join(file), "pub fn g() {}\n").map_err(|e| e.to_string())?;
        }
        Ok((top, sub))
    }

    /// #13947: under a subdirectory `--root`, tracked dirty paths are spelled
    /// relative to the root. The tracked operational file is exempted (positive),
    /// the root's own production file is named root-relative, and the
    /// repository-level namesake is named outside the root rather than
    /// collapsing onto the same spelling (discriminating negative).
    #[test]
    fn dirty_premise_preflight_matches_root_relative_rules_under_a_subdirectory_root()
    -> Result<(), String> {
        let (top, sub) = subdir_root_fixture("dirty-preflight-subdir")?;
        let result = (|| -> Result<(), String> {
            let head = crate::agent::artifact::current_git_head(&sub)?;
            let violations = conservative_dirty_premise_violations(&sub, &head, None, None)?;
            if violations != vec!["src/plain.rs".to_string(), "../src/plain.rs".to_string()] {
                return Err(format!(
                    "expected the namesake outside the root and the root's file root-relative, never the operational file: {violations:?}"
                ));
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&top);
        result
    }

    /// #13947: a user's `diff.relative=true` must not change which dirty paths
    /// the preflight names or how they are spelled under a subdirectory root.
    #[test]
    fn dirty_premise_preflight_ignores_a_diff_relative_setting_under_a_subdirectory_root()
    -> Result<(), String> {
        let (top, sub) = subdir_root_fixture("dirty-preflight-diff-relative")?;
        let result = (|| -> Result<(), String> {
            run_git(&top, &["config", "diff.relative", "true"])?;
            let head = crate::agent::artifact::current_git_head(&sub)?;
            let violations = conservative_dirty_premise_violations(&sub, &head, None, None)?;
            if violations != vec!["src/plain.rs".to_string(), "../src/plain.rs".to_string()] {
                return Err(format!(
                    "diff.relative must not change the inventory: {violations:?}"
                ));
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&top);
        result
    }

    /// #13947: the exact check admits the confined target only for the root's
    /// own file. The repository-level namesake `src/plain.rs` is refused even
    /// though the packet allows the root-relative `src/plain.rs`.
    #[test]
    fn trusted_surface_does_not_admit_a_repository_level_namesake_under_a_subdirectory_root()
    -> Result<(), String> {
        let (top, sub) = subdir_root_fixture("trusted-surface-subdir")?;
        let result = (|| -> Result<(), String> {
            let packet = serde_json::json!({
                "seam_id": "seam:sample",
                "allowed_edit_surface": ["src/plain.rs"],
                "forbidden_files": []
            });
            let policy = edit_cage_policy_from_packet(
                &serde_json::to_string(&packet).map_err(|error| error.to_string())?,
                "seam:sample",
            )?;
            let head = crate::agent::artifact::current_git_head(&sub)?;
            let violations = trusted_head_surface_violations(&sub, &policy, &[], &head)?;
            if violations != vec!["../src/plain.rs".to_string()] {
                return Err(format!(
                    "only the repository-level namesake may violate: {violations:?}"
                ));
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&top);
        result
    }

    /// The terminal receipt-refusal authority records the narration beside a
    /// committed after verdict (#5262 review): the late trusted-surface
    /// refusal fires only after `finish_repair_attempt`, so the resumable
    /// authority refuses it by design and the recovery route would otherwise
    /// never reach `agent status`. Pins that the record lands, that state and
    /// the after verdict are untouched, and that the resumable authority
    /// stays guarded for this attempt.
    #[test]
    fn terminal_receipt_refusal_records_beside_the_after_verdict() -> Result<(), String> {
        let root = test_repo_root("terminal-receipt-refusal")?;
        let result = (|| -> Result<(), String> {
            let prepared = prepare_sample_attempt(&root, "seam:sample", "a")?;
            let finished = finish_sample_attempt(&root, &prepared)?;
            let attempt_id = &finished.repair_attempt_id;
            let reason = "repair receipt observed repository path outside trusted edit surface: src.rs. to recover: commit the production change, then start a new attempt.";

            record_repair_attempt_terminal_receipt_refusal_from(&root, None, attempt_id, reason)?;
            let manifest = load_repair_attempt_manifest(&root, attempt_id)?;
            let refusal = manifest.last_after_refusal.as_ref().ok_or_else(|| {
                "the terminal receipt refusal was not recorded on the manifest".to_string()
            })?;
            if !refusal.reason.contains("to recover:") {
                return Err(format!(
                    "recorded refusal lost the recovery route: {refusal:?}"
                ));
            }
            if manifest.after.is_none() || manifest.state != RepairAttemptState::ReadyToFinish {
                return Err(format!(
                    "the terminal record moved the attempt's finish: state {:?}, after present {}",
                    manifest.state,
                    manifest.after.is_some()
                ));
            }

            // The resumable authority stays guarded beside the committed
            // verdict: only the trusted-surface family routes to the terminal
            // writer.
            match record_repair_attempt_after_refusal_from(&root, None, attempt_id, "resumable") {
                Err(error) if error.contains("already has an after verdict") => {}
                other => {
                    return Err(format!(
                        "resumable refusal authority must stay guarded: {other:?}"
                    ));
                }
            }
            // The terminal authority refuses an attempt that never finished:
            // its observation belongs to the resumable authority.
            run_git(&root, &["checkout", "--", "tests/target.rs"])?;
            let awaiting = prepare_sample_attempt(&root, "seam:sample", "b")?;
            match record_repair_attempt_terminal_receipt_refusal_from(
                &root,
                None,
                &awaiting.manifest.repair_attempt_id,
                reason,
            ) {
                Err(error) if error.contains("no after verdict") => {}
                other => {
                    return Err(format!(
                        "terminal authority must refuse an attempt without a verdict: {other:?}"
                    ));
                }
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// The terminal after-phase authority (#7378) shares the receipt
    /// authority's locked write: a cage-violation narration recorded after
    /// the durable finish lands beside the verdict, keeps state and verdict
    /// byte-preserved, and refuses an attempt that never finished.
    #[test]
    fn terminal_after_refusal_records_beside_the_verdict() -> Result<(), String> {
        let root = test_repo_root("terminal-after-refusal")?;
        let result = (|| -> Result<(), String> {
            let prepared = prepare_sample_attempt(&root, "seam:sample", "a")?;
            let finished = finish_sample_attempt(&root, &prepared)?;
            let attempt_id = &finished.repair_attempt_id;
            let reason = "edit-cage verdict for the attempt: Violated; the edit cage refused 1 path(s): src/lib.rs (ForbiddenPath). To recover: undo the refused changes, then start a new attempt.";

            record_repair_attempt_terminal_after_refusal_from(&root, None, attempt_id, reason)?;
            let manifest = load_repair_attempt_manifest(&root, attempt_id)?;
            let refusal = manifest.last_after_refusal.as_ref().ok_or_else(|| {
                "the terminal after-phase refusal was not recorded on the manifest".to_string()
            })?;
            if !refusal.reason.contains("ForbiddenPath") {
                return Err(format!("recorded refusal lost the cage cause: {refusal:?}"));
            }
            if manifest.after.is_none() || manifest.state != RepairAttemptState::ReadyToFinish {
                return Err(format!(
                    "the terminal record moved the attempt's finish: state {:?}, after present {}",
                    manifest.state,
                    manifest.after.is_some()
                ));
            }

            // The terminal authority refuses an attempt that never finished:
            // its observation belongs to the resumable authority.
            run_git(&root, &["checkout", "--", "tests/target.rs"])?;
            let awaiting = prepare_sample_attempt(&root, "seam:sample", "b")?;
            match record_repair_attempt_terminal_after_refusal_from(
                &root,
                None,
                &awaiting.manifest.repair_attempt_id,
                reason,
            ) {
                Err(error) if error.contains("no after verdict") => {}
                other => {
                    return Err(format!(
                        "terminal authority must refuse an attempt without a verdict: {other:?}"
                    ));
                }
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    #[test]
    fn strict_git_paths_inventory_rejects_non_utf8() -> Result<(), String> {
        // The strict-failure side of the NUL authority at the repair-attempt
        // decode boundary: non-UTF-8 records fail loudly instead of
        // collapsing through lossy conversion (which would admit a rewritten
        // path in the trusted-surface validator).
        let err = match decode_git_paths(b"ok.txt\0\xffbad\0", "diff --name-only -z") {
            Err(err) => err,
            Ok(paths) => {
                return Err(format!("non-UTF-8 inventory must fail, decoded {paths:?}"));
            }
        };
        if !err.contains("not valid UTF-8") {
            return Err(format!("unexpected strict-decode error: {err}"));
        }
        Ok(())
    }

    #[test]
    fn git_paths_decode_exotic_names_exact() -> Result<(), String> {
        // No-regression pin for the #4006 strict-decode migration: this
        // route already passed `-z`, so space and non-ASCII names decoded
        // before and must decode after. The migration's behavior delta is
        // strictness (non-UTF-8/empty records fail instead of collapsing),
        // pinned by `strict_git_paths_inventory_rejects_non_utf8`; live
        // non-UTF-8 names are impractical on Windows runners. Asserts
        // through the real `git_paths` production path.
        let root = test_repo_root("nul-paths")?;
        let result = (|| -> Result<(), String> {
            std::fs::write(root.join("sp ace.txt"), "spaces\n")
                .map_err(|error| format!("write fixture failed: {error}"))?;
            std::fs::write(root.join("uni-\u{e9}.txt"), "unicode\n")
                .map_err(|error| format!("write fixture failed: {error}"))?;
            run_git(&root, &["add", "-A"])?;
            run_git(&root, &["commit", "--no-gpg-sign", "-qm", "exotic"])?;
            let mut paths = git_paths(&root, &["diff", "--name-only", "-z", "HEAD~1", "HEAD"])?;
            paths.sort();
            let expected = vec!["sp ace.txt".to_string(), "uni-\u{e9}.txt".to_string()];
            if paths != expected {
                return Err(format!(
                    "exotic path inventory mismatch: got {paths:?}, want {expected:?}"
                ));
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    #[test]
    fn git_paths_spawns_through_the_shared_git_authority() -> Result<(), String> {
        // #4363: the trusted-surface inventory must spawn through the shared
        // `crate::git` deadline/process-owner authority, not a direct git
        // process construction. A missing root fails the spawn inside the
        // shared collector, and the collector's describe text (`git -C <root>
        // ...`) is produced only on that shared path — a direct spawn can
        // never emit it, so its presence discriminates the routing. The
        // caller's own `run git ... failed` wrapper must survive so the
        // fail-closed admission error family is unchanged. The deadline
        // plumbing is established adapter-level by
        // `git_paths_supplies_the_promised_bounded_deadline`; the
        // terminate-and-reap behavior with a named timeout error is owned
        // by `git.rs`'s re-exec harness tests.
        let missing = Path::new("definitely-missing-git-root-for-4363");
        let Err(error) = git_paths(
            missing,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        ) else {
            return Err(
                "an inventory against a missing root must fail closed, not succeed".to_string(),
            );
        };
        if !error.starts_with("run git ") {
            return Err(format!(
                "expected the caller wrapper to survive, got: {error}"
            ));
        }
        if !error.contains("git -C") {
            return Err(format!(
                "expected the shared authority's describe text (git -C), got: {error}"
            ));
        }
        if !error.contains("failed to run") {
            return Err(format!(
                "expected the shared spawn-failure family text, got: {error}"
            ));
        }
        Ok(())
    }

    #[test]
    fn git_paths_supplies_the_promised_bounded_deadline() -> Result<(), String> {
        // #4363 review: the routing witness above proves git_paths spawns
        // through the shared authority, but not that it supplies a bounded
        // deadline — a `None` (unbounded) argument would pass it. A zero
        // injected deadline through the same production wrapper path is
        // rejected by the shared authority BEFORE any spawn with the named
        // timeout-family error, so this case fails deterministically (no
        // git execution, no hung fixture) unless the deadline reaches the
        // shared authority. The production wrapper binds the fixed
        // `GIT_PATHS_DEADLINE` ceiling by construction; this test pins the
        // ceiling as nonzero and proves the plumbing honors a supplied
        // bound.
        if GIT_PATHS_DEADLINE.is_zero() {
            return Err("the trusted-surface deadline must be positive".to_string());
        }
        let plain_dir = std::env::temp_dir().join(format!(
            "ripr-git-paths-deadline-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&plain_dir).map_err(|err| format!("create plain root: {err}"))?;
        let result = git_paths_with_deadline(
            &plain_dir,
            &["ls-files", "--others", "--exclude-standard", "-z"],
            Some(Duration::ZERO),
        );
        std::fs::remove_dir_all(&plain_dir).map_err(|err| format!("remove plain root: {err}"))?;
        let Err(error) = result else {
            return Err("a zero injected deadline must fail closed, not succeed".to_string());
        };
        if !error.starts_with("run git ") {
            return Err(format!(
                "expected the caller wrapper to survive, got: {error}"
            ));
        }
        if !error.contains(crate::git::GIT_INVOCATION_TIMEOUT_PREFIX) {
            return Err(format!(
                "expected the shared timeout family for the injected deadline, got: {error}"
            ));
        }
        if !error.contains("zero deadline") {
            return Err(format!(
                "expected the shared zero-deadline rejection (no spawn), got: {error}"
            ));
        }
        Ok(())
    }

    #[test]
    fn restore_returns_a_finished_attempt_to_retryable_awaiting_edit() -> Result<(), String> {
        let root = test_repo_root("restore")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "restore")?;
        let attempt_id = prepared.manifest.repair_attempt_id.clone();
        let resolved = resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;

        // Finish without the focused edit: a terminal after state the apply
        // path can no longer retry through.
        finish_repair_attempt(
            &root,
            &attempt_id,
            &resolved.packet_path,
            HeadMovement::AdmitDescendantCommits,
        )?;
        let (_, _, finished) = open_attempt(&root, None, &attempt_id)?;
        if finished.state == RepairAttemptState::AwaitingEdit || finished.after.is_none() {
            return Err(format!(
                "the sample attempt did not finish into a terminal state: {:?}",
                finished.state
            ));
        }

        // Restoring returns the exact before state, so the identical retry
        // resolves the attempt again.
        restore_repair_attempt_to_awaiting_edit(&root, &attempt_id)?;
        let (_, _, restored) = open_attempt(&root, None, &attempt_id)?;
        if restored.state != RepairAttemptState::AwaitingEdit || restored.after.is_some() {
            return Err(format!(
                "the restored attempt is not awaiting_edit without an after block: {:?}",
                restored.state
            ));
        }
        resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;

        // Restoring an already-awaiting attempt is a typed refusal.
        let again = restore_repair_attempt_to_awaiting_edit(&root, &attempt_id);
        match again {
            Err(error) if error.contains("already awaiting_edit") => {}
            other => {
                return Err(format!(
                    "restoring an awaiting attempt was not refused: {other:?}"
                ));
            }
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// Two after phases racing the same attempt must not both report success
    /// with a silent lost update: exactly one commits, the loser gets a typed
    /// refusal (contention or already-ended), and the manifest matches the
    /// winner's verdict (#5287).
    ///
    /// A race that ends in an infrastructure error (a transient file or
    /// process failure under parallel load, never a typed refusal) retries
    /// with a fresh attempt: only a clean double-success fails fast, so the
    /// lost-update signal stays loud while Windows rename flakes stay quiet.
    #[test]
    fn concurrent_finish_attempts_leave_exactly_one_winner() -> Result<(), String> {
        let mut last_infrastructure_error = String::new();
        for round in 0..3 {
            let label = format!("concurrent-finish-{round}");
            // Setup/teardown IO failures (fixture git, temp dirs) are
            // infrastructure too: a real product bug still fails, either as a
            // lost update, a wrong refusal, or three exhausted rounds.
            let outcome = match race_two_finishes(&label) {
                Ok(outcome) => outcome,
                Err(error) => RaceOutcome::Infrastructure(error),
            };
            match outcome {
                RaceOutcome::Clean => return Ok(()),
                RaceOutcome::LostUpdate => {
                    return Err(
                        "both concurrent after phases reported success; one verdict was silently lost"
                            .to_string(),
                    );
                }
                RaceOutcome::Infrastructure(error) => {
                    last_infrastructure_error = error;
                }
                RaceOutcome::WrongRefusal(error) => return Err(error),
            }
        }
        Err(format!(
            "the race kept hitting infrastructure errors: {last_infrastructure_error}"
        ))
    }

    enum RaceOutcome {
        Clean,
        LostUpdate,
        Infrastructure(String),
        WrongRefusal(String),
    }

    fn race_two_finishes(label: &str) -> Result<RaceOutcome, String> {
        let root = test_repo_root(label)?;
        let outcome = race_two_finishes_at(&root, label)?;
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(outcome)
    }

    fn race_two_finishes_at(root: &Path, label: &str) -> Result<RaceOutcome, String> {
        let prepared = prepare_sample_attempt(root, "seam:sample", label)?;
        let attempt_id = prepared.manifest.repair_attempt_id.clone();
        let packet = root.join(&find_manifest_artifact(&prepared.manifest, "agent_packet")?.path);
        let test_path = root.join("tests/target.rs");
        std::fs::create_dir_all(
            test_path
                .parent()
                .ok_or_else(|| "test path has no parent".to_string())?,
        )
        .map_err(|error| format!("create tests dir failed: {error}"))?;
        std::fs::write(&test_path, "#[test]\nfn focused() {}\n")
            .map_err(|error| format!("write {} failed: {error}", test_path.display()))?;

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let run_finish = |barrier: std::sync::Arc<std::sync::Barrier>| {
            let root = root.to_path_buf();
            let attempt_id = attempt_id.clone();
            let packet = packet.clone();
            std::thread::spawn(move || {
                barrier.wait();
                finish_repair_attempt(
                    &root,
                    &attempt_id,
                    &packet,
                    HeadMovement::AdmitDescendantCommits,
                )
            })
        };
        let first = run_finish(std::sync::Arc::clone(&barrier));
        let second = run_finish(barrier);
        let first = first
            .join()
            .map_err(|payload| format!("first finish thread panicked: {payload:?}"))?;
        let second = second
            .join()
            .map_err(|payload| format!("second finish thread panicked: {payload:?}"))?;

        let (winner, loser) = match (first, second) {
            (Ok(after), Err(error)) | (Err(error), Ok(after)) => (after, error),
            (Ok(_), Ok(_)) => return Ok(RaceOutcome::LostUpdate),
            (Err(first), Err(second)) => {
                return Ok(RaceOutcome::Infrastructure(format!(
                    "both concurrent after phases failed: {first:?} / {second:?}"
                )));
            }
        };
        if loser.contains("failed:") {
            return Ok(RaceOutcome::Infrastructure(format!(
                "the losing after phase hit an infrastructure error: {loser:?}"
            )));
        }
        if !loser.contains("another process") && !loser.contains("already ") {
            return Ok(RaceOutcome::WrongRefusal(format!(
                "the losing after phase was not refused as contention or already-ended: {loser:?}"
            )));
        }
        let finished = load_repair_attempt_manifest(root, &attempt_id)?;
        if finished.after.as_ref() != Some(&winner) {
            return Ok(RaceOutcome::WrongRefusal(format!(
                "the manifest verdict does not match the winning after phase: {:?}",
                finished.after
            )));
        }
        Ok(RaceOutcome::Clean)
    }

    /// A commit attempted while another holder owns the attempt lock is
    /// refused as contention without touching the manifest (#5287).
    #[test]
    fn manifest_commit_under_a_held_lock_is_refused_as_contention() -> Result<(), String> {
        let root = test_repo_root("commit-contention")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "commit-contention")?;
        let attempt_id = prepared.manifest.repair_attempt_id.clone();
        let (_store, manifest_path, _manifest) = open_attempt(&root, None, &attempt_id)?;
        let attempt_dir = manifest_path
            .parent()
            .ok_or_else(|| "manifest path has no parent".to_string())?;
        let base_bytes = std::fs::read(&manifest_path)
            .map_err(|error| format!("read {} failed: {error}", manifest_path.display()))?;

        let _held = lock_manifest_for_commit(attempt_dir, &attempt_id)?;
        let refused = commit_manifest_locked(
            &manifest_path,
            &attempt_id,
            &base_bytes,
            &base_bytes,
            |_| Ok(()),
        );
        match refused {
            Err(error) if error.contains("being finished by another process") => {}
            other => {
                return Err(format!(
                    "a commit under a held lock was not refused as contention: {other:?}"
                ));
            }
        }
        let untouched = std::fs::read(&manifest_path)
            .map_err(|error| format!("read {} failed: {error}", manifest_path.display()))?;
        if untouched != base_bytes {
            return Err("a refused commit changed the manifest bytes".to_string());
        }
        drop(_held);
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// A rejected state check must preserve bytes and release the commit lock,
    /// so a later after-phase observation and finish can still commit.
    #[test]
    fn rejected_manifest_commit_releases_lock_for_retry() -> Result<(), String> {
        let root = test_repo_root("commit-check-retry")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "commit-check-retry")?;
        let attempt_id = prepared.manifest.repair_attempt_id.clone();
        let (_, manifest_path, base_bytes, _) = open_attempt_with_bytes(&root, None, &attempt_id)?;
        let rejected = commit_manifest_locked(
            &manifest_path,
            &attempt_id,
            &base_bytes,
            b"must never replace the manifest",
            |_| Err("injected state-check refusal".to_string()),
        );
        if rejected != Err("injected state-check refusal".to_string()) {
            return Err(format!("state check did not refuse: {rejected:?}"));
        }
        let untouched = std::fs::read(&manifest_path)
            .map_err(|error| format!("read manifest after refusal: {error}"))?;
        if untouched != base_bytes {
            return Err("rejected state check changed the manifest".to_string());
        }
        record_repair_attempt_after_refusal(&root, &attempt_id, "retry observation")?;
        let resolved = resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;
        finish_repair_attempt(
            &root,
            &attempt_id,
            &resolved.packet_path,
            HeadMovement::AdmitDescendantCommits,
        )?;
        let (_, _, finished) = open_attempt(&root, None, &attempt_id)?;
        if finished.state == RepairAttemptState::AwaitingEdit
            || finished.after.is_none()
            || finished.last_after_refusal.is_some()
        {
            return Err(format!(
                "retry did not finish and clear refusal: {finished:?}"
            ));
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// A read error after acquiring the commit lock must preserve prior evidence
    /// and remain operational, even when its path contains retry-refusal text.
    #[test]
    fn manifest_read_failure_preserves_evidence_without_retry_classification() -> Result<(), String>
    {
        let root = test_repo_root(REPAIR_ATTEMPT_CHANGED_UNDERFOOT_TAIL)?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "read-failure")?;
        let attempt_id = prepared.manifest.repair_attempt_id.clone();
        let (_, manifest_path, base_bytes, _) = open_attempt_with_bytes(&root, None, &attempt_id)?;
        let attempt_dir = manifest_path
            .parent()
            .ok_or_else(|| "manifest path has no parent".to_string())?;
        let backup = attempt_dir.join("interrupted-manifest.json");
        let evidence = prepared
            .manifest
            .artifacts
            .iter()
            .map(|artifact| {
                let path = root.join(&artifact.path);
                std::fs::read(&path)
                    .map(|bytes| (path.clone(), bytes))
                    .map_err(|error| format!("capture {} failed: {error}", path.display()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if evidence.len() != 3 {
            return Err(format!(
                "expected three captured artifacts, got {}",
                evidence.len()
            ));
        }

        // Preserve the real manifest, then make its leaf unreadable as bytes.
        // Unlike permission bits, reading a directory fails on Unix and Windows.
        std::fs::rename(&manifest_path, &backup)
            .map_err(|error| format!("backup manifest failed: {error}"))?;
        std::fs::create_dir(&manifest_path)
            .map_err(|error| format!("inject manifest read failure: {error}"))?;
        let checked = std::cell::Cell::new(false);
        let result = commit_manifest_locked(
            &manifest_path,
            &attempt_id,
            &base_bytes,
            b"must never replace the manifest",
            |_| {
                checked.set(true);
                Ok(())
            },
        );
        let error = result
            .err()
            .ok_or_else(|| "manifest read unexpectedly succeeded".to_string())?;
        if !error.starts_with(&format!("read {} failed:", manifest_path.display()))
            || !error.contains(REPAIR_ATTEMPT_CHANGED_UNDERFOOT_TAIL)
        {
            return Err(format!("did not reach the intended read failure: {error}"));
        }
        if repair_attempt_commit_error_is_retry_refusal(&error) {
            return Err(format!("operational read error became retryable: {error}"));
        }
        if checked.get()
            || !manifest_path.is_dir()
            || std::fs::read(&backup).map_err(|e| e.to_string())? != base_bytes
        {
            return Err(
                "read failure ran the state check, replaced the destination, or changed the backup"
                    .to_string(),
            );
        }
        let released = lock_manifest_for_commit(attempt_dir, &attempt_id)?;
        drop(released);
        for (path, bytes) in &evidence {
            if std::fs::read(path).map_err(|error| error.to_string())? != *bytes {
                return Err(format!(
                    "read failure changed captured evidence: {}",
                    path.display()
                ));
            }
        }

        // Recovery is explicit: no finish or state transition happened on error.
        std::fs::remove_dir(&manifest_path).map_err(|error| error.to_string())?;
        std::fs::rename(&backup, &manifest_path).map_err(|error| error.to_string())?;
        let (_, _, resumed) = open_attempt(&root, None, &attempt_id)?;
        if resumed.state != RepairAttemptState::AwaitingEdit
            || resumed.after.is_some()
            || resumed.last_after_refusal.is_some()
        {
            return Err(format!("read failure advanced the attempt: {resumed:?}"));
        }
        let resolved = resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;
        finish_repair_attempt(
            &root,
            &attempt_id,
            &resolved.packet_path,
            HeadMovement::AdmitDescendantCommits,
        )?;
        let (_, _, finished) = open_attempt(&root, None, &attempt_id)?;
        if finished.state == RepairAttemptState::AwaitingEdit || finished.after.is_none() {
            return Err("explicit recovery did not finish the attempt".to_string());
        }
        let terminal_bytes = std::fs::read(&manifest_path).map_err(|error| error.to_string())?;
        match finish_repair_attempt(
            &root,
            &attempt_id,
            &resolved.packet_path,
            HeadMovement::AdmitDescendantCommits,
        ) {
            Err(error) if error.contains("already ") => {}
            other => return Err(format!("finished attempt was not refused: {other:?}")),
        }
        if std::fs::read(&manifest_path).map_err(|error| error.to_string())? != terminal_bytes {
            return Err("repeated finish changed the terminal manifest".to_string());
        }
        for (path, bytes) in &evidence {
            if std::fs::read(path).map_err(|error| error.to_string())? != *bytes {
                return Err(format!(
                    "recovery changed captured evidence: {}",
                    path.display()
                ));
            }
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// A commit whose base predates a concurrent manifest change is refused
    /// without overwriting the newer bytes (#5287).
    #[test]
    fn manifest_commit_on_a_stale_base_is_refused_without_overwriting() -> Result<(), String> {
        let root = test_repo_root("commit-stale-base")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "commit-stale-base")?;
        let attempt_id = prepared.manifest.repair_attempt_id.clone();
        let (_store, manifest_path, _manifest) = open_attempt(&root, None, &attempt_id)?;
        let base_bytes = std::fs::read(&manifest_path)
            .map_err(|error| format!("read {} failed: {error}", manifest_path.display()))?;

        // A concurrent writer moves the manifest (a refusal keeps the state,
        // so only the byte comparison can catch it).
        record_repair_attempt_after_refusal(&root, &attempt_id, "concurrent refusal")?;
        let committed = commit_manifest_locked(
            &manifest_path,
            &attempt_id,
            &base_bytes,
            &base_bytes,
            |_| Ok(()),
        );
        match committed {
            Err(error) if error.contains("changed while the after phase ran") => {}
            other => {
                return Err(format!(
                    "a commit on a stale base was not refused: {other:?}"
                ));
            }
        }
        let (_, _, current) = open_attempt(&root, None, &attempt_id)?;
        if current.last_after_refusal.is_none() {
            return Err("a refused stale commit clobbered the concurrent refusal".to_string());
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// The committing opener returns the exact bytes its manifest was
    /// decoded from: base and parse are one snapshot, so no concurrent
    /// commit can slip between them (#5406 review).
    #[test]
    fn open_attempt_with_bytes_returns_its_decoded_snapshot() -> Result<(), String> {
        let root = test_repo_root("snapshot-round-trip")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "snapshot-round-trip")?;
        let attempt_id = prepared.manifest.repair_attempt_id.clone();
        let (_, manifest_path, base_bytes, manifest) =
            open_attempt_with_bytes(&root, None, &attempt_id)?;
        let decoded: RepairAttemptManifest = serde_json::from_slice(&base_bytes)
            .map_err(|error| format!("decode snapshot bytes failed: {error}"))?;
        if decoded.repair_attempt_id != manifest.repair_attempt_id
            || decoded.state != manifest.state
        {
            return Err("snapshot bytes do not decode to the opened manifest".to_string());
        }
        let on_disk = std::fs::read(&manifest_path)
            .map_err(|error| format!("read {} failed: {error}", manifest_path.display()))?;
        if on_disk != base_bytes {
            return Err("snapshot bytes do not match the manifest on disk".to_string());
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// The retry-refusal classifier accepts exactly the two commit-refusal
    /// sentences and rejects terminal, operational, and lookalike errors,
    /// so only a genuinely retryable commit loss maps to exit 3.
    #[test]
    fn commit_retry_refusal_classifier_matches_only_retryable_losses() -> Result<(), String> {
        let id = "repair-attempt-0123456789abcdef01234567";
        let contention = format!("repair attempt {id} {REPAIR_ATTEMPT_CONTENTION_TAIL}");
        let underfoot = format!("repair attempt {id} {REPAIR_ATTEMPT_CHANGED_UNDERFOOT_TAIL}");
        for error in [&contention, &underfoot] {
            if !repair_attempt_commit_error_is_retry_refusal(error) {
                return Err(format!("retry refusal not classified: {error:?}"));
            }
        }
        for error in [
            format!("repair attempt {id} already finished; restore it for a retry"),
            "read attempt.json failed: Access is denied.".to_string(),
            "repair attempt is being finished".to_string(),
            String::new(),
        ] {
            if repair_attempt_commit_error_is_retry_refusal(&error) {
                return Err(format!("non-retry error misclassified: {error:?}"));
            }
        }
        Ok(())
    }

    #[test]
    fn commit_retry_refusal_rejects_embedded_messages_and_invalid_ids() -> Result<(), String> {
        let id = "repair-attempt-0123456789abcdef01234567";
        for tail in [
            REPAIR_ATTEMPT_CONTENTION_TAIL,
            REPAIR_ATTEMPT_CHANGED_UNDERFOOT_TAIL,
        ] {
            let sentence = format!("repair attempt {id} {tail}");
            for error in [
                format!("read /tmp/{sentence}/attempt.json failed: Permission denied"),
                format!("open /tmp/{tail}/after.lock failed: Permission denied"),
                format!("{sentence}: Permission denied"),
                format!("{sentence}\n"),
                format!("repair attempt invalid {tail}"),
                format!("repair attempt repair-attempt-0123456789abcdef0123456g {tail}"),
            ] {
                if repair_attempt_commit_error_is_retry_refusal(&error) {
                    return Err(format!(
                        "operational or malformed error became retryable: {error:?}"
                    ));
                }
            }
        }
        Ok(())
    }

    /// A recorded after-phase refusal is an observation on the attempt: the
    /// manifest still validates against its before commitment, the attempt
    /// stays resumable, the reason is bounded, and the next after phase that
    /// reaches the durable finish clears it.
    #[test]
    fn recorded_after_refusal_keeps_the_attempt_resumable_until_finish() -> Result<(), String> {
        let root = test_repo_root("refusal")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "refusal")?;
        let attempt_id = prepared.manifest.repair_attempt_id.clone();
        let (_, manifest_path, _) = open_attempt(&root, None, &attempt_id)?;
        let before_bytes = std::fs::read(&manifest_path)
            .map_err(|error| format!("read {} failed: {error}", manifest_path.display()))?;
        if String::from_utf8_lossy(&before_bytes).contains("last_after_refusal") {
            return Err("a manifest without a refusal must not carry the field".to_string());
        }

        let long_reason = format!("agent verify refused: {}", "x".repeat(10_000));
        record_repair_attempt_after_refusal(&root, &attempt_id, &long_reason)?;
        let (_, _, refused) = open_attempt(&root, None, &attempt_id)?;
        let refusal = refused
            .last_after_refusal
            .clone()
            .ok_or_else(|| "the refusal was not recorded".to_string())?;
        if refused.state != RepairAttemptState::AwaitingEdit || refused.after.is_some() {
            return Err(format!(
                "recording a refusal moved the attempt: {:?}",
                refused.state
            ));
        }
        if !refusal.reason.starts_with("agent verify refused: ")
            || !refusal.reason.ends_with(" [truncated]")
            || refusal.reason.len() > REPAIR_ATTEMPT_REFUSAL_MAX_BYTES + " [truncated]".len()
        {
            return Err(format!(
                "the refusal reason is not bounded: {} bytes",
                refusal.reason.len()
            ));
        }
        if refusal.repository_head.as_deref() != Some(refused.repository_head.as_str()) {
            return Err(format!(
                "the refusal did not record the current HEAD: {:?}",
                refusal.repository_head
            ));
        }
        // The inventory status reads sees the same refusal, and the after
        // phase can still select the attempt.
        let inventory = inventory_repair_attempts(&root)?;
        match inventory.as_slice() {
            [RepairAttemptInventoryEntry::Valid(manifest)]
                if manifest.last_after_refusal.as_ref() == Some(&refusal) => {}
            other => return Err(format!("inventory lost the refusal: {other:?}")),
        }
        let resolved = resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;

        if record_repair_attempt_after_refusal(&root, &attempt_id, "  ").is_ok() {
            return Err("an empty refusal reason must be refused".to_string());
        }

        // The sample attempt is an ordinary (not trust-bound) attempt, so its
        // after phase admits commits on top of the prepared head.
        finish_repair_attempt(
            &root,
            &attempt_id,
            &resolved.packet_path,
            HeadMovement::AdmitDescendantCommits,
        )?;
        let (_, _, finished) = open_attempt(&root, None, &attempt_id)?;
        if finished.last_after_refusal.is_some() {
            return Err("finish must clear the earlier refusal".to_string());
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// A refusal recorded for an already-finished attempt is refused and
    /// leaves the terminal manifest byte-identical: the after verdict
    /// supersedes the refusal observation.
    #[test]
    fn after_refusal_on_a_finished_attempt_is_refused_without_touching_the_manifest()
    -> Result<(), String> {
        let root = test_repo_root("refusal-finished")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "refusal-finished")?;
        let attempt_id = prepared.manifest.repair_attempt_id.clone();
        let resolved = resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;
        finish_repair_attempt(
            &root,
            &attempt_id,
            &resolved.packet_path,
            HeadMovement::AdmitDescendantCommits,
        )?;
        let (_, manifest_path, _) = open_attempt(&root, None, &attempt_id)?;
        let finished_bytes = std::fs::read(&manifest_path)
            .map_err(|error| format!("read {} failed: {error}", manifest_path.display()))?;
        match record_repair_attempt_after_refusal(&root, &attempt_id, "late refusal") {
            Err(error) if error.contains("already has an after verdict") => {}
            Err(error) => return Err(format!("unexpected refusal error: {error:?}")),
            Ok(()) => return Err("a refusal landed on a finished attempt".to_string()),
        }
        let kept_bytes = std::fs::read(&manifest_path)
            .map_err(|error| format!("read {} failed: {error}", manifest_path.display()))?;
        if kept_bytes != finished_bytes {
            return Err("the refused write still touched the terminal manifest".to_string());
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// One head rule for the after phase and `ripr agent status`: an
    /// ordinary attempt is current at its prepared head and at a commit on
    /// top of it, and refused (still awaiting the edit) once history is
    /// rewritten; a trust-bound attempt is current only at the exact
    /// prepared head and otherwise finishes stale.
    #[test]
    fn after_phase_head_admission_follows_the_attempt_lineage() -> Result<(), String> {
        let root = test_repo_root("head-admission")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "admission")?;
        let manifest = prepared.manifest;
        let current = || AfterPhaseHeadAdmission::Current {
            movement: HeadMovement::AdmitDescendantCommits,
        };
        if after_phase_head_admission(&root, &manifest)? != current() {
            return Err("an ordinary attempt at its prepared head is current".to_string());
        }
        let mut trust_bound = manifest.clone();
        trust_bound.artifacts.push(RepairAttemptArtifact {
            role: crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE.to_string(),
            path: "unused".to_string(),
            sha256: "unused".to_string(),
            bytes: 0,
        });
        if after_phase_head_admission(&root, &trust_bound)?
            != (AfterPhaseHeadAdmission::Current {
                movement: HeadMovement::RequireBaselineHead,
            })
        {
            return Err("a trust-bound attempt at its prepared head is current".to_string());
        }

        run_git(
            &root,
            &[
                "commit",
                "--no-gpg-sign",
                "--allow-empty",
                "-qm",
                "focused test",
            ],
        )?;
        let descendant = crate::agent::artifact::current_git_head(&root)?;
        if after_phase_head_admission(&root, &manifest)? != current() {
            return Err("an ordinary attempt admits a descendant commit".to_string());
        }
        if after_phase_head_admission(&root, &trust_bound)?
            != (AfterPhaseHeadAdmission::FinishesStale {
                current_head: descendant,
            })
        {
            return Err("a trust-bound attempt pins the exact prepared head".to_string());
        }

        // Rewrite the prepared commit itself (as `git commit --amend` right
        // after the before phase would).
        run_git(&root, &["reset", "-q", "--soft", &manifest.repository_head])?;
        run_git(
            &root,
            &[
                "commit",
                "--no-gpg-sign",
                "--amend",
                "--allow-empty",
                "-qm",
                "rewritten",
            ],
        )?;
        let rewritten = crate::agent::artifact::current_git_head(&root)?;
        match after_phase_head_admission(&root, &manifest)? {
            AfterPhaseHeadAdmission::RefusedDiverged { current_head }
                if current_head == rewritten => {}
            other => return Err(format!("rewritten history must refuse: {other:?}")),
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// #9501 negative experiment: `status` read currentness from HEAD alone, so
    /// an uncommitted production edit after the finish still printed `current`
    /// while `receipt` refused the same state. Both now share one binding.
    #[test]
    fn finished_attempt_currentness_follows_worktree_drift_like_the_receipt() -> Result<(), String>
    {
        let root = test_repo_root("worktree-drift-currentness")?;
        let result = (|| -> Result<(), String> {
            let prepared = prepare_sample_attempt(&root, "seam:sample", "drift")?;
            let unrelated = root.join("target/ripr/unrelated.txt");
            std::fs::write(&unrelated, "prior unrelated bytes\n")
                .map_err(|error| error.to_string())?;
            let finished = finish_sample_attempt(&root, &prepared)?;
            if finished.state != RepairAttemptState::ReadyToFinish {
                return Err(format!("expected a finished attempt: {:?}", finished.state));
            }
            let head = crate::agent::artifact::current_git_head(&root)?;
            let reading = repair_attempt_head_reading(&root, &finished, Some(&head));
            if reading.currentness() != "current" {
                return Err(format!(
                    "undrifted finished attempt must read current: {reading:?}"
                ));
            }

            std::fs::write(&unrelated, "different unrelated bytes\n")
                .map_err(|error| error.to_string())?;
            if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current == Some(true)
            {
                return Err("changed unrelated operational path remained current".to_string());
            }
            std::fs::write(&unrelated, "prior unrelated bytes\n")
                .map_err(|error| error.to_string())?;
            if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current != Some(true)
            {
                return Err(
                    "restored unrelated operational path did not recover currentness".to_string(),
                );
            }

            let mut legacy = finished.clone();
            if let Some(after) = legacy.after.as_mut() {
                after.delta_binding = None;
            }
            let legacy_reading = repair_attempt_head_reading(&root, &legacy, Some(&head));
            if legacy_reading.head_current.is_some() {
                return Err(format!(
                    "legacy path-only binding must be unknown: {legacy_reading:?}"
                ));
            }
            let mut invalid = legacy.clone();
            if let Some(after) = invalid.after.as_mut() {
                after.delta_binding = Some("unknown-version".to_string());
            }
            if validate_manifest(&invalid).is_ok() {
                return Err("unknown delta binding version was accepted".to_string());
            }
            let manifest_bytes =
                std::fs::read(&prepared.manifest_path).map_err(|error| error.to_string())?;
            let mut legacy_json: serde_json::Value =
                serde_json::from_slice(&manifest_bytes).map_err(|error| error.to_string())?;
            legacy_json["after"]
                .as_object_mut()
                .ok_or("missing after")?
                .remove("delta_binding");
            let mut null_json = legacy_json.clone();
            null_json["after"]["delta_binding"] = serde_json::Value::Null;
            let null_manifest: RepairAttemptManifest =
                serde_json::from_value(null_json).map_err(|error| error.to_string())?;
            validate_manifest(&null_manifest)?;
            if repair_attempt_head_reading(&root, &null_manifest, Some(&head))
                .head_current
                .is_some()
            {
                return Err("null delta binding must remain unknown".to_string());
            }
            std::fs::write(
                &prepared.manifest_path,
                serde_json::to_vec(&legacy_json).map_err(|error| error.to_string())?,
            )
            .map_err(|error| error.to_string())?;
            let packet = root.join(&find_manifest_artifact(&finished, "agent_packet")?.path);
            let attempt = finished.repair_attempt_id.as_str();
            match receipt_binding_from(&root, None, "seam:sample", &packet, Some(attempt)) {
                Err(error)
                    if error
                        .message()
                        .contains("no post-change path identity binding") => {}
                other => return Err(format!("legacy receipt must be unavailable: {other:?}")),
            }
            std::fs::write(&prepared.manifest_path, manifest_bytes)
                .map_err(|error| error.to_string())?;

            // The selected path already appears in the finished delta. A
            // second edit keeps its kind (Modified) but changes its identity.
            let selected = root.join("tests/target.rs");
            let original = std::fs::read(&selected).map_err(|error| error.to_string())?;
            std::fs::write(&selected, b"#[test]\nfn focused() { assert!(false); }\n")
                .map_err(|error| error.to_string())?;
            if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current == Some(true)
            {
                return Err("second edit to bound selected path remained current".to_string());
            }
            match receipt_binding_from(&root, None, "seam:sample", &packet, Some(attempt)) {
                Err(error) if error.message().contains("tampered or stale") => {}
                other => return Err(format!("receipt must refuse changed test bytes: {other:?}")),
            }
            std::fs::write(&selected, original).map_err(|error| error.to_string())?;
            if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current != Some(true)
            {
                return Err("restored selected path did not recover currentness".to_string());
            }

            run_git(&root, &["add", "tests/target.rs"])?;
            if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current == Some(true)
            {
                return Err("staging the selected path remained current".to_string());
            }
            run_git(&root, &["reset", "-q", "HEAD", "--", "tests/target.rs"])?;
            if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current != Some(true)
            {
                return Err("restoring the index did not recover currentness".to_string());
            }
            let selected_bytes = std::fs::read(&selected).map_err(|error| error.to_string())?;
            std::fs::remove_file(&selected).map_err(|error| error.to_string())?;
            if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current == Some(true)
            {
                return Err("deleting the selected path remained current".to_string());
            }
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink("../README.md", &selected)
                    .map_err(|error| error.to_string())?;
                if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current
                    == Some(true)
                {
                    return Err(
                        "replacing the selected path with a symlink remained current".to_string(),
                    );
                }
                std::fs::remove_file(&selected).map_err(|error| error.to_string())?;
            }
            std::fs::write(&selected, selected_bytes).map_err(|error| error.to_string())?;
            if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current != Some(true)
            {
                return Err(
                    "restoring the deleted selected path did not recover currentness".to_string(),
                );
            }

            // Drift: an uncommitted production edit outside the allowed
            // surface after the verdict was bound. HEAD does not move.
            let production = root.join("src.rs");
            std::fs::write(&production, "pub fn drifted() {}\n")
                .map_err(|error| format!("write {} failed: {error}", production.display()))?;
            if crate::agent::artifact::current_git_head(&root)? != head {
                return Err("the drift must not move HEAD".to_string());
            }
            let drifted = repair_attempt_head_reading(&root, &finished, Some(&head));
            if drifted.currentness() == "current" {
                return Err(format!(
                    "a drifted worktree must not read current: {drifted:?}"
                ));
            }
            // The authority path refuses the same state, and issues the
            // receipt before the drift.
            match receipt_binding_from(&root, None, "seam:sample", &packet, Some(attempt)) {
                Err(error) if error.message().contains("tampered or stale") => {}
                other => return Err(format!("receipt must refuse drift: {other:?}")),
            }
            std::fs::remove_file(&production)
                .map_err(|error| format!("remove {} failed: {error}", production.display()))?;
            let restored = repair_attempt_head_reading(&root, &finished, Some(&head));
            if restored.currentness() != "current" {
                return Err(format!(
                    "reverting the drift must restore current: {restored:?}"
                ));
            }
            receipt_binding_from(&root, None, "seam:sample", &packet, Some(attempt))
                .map_err(|error| error.message())?;
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    #[test]
    fn ignored_selected_test_uses_content_identity_for_currentness() -> Result<(), String> {
        let root = test_repo_root("ignored-bound-test")?;
        let result = (|| -> Result<(), String> {
            std::fs::write(root.join(".gitignore"), "tests/target.py\n")
                .map_err(|error| error.to_string())?;
            run_git(&root, &["add", ".gitignore"])?;
            run_git(&root, &["commit", "-q", "-m", "ignore selected test"])?;
            // Rust external targets must already be committed; an ignored
            // Python test retains the path-only content-identity control.
            let prepared = prepare_sample_attempt_for_target(
                &root,
                "seam:sample",
                "ignored",
                "tests/target.py",
            )?;
            std::fs::write(root.join("tests/target.py"), "def test_focused(): pass\n")
                .map_err(|error| error.to_string())?;
            let packet =
                root.join(&find_manifest_artifact(&prepared.manifest, "agent_packet")?.path);
            finish_repair_attempt(
                &root,
                &prepared.manifest.repair_attempt_id,
                &packet,
                HeadMovement::AdmitDescendantCommits,
            )?;
            let finished =
                load_repair_attempt_manifest(&root, &prepared.manifest.repair_attempt_id)?;
            let head = crate::agent::artifact::current_git_head(&root)?;
            if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current != Some(true)
            {
                return Err("ignored selected test was not initially current".to_string());
            }
            let selected = root.join("tests/target.py");
            let original = std::fs::read(&selected).map_err(|error| error.to_string())?;
            std::fs::write(&selected, b"def test_changed(): pass\n")
                .map_err(|error| error.to_string())?;
            if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current == Some(true)
            {
                return Err("changed ignored selected test remained current".to_string());
            }
            std::fs::write(&selected, original).map_err(|error| error.to_string())?;
            if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current != Some(true)
            {
                return Err("restored ignored test did not recover currentness".to_string());
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// The after-phase window decision observes the production currentness
    /// predicate `finish_repair_attempt_from` calls, not just helper
    /// equality (#5930, #6827 review): a `before` identity that predates an
    /// A-B-A swap decides `current=false` even though the commit comparison
    /// alone would pass. Movement cannot be injected mid-evaluation
    /// deterministically, so the test brackets the decision with a stale
    /// `before`, which is exactly what the call site passes after a
    /// mid-window swap.
    #[test]
    fn after_phase_window_reports_an_a_b_a_swap_as_not_current() -> Result<(), String> {
        let root = test_repo_root("window-aba")?;
        let head = crate::agent::artifact::current_git_head(&root)?;
        let before = crate::agent::artifact::current_git_head_identity(&root)?;
        let (current, recorded) = after_phase_window_is_current(
            &root,
            &before,
            &head,
            HeadMovement::AdmitDescendantCommits,
        )?;
        if !current {
            return Err("a quiet window at the manifest head must be current".to_string());
        }
        if recorded != head {
            return Err(format!(
                "the window must record the bracketing head, got {recorded}"
            ));
        }
        // A -> B -> A between the bracketing reads.
        run_git(
            &root,
            &[
                "commit",
                "--no-gpg-sign",
                "--allow-empty",
                "-qm",
                "interleaved",
            ],
        )?;
        run_git(&root, &["reset", "-q", "--soft", &head])?;
        if crate::agent::artifact::current_git_head(&root)? != head {
            return Err("the swap setup must return HEAD to the same commit".to_string());
        }
        let (moved, _) = after_phase_window_is_current(
            &root,
            &before,
            &head,
            HeadMovement::AdmitDescendantCommits,
        )?;
        if moved {
            return Err("an A-B-A swap inside the window must not be current".to_string());
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    fn prepare_sample_attempt(
        root: &Path,
        seam_id: &str,
        label: &str,
    ) -> Result<BeginRepairAttemptResult, String> {
        prepare_sample_attempt_for_target(root, seam_id, label, "tests/target.rs")
    }

    fn prepare_sample_attempt_for_target(
        root: &Path,
        seam_id: &str,
        label: &str,
        target: &str,
    ) -> Result<BeginRepairAttemptResult, String> {
        let workflow = root.join("target/ripr/workflow");
        std::fs::create_dir_all(&workflow)
            .map_err(|error| format!("create {} failed: {error}", workflow.display()))?;
        let before = workflow.join(format!("before-{label}.json"));
        let packet = workflow.join(format!("packet-{label}.json"));
        let baseline = workflow.join(format!("baseline-{label}.json"));
        // Evidence-grade before snapshot, not an opaque blob: terminal-receipt
        // and retention tests bind verify documents to its validated content
        // digest, and every other consumer treats the bytes opaquely.
        let before_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
            root,
            serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
                seam_id,
                "predicate_boundary",
                "src/lib.rs",
                1,
                "weakly_gripped",
            )]),
        )?;
        std::fs::write(&before, before_snapshot.as_bytes())
            .map_err(|error| format!("write {} failed: {error}", before.display()))?;
        let packet_value = serde_json::json!({
            "seam_id": seam_id,
            "allowed_edit_surface": [target],
            "forbidden_files": []
        });
        let packet_text = serde_json::to_string_pretty(&packet_value)
            .map_err(|error| format!("serialize test packet failed: {error}"))?;
        std::fs::write(&packet, packet_text.as_bytes())
            .map_err(|error| format!("write {} failed: {error}", packet.display()))?;
        let policy = edit_cage_policy_from_packet(&packet_text, seam_id)?;
        write_edit_cage_baseline(root, &baseline, &policy)?;
        begin_repair_attempt_with(BeginRepairAttemptOptions {
            root,
            root_argument: root,
            seam_id,
            sources: &[
                BeforeArtifactSource {
                    role: "before_snapshot",
                    path: &before,
                },
                BeforeArtifactSource {
                    role: "agent_packet",
                    path: &packet,
                },
                BeforeArtifactSource {
                    role: "edit_cage_baseline",
                    path: &baseline,
                },
            ],
            expected_repository_head: None,
            next_command_suffix: None,
            store: None,
        })
    }

    fn test_repo_root(label: &str) -> Result<PathBuf, String> {
        let root = test_root(label)?;
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        let readme = root.join("README.md");
        std::fs::write(&readme, "# test\n")
            .map_err(|error| format!("write {} failed: {error}", readme.display()))?;
        // The external Rust cage requires a committed selected target at
        // before-time. An empty Rust file is a clean insertion surface for
        // the lifecycle fixtures that add focused() after preparing an attempt.
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|error| format!("create tests dir failed: {error}"))?;
        std::fs::write(root.join("tests/target.rs"), "")
            .map_err(|error| format!("write baseline target failed: {error}"))?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        Ok(root)
    }

    fn finish_sample_attempt(
        root: &Path,
        prepared: &BeginRepairAttemptResult,
    ) -> Result<RepairAttemptManifest, String> {
        let test_path = root.join("tests/target.rs");
        std::fs::create_dir_all(
            test_path
                .parent()
                .ok_or_else(|| "test path has no parent".to_string())?,
        )
        .map_err(|error| format!("create tests dir failed: {error}"))?;
        std::fs::write(&test_path, "#[test]\nfn focused() {}\n")
            .map_err(|error| format!("write {} failed: {error}", test_path.display()))?;
        let packet = root.join(&find_manifest_artifact(&prepared.manifest, "agent_packet")?.path);
        finish_repair_attempt(
            root,
            &prepared.manifest.repair_attempt_id,
            &packet,
            HeadMovement::AdmitDescendantCommits,
        )?;
        load_repair_attempt_manifest(root, &prepared.manifest.repair_attempt_id)
    }

    fn bound_receipt_bytes(manifest: &RepairAttemptManifest) -> Result<Vec<u8>, String> {
        bound_receipt_bytes_with_verify(manifest, None)
    }

    /// An attempt whose captured baseline already records `ambiguous: true`
    /// is born unscorable: the manifest must say so in its limitations at
    /// before-time (#7204), not exit 0 with the ambiguity living only in the
    /// baseline artifact.
    #[test]
    fn ambiguous_baseline_attempt_discloses_the_ambiguity_in_its_manifest() -> Result<(), String> {
        let root = test_repo_root("ambiguous-baseline-disclosure")?;
        let result = (|| -> Result<(), String> {
            crate::testing::fixture_git::stage_case_collision_index_entries(&root)?;
            let prepared = prepare_sample_attempt(&root, "seam:sample", "ambiguous")?;
            // Control 1: the staged baseline really is the ambiguous one, so
            // the limitation below cannot drift from the artifact it cites.
            let baseline_artifact =
                find_manifest_artifact(&prepared.manifest, "edit_cage_baseline")?;
            let baseline_bytes = std::fs::read(root.join(&baseline_artifact.path))
                .map_err(|error| format!("read staged baseline failed: {error}"))?;
            // Control 2: the bytes this test decodes are the exact bytes the
            // manifest binds, so a capture-side artifact swap or rename
            // cannot bypass the disclosure without failing here.
            if u64::try_from(baseline_bytes.len()).map_err(|error| error.to_string())?
                != baseline_artifact.bytes
                || sha256_bytes(&baseline_bytes) != baseline_artifact.sha256
            {
                return Err(
                    "the manifest's edit_cage_baseline binding does not match the staged bytes"
                        .to_string(),
                );
            }
            let baseline: serde_json::Value = serde_json::from_slice(&baseline_bytes)
                .map_err(|error| format!("decode staged baseline failed: {error}"))?;
            if baseline["ambiguous"] != serde_json::Value::Bool(true) {
                return Err(format!(
                    "fixture baseline must record the ambiguity, got: {baseline}"
                ));
            }
            let joined = prepared.manifest.limitations.join("\n");
            if !joined.contains("ambiguous") {
                return Err(format!(
                    "an attempt born with an ambiguous baseline must disclose it in the manifest limitations: {joined}"
                ));
            }
            Ok(())
        })();
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        result
    }

    /// #13216: decoding is a distinct requirement from digest binding. A
    /// missing/nonboolean flag in bound bytes must remain unavailable, never
    /// a legacy false default. The test rebinds only the reader's in-memory
    /// artifact descriptor; it does not claim a tampered manifest validates.
    #[test]
    fn retained_baseline_reader_refuses_bound_malformed_ambiguity() -> Result<(), String> {
        let root = test_repo_root("baseline-reading-malformed")?;
        let result = (|| -> Result<(), String> {
            let prepared = prepare_sample_attempt(&root, "seam:sample", "reader")?;
            let original = prepared.manifest;
            assert_eq!(
                repair_attempt_baseline_reading(&root, &original),
                RepairAttemptBaselineReading::Unambiguous
            );
            let artifact = find_manifest_artifact(&original, "edit_cage_baseline")?;
            let path = root.join(&artifact.path);
            let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
            let baseline: serde_json::Value =
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            for malformed in [None, Some(serde_json::json!("false"))] {
                let mut value = baseline.clone();
                let object = value
                    .as_object_mut()
                    .ok_or_else(|| "captured baseline is not an object".to_string())?;
                match malformed {
                    Some(flag) => {
                        object.insert("ambiguous".to_string(), flag);
                    }
                    None => {
                        object.remove("ambiguous");
                    }
                }
                let changed = serde_json::to_vec(&value).map_err(|error| error.to_string())?;
                std::fs::write(&path, &changed).map_err(|error| error.to_string())?;
                let mut rebound = original.clone();
                let descriptor = rebound
                    .artifacts
                    .iter_mut()
                    .find(|entry| entry.role == "edit_cage_baseline")
                    .ok_or_else(|| "fixture lost its baseline descriptor".to_string())?;
                descriptor.bytes =
                    u64::try_from(changed.len()).map_err(|error| error.to_string())?;
                descriptor.sha256 = sha256_bytes(&changed);
                let reading = repair_attempt_baseline_reading(&root, &rebound);
                assert_eq!(reading.ambiguous(), None);
                assert!(!reading.permits_continuation());
                assert!(
                    reading
                        .unavailable_reason()
                        .is_some_and(|reason| reason.contains("decode edit-cage baseline failed"))
                );
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// The disclosure is earned, not unconditional: a clean baseline keeps
    /// the manifest's happy-path limitations exactly as before (#7204).
    #[test]
    fn clean_baseline_attempt_manifest_stays_without_an_ambiguity_disclosure() -> Result<(), String>
    {
        let root = test_repo_root("clean-baseline-disclosure")?;
        let result = (|| -> Result<(), String> {
            let prepared = prepare_sample_attempt(&root, "seam:sample", "clean")?;
            let ambiguous_limitation = prepared
                .manifest
                .limitations
                .iter()
                .find(|limitation| limitation.contains("ambiguous"));
            if let Some(limitation) = ambiguous_limitation {
                return Err(format!(
                    "a clean baseline must not carry an ambiguity disclosure: {limitation}"
                ));
            }
            Ok(())
        })();
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        result
    }

    /// Retain a receipt/verify pair through the production path and return
    /// the reloaded manifest.
    fn retain_minted_pair(
        root: &Path,
        finished: &RepairAttemptManifest,
        receipt_bytes: &[u8],
        verify_bytes: &[u8],
    ) -> Result<RepairAttemptManifest, String> {
        let reports = root.join("target/ripr/reports");
        std::fs::create_dir_all(&reports)
            .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
        let receipt_source = reports.join("agent-receipt.json");
        let verify_source = root.join("target/ripr/workflow/agent-verify.json");
        std::fs::write(&receipt_source, receipt_bytes)
            .map_err(|error| format!("write receipt failed: {error}"))?;
        std::fs::write(&verify_source, verify_bytes)
            .map_err(|error| format!("write verify failed: {error}"))?;
        retain_terminal_evidence(
            root,
            &finished.repair_attempt_id,
            &[
                BeforeArtifactSource {
                    role: TERMINAL_RECEIPT_ROLE,
                    path: &receipt_source,
                },
                BeforeArtifactSource {
                    role: TERMINAL_VERIFY_ROLE,
                    path: &verify_source,
                },
            ],
        )?;
        load_repair_attempt_manifest(root, &finished.repair_attempt_id)
    }

    /// Rewrite one retained terminal artifact's bytes and rebind its manifest
    /// entry (bytes + sha256), as a forgery that also holds the manifest
    /// would. Returns the reloaded manifest.
    fn rewrite_retained_terminal_artifact(
        root: &Path,
        manifest: &RepairAttemptManifest,
        role: &str,
        bytes: &[u8],
    ) -> Result<RepairAttemptManifest, String> {
        let artifact_path = root.join(
            &find_terminal_artifact_by_role(manifest, role)
                .ok_or_else(|| format!("retained pair has no {role}"))?
                .path,
        );
        std::fs::write(&artifact_path, bytes)
            .map_err(|error| format!("write forged {role} failed: {error}"))?;
        let manifest_path = repair_attempt_directory(root, &manifest.repair_attempt_id)
            .join(REPAIR_ATTEMPT_MANIFEST);
        let manifest_raw = std::fs::read_to_string(&manifest_path)
            .map_err(|error| format!("read manifest failed: {error}"))?;
        let mut manifest_value: serde_json::Value = serde_json::from_str(&manifest_raw)
            .map_err(|error| format!("parse manifest failed: {error}"))?;
        let entry = manifest_value["terminal_artifacts"]
            .as_array_mut()
            .ok_or("manifest lost terminal_artifacts")?
            .iter_mut()
            .find(|artifact| artifact["role"] == role)
            .ok_or_else(|| format!("manifest lost its {role} entry"))?;
        entry["sha256"] = serde_json::Value::String(sha256_bytes(bytes));
        entry["bytes"] =
            serde_json::Value::from(u64::try_from(bytes.len()).map_err(|error| error.to_string())?);
        std::fs::write(
            &manifest_path,
            serde_json::to_vec_pretty(&manifest_value)
                .map_err(|error| format!("serialize rebound manifest failed: {error}"))?,
        )
        .map_err(|error| format!("write rebound manifest failed: {error}"))?;
        load_repair_attempt_manifest(root, &manifest.repair_attempt_id)
    }

    /// The CLI status disposition for one attempt, plus whether the
    /// unconfirmed-receipt warning fired.
    fn cli_disposition_for(root: &Path, attempt_id: &str) -> Result<(String, bool), String> {
        let report = crate::app::agent_status::build_agent_status_report_from(root, root, None);
        let attempt = report
            .repair_attempts
            .iter()
            .find(|attempt| attempt.attempt_id == attempt_id)
            .ok_or("status lost the attempt")?;
        let warned = report
            .warnings
            .iter()
            .any(|warning| warning.kind == "repair_receipt_unconfirmed");
        Ok((attempt.disposition.to_string(), warned))
    }

    fn bound_receipt_bytes_with_verify(
        manifest: &RepairAttemptManifest,
        verify_sha256: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let after = manifest
            .after
            .as_ref()
            .ok_or("finished sample has no after")?;
        let mut provenance = serde_json::json!({ "movement": "unchanged" });
        if let Some(sha256) = verify_sha256 {
            provenance["verify_artifact"] = serde_json::json!({
                "path": crate::agent::loop_commands::WORKFLOW_AGENT_VERIFY_ARTIFACT,
                "sha256": sha256
            });
        }
        let value = serde_json::json!({
            "status": "advisory",
            "provenance": provenance,
            "repair_attempt": {
                "attempt_id": after.attempt_id.as_str(),
                "after_head": after.repository_head,
                "delta_sha256": after.delta_sha256,
                "packet_sha256": after.packet_sha256
            }
        });
        serde_json::to_vec_pretty(&value)
            .map_err(|error| format!("serialize sample receipt failed: {error}"))
    }

    #[test]
    fn terminal_retention_survives_a_later_compatibility_receipt() -> Result<(), String> {
        let root = test_repo_root("retain-terminal")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "a")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        let before_commitment = std::fs::read_to_string(
            repair_attempt_directory(&root, &finished.repair_attempt_id)
                .join(REPAIR_ATTEMPT_COMMITMENT),
        )
        .map_err(|error| format!("read before commitment failed: {error}"))?;

        let reports = root.join("target/ripr/reports");
        std::fs::create_dir_all(&reports)
            .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
        let receipt_path = reports.join("agent-receipt.json");
        let verify_path = root.join("target/ripr/workflow/agent-verify.json");
        let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "unchanged")?;
        std::fs::write(&receipt_path, &receipt_bytes)
            .map_err(|error| format!("write receipt failed: {error}"))?;
        std::fs::write(&verify_path, &verify_bytes)
            .map_err(|error| format!("write verify failed: {error}"))?;

        retain_terminal_evidence(
            &root,
            &finished.repair_attempt_id,
            &[
                BeforeArtifactSource {
                    role: TERMINAL_RECEIPT_ROLE,
                    path: &receipt_path,
                },
                BeforeArtifactSource {
                    role: TERMINAL_VERIFY_ROLE,
                    path: &verify_path,
                },
            ],
        )?;
        let retained = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
        let after_commitment = std::fs::read_to_string(
            repair_attempt_directory(&root, &retained.repair_attempt_id)
                .join(REPAIR_ATTEMPT_COMMITMENT),
        )
        .map_err(|error| format!("reread before commitment failed: {error}"))?;
        if before_commitment != after_commitment {
            return Err("terminal retention rewrote the immutable before commitment".to_string());
        }
        match load_attempt_terminal_receipt(&root, &retained) {
            AttemptTerminalReceipt::Issued { path, value } => {
                if !path.contains(retained.repair_attempt_id.as_str()) {
                    return Err(format!("retained path left the attempt directory: {path}"));
                }
                if value["repair_attempt"]["attempt_id"] != retained.repair_attempt_id.as_str() {
                    return Err("retained receipt is not bound to this attempt".to_string());
                }
            }
            other => return Err(format!("expected issued local receipt, got {other:?}")),
        }

        std::fs::write(
            &receipt_path,
            b"{\"repair_attempt\":{\"attempt_id\":\"other\"}}\n",
        )
        .map_err(|error| format!("overwrite compatibility receipt failed: {error}"))?;
        match load_attempt_terminal_receipt(&root, &retained) {
            AttemptTerminalReceipt::Issued { .. } => {}
            other => {
                return Err(format!(
                    "rewriting the one-slot projection must not drop A's result: {other:?}"
                ));
            }
        }

        let local = root.join(
            find_terminal_artifact_by_role(&retained, TERMINAL_RECEIPT_ROLE)
                .ok_or("missing retained receipt")?
                .path
                .clone(),
        );
        std::fs::write(&local, b"tampered")
            .map_err(|error| format!("tamper local receipt failed: {error}"))?;
        match load_attempt_terminal_receipt(&root, &retained) {
            AttemptTerminalReceipt::Unavailable { .. } => {}
            other => {
                return Err(format!(
                    "a tampered local receipt must be unavailable, not {other:?}"
                ));
            }
        }

        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    #[test]
    fn terminal_receipt_path_escape_is_unavailable() -> Result<(), String> {
        let root = test_repo_root("retain-escape")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "escape")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        // Retain a complete pair through the production path; the escape
        // below is the only defect under test.
        let reports = root.join("target/ripr/reports");
        std::fs::create_dir_all(&reports)
            .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
        let receipt_source = reports.join("agent-receipt.json");
        let verify_source = root.join("target/ripr/workflow/agent-verify.json");
        std::fs::write(&receipt_source, bound_receipt_bytes(&finished)?)
            .map_err(|error| format!("write receipt failed: {error}"))?;
        std::fs::write(&verify_source, b"{\"kind\":\"verify\"}\n")
            .map_err(|error| format!("write verify failed: {error}"))?;
        retain_terminal_evidence(
            &root,
            &finished.repair_attempt_id,
            &[
                BeforeArtifactSource {
                    role: TERMINAL_RECEIPT_ROLE,
                    path: &receipt_source,
                },
                BeforeArtifactSource {
                    role: TERMINAL_VERIFY_ROLE,
                    path: &verify_source,
                },
            ],
        )?;
        let mut retained = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
        // Point the retained receipt at a same-bytes file outside the attempt.
        let outside = reports.join("other-receipt.json");
        std::fs::write(&outside, bound_receipt_bytes(&finished)?)
            .map_err(|error| format!("write outside receipt failed: {error}"))?;
        let receipt = retained
            .terminal_artifacts
            .iter_mut()
            .find(|artifact| artifact.role == TERMINAL_RECEIPT_ROLE)
            .ok_or("retained pair has no agent_receipt")?;
        receipt.path = display_path(
            outside
                .strip_prefix(&root)
                .map_err(|error| format!("outside receipt is not under root: {error}"))?,
        );
        match load_attempt_terminal_receipt(&root, &retained) {
            AttemptTerminalReceipt::Unavailable { reason, .. }
                if reason.contains("escapes its attempt") => {}
            other => {
                return Err(format!(
                    "a path outside the attempt must be unavailable, not {other:?}"
                ));
            }
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    #[test]
    fn terminal_receipt_without_verify_descriptor_is_unavailable() -> Result<(), String> {
        let root = test_repo_root("retain-no-verify-role")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "no-verify-role")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        let reports = root.join("target/ripr/reports");
        std::fs::create_dir_all(&reports)
            .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
        let receipt_source = reports.join("agent-receipt.json");
        let verify_source = root.join("target/ripr/workflow/agent-verify.json");
        let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "unchanged")?;
        std::fs::write(&receipt_source, &receipt_bytes)
            .map_err(|error| format!("write receipt failed: {error}"))?;
        std::fs::write(&verify_source, &verify_bytes)
            .map_err(|error| format!("write verify failed: {error}"))?;
        retain_terminal_evidence(
            &root,
            &finished.repair_attempt_id,
            &[
                BeforeArtifactSource {
                    role: TERMINAL_RECEIPT_ROLE,
                    path: &receipt_source,
                },
                BeforeArtifactSource {
                    role: TERMINAL_VERIFY_ROLE,
                    path: &verify_source,
                },
            ],
        )?;
        let mut retained = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
        match load_attempt_terminal_receipt(&root, &retained) {
            AttemptTerminalReceipt::Issued { .. } => {}
            other => return Err(format!("the retained pair must read issued: {other:?}")),
        }
        // The before commitment excludes `terminal_artifacts`, so dropping the
        // verify descriptor models a manifest that lost its verify role; the
        // surviving receipt alone must not read `finished_*`.
        retained
            .terminal_artifacts
            .retain(|artifact| artifact.role != TERMINAL_VERIFY_ROLE);
        match load_attempt_terminal_receipt(&root, &retained) {
            AttemptTerminalReceipt::Unavailable { reason, .. }
                if reason.contains("no agent_verify") => {}
            other => {
                return Err(format!(
                    "a receipt without its verify role must be unavailable, not {other:?}"
                ));
            }
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    #[test]
    fn pending_terminal_retention_completes_from_a_matching_projection() -> Result<(), String> {
        let root = test_repo_root("retain-pending")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "pending")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        // A qualifying projection: the canonical verify render over the
        // retained before snapshot and a descendant-head after snapshot, plus
        // a verdict-consistent receipt. Commit the finished test edit first
        // so the after snapshot's head descends from the before head.
        run_git(&root, &["add", "tests/target.rs"])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "focused test"])?;
        let after_path = root.join("target/ripr/workflow/after.json");
        let after_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
            root.as_path(),
            serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
                "seam:sample",
                "predicate_boundary",
                "src/lib.rs",
                1,
                "strongly_gripped",
            )]),
        )?;
        std::fs::write(&after_path, after_snapshot.as_bytes())
            .map_err(|error| format!("write {} failed: {error}", after_path.display()))?;
        let retained_before =
            root.join(&find_manifest_artifact(&finished, "before_snapshot")?.path);
        let verify = crate::testing::verify_fixture::mint_canonical_verify(
            root.as_path(),
            &retained_before,
            &after_path,
        )?;
        let verify_value: serde_json::Value = serde_json::from_str(&verify)
            .map_err(|error| format!("parse canonical verify failed: {error}"))?;
        let movement = verify_value["changed_seams"][0]["change"]
            .as_str()
            .ok_or("canonical verify lost its seam movement")?;
        if movement != "improved" {
            return Err(format!(
                "canonical verify must record improved movement, got {movement}"
            ));
        }
        let reports = root.join("target/ripr/reports");
        std::fs::create_dir_all(&reports)
            .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
        let verify_path = root.join("target/ripr/workflow/agent-verify.json");
        std::fs::write(&verify_path, verify.as_bytes())
            .map_err(|error| format!("write verify failed: {error}"))?;
        let verify_bytes =
            std::fs::read(&verify_path).map_err(|error| format!("read verify failed: {error}"))?;
        std::fs::write(
            reports.join("agent-receipt.json"),
            mint_bound_receipt(&finished, movement, &sha256_bytes(&verify_bytes))?,
        )
        .map_err(|error| format!("write receipt failed: {error}"))?;

        if !complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
            return Err("matching compatibility receipt should complete retention".to_string());
        }
        let retained = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
        match load_attempt_terminal_receipt(&root, &retained) {
            AttemptTerminalReceipt::Issued { .. } => {}
            other => return Err(format!("pending completion did not retain: {other:?}")),
        }
        if complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
            return Err("a second completion must be a no-op".to_string());
        }

        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    #[test]
    fn pending_terminal_retention_refuses_a_replaced_verify_projection() -> Result<(), String> {
        let root = test_repo_root("retain-pending-verify")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "pending-verify")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        let reports = root.join("target/ripr/reports");
        std::fs::create_dir_all(&reports)
            .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
        let original_verify = b"{\"kind\":\"verify\",\"attempt\":\"a\"}\n";
        std::fs::write(
            reports.join("agent-receipt.json"),
            bound_receipt_bytes_with_verify(&finished, Some(&sha256_bytes(original_verify)))?,
        )
        .map_err(|error| format!("write receipt failed: {error}"))?;
        std::fs::write(
            root.join("target/ripr/workflow/agent-verify.json"),
            b"{\"kind\":\"verify\",\"attempt\":\"b\"}\n",
        )
        .map_err(|error| format!("write replaced verify failed: {error}"))?;

        if complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
            return Err(
                "a replaced verify projection must not be retained as A's evidence".to_string(),
            );
        }
        let manifest = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
        if !manifest.terminal_artifacts.is_empty() {
            return Err("pending completion must leave terminal_artifacts empty".to_string());
        }

        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// #5256 F1: flipping the terminal receipt's verdict strings
    /// (`summary.receipt_state`, `summary.next_action.kind`, `seam.change`)
    /// and rebinding the manifest digest must read as a binding failure —
    /// never `finished` — with an `unconfirmed` disposition and warning.
    /// The forgery leaves `/provenance/movement` behind exactly as filed, so
    /// the receipt is also internally inconsistent.
    #[test]
    fn terminal_receipt_forged_verdict_never_reports_finished() -> Result<(), String> {
        let root = test_repo_root("forged-verdict")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "forged")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        // Honest gap-open pair first: the positive control reads issued.
        let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "unchanged")?;
        let reports = root.join("target/ripr/reports");
        std::fs::create_dir_all(&reports)
            .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
        let receipt_source = reports.join("agent-receipt.json");
        let verify_source = root.join("target/ripr/workflow/agent-verify.json");
        std::fs::write(&receipt_source, &receipt_bytes)
            .map_err(|error| format!("write receipt failed: {error}"))?;
        std::fs::write(&verify_source, &verify_bytes)
            .map_err(|error| format!("write verify failed: {error}"))?;
        retain_terminal_evidence(
            &root,
            &finished.repair_attempt_id,
            &[
                BeforeArtifactSource {
                    role: TERMINAL_RECEIPT_ROLE,
                    path: &receipt_source,
                },
                BeforeArtifactSource {
                    role: TERMINAL_VERIFY_ROLE,
                    path: &verify_source,
                },
            ],
        )?;
        let retained = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
        match load_attempt_terminal_receipt(&root, &retained) {
            AttemptTerminalReceipt::Issued { .. } => {}
            other => return Err(format!("honest pair must read issued, got {other:?}")),
        }
        // Forge the retained receipt exactly as filed, then rebind the
        // manifest entry (bytes + sha256). The before commitment excludes
        // `terminal_artifacts`, so the manifest itself stays valid.
        let receipt_path = root.join(
            &find_terminal_artifact_by_role(&retained, TERMINAL_RECEIPT_ROLE)
                .ok_or("retained pair has no agent_receipt")?
                .path,
        );
        let raw = std::fs::read(&receipt_path)
            .map_err(|error| format!("read retained receipt failed: {error}"))?;
        let mut forged: serde_json::Value = serde_json::from_slice(&raw)
            .map_err(|error| format!("parse retained receipt failed: {error}"))?;
        forged["summary"]["receipt_state"] =
            serde_json::Value::String("receipt_movement_improved".to_string());
        forged["summary"]["next_action"]["kind"] =
            serde_json::Value::String("improved".to_string());
        forged["seam"]["change"] = serde_json::Value::String("improved".to_string());
        if forged["provenance"]["movement"] != "unchanged" {
            return Err("forgery precondition lost its unchanged movement".to_string());
        }
        let mut forged_bytes = serde_json::to_vec_pretty(&forged)
            .map_err(|error| format!("serialize forged receipt failed: {error}"))?;
        forged_bytes.push(b'\n');
        let forged_manifest = rewrite_retained_terminal_artifact(
            &root,
            &retained,
            TERMINAL_RECEIPT_ROLE,
            &forged_bytes,
        )?;
        match load_attempt_terminal_receipt(&root, &forged_manifest) {
            AttemptTerminalReceipt::Unavailable { reason, .. } if reason.contains("verdict") => {}
            other => {
                return Err(format!(
                    "a forged verdict must fail verdict binding, got {other:?}"
                ));
            }
        }
        let report = crate::app::agent_status::build_agent_status_report_from(&root, &root, None);
        let attempt = report
            .repair_attempts
            .iter()
            .find(|attempt| attempt.attempt_id == forged_manifest.repair_attempt_id.as_str())
            .ok_or("status lost the forged attempt")?;
        if attempt.disposition == "finished" {
            return Err("a forged verdict must never report finished".to_string());
        }
        if attempt.disposition != "unconfirmed" {
            return Err(format!(
                "a forged verdict must read unconfirmed, got {}",
                attempt.disposition
            ));
        }
        if !report
            .warnings
            .iter()
            .any(|warning| warning.kind == "repair_receipt_unconfirmed")
        {
            return Err("a forged verdict must warn it is unconfirmed".to_string());
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// #5256 F2: planted workflow receipt+verify files that are 4-field bound
    /// and digest-consistent — but verdict-inconsistent and non-canonical —
    /// must not be promoted by pending retention, and status must not read
    /// them as finished through the legacy fallback either.
    #[test]
    fn pending_terminal_retention_refuses_planted_projection() -> Result<(), String> {
        let root = test_repo_root("planted-retention")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "planted")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        // The plant passes the old checks: the receipt is 4-field bound and
        // records the planted verify's digest. It claims improved while the
        // verify records unchanged, and the hand-shaped verify is not the
        // canonical render of the named snapshots.
        let (_, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "unchanged")?;
        let (receipt_bytes, _) = mint_bound_receipt_pair(&root, &finished, "improved")?;
        let mut planted: serde_json::Value = serde_json::from_slice(&receipt_bytes)
            .map_err(|error| format!("parse planted receipt failed: {error}"))?;
        planted["provenance"]["verify_artifact"]["sha256"] =
            serde_json::Value::String(sha256_bytes(&verify_bytes));
        let mut planted_bytes = serde_json::to_vec_pretty(&planted)
            .map_err(|error| format!("serialize planted receipt failed: {error}"))?;
        planted_bytes.push(b'\n');
        let reports = root.join("target/ripr/reports");
        std::fs::create_dir_all(&reports)
            .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
        std::fs::write(reports.join("agent-receipt.json"), &planted_bytes)
            .map_err(|error| format!("plant receipt failed: {error}"))?;
        std::fs::write(
            root.join("target/ripr/workflow/agent-verify.json"),
            &verify_bytes,
        )
        .map_err(|error| format!("plant verify failed: {error}"))?;
        if complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
            return Err("a planted projection must not complete retention".to_string());
        }
        let manifest = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
        if !manifest.terminal_artifacts.is_empty() {
            return Err("a refused plant must leave terminal_artifacts empty".to_string());
        }
        let report = crate::app::agent_status::build_agent_status_report_from(&root, &root, None);
        let attempt = report
            .repair_attempts
            .iter()
            .find(|attempt| attempt.attempt_id == finished.repair_attempt_id.as_str())
            .ok_or("status lost the planted attempt")?;
        if attempt.disposition == "finished" {
            return Err("a planted projection must never report finished".to_string());
        }
        if attempt.disposition != "unconfirmed" {
            return Err(format!(
                "a planted projection must read unconfirmed, got {}",
                attempt.disposition
            ));
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// Pending retention runs the full canonical receipt-issuance validation,
    /// not just binding and consistency: a verdict-consistent pair that is
    /// not the canonical render of the named snapshots must still be refused.
    /// This isolates the canonical gate — the consistency gate alone would
    /// admit this pair. The legacy status read refuses it too, through the
    /// same canonical admission over the still-present snapshots.
    #[test]
    fn pending_terminal_retention_requires_canonical_verify() -> Result<(), String> {
        let root = test_repo_root("retention-canonical")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "canonical")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        // Fully consistent improved pair, but hand-shaped: no canonical
        // render of the named snapshots can match it.
        let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "improved")?;
        let reports = root.join("target/ripr/reports");
        std::fs::create_dir_all(&reports)
            .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
        std::fs::write(reports.join("agent-receipt.json"), &receipt_bytes)
            .map_err(|error| format!("write receipt failed: {error}"))?;
        std::fs::write(
            root.join("target/ripr/workflow/agent-verify.json"),
            &verify_bytes,
        )
        .map_err(|error| format!("write verify failed: {error}"))?;
        // The snapshots are present, so readers can evaluate canonical
        // admission against them.
        let after_path = root.join("target/ripr/workflow/after.json");
        let after_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
            root.as_path(),
            serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
                "seam:sample",
                "predicate_boundary",
                "src/lib.rs",
                1,
                "strongly_gripped",
            )]),
        )?;
        std::fs::write(&after_path, after_snapshot.as_bytes())
            .map_err(|error| format!("write {} failed: {error}", after_path.display()))?;
        if complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
            return Err("a non-canonical projection must not complete retention".to_string());
        }
        let manifest = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
        if !manifest.terminal_artifacts.is_empty() {
            return Err("a refused projection must leave terminal_artifacts empty".to_string());
        }
        match canonically_admit_terminal_pair(&root, &verify_bytes) {
            CanonicalAdmission::Refused { .. } => {}
            other => {
                return Err(format!(
                    "a non-canonical projection must be refused admission, got {other:?}"
                ));
            }
        }
        let (disposition, warned) =
            cli_disposition_for(&root, finished.repair_attempt_id.as_str())?;
        if disposition == "finished" {
            return Err("a non-canonical projection must never report finished".to_string());
        }
        if disposition != "unconfirmed" {
            return Err(format!(
                "a refused non-canonical projection must read unconfirmed, got {disposition}"
            ));
        }
        if !warned {
            return Err(
                "a refused non-canonical projection must warn it is unconfirmed".to_string(),
            );
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// #5256 review R1: a retained receipt rewritten to another seam — with
    /// the same movement and a rebound manifest digest — must fail seam
    /// binding, never report finished. Each rendered seam field binds
    /// independently.
    #[test]
    fn terminal_receipt_wrong_seam_never_reports_finished() -> Result<(), String> {
        let root = test_repo_root("wrong-seam")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "wrong-seam")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "improved")?;
        let retained = retain_minted_pair(&root, &finished, &receipt_bytes, &verify_bytes)?;
        match load_attempt_terminal_receipt(&root, &retained) {
            AttemptTerminalReceipt::Issued { .. } => {}
            other => return Err(format!("honest pair must read issued, got {other:?}")),
        }
        // Each seam field binds independently: breaking either one alone
        // fails the shared validator while the other still matches.
        let honest: serde_json::Value = serde_json::from_slice(&receipt_bytes)
            .map_err(|error| format!("parse honest receipt failed: {error}"))?;
        for pointer in ["/seam/seam_id", "/provenance/seam_id"] {
            let mut broken = honest.clone();
            let slot = broken
                .pointer_mut(pointer)
                .ok_or_else(|| format!("honest receipt lost {pointer}"))?;
            *slot = serde_json::Value::String("seam:other".to_string());
            match validate_issued_receipt_evidence(&root, &finished, &broken, &verify_bytes) {
                Err(reason) if reason.contains("is not the attempt seam") => {}
                other => {
                    return Err(format!(
                        "breaking {pointer} alone must fail seam binding, got {other:?}"
                    ));
                }
            }
        }
        let raw = std::fs::read(
            root.join(
                &find_terminal_artifact_by_role(&retained, TERMINAL_RECEIPT_ROLE)
                    .ok_or("retained pair has no agent_receipt")?
                    .path,
            ),
        )
        .map_err(|error| format!("read retained receipt failed: {error}"))?;
        let mut forged: serde_json::Value = serde_json::from_slice(&raw)
            .map_err(|error| format!("parse retained receipt failed: {error}"))?;
        // Same movement, another seam: the verdict checks alone would pass.
        forged["seam"]["seam_id"] = serde_json::Value::String("seam:other".to_string());
        forged["provenance"]["seam_id"] = serde_json::Value::String("seam:other".to_string());
        let mut forged_bytes = serde_json::to_vec_pretty(&forged)
            .map_err(|error| format!("serialize forged receipt failed: {error}"))?;
        forged_bytes.push(b'\n');
        let forged_manifest = rewrite_retained_terminal_artifact(
            &root,
            &retained,
            TERMINAL_RECEIPT_ROLE,
            &forged_bytes,
        )?;
        match load_attempt_terminal_receipt(&root, &forged_manifest) {
            AttemptTerminalReceipt::Unavailable { reason, .. }
                if reason.contains("is not the attempt seam") => {}
            other => {
                return Err(format!(
                    "a wrong-seam receipt must fail seam binding, got {other:?}"
                ));
            }
        }
        let (disposition, warned) =
            cli_disposition_for(&root, forged_manifest.repair_attempt_id.as_str())?;
        if disposition == "finished" {
            return Err("a wrong-seam receipt must never report finished".to_string());
        }
        if disposition != "unconfirmed" {
            return Err(format!(
                "a wrong-seam receipt must read unconfirmed, got {disposition}"
            ));
        }
        if !warned {
            return Err("a wrong-seam receipt must warn it is unconfirmed".to_string());
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// #5256 review R1 (legacy path): a workflow receipt rewritten to another
    /// seam — digest-consistent with its verify document — must read
    /// unconfirmed through the legacy fallback, never finished, and must not
    /// be promoted.
    #[test]
    fn legacy_workflow_receipt_wrong_seam_is_unconfirmed() -> Result<(), String> {
        let root = test_repo_root("wrong-seam-legacy")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "wrong-seam")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "improved")?;
        let mut planted: serde_json::Value = serde_json::from_slice(&receipt_bytes)
            .map_err(|error| format!("parse planted receipt failed: {error}"))?;
        planted["seam"]["seam_id"] = serde_json::Value::String("seam:other".to_string());
        planted["provenance"]["seam_id"] = serde_json::Value::String("seam:other".to_string());
        // The verify digest still matches: only the seam binding is broken.
        let mut planted_bytes = serde_json::to_vec_pretty(&planted)
            .map_err(|error| format!("serialize planted receipt failed: {error}"))?;
        planted_bytes.push(b'\n');
        let reports = root.join("target/ripr/reports");
        std::fs::create_dir_all(&reports)
            .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
        std::fs::write(reports.join("agent-receipt.json"), &planted_bytes)
            .map_err(|error| format!("plant receipt failed: {error}"))?;
        std::fs::write(
            root.join("target/ripr/workflow/agent-verify.json"),
            &verify_bytes,
        )
        .map_err(|error| format!("plant verify failed: {error}"))?;
        if complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
            return Err("a wrong-seam projection must not complete retention".to_string());
        }
        let (disposition, warned) =
            cli_disposition_for(&root, finished.repair_attempt_id.as_str())?;
        if disposition == "finished" {
            return Err("a wrong-seam projection must never report finished".to_string());
        }
        if disposition != "unconfirmed" {
            return Err(format!(
                "a wrong-seam projection must read unconfirmed, got {disposition}"
            ));
        }
        if !warned {
            return Err("a wrong-seam projection must warn it is unconfirmed".to_string());
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// #5256 review R5: a retained receipt whose status says `advisory` while
    /// its own recorded analysis-outcome projection still says incomplete is
    /// a status-only forgery: it must fail status binding, never finished. A
    /// consistent incomplete pair stays issued as the control.
    #[test]
    fn terminal_receipt_status_flip_never_reports_finished() -> Result<(), String> {
        let root = test_repo_root("status-flip")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "status-flip")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "improved")?;
        let retained = retain_minted_pair(&root, &finished, &receipt_bytes, &verify_bytes)?;
        match load_attempt_terminal_receipt(&root, &retained) {
            AttemptTerminalReceipt::Issued { .. } => {}
            other => return Err(format!("honest pair must read issued, got {other:?}")),
        }
        // Consistent incomplete control: status and projection agree, so the
        // pair stays issued (the gap simply does not read closed).
        let mut control: serde_json::Value = serde_json::from_slice(&receipt_bytes)
            .map_err(|error| format!("parse retained receipt failed: {error}"))?;
        control["status"] = serde_json::Value::String("incomplete".to_string());
        control["analysis_outcome_status"] = serde_json::Value::String("incomplete".to_string());
        let mut control_bytes = serde_json::to_vec_pretty(&control)
            .map_err(|error| format!("serialize control receipt failed: {error}"))?;
        control_bytes.push(b'\n');
        let control_manifest = rewrite_retained_terminal_artifact(
            &root,
            &retained,
            TERMINAL_RECEIPT_ROLE,
            &control_bytes,
        )?;
        match load_attempt_terminal_receipt(&root, &control_manifest) {
            AttemptTerminalReceipt::Issued { .. } => {}
            other => {
                return Err(format!(
                    "a consistent incomplete receipt must stay issued, got {other:?}"
                ));
            }
        }
        // The attack: the projection says incomplete, the status says advisory.
        let mut forged: serde_json::Value = serde_json::from_slice(&control_bytes)
            .map_err(|error| format!("parse control receipt failed: {error}"))?;
        forged["status"] = serde_json::Value::String("advisory".to_string());
        let mut forged_bytes = serde_json::to_vec_pretty(&forged)
            .map_err(|error| format!("serialize forged receipt failed: {error}"))?;
        forged_bytes.push(b'\n');
        let forged_manifest = rewrite_retained_terminal_artifact(
            &root,
            &control_manifest,
            TERMINAL_RECEIPT_ROLE,
            &forged_bytes,
        )?;
        match load_attempt_terminal_receipt(&root, &forged_manifest) {
            AttemptTerminalReceipt::Unavailable { reason, .. }
                if reason.contains("does not match its recorded analysis outcome status") => {}
            other => {
                return Err(format!(
                    "a status-flipped receipt must fail status binding, got {other:?}"
                ));
            }
        }
        let (disposition, warned) =
            cli_disposition_for(&root, forged_manifest.repair_attempt_id.as_str())?;
        if disposition == "finished" {
            return Err("a status-flipped receipt must never report finished".to_string());
        }
        if disposition != "unconfirmed" {
            return Err(format!(
                "a status-flipped receipt must read unconfirmed, got {disposition}"
            ));
        }
        if !warned {
            return Err("a status-flipped receipt must warn it is unconfirmed".to_string());
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// #5256 review R6+R7: a joint rewrite of the verify document (seam
    /// change) and receipt (verdict fields), with the receipt's verify
    /// digest rebound, passes digest-plus-verdict validation — but the
    /// rewritten verify is not the canonical render of the still-present
    /// snapshots, so pending promotion must refuse it and readers must
    /// stay unconfirmed. Retained reads are validator-only by design: a
    /// retained pair claims a historical basis the live snapshots
    /// legitimately advance past, so admission is enforced at the
    /// promotion boundary, not at retained read.
    #[test]
    fn terminal_pair_joint_forgery_with_present_snapshots_is_refused() -> Result<(), String> {
        let root = test_repo_root("joint-forgery")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "joint")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        // Honest canonical unchanged pair: commit the focused test so the
        // after snapshot descends, then mint through the production render.
        run_git(&root, &["add", "tests/target.rs"])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "focused test"])?;
        let after_path = root.join("target/ripr/workflow/after.json");
        let after_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
            root.as_path(),
            serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
                "seam:sample",
                "predicate_boundary",
                "src/lib.rs",
                1,
                "weakly_gripped",
            )]),
        )?;
        std::fs::write(&after_path, after_snapshot.as_bytes())
            .map_err(|error| format!("write {} failed: {error}", after_path.display()))?;
        let retained_before =
            root.join(&find_manifest_artifact(&finished, "before_snapshot")?.path);
        let verify = crate::testing::verify_fixture::mint_canonical_verify(
            root.as_path(),
            &retained_before,
            &after_path,
        )?;
        let verify_value: serde_json::Value = serde_json::from_str(&verify)
            .map_err(|error| format!("parse canonical verify failed: {error}"))?;
        let movement = verify_value["unchanged_seams"][0]["change"]
            .as_str()
            .ok_or("canonical verify lost its seam movement")?;
        if movement != "unchanged" {
            return Err(format!(
                "canonical verify must record unchanged movement, got {movement}"
            ));
        }
        let verify_bytes = verify.into_bytes();
        let receipt_bytes =
            mint_bound_receipt(&finished, "unchanged", &sha256_bytes(&verify_bytes))?;
        // Positive control: the honest canonical pair is admitted. The
        // attempt stays unretained so the forged projection below can drive
        // pending promotion (promotion is a no-op once terminal artifacts
        // exist, which would make the refusal assertion vacuous).
        match canonically_admit_terminal_pair(&root, &verify_bytes) {
            CanonicalAdmission::Admitted => {}
            other => return Err(format!("honest pair must be admitted, got {other:?}")),
        }
        // Joint rewrite: the verify seam change and every receipt verdict
        // field move to improved together, with the digest and both manifest
        // entries rebound. Digest-plus-verdict validation passes by
        // construction; only canonical admission can refuse it.
        // The joint rewrite lands as a never-promoted pending projection
        // in the compatibility files, not as retained bytes.
        let mut forged_verify: serde_json::Value = serde_json::from_slice(&verify_bytes)
            .map_err(|error| format!("parse honest verify failed: {error}"))?;
        let unchanged = forged_verify["unchanged_seams"]
            .as_array_mut()
            .ok_or("retained verify lost unchanged_seams")?
            .pop()
            .ok_or("retained verify lost its seam row")?;
        let mut improved_row = unchanged;
        improved_row["change"] = serde_json::Value::String("improved".to_string());
        improved_row["after"] = serde_json::Value::String("strongly_gripped".to_string());
        forged_verify["changed_seams"]
            .as_array_mut()
            .ok_or("retained verify lost changed_seams")?
            .push(improved_row);
        forged_verify["summary"]["unchanged"] = serde_json::json!(0);
        forged_verify["summary"]["improved"] = serde_json::json!(1);
        let mut forged_verify_bytes = serde_json::to_vec_pretty(&forged_verify)
            .map_err(|error| format!("serialize forged verify failed: {error}"))?;
        forged_verify_bytes.push(b'\n');
        let mut forged_receipt: serde_json::Value = serde_json::from_slice(&receipt_bytes)
            .map_err(|error| format!("parse honest receipt failed: {error}"))?;
        forged_receipt["seam"]["change"] = serde_json::Value::String("improved".to_string());
        forged_receipt["provenance"]["movement"] =
            serde_json::Value::String("improved".to_string());
        forged_receipt["summary"]["receipt_state"] =
            serde_json::Value::String("receipt_movement_improved".to_string());
        forged_receipt["summary"]["next_action"]["kind"] =
            serde_json::Value::String("improved".to_string());
        forged_receipt["provenance"]["verify_artifact"]["sha256"] =
            serde_json::Value::String(sha256_bytes(&forged_verify_bytes));
        let mut forged_receipt_bytes = serde_json::to_vec_pretty(&forged_receipt)
            .map_err(|error| format!("serialize forged receipt failed: {error}"))?;
        forged_receipt_bytes.push(b'\n');
        // The validator alone passes: prove the joint rewrite is consistent.
        let forged_value: serde_json::Value = serde_json::from_slice(&forged_receipt_bytes)
            .map_err(|error| format!("parse forged receipt failed: {error}"))?;
        validate_issued_receipt_evidence(&root, &finished, &forged_value, &forged_verify_bytes)
            .map_err(|error| format!("joint forgery must pass the validator: {error}"))?;
        // ...but canonical admission refuses it, so pending promotion must
        // refuse it and readers stay unconfirmed.
        match canonically_admit_terminal_pair(&root, &forged_verify_bytes) {
            CanonicalAdmission::Refused { .. } => {}
            other => {
                return Err(format!(
                    "joint forgery must be refused admission, got {other:?}"
                ));
            }
        }
        let reports = root.join("target/ripr/reports");
        std::fs::create_dir_all(&reports)
            .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
        std::fs::write(reports.join("agent-receipt.json"), &forged_receipt_bytes)
            .map_err(|error| format!("write forged receipt failed: {error}"))?;
        std::fs::write(
            root.join("target/ripr/workflow/agent-verify.json"),
            &forged_verify_bytes,
        )
        .map_err(|error| format!("write forged verify failed: {error}"))?;
        if complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
            return Err("a jointly forged projection must not complete retention".to_string());
        }
        let manifest = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
        if !manifest.terminal_artifacts.is_empty() {
            return Err("a refused projection must leave terminal_artifacts empty".to_string());
        }
        let (disposition, warned) =
            cli_disposition_for(&root, finished.repair_attempt_id.as_str())?;
        if disposition == "finished" {
            return Err("a jointly forged pair must never report finished".to_string());
        }
        if disposition != "unconfirmed" {
            return Err(format!(
                "a jointly forged pair must read unconfirmed, got {disposition}"
            ));
        }
        if !warned {
            return Err("a jointly forged pair must warn it is unconfirmed".to_string());
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// #5256 CI regression: a retained honest pair keeps its reading after
    /// a later attempt advances the live shared snapshots. Canonical
    /// admission is enforced at promotion, never at retained read, so the
    /// earlier attempt still reports its retained outcome once its
    /// historical basis is no longer live.
    #[test]
    fn retained_honest_pair_survives_later_snapshot_advance() -> Result<(), String> {
        let root = test_repo_root("retained-advance")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "advance")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        run_git(&root, &["add", "tests/target.rs"])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "focused test"])?;
        let after_path = root.join("target/ripr/workflow/after.json");
        let after_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
            root.as_path(),
            serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
                "seam:sample",
                "predicate_boundary",
                "src/lib.rs",
                1,
                "weakly_gripped",
            )]),
        )?;
        std::fs::write(&after_path, after_snapshot.as_bytes())
            .map_err(|error| format!("write {} failed: {error}", after_path.display()))?;
        let retained_before =
            root.join(&find_manifest_artifact(&finished, "before_snapshot")?.path);
        let verify = crate::testing::verify_fixture::mint_canonical_verify(
            root.as_path(),
            &retained_before,
            &after_path,
        )?;
        let verify_bytes = verify.into_bytes();
        let receipt_bytes =
            mint_bound_receipt(&finished, "unchanged", &sha256_bytes(&verify_bytes))?;
        let retained = retain_minted_pair(&root, &finished, &receipt_bytes, &verify_bytes)?;
        match load_attempt_terminal_receipt(&root, &retained) {
            AttemptTerminalReceipt::Issued { .. } => {}
            other => return Err(format!("honest pair must read issued, got {other:?}")),
        }
        let (first_disposition, _) =
            cli_disposition_for(&root, finished.repair_attempt_id.as_str())?;
        // A later attempt advances the live shared after snapshot. The
        // retained pair's basis is historical; the advance must not
        // un-issue it.
        let advanced = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
            root.as_path(),
            serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
                "seam:sample",
                "predicate_boundary",
                "src/lib.rs",
                1,
                "strongly_gripped",
            )]),
        )?;
        std::fs::write(&after_path, advanced.as_bytes())
            .map_err(|error| format!("advance {} failed: {error}", after_path.display()))?;
        match load_attempt_terminal_receipt(&root, &retained) {
            AttemptTerminalReceipt::Issued { .. } => {}
            other => {
                return Err(format!(
                    "honest pair must stay issued after the snapshots advance, got {other:?}"
                ));
            }
        }
        let (later_disposition, _) =
            cli_disposition_for(&root, finished.repair_attempt_id.as_str())?;
        if later_disposition != first_disposition {
            return Err(format!(
                "honest pair must keep disposition {first_disposition} after the snapshots advance, got {later_disposition}"
            ));
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// #3056: `before_produced_from_dirty` / `after_produced_from_dirty` are
    /// read-time Historical observations like `artifact_currentness`, so a
    /// verify document minted before they existed (or when the artifact was
    /// still current) must stay admitted after the artifact became
    /// historical-and-dirty-produced. Dropping the two `remove()` strips in
    /// `canonically_admit_terminal_pair` makes the flagless pair refused.
    #[test]
    fn terminal_pair_minted_without_produced_from_dirty_stays_admitted() -> Result<(), String> {
        let root = test_repo_root("produced-from-dirty-strip")?;
        let dirty_source = root.join("src/lib.rs");
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create src failed: {error}"))?;
        std::fs::write(&dirty_source, "pub fn sample() {}\n")
            .map_err(|error| format!("write {} failed: {error}", dirty_source.display()))?;
        let seams = || {
            serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
                "seam:sample",
                "predicate_boundary",
                "src/lib.rs",
                1,
                "weakly_gripped",
            )])
        };
        // Before snapshot minted while the worktree is dirty (untracked Rust
        // source), then HEAD advances so it classifies as Historical.
        let before_path = root.join("before.json");
        let before =
            crate::testing::verify_fixture::mint_repo_exposure_snapshot(root.as_path(), seams())?;
        std::fs::write(&before_path, before.as_bytes())
            .map_err(|error| format!("write {} failed: {error}", before_path.display()))?;
        run_git(&root, &["add", "src/lib.rs"])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "advance"])?;
        let after_path = root.join("after.json");
        let after =
            crate::testing::verify_fixture::mint_repo_exposure_snapshot(root.as_path(), seams())?;
        std::fs::write(&after_path, after.as_bytes())
            .map_err(|error| format!("write {} failed: {error}", after_path.display()))?;
        let verify = crate::testing::verify_fixture::mint_canonical_verify(
            root.as_path(),
            &before_path,
            &after_path,
        )?;
        let mut flagged: serde_json::Value = serde_json::from_str(&verify)
            .map_err(|error| format!("parse canonical verify failed: {error}"))?;
        // Precondition: the current canonical render really carries the flag,
        // otherwise the strip would be vacuous.
        if flagged["before_produced_from_dirty"] != serde_json::json!(true) {
            return Err("canonical render must carry before_produced_from_dirty".to_string());
        }
        // Control: the flagged document is admitted as-is.
        match canonically_admit_terminal_pair(root.as_path(), verify.as_bytes()) {
            CanonicalAdmission::Admitted => {}
            other => return Err(format!("flagged pair must be admitted, got {other:?}")),
        }
        // A document minted without the flag is admitted too.
        if let Some(object) = flagged.as_object_mut() {
            object.remove("before_produced_from_dirty");
            object.remove("after_produced_from_dirty");
        }
        let flagless = serde_json::to_vec_pretty(&flagged)
            .map_err(|error| format!("serialize flagless verify failed: {error}"))?;
        match canonically_admit_terminal_pair(root.as_path(), &flagless) {
            CanonicalAdmission::Admitted => {}
            other => return Err(format!("flagless pair must be admitted, got {other:?}")),
        }
        // Negative control: the strip is scoped to the two flags; any other
        // divergence is still refused.
        flagged["summary"]["unchanged"] = serde_json::json!(99);
        let tampered = serde_json::to_vec_pretty(&flagged)
            .map_err(|error| format!("serialize tampered verify failed: {error}"))?;
        match canonically_admit_terminal_pair(root.as_path(), &tampered) {
            CanonicalAdmission::Refused { .. } => {}
            other => return Err(format!("tampered pair must be refused, got {other:?}")),
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// #5256 review: a pending projection whose verify names a missing
    /// after snapshot must stay unconfirmed. The validator binds digest,
    /// seam, verdict, and status but does not check after-path existence,
    /// so without fail-closed unavailable handling the legacy fallback
    /// would issue a gap-closing receipt from an unevaluable basis.
    #[test]
    fn pending_pair_naming_missing_snapshot_stays_unconfirmed() -> Result<(), String> {
        let root = test_repo_root("missing-after")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "missing")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        run_git(&root, &["add", "tests/target.rs"])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "focused test"])?;
        let after_path = root.join("target/ripr/workflow/after.json");
        let after_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
            root.as_path(),
            serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
                "seam:sample",
                "predicate_boundary",
                "src/lib.rs",
                1,
                "weakly_gripped",
            )]),
        )?;
        std::fs::write(&after_path, after_snapshot.as_bytes())
            .map_err(|error| format!("write {} failed: {error}", after_path.display()))?;
        let retained_before =
            root.join(&find_manifest_artifact(&finished, "before_snapshot")?.path);
        let verify = crate::testing::verify_fixture::mint_canonical_verify(
            root.as_path(),
            &retained_before,
            &after_path,
        )?;
        // Control: the honest canonical pair is admitted while its basis
        // is present.
        match canonically_admit_terminal_pair(root.as_path(), verify.as_bytes()) {
            CanonicalAdmission::Admitted => {}
            other => return Err(format!("honest pair must be admitted, got {other:?}")),
        }
        // Attack: point inputs.after at a missing path and rebind the
        // receipt's verify digest so the validator still passes.
        let mut forged_verify: serde_json::Value = serde_json::from_str(&verify)
            .map_err(|error| format!("parse honest verify failed: {error}"))?;
        forged_verify["inputs"]["after"] =
            serde_json::Value::String("target/ripr/workflow/after.gone.json".to_string());
        let mut forged_verify_bytes = serde_json::to_vec_pretty(&forged_verify)
            .map_err(|error| format!("serialize forged verify failed: {error}"))?;
        forged_verify_bytes.push(b'\n');
        let receipt_bytes =
            mint_bound_receipt(&finished, "unchanged", &sha256_bytes(&forged_verify_bytes))?;
        let receipt_value: serde_json::Value = serde_json::from_slice(&receipt_bytes)
            .map_err(|error| format!("parse forged receipt failed: {error}"))?;
        validate_issued_receipt_evidence(&root, &finished, &receipt_value, &forged_verify_bytes)
            .map_err(|error| format!("missing-basis pair must pass the validator: {error}"))?;
        match canonically_admit_terminal_pair(&root, &forged_verify_bytes) {
            CanonicalAdmission::Unavailable { .. } => {}
            other => {
                return Err(format!(
                    "missing-basis pair must be unavailable, not {other:?}"
                ));
            }
        }
        let reports = root.join("target/ripr/reports");
        std::fs::create_dir_all(&reports)
            .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
        std::fs::write(reports.join("agent-receipt.json"), &receipt_bytes)
            .map_err(|error| format!("write forged receipt failed: {error}"))?;
        std::fs::write(
            root.join("target/ripr/workflow/agent-verify.json"),
            &forged_verify_bytes,
        )
        .map_err(|error| format!("write forged verify failed: {error}"))?;
        if complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
            return Err("a missing-basis projection must not complete retention".to_string());
        }
        let (disposition, warned) =
            cli_disposition_for(&root, finished.repair_attempt_id.as_str())?;
        if disposition == "finished" {
            return Err("a missing-basis pair must never report finished".to_string());
        }
        if disposition != "unconfirmed" {
            return Err(format!(
                "a missing-basis pair must read unconfirmed, got {disposition}"
            ));
        }
        if !warned {
            return Err("a missing-basis pair must warn it is unconfirmed".to_string());
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    /// #5256 review R6 residual: a validator-consistent pair whose snapshots
    /// are gone (historical) keeps its validator-only reading: canonical
    /// admission is unavailable, not a refusal.
    #[test]
    fn historical_pair_without_snapshots_stays_readable() -> Result<(), String> {
        let root = test_repo_root("historical-readable")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "historical")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "improved")?;
        let retained = retain_minted_pair(&root, &finished, &receipt_bytes, &verify_bytes)?;
        // The minted after snapshot was never written: the pair is historical.
        match canonically_admit_terminal_pair(&root, &verify_bytes) {
            CanonicalAdmission::Unavailable { .. } => {}
            other => {
                return Err(format!(
                    "a pair with gone snapshots must be unavailable, not {other:?}"
                ));
            }
        }
        match load_attempt_terminal_receipt(&root, &retained) {
            AttemptTerminalReceipt::Issued { .. } => {}
            other => {
                return Err(format!(
                    "a historical consistent pair must stay issued, got {other:?}"
                ));
            }
        }
        let (disposition, _) = cli_disposition_for(&root, retained.repair_attempt_id.as_str())?;
        if disposition != "finished" {
            return Err(format!(
                "a historical improved pair must still report finished, got {disposition}"
            ));
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    #[test]
    fn restored_attempt_may_replace_unpublished_terminal_files() -> Result<(), String> {
        let root = test_repo_root("retain-restore")?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "restore")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        let reports = root.join("target/ripr/reports");
        std::fs::create_dir_all(&reports)
            .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
        let receipt_path = reports.join("agent-receipt.json");
        let verify_path = root.join("target/ripr/workflow/agent-verify.json");
        let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "unchanged")?;
        std::fs::write(&receipt_path, &receipt_bytes)
            .map_err(|error| format!("write receipt failed: {error}"))?;
        std::fs::write(&verify_path, &verify_bytes)
            .map_err(|error| format!("write verify failed: {error}"))?;
        retain_terminal_evidence(
            &root,
            &finished.repair_attempt_id,
            &[
                BeforeArtifactSource {
                    role: TERMINAL_RECEIPT_ROLE,
                    path: &receipt_path,
                },
                BeforeArtifactSource {
                    role: TERMINAL_VERIFY_ROLE,
                    path: &verify_path,
                },
            ],
        )?;

        restore_repair_attempt_to_awaiting_edit(&root, &finished.repair_attempt_id)?;
        let restored = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
        let packet = root.join(&find_manifest_artifact(&restored, "agent_packet")?.path);
        finish_repair_attempt(
            &root,
            &finished.repair_attempt_id,
            &packet,
            HeadMovement::AdmitDescendantCommits,
        )?;
        let retried = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
        let (retried_receipt_bytes, retried_verify_bytes) =
            mint_bound_receipt_pair(&root, &retried, "unchanged")?;
        let mut receipt: serde_json::Value = serde_json::from_slice(&retried_receipt_bytes)
            .map_err(|error| format!("parse retried receipt: {error}"))?;
        // The marker changes the receipt bytes only; the recorded verify
        // digest still covers the retried verify bytes minted above.
        receipt["generated_at"] = serde_json::json!("retry");
        std::fs::write(
            &receipt_path,
            serde_json::to_vec_pretty(&receipt)
                .map_err(|error| format!("serialize retried receipt: {error}"))?,
        )
        .map_err(|error| format!("write retried receipt failed: {error}"))?;
        std::fs::write(&verify_path, &retried_verify_bytes)
            .map_err(|error| format!("write retried verify failed: {error}"))?;

        retain_terminal_evidence(
            &root,
            &retried.repair_attempt_id,
            &[
                BeforeArtifactSource {
                    role: TERMINAL_RECEIPT_ROLE,
                    path: &receipt_path,
                },
                BeforeArtifactSource {
                    role: TERMINAL_VERIFY_ROLE,
                    path: &verify_path,
                },
            ],
        )?;
        let retained = load_repair_attempt_manifest(&root, &retried.repair_attempt_id)?;
        match load_attempt_terminal_receipt(&root, &retained) {
            AttemptTerminalReceipt::Issued { value, .. } => {
                if value["generated_at"] != "retry" {
                    return Err("retry must retain the new receipt bytes".to_string());
                }
            }
            other => return Err(format!("expected issued retried receipt, got {other:?}")),
        }

        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    #[test]
    fn explicit_store_before_and_after_share_identity_and_stay_isolated() -> Result<(), String> {
        let root = test_repo_root("store-roundtrip")?;
        let alt = Path::new("target/ripr/alt-attempts");
        let first = {
            let workflow = root.join("target/ripr/workflow");
            std::fs::create_dir_all(&workflow)
                .map_err(|error| format!("create {} failed: {error}", workflow.display()))?;
            let before = workflow.join("before-alt.json");
            let packet = workflow.join("packet-alt.json");
            let baseline = workflow.join("baseline-alt.json");
            std::fs::write(&before, b"{}")
                .map_err(|error| format!("write {} failed: {error}", before.display()))?;
            let packet_text = serde_json::json!({
                "seam_id": "seam:alt",
                "allowed_edit_surface": ["tests/target.rs"],
                "forbidden_files": []
            })
            .to_string();
            std::fs::write(&packet, packet_text.as_bytes())
                .map_err(|error| format!("write {} failed: {error}", packet.display()))?;
            let policy = edit_cage_policy_from_packet(&packet_text, "seam:alt")?;
            write_edit_cage_baseline(&root, &baseline, &policy)?;
            begin_repair_attempt_with(BeginRepairAttemptOptions {
                root: &root,
                root_argument: &root,
                seam_id: "seam:alt",
                sources: &[
                    BeforeArtifactSource {
                        role: "before_snapshot",
                        path: &before,
                    },
                    BeforeArtifactSource {
                        role: "agent_packet",
                        path: &packet,
                    },
                    BeforeArtifactSource {
                        role: "edit_cage_baseline",
                        path: &baseline,
                    },
                ],
                expected_repository_head: None,
                next_command_suffix: None,
                store: Some(alt),
            })?
        };
        if first.manifest.store.is_none() {
            return Err("explicit store omitted its manifest identity".to_string());
        }
        if !first.manifest.next_command.contains("--store")
            || !first
                .manifest
                .next_command
                .contains("target/ripr/alt-attempts")
        {
            return Err(format!(
                "explicit next command lost --store: {}",
                first.manifest.next_command
            ));
        }
        let encoded = serde_json::to_value(&first.manifest)
            .map_err(|error| format!("encode explicit manifest failed: {error}"))?;
        if encoded.get("store").and_then(|value| value.get("locator"))
            != Some(&serde_json::Value::String(
                "target/ripr/alt-attempts".to_string(),
            ))
        {
            return Err(format!(
                "explicit store identity was not retained: {encoded}"
            ));
        }

        let resolved = resolve_awaiting_repair_attempt_from(
            &root,
            Some(alt),
            Some(first.manifest.repair_attempt_id.as_str()),
            None,
        )?;
        if resolved.attempt_id != first.manifest.repair_attempt_id {
            return Err("explicit after resolved a different attempt".to_string());
        }

        let default_miss = resolve_awaiting_repair_attempt(
            &root,
            Some(first.manifest.repair_attempt_id.as_str()),
            None,
        );
        match default_miss {
            Err(error) if error.contains("not found") => {}
            other => {
                return Err(format!(
                    "default store must not see an explicit-store attempt: {other:?}"
                ));
            }
        }

        let other = Path::new("target/ripr/other-attempts");
        let other_miss = resolve_awaiting_repair_attempt_from(
            &root,
            Some(other),
            Some(first.manifest.repair_attempt_id.as_str()),
            None,
        );
        match other_miss {
            Err(error) if error.contains("does not fall back") || error.contains("not found") => {}
            other => {
                return Err(format!(
                    "a second explicit store must not resolve the first: {other:?}"
                ));
            }
        }

        let defaulted = prepare_sample_attempt(&root, "seam:default", "default")?;
        if defaulted.manifest.store.is_some() {
            return Err("default store leaked a manifest store object".to_string());
        }
        if defaulted.manifest.next_command.contains("--store") {
            return Err(format!(
                "default next command named --store: {}",
                defaulted.manifest.next_command
            ));
        }
        let default_bytes = serde_json::to_vec(&defaulted.manifest)
            .map_err(|error| format!("encode default manifest failed: {error}"))?;
        if default_bytes
            .windows(7)
            .any(|window| window == b"\"store\"")
        {
            return Err("default manifest serialized a store field".to_string());
        }

        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
        Ok(())
    }

    #[test]
    fn gap_bound_receipt_closure_needs_a_closed_bound_gap_in_verify_and_receipt()
    -> Result<(), String> {
        let gap = "gap:typescript:typescript_preview:1a2b3c4d";
        let bound = serde_json::json!({
            "gap_id": gap, "before_classification": "weakly_exposed",
            "after_classification": "exposed", "file": "src/a.ts", "line": 5, "closed": true
        });
        let verify = serde_json::json!({ "bound_gap": bound });
        let receipt = serde_json::json!({ "bound_gap": bound });
        // Positive: closed in both documents, identical.
        validate_gap_bound_receipt_closure(true, gap, &verify, &receipt)?;
        // A seam-bound attempt is not subject to the gap rule.
        validate_gap_bound_receipt_closure(false, gap, &serde_json::json!({}), &receipt)?;

        let mut open = bound.clone();
        open["closed"] = serde_json::json!(false);
        let mut other_gap = bound.clone();
        other_gap["gap_id"] = serde_json::json!("gap:typescript:typescript_preview:ffff");
        let mut edited = bound.clone();
        edited["after_classification"] = serde_json::json!("reachable_unrevealed");
        for (label, verify, receipt) in [
            (
                "verify has no bound_gap",
                serde_json::json!({}),
                receipt.clone(),
            ),
            (
                "verify bound_gap is not closed",
                serde_json::json!({ "bound_gap": open }),
                receipt.clone(),
            ),
            (
                "verify bound_gap names another gap",
                serde_json::json!({ "bound_gap": other_gap }),
                receipt.clone(),
            ),
            (
                "receipt omits bound_gap",
                verify.clone(),
                serde_json::json!({}),
            ),
            (
                "receipt bound_gap differs from the verify closure",
                verify.clone(),
                serde_json::json!({ "bound_gap": edited }),
            ),
        ] {
            if validate_gap_bound_receipt_closure(true, gap, &verify, &receipt).is_ok() {
                return Err(format!("{label}: a gap-bound receipt was accepted"));
            }
        }
        Ok(())
    }

    fn refusal_fixture(reason: &str, recorded_unix_ms: u64) -> RepairAttemptAfterRefusal {
        RepairAttemptAfterRefusal {
            reason: reason.to_string(),
            repository_head: None,
            recorded_unix_ms,
        }
    }

    /// The retry budget and the capped history are separate bounds: the
    /// budget trips at exactly the fifth refusal, while the history keeps only
    /// the newest entries without letting the count fall behind.
    #[test]
    fn refusal_budget_trips_at_the_fifth_refusal_and_history_drops_the_oldest() -> Result<(), String>
    {
        let root = test_root("refusal-budget-cap")?;
        let mut manifest = sample_manifest(&root)?;
        let budget = REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET;
        for n in 1..budget {
            push_after_refusal(
                &mut manifest,
                refusal_fixture(&format!("r{n}"), u64::from(n)),
            );
        }
        if after_refusal_budget_exhausted(&manifest) {
            return Err(format!("budget exhausted early at {}", budget - 1));
        }
        push_after_refusal(&mut manifest, refusal_fixture("r5", 5));
        if !after_refusal_budget_exhausted(&manifest) {
            return Err("budget did not trip at the budgeted refusal".to_string());
        }
        for n in (budget + 1)..=10 {
            push_after_refusal(
                &mut manifest,
                refusal_fixture(&format!("r{n}"), u64::from(n)),
            );
        }
        let reasons = manifest
            .after_refusal_history
            .iter()
            .map(|refusal| refusal.reason.as_str())
            .collect::<Vec<_>>();
        let last = manifest
            .last_after_refusal
            .as_ref()
            .map(|refusal| refusal.reason.as_str());
        let expected = ["r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10"];
        if manifest.after_refusal_count != 10
            || reasons != expected
            || reasons.len() != REPAIR_ATTEMPT_REFUSAL_HISTORY_MAX
            || last != Some("r10")
        {
            return Err(format!(
                "capped history wrong: count {} {reasons:?} last {last:?}",
                manifest.after_refusal_count
            ));
        }
        validate_manifest(&manifest)?;
        // Single-change negative control: a history longer than the cap is
        // rejected by the same validator that accepted the capped one.
        manifest
            .after_refusal_history
            .insert(0, refusal_fixture("overflow", 0));
        if validate_manifest(&manifest).is_ok() {
            return Err("an over-cap refusal history was accepted".to_string());
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// A refusal reason is trimmed, left alone at the byte bound, and cut on a
    /// character boundary one byte past it.
    #[test]
    fn bounded_refusal_reason_cuts_on_a_character_boundary_only_past_the_bound()
    -> Result<(), String> {
        if bounded_refusal_reason("  spaced out \n") != "spaced out" {
            return Err("reason was not trimmed".to_string());
        }
        // The 4096-byte bound is pinned literally, not through the constant.
        let exact = "a".repeat(4096);
        if bounded_refusal_reason(&exact) != exact {
            return Err("a reason at the bound was altered".to_string());
        }
        let over = "a".repeat(4097);
        let cut = bounded_refusal_reason(&over);
        if cut != format!("{} [truncated]", "a".repeat(4096)) {
            return Err(format!("over-bound reason cut wrong: {} bytes", cut.len()));
        }
        // 'é' is two bytes; the bound lands inside the last one.
        let multibyte = format!("{}é", "a".repeat(4095));
        let cut = bounded_refusal_reason(&multibyte);
        let expected = format!("{} [truncated]", "a".repeat(4095));
        if cut != expected {
            return Err(format!(
                "multibyte cut was not on a boundary: {} bytes",
                cut.len()
            ));
        }
        Ok(())
    }

    /// Each verdict status maps to its own durable state, and a non-current
    /// after phase is always stale whatever the verdict says.
    #[test]
    fn finish_state_follows_verdict_status_and_currentness() -> Result<(), String> {
        use crate::edit_cage::EditCageVerdictStatus as Status;
        let root = test_root("finish-state")?;
        let manifest = sample_manifest(&root)?;
        let after_with = |current: bool, status: Status| RepairAttemptAfter {
            attempt_id: manifest.repair_attempt_id.clone(),
            repository_head: manifest.repository_head.clone(),
            delta_sha256: String::new(),
            delta_binding: None,
            receipt_projection_predecessor: None,
            focused_result: None,
            packet_sha256: String::new(),
            line_ending_only_paths: Vec::new(),
            current,
            verdict: crate::edit_cage::EditCageVerdict {
                status,
                changed_paths: Vec::new(),
                violations: Vec::new(),
            },
        };
        let cases = [
            (true, Status::Compliant, RepairAttemptState::ReadyToFinish),
            (true, Status::Violated, RepairAttemptState::Failed),
            (true, Status::Incomparable, RepairAttemptState::Incomparable),
            (false, Status::Compliant, RepairAttemptState::Stale),
            (false, Status::Violated, RepairAttemptState::Stale),
            (false, Status::Incomparable, RepairAttemptState::Stale),
        ];
        for (current, status, expected) in cases {
            let got = repair_attempt_state_for_finish(&after_with(current, status));
            if got != expected {
                return Err(format!(
                    "current {current} {status:?}: expected {expected:?}, got {got:?}"
                ));
            }
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// Only Cargo manifests, the workspace lockfile and the root config feed
    /// the analysis input identity; near-miss names do not.
    #[test]
    fn analysis_input_paths_are_exact_file_names() -> Result<(), String> {
        for path in [
            crate::config::CONFIG_FILE_NAME,
            "Cargo.toml",
            "crates/a/Cargo.toml",
            CARGO_WORKSPACE_LOCKFILE,
            "nested/Cargo.lock",
        ] {
            if !is_analysis_input_path(path) {
                return Err(format!("{path} should be an input"));
            }
        }
        for path in [
            "Cargo.toml.bak",
            "crates/a/MyCargo.toml",
            "crates/a/src/lib.rs",
            "docs/ripr.toml",
            "Cargo.toml/readme.md",
        ] {
            if is_analysis_input_path(path) {
                return Err(format!("{path} should not be an input"));
            }
        }
        Ok(())
    }
}
