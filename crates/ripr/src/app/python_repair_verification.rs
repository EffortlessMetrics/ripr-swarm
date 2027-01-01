//! Verification/acceptance phase for one trust-bound Python repair attempt
//! (RIPR-SPEC-0176, #3570).
//!
//! The phase closes the prepare→apply→verify chain the merged rounds built:
//! it revalidates every identity the retained #3569 apply record and the
//! #3568 binding pin (attempt, worktree, source tree, patch, config, input,
//! target, command), executes ONLY the producer-owned typed `CommandSpec`
//! the retained packet declares — under an explicit verification
//! authorization, through the bounded execution rails of the existing
//! `verification_execution` module — reruns the current RIPR analysis
//! against the exact post-edit state, compares the intended native Python
//! behavior/gap evidence before and after by exact native identity, and
//! publishes ONE immutable candidate receipt.
//!
//! Separation law (the receipt's reason to exist): execution and static
//! movement are two independent fields with no derivation between them. A
//! passed command never forces a movement state, and a movement state never
//! implies a command outcome; the receipt records both plus the evidence
//! digests, and no lifecycle, acceptance, or closure state exists anywhere
//! in its schema.
//!
//! Claim boundary: the receipt is draft evidence only. It claims no
//! lifecycle state, no repair correctness, no support/gate/badge/promotion
//! outcome; real mutation testing confirms behavior-change detection later.

use crate::app::python_repair_binding::APPLY_RECORD_COMPAT_PATH;
use crate::app::python_repair_binding::{self, RetainedBinding, VerifiedSelection};
use crate::app::repair_attempt::{
    RepairAttemptId, RepairAttemptState, find_manifest_artifact_by_role,
    load_edit_cage_policy_from, load_repair_attempt_manifest_from, replace_file_atomically,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;
use std::{io::Write, path::Path, path::PathBuf};

/// Wire schema of the verification receipt. Versioned independently of the
/// durable attempt manifest and of the driver binding record.
pub(crate) const RECEIPT_SCHEMA_VERSION: &str = "0.1";
pub(crate) const RECEIPT_KIND: &str = "python_repair_verification_receipt";
/// The phase extends the #3568/#3569 model, so it carries that spec identity;
/// it introduces no new spec number.
pub(crate) const RECEIPT_SPEC: &str = "RIPR-SPEC-0176";
/// Repository-global compatibility projection of the immutable receipt.
pub(crate) const RECEIPT_COMPAT_PATH: &str =
    "target/ripr/workflow/python-repair-driver-verification.json";
/// Repository-global compatibility projection of the bounded execution
/// observation (the full preflight plus the committed result of the packet
/// route). The receipt restates the observation without host-local paths;
/// this file is the workflow-side full record.
pub(crate) const EXECUTION_RESULT_COMPAT_PATH: &str =
    "target/ripr/workflow/python-repair-driver-verification-execution.json";
/// The fresh post-edit analysis the movement comparison binds (never the
/// apply phase's after snapshot, which binds the apply-time binary instead).
const AFTER_VERIFICATION_SNAPSHOT_REL: &str =
    "target/ripr/workflow/after-verification.repo-exposure.json";

/// The explicit verification authorization signals. Both are required
/// together; the phase never infers, defaults, or persists an authorization.
const VERIFY_AUTHORIZATION_STATUS: &str = "granted";
const VERIFY_AUTHORIZATION_METHOD: &str = "explicit-operator-flags";

/// The standing non-claims of every verification receipt.
pub(crate) const VERIFICATION_NON_CLAIMS: [&str; 3] = [
    "no lifecycle, acceptance, or closure state is claimed by the verification record",
    "no repair correctness is claimed by the verification record",
    "no support, gate, badge, or promotion claim is made",
];

const CLAIM_BOUNDARY: &str = "Execution observation and static before/after movement are separate draft evidence axes; real mutation testing confirms behavior-change detection later.";

/// Closed execution-state vocabulary (shared with the #3568 corpus model).
pub(crate) const EXECUTION_STATES: [&str; 7] = [
    "passed",
    "failed",
    "timed_out",
    "cancelled",
    "unavailable",
    "not_run",
    "invalid",
];

/// Closed movement-state vocabulary (shared with the #3568 corpus model).
pub(crate) const MOVEMENT_STATES: [&str; 7] = [
    "closed",
    "improved",
    "unchanged",
    "regressed",
    "limited",
    "stale",
    "uncertain",
];

/// Closed rollback-state vocabulary.
pub(crate) const ROLLBACK_STATES: [&str; 3] = ["proved", "blocked", "not_run"];

/// CLI-provided verification authorization: `authorized` is true only when
/// the explicit flag was passed; `authority` is the non-empty operator/agent
/// identity supplied with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VerifyAuthorization {
    pub(crate) authorized: bool,
    pub(crate) authority: Option<String>,
}

impl VerifyAuthorization {
    /// The typed refusal names the missing signals; the phase never
    /// authorizes a verification automatically.
    fn verify(&self) -> Result<String, String> {
        if !self.authorized {
            return Err(
                "agent repair --phase verify refuses to run: explicit --verify-authorized and --verify-authority <identity> are required; the driver never authorizes a verification automatically; pass `--verify-authorized` together with `--verify-authority <identity>`"
                    .to_string(),
            );
        }
        self.authority
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .ok_or_else(|| {
                "agent repair --phase verify refuses to run: --verify-authorized requires --verify-authority <identity>"
                    .to_string()
            })
    }
}

/// Inputs of one verification phase run.
pub(crate) struct VerificationOptions<'a> {
    pub(crate) root: &'a Path,
    pub(crate) attempt_id: &'a str,
    pub(crate) authorization: VerifyAuthorization,
    pub(crate) rollback: bool,
    pub(crate) store: Option<&'a Path>,
}

/// SHA-256 over bytes, lowercase hex (no prefix) — the binding digest shape.
fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut rendered = String::with_capacity(64);
    for byte in digest {
        rendered.push_str(&format!("{byte:02x}"));
    }
    rendered
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn as_object<'a>(
    value: &'a Value,
    subject: &str,
) -> Result<&'a serde_json::Map<String, Value>, String> {
    value.as_object().ok_or_else(|| {
        format!("python repair verification: subject=`{subject}`: must be a JSON object")
    })
}

fn require_string(
    subject: &str,
    object: &serde_json::Map<String, Value>,
    field: &str,
) -> Result<String, String> {
    match object.get(field) {
        None => Err(format!(
            "python repair verification: subject=`{subject}` field=`{field}`: required field is missing; the retained artifact is malformed, so start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags) rather than editing it by hand"
        )),
        Some(Value::Null) => Err(format!(
            "python repair verification: subject=`{subject}` field=`{field}`: a present null is not a value; the retained artifact is malformed, so start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags) rather than editing it by hand"
        )),
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(text.clone()),
        Some(Value::String(_)) => Err(format!(
            "python repair verification: subject=`{subject}` field=`{field}`: required field must be non-empty; the retained artifact is malformed, so start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags) rather than editing it by hand"
        )),
        Some(_) => Err(format!(
            "python repair verification: subject=`{subject}` field=`{field}`: field must be a string; the retained artifact is malformed, so start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags) rather than editing it by hand"
        )),
    }
}

fn opt_string(object: &serde_json::Map<String, Value>, field: &str) -> Option<String> {
    match object.get(field) {
        Some(Value::String(text)) if !text.trim().is_empty() => Some(text.clone()),
        _ => None,
    }
}

fn opt_u64(object: &serde_json::Map<String, Value>, field: &str) -> Option<u64> {
    object.get(field).and_then(Value::as_u64)
}

fn opt_bool(object: &serde_json::Map<String, Value>, field: &str) -> Option<bool> {
    object.get(field).and_then(Value::as_bool)
}

// ---------------------------------------------------------------------------
// Revalidation (before anything runs)
// ---------------------------------------------------------------------------

/// Everything the phase revalidated and needs downstream, bound together so
/// the receipt restates verified identities instead of re-deriving them.
struct RevalidatedAttempt {
    verified: VerifiedSelection,
    binding_artifact_sha256: String,
    manifest_seam_id: String,
    packet_path: PathBuf,
    before_snapshot_path: PathBuf,
    packet_sha256: String,
    before_snapshot_sha256: String,
    patch_sha256: String,
    changed_paths: Vec<String>,
    allowed_surface: std::collections::BTreeSet<String>,
    repository_head: String,
    config_profile: String,
    /// The producer-owned typed verify route (digest + display), or `None`
    /// when the retained packet declares no canonical typed route.
    command_route: Option<(String, String)>,
}

/// Revalidates attempt, worktree, source tree, patch, config, input, target,
/// and command identities against the retained #3569 apply record and the
/// #3568 binding. Every drift refuses before execution with a typed error
/// naming the drifted identity.
fn revalidate_for_verification(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
    authority: &str,
) -> Result<RevalidatedAttempt, String> {
    let manifest = load_repair_attempt_manifest_from(root, store, attempt_id)?;

    // Durable state gate: only an applied, current, compliant attempt
    // carries a post-edit state a verification could observe.
    if manifest.state != RepairAttemptState::ReadyToFinish {
        return Err(match manifest.state {
            RepairAttemptState::AwaitingEdit => format!(
                "python repair verification refuses attempt `{}`: the attempt is awaiting_edit; the verification phase requires an applied edit (run the after phase first)",
                attempt_id.as_str()
            ),
            RepairAttemptState::Stale => format!(
                "python repair verification refuses attempt `{}`: the attempt is stale (the repository moved after the edit); a drifted tree requires a new re-authorized attempt",
                attempt_id.as_str()
            ),
            RepairAttemptState::Failed => format!(
                "python repair verification refuses attempt `{}`: the attempt edited files it was not allowed to change; that edit is retained failure evidence, never a verification subject",
                attempt_id.as_str()
            ),
            RepairAttemptState::Incomparable => format!(
                "python repair verification refuses attempt `{}`: the attempt is incomparable; ripr could not measure what the attempt changed",
                attempt_id.as_str()
            ),
            RepairAttemptState::Prepared => format!(
                "python repair verification refuses attempt `{}`: the attempt is prepared but its after phase never ran",
                attempt_id.as_str()
            ),
            RepairAttemptState::ReadyToFinish => String::new(),
        });
    }
    let after = manifest.after.as_ref().ok_or_else(|| {
        format!(
            "python repair verification refuses attempt `{}`: the ready_to_finish attempt carries no after verdict",
            attempt_id.as_str()
        )
    })?;
    if !after.current || after.verdict.status != crate::edit_cage::EditCageVerdictStatus::Compliant
    {
        return Err(format!(
            "python repair verification refuses attempt `{}`: the after verdict is not a current compliant edit (current {}, cage status {:?}); start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)",
            attempt_id.as_str(),
            after.current,
            after.verdict.status
        ));
    }

    // Tree identity: the exact post-edit tree the finish measured must still
    // be checked out. A moved HEAD is a different tree; the phase refuses
    // instead of verifying against drifted state.
    let repository_head = crate::agent::artifact::current_git_head(root)?;
    if repository_head != manifest.repository_head || repository_head != after.repository_head {
        return Err(format!(
            "python repair verification refuses attempt `{}`: stale tree — the attempt pins head `{}` (after `{}`) but the repository HEAD is `{repository_head}`; a moved repository requires a new re-authorized attempt; check out the pinned head again, or start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)",
            attempt_id.as_str(),
            manifest.repository_head,
            after.repository_head
        ));
    }

    // Source-tree identity: the worktree must still carry the exact applied
    // edit ON THE DECLARED EDIT SURFACE. The edit-cage baseline is
    // re-evaluated through the same authority the finish used; the fresh
    // verdict must stay compliant, and the fresh changed paths restricted to
    // the cage's allowed surface must equal the retained ones. Paths outside
    // the cage (the driver's own target/ripr workflow artifacts, which the
    // phases keep writing between finish and verification) are not the edit
    // and are excluded from the identity on both sides.
    let baseline = load_baseline(root, &manifest, attempt_id)?;
    let policy = load_edit_cage_policy_from(root, store, attempt_id)?;
    let (_, verdict) = crate::edit_cage::evaluate_repository_edit_cage_with_delta(&baseline)?;
    if verdict.status != crate::edit_cage::EditCageVerdictStatus::Compliant {
        return Err(format!(
            "python repair verification refuses attempt `{}`: stale tree — the worktree no longer matches the files the repair allows ({:?}); the exact post-edit state is gone; revert changes outside the allowed edit surface, or start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)",
            attempt_id.as_str(),
            verdict.status
        ));
    }
    let allowed_paths: std::collections::BTreeSet<String> = policy
        .allowed_edit_surface
        .iter()
        .map(|rule| rule.path().to_string())
        .collect();
    let on_surface = |paths: &[String]| -> Vec<String> {
        paths
            .iter()
            .filter(|path| allowed_paths.contains(*path))
            .cloned()
            .collect()
    };
    let fresh_surface = on_surface(&verdict.changed_paths);
    let retained_surface = on_surface(&after.verdict.changed_paths);
    if fresh_surface != retained_surface || fresh_surface.is_empty() {
        return Err(format!(
            "python repair verification refuses attempt `{}`: stale tree — the worktree no longer carries the applied edit on the declared surface (fresh {fresh_surface:?}, retained {retained_surface:?}); the exact post-edit state is gone; restore the applied edit on the declared surface, or start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)",
            attempt_id.as_str()
        ));
    }
    let patch_sha256 = after.delta_sha256.trim_start_matches("sha256:").to_string();
    if !is_sha256_hex(&patch_sha256) {
        return Err(
            "python repair verification refuses the attempt: the durable patch digest is malformed; start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)"
                .to_string(),
        );
    }

    // Input identity: the retained packet is the command authority and the
    // retained before snapshot is the movement baseline; both are
    // digest-pinned by the attempt manifest (re-verified at load).
    let packet_artifact = find_manifest_artifact_by_role(&manifest, "agent_packet").ok_or_else(
        || {
            format!(
                "python repair verification refuses attempt `{}`: the attempt carries no retained agent packet",
                attempt_id.as_str()
            )
        },
    )?;
    let packet_path = root.join(&packet_artifact.path);
    let packet_bytes = crate::bounded_input::read_regular_bytes(&packet_path).map_err(|error| {
        format!(
            "python repair verification: read retained packet {} failed: {error}",
            packet_path.display()
        )
    })?;
    let packet_sha256 = sha256_hex(&packet_bytes);
    let before_artifact = find_manifest_artifact_by_role(&manifest, "before_snapshot")
        .ok_or_else(|| {
            format!(
                "python repair verification refuses attempt `{}`: the attempt carries no retained before snapshot",
                attempt_id.as_str()
            )
        })?;
    let before_snapshot_path = root.join(&before_artifact.path);
    let before_snapshot_sha256 = before_artifact
        .sha256
        .trim_start_matches("sha256:")
        .to_string();
    if !is_sha256_hex(&before_snapshot_sha256) {
        return Err(
            "python repair verification refuses the attempt: the retained before-snapshot digest is malformed; start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)"
                .to_string(),
        );
    }

    // Trust binding: digest recompute + identity agreement, including the
    // selection manifest bytes, the selection row digest, the target
    // alignment with the packet's selected edit target, the packet digest,
    // and the authorization authority. The verify invocation must re-affirm
    // the SAME authority that authorized the edit.
    let binding = python_repair_binding::load_retained_binding_from(root, store, attempt_id)?.ok_or_else(
        || {
            format!(
                "python repair verification refuses attempt `{}`: the attempt records no python repair-trust binding; the verification phase runs only for trust-bound attempts",
                attempt_id.as_str()
            )
        },
    )?;
    let verified = python_repair_binding::reverify_for_apply(
        &manifest.seam_id,
        &policy,
        &packet_bytes,
        &binding,
        &python_repair_binding::EditAuthorization {
            authorized: true,
            authority: Some(authority.to_string()),
        },
    )?;
    python_repair_binding::confirm_manifest_unchanged(&binding)?;

    // Apply-record identity: the retained #3569 record must agree with the
    // durable attempt, the binding artifact chain, the patch, the packet,
    // and the resulting head.
    let apply_record_path = root.join(APPLY_RECORD_COMPAT_PATH);
    let apply_text =
        crate::bounded_input::read_regular_input(&apply_record_path).map_err(|error| {
            format!(
                "python repair verification: read apply record {} failed: {error}",
                apply_record_path.display()
            )
        })?;
    let apply_value: Value = serde_json::from_str(&apply_text).map_err(|error| {
        format!(
            "python repair verification: apply record {} is not well-formed JSON: {error}",
            apply_record_path.display()
        )
    })?;
    let apply = as_object(&apply_value, "apply record")?;
    check_apply_record(
        apply,
        attempt_id,
        &binding,
        &verified,
        ApplyRecordPins {
            patch_sha256: &patch_sha256,
            packet_sha256: &packet_sha256,
            before_snapshot_sha256: &before_snapshot_sha256,
            repository_head: &repository_head,
        },
    )?;

    // Config identity: the analyzed root's config profile must still be the
    // profile the apply record retained.
    let config_profile = detect_config_profile(root);
    let record_profile = apply
        .get("config")
        .and_then(|config| config.get("profile"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if record_profile != config_profile {
        return Err(format!(
            "python repair verification refuses attempt `{}`: stale config — the apply record pins config profile `{record_profile}` but the analyzed root now detects `{config_profile}`; restore the analyzed root's `ripr.toml` to the retained profile, or start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)",
            attempt_id.as_str()
        ));
    }

    // Command identity: the packet's headline verify route must reproduce as
    // one typed CommandSpec before anything runs. The authoritative route
    // validation (consistency plus producer provenance) is re-run by the
    // bounded execution rails. A packet that declares NO canonical typed
    // verify route is a producer state, not a tamper — the packet bytes are
    // already digest-pinned — so the phase records the route as unavailable
    // and still compares movement; it never executes a reconstructed command.
    let packet_text = String::from_utf8(packet_bytes).map_err(|error| {
        format!("python repair verification: retained packet is not UTF-8: {error}")
    })?;
    let packet_value: Value = serde_json::from_str(&packet_text).map_err(|error| {
        format!("python repair verification: retained packet is not well-formed JSON: {error}")
    })?;
    // The headline route lives on the single packet entry of the envelope
    // (the same place the bounded rails read it from).
    let packet_entry = packet_value
        .get("packets")
        .and_then(Value::as_array)
        .and_then(|packets| packets.first())
        .cloned()
        .ok_or_else(|| {
            format!(
                "python repair verification refuses attempt `{}`: the retained packet envelope carries no packet entry",
                attempt_id.as_str()
            )
        })?;
    let command_display = packet_entry
        .get("verify_command")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let command_route: Option<(String, String)> =
        match crate::agent::command_specs::agent_command_spec_from_display(&command_display, root) {
            Some(command_spec) => {
                let digest = crate::domain::command_spec_sha256(&command_spec).map_err(|error| {
                    format!(
                        "python repair verification refuses attempt `{}`: the verify command digest failed: {error}",
                        attempt_id.as_str()
                    )
                })?;
                let digest = digest.trim_start_matches("sha256:").to_string();
                if !is_sha256_hex(&digest) {
                    return Err(
                        "python repair verification refuses the attempt: the verify command digest is malformed; this is a ripr bug, report it with the command you ran"
                            .to_string(),
                    );
                }
                Some((digest, command_display))
            }
            None if command_display.trim().is_empty() => None,
            None => {
                return Err(format!(
                    "python repair verification refuses attempt `{}`: stale command — the retained packet's verify route is not a canonical typed route; a non-canonical display is never executed; start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags) so the packet is produced again",
                    attempt_id.as_str()
                ));
            }
        };

    Ok(RevalidatedAttempt {
        verified,
        binding_artifact_sha256: binding.artifact_sha256,
        manifest_seam_id: manifest.seam_id,
        packet_path,
        before_snapshot_path,
        packet_sha256,
        before_snapshot_sha256,
        patch_sha256,
        changed_paths: after.verdict.changed_paths.clone(),
        allowed_surface: allowed_paths,
        repository_head,
        config_profile,
        command_route,
    })
}

/// Loads and digest-verifies the retained edit-cage baseline (the same
/// artifact the finish authority used).
fn load_baseline(
    root: &Path,
    manifest: &crate::app::repair_attempt::RepairAttemptManifest,
    attempt_id: &RepairAttemptId,
) -> Result<crate::edit_cage::AttemptBaseline, String> {
    let artifact = find_manifest_artifact_by_role(manifest, "edit_cage_baseline").ok_or_else(
        || {
            format!(
                "python repair verification refuses attempt `{}`: the attempt carries no edit-cage baseline",
                attempt_id.as_str()
            )
        },
    )?;
    let path = root.join(&artifact.path);
    let bytes =
        crate::bounded_input::read_regular_bytes(&path).map_err(|error| format!("read {} failed: {error}; check that the file exists and is readable, then rerun the verify phase", path.display()))?;
    if sha256_hex(&bytes) != artifact.sha256.trim_start_matches("sha256:") {
        return Err(
            "python repair verification refuses the attempt: the edit-cage baseline binding failed; the retained baseline no longer matches its recorded digest, so start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)"
                .to_string(),
        );
    }
    serde_json::from_slice(&bytes)
        .map_err(|error| {
            format!("decode edit-cage baseline failed: {error}; the digest-verified baseline does not parse, which is a ripr bug; report it with the command you ran")
        })
}

/// The pinned identities the apply record must restate, sliced out of the
/// revalidated attempt by the caller.
struct ApplyRecordPins<'a> {
    patch_sha256: &'a str,
    packet_sha256: &'a str,
    before_snapshot_sha256: &'a str,
    repository_head: &'a str,
}

/// The apply record must agree with the durable attempt, the binding
/// artifact chain, the patch, the input digests, and the resulting head.
fn check_apply_record(
    apply: &serde_json::Map<String, Value>,
    attempt_id: &RepairAttemptId,
    binding: &RetainedBinding,
    verified: &VerifiedSelection,
    pins: ApplyRecordPins<'_>,
) -> Result<(), String> {
    let ApplyRecordPins {
        patch_sha256,
        packet_sha256,
        before_snapshot_sha256,
        repository_head,
    } = pins;
    let record_attempt = require_string("apply record", apply, "durable_attempt_id")?;
    if record_attempt != attempt_id.as_str() {
        return Err(format!(
            "python repair verification refuses the attempt: the apply record names durable attempt `{record_attempt}`, not `{}`; pass the attempt this apply record names with `--attempt`, or start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)",
            attempt_id.as_str()
        ));
    }
    let record_binding_digest = require_string("apply record", apply, "binding_artifact_sha256")?;
    if record_binding_digest != binding.artifact_sha256 {
        return Err(format!(
            "python repair verification refuses the attempt: the apply record chains binding artifact `{record_binding_digest}` but the retained binding digests to `{}`; start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)",
            binding.artifact_sha256
        ));
    }
    let record_head = require_string("apply record", apply, "repository_head")?;
    if record_head != verified.head || repository_head != verified.head {
        return Err(format!(
            "python repair verification refuses the attempt: stale tree — the apply record pins head `{record_head}`, the binding pins `{}`, and the repository HEAD is `{repository_head}`; all three must agree; start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)",
            verified.head
        ));
    }
    let trust = as_object(
        apply.get("trust").ok_or_else(|| {
            "python repair verification: apply record is missing trust".to_string()
        })?,
        "apply record trust",
    )?;
    let record_trust_attempt = require_string("apply record trust", trust, "attempt_id")?;
    if record_trust_attempt != verified.attempt_id {
        return Err(format!(
            "python repair verification refuses the attempt: the apply record binds trust attempt `{record_trust_attempt}` but the retained binding binds `{}`; start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)",
            verified.attempt_id
        ));
    }
    let record_selection_digest = require_string("apply record trust", trust, "selection_digest")?;
    if record_selection_digest != verified.selection_digest {
        return Err(
            "python repair verification refuses the attempt: the apply record's selection digest leaves the retained binding; start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)"
                .to_string(),
        );
    }
    let record_apply = as_object(
        apply.get("apply").ok_or_else(|| {
            "python repair verification: apply record is missing its apply block".to_string()
        })?,
        "apply record apply block",
    )?;
    let record_patch = require_string("apply record apply block", record_apply, "patch_sha256")?;
    if record_patch != patch_sha256 {
        return Err(format!(
            "python repair verification refuses the attempt: stale patch — the apply record pins patch `{record_patch}` but the durable verdict digests to `{patch_sha256}`; start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)"
        ));
    }
    if !opt_bool(record_apply, "current").unwrap_or(false) {
        return Err(
            "python repair verification refuses the attempt: the apply record does not carry a current repository; start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)"
                .to_string(),
        );
    }
    let record_cage = require_string("apply record apply block", record_apply, "cage_status")?;
    if record_cage != "compliant" {
        return Err(format!(
            "python repair verification refuses the attempt: the apply record's edit-cage decision is `{record_cage}`, not compliant; revert changes outside the allowed edit surface, then start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)"
        ));
    }
    let input = as_object(
        apply.get("input").ok_or_else(|| {
            "python repair verification: apply record is missing input".to_string()
        })?,
        "apply record input",
    )?;
    let record_packet = require_string("apply record input", input, "packet_sha256")?;
    if record_packet != packet_sha256 {
        return Err(format!(
            "python repair verification refuses the attempt: stale packet — the apply record pins packet `{record_packet}` but the retained packet digests to `{packet_sha256}`; start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)"
        ));
    }
    let record_before = require_string("apply record input", input, "before_snapshot_sha256")?;
    if record_before != before_snapshot_sha256 {
        return Err(format!(
            "python repair verification refuses the attempt: stale input — the apply record pins before snapshot `{record_before}` but the attempt retains `{before_snapshot_sha256}`; start a new attempt with `ripr agent repair --phase before --seam-id <id>` (repeating the original `--root` and any `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags)"
        ));
    }
    Ok(())
}

/// The analyzed root's config identity (the same real producer the binding
/// uses: `ripr.toml` presence under the analyzed root). Presence uses the
/// same rule as config discovery: a dangling `ripr.toml` link is present,
/// not defaults.
fn detect_config_profile(root: &Path) -> String {
    if crate::config::config_present_at_root(root) {
        "subject-ripr-toml".to_string()
    } else {
        "default".to_string()
    }
}

// ---------------------------------------------------------------------------
// Execution mapping
// ---------------------------------------------------------------------------

/// The execution observation the receipt retains, restated from the bounded
/// rails' committed response. Host-local paths (the root identity, the
/// artifact paths) are deliberately dropped here; the digests are the
/// commitments.
#[derive(Debug)]
struct ObservedExecution {
    state: &'static str,
    process_disposition: String,
    exit_status: Option<i32>,
    exit_signal: Option<i32>,
    stdout_sha256: Option<String>,
    stderr_sha256: Option<String>,
    stdout_bytes: Option<u64>,
    stderr_bytes: Option<u64>,
    stdout_truncated: bool,
    stderr_truncated: bool,
    currentness: Option<String>,
    duration_ms: Option<u64>,
    cancellation_requested: bool,
    reason: Option<String>,
}

/// The typed observation for a packet that declares no canonical producer
/// route: the runner is unavailable, nothing runs, nothing is reconstructed.
fn unavailable_route_observation() -> ObservedExecution {
    ObservedExecution {
        state: "unavailable",
        process_disposition: "route_unavailable".to_string(),
        exit_status: None,
        exit_signal: None,
        stdout_sha256: None,
        stderr_sha256: None,
        stdout_bytes: None,
        stderr_bytes: None,
        stdout_truncated: false,
        stderr_truncated: false,
        currentness: None,
        duration_ms: None,
        cancellation_requested: false,
        reason: Some(
            "the retained packet declares no canonical typed verify route; the packet producer owns the verification route and this packet carries none"
                .to_string(),
        ),
    }
}

/// Executes ONLY the packet's producer-owned verify route through the bounded
/// rails and maps the observation onto the closed execution vocabulary. The
/// rails' typed response is the single source: when the rails executed the
/// route but could not commit the observation artifact, the observation and
/// its commitments are still retained here and the commit failure is named in
/// the execution reason — a run that happened is never recorded as one that
/// did not.
fn execute_packet_route(root: &Path, packet_path: &Path) -> Result<ObservedExecution, String> {
    let result_path = root.join(EXECUTION_RESULT_COMPAT_PATH);
    let outcome = crate::app::verification_execution::execute_verify_packet(
        root,
        packet_path,
        &result_path,
        // Authorization was verified and re-affirmed against the retained
        // binding before this call; the rails see the granted pair.
        true,
        None,
    );
    map_execution_response(&outcome.rendered)
}

/// Maps the bounded rails' typed JSON response onto the receipt's execution
/// observation. A response with `executed: true` and a `result` object keeps
/// its full observation even when the rails could not commit the artifact
/// (the reason names the commit failure); every other response is a typed
/// pre-execution rejection with no observation to retain.
fn map_execution_response(rendered: &str) -> Result<ObservedExecution, String> {
    let response: Value = serde_json::from_str(rendered.trim()).map_err(|error| {
        format!(
            "python repair verification: the committed execution response is not well-formed JSON: {error}"
        )
    })?;
    let result = response
        .get("result")
        .and_then(Value::as_object)
        .filter(|_| response.get("executed").and_then(Value::as_bool) == Some(true));
    if let Some(result) = result {
        let disposition = require_string("execution result", result, "process_disposition")?;
        let exit_status = result.get("exit_status").and_then(Value::as_i64);
        let exit_signal = result.get("exit_signal").and_then(Value::as_i64);
        let state = map_execution_state(&disposition, exit_status, exit_signal)?;
        return Ok(ObservedExecution {
            state,
            process_disposition: disposition,
            exit_status: exit_status.map(|value| value as i32),
            exit_signal: exit_signal.map(|value| value as i32),
            stdout_sha256: opt_string(result, "stdout_sha256"),
            stderr_sha256: opt_string(result, "stderr_sha256"),
            stdout_bytes: opt_u64(result, "stdout_bytes"),
            stderr_bytes: opt_u64(result, "stderr_bytes"),
            stdout_truncated: opt_bool(result, "stdout_truncated").unwrap_or(false),
            stderr_truncated: opt_bool(result, "stderr_truncated").unwrap_or(false),
            currentness: opt_string(result, "currentness"),
            duration_ms: opt_u64(result, "duration_ms"),
            cancellation_requested: opt_bool(result, "cancellation_requested").unwrap_or(false),
            reason: response
                .get("reason")
                .and_then(Value::as_str)
                .map(str::to_string),
        });
    }
    let disposition = response
        .get("disposition")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let reason = response
        .get("reason")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("the bounded execution rails reported `{disposition}`"));
    Ok(rejected_before_execution_observation(disposition, reason))
}

/// The typed observation for a pre-execution rejection: nothing ran, no
/// exit status, no output commitments.
fn rejected_before_execution_observation(disposition: &str, reason: String) -> ObservedExecution {
    let state = match disposition {
        "verification_command_not_found" => "unavailable",
        _ => "invalid",
    };
    ObservedExecution {
        state,
        process_disposition: "rejected_before_execution".to_string(),
        exit_status: None,
        exit_signal: None,
        stdout_sha256: None,
        stderr_sha256: None,
        stdout_bytes: None,
        stderr_bytes: None,
        stdout_truncated: false,
        stderr_truncated: false,
        currentness: None,
        duration_ms: None,
        cancellation_requested: false,
        reason: Some(reason),
    }
}

/// The closed mapping from the bounded observation to the execution
/// vocabulary. `completed` with the route's accepted exit code (0) is the
/// only pass; every other terminal state keeps its own name so timeout,
/// cancellation, spawn failure, non-zero exit, and unobservable runs stay
/// distinct. A completed process terminated by signal carries no exit code
/// but retains the signal, and maps to `failed` — dropping the observation
/// would lose a real terminal run. A completed observation carrying neither
/// status nor signal is malformed and fails closed.
fn map_execution_state(
    disposition: &str,
    exit_status: Option<i64>,
    exit_signal: Option<i64>,
) -> Result<&'static str, String> {
    match disposition {
        "completed" => match exit_status {
            Some(0) => Ok("passed"),
            Some(_) => Ok("failed"),
            None if exit_signal.is_some() => Ok("failed"),
            None => Err(
                "python repair verification: a completed execution carries neither an exit status nor a termination signal; this is a ripr bug, report it with the command you ran"
                    .to_string(),
            ),
        },
        "timed_out" => Ok("timed_out"),
        "cancelled" => Ok("cancelled"),
        "failed_to_start" => Ok("unavailable"),
        "output_limit_exceeded" => Ok("invalid"),
        other => Err(format!(
            "python repair verification: unknown execution disposition `{other}`; this is a ripr bug, report it with the command you ran"
        )),
    }
}

// ---------------------------------------------------------------------------
// After analysis and movement
// ---------------------------------------------------------------------------

/// Writes the fresh post-edit repo-exposure snapshot the movement comparison
/// binds (the same producer the after phase uses, re-run now so the analyzer
/// identity is the current binary/config/input).
fn write_after_verification_snapshot(root: &Path) -> Result<(String, String), String> {
    let config = crate::config::load_for_root(root)?;
    let report = crate::analysis::inventory_classified_seams_report_at_with_config(root, &config)?;
    let ts_guidance =
        crate::output::render::detect_ts_full_repo_guidance_pub(root, &report.classified);
    let python_guidance =
        crate::output::render::detect_python_repo_exposure_guidance_pub(root, &report.classified);
    let declined_files = !report.declined_rust_files.is_empty();
    let generated_skip = crate::output::repo_exposure::GeneratedRustSkip::from_parts(
        report.skipped_generated,
        report.naming_only_skips,
        report.declined_rust_files,
    );
    let context = crate::agent::artifact::RepoExposureArtifactContext::for_repo_exposure(
        root.to_path_buf(),
        "ready".to_string(),
        None,
        &config,
    )?
    .with_rust_inventory(
        report.corpus_key.as_ref(),
        report.portable_workspace_identity.as_deref(),
        &report.analyzed_production_files,
    );
    let path = root.join(AFTER_VERIFICATION_SNAPSHOT_REL);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {} failed: {error}; check that the directory is writable and has free space, then rerun the verify phase", parent.display()))?;
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temporary = path.with_extension(format!("json.tmp-{}-{nonce}", std::process::id()));
    // Mirrors the snapshot's own run_status so the receipt never calls an
    // after analysis complete when the file it hashes says it is limited.
    let run_status = after_analysis_run_status(
        !report.evidence_limitations.is_empty(),
        report.limit_info.is_some(),
        declined_files,
    )
    .to_string();
    let write_result = (|| -> Result<(), String> {
        let file = crate::output::file_write::create_exclusive(&temporary)
            .map_err(|error| format!("create {} failed: {error}; check that the directory is writable and has free space, then rerun the verify phase", temporary.display()))?;
        let mut writer = std::io::BufWriter::new(file);
        crate::output::repo_exposure::write_repo_exposure_json_with_context(
            &report.classified,
            report.limit_info.as_ref(),
            ts_guidance.as_ref(),
            python_guidance.as_ref(),
            generated_skip.as_ref(),
            &report.evidence_limitations,
            crate::analysis::owner_opt_out::RepoOwnerOptOuts::default(),
            &context,
            &mut writer,
        )
        .map_err(|error| format!("write {} failed: {error}; check that the directory is writable and has free space, then rerun the verify phase", temporary.display()))?;
        writer
            .flush()
            .map_err(|error| format!("flush {} failed: {error}; check that the directory is writable and has free space, then rerun the verify phase", temporary.display()))?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    let bytes = std::fs::read(&temporary)
        .map_err(|error| format!("read {} failed: {error}; check that the file was written and is readable, then rerun the verify phase", temporary.display()))?;
    let digest = sha256_hex(&bytes);
    let published = replace_file_atomically(&path, &bytes);
    // The intermediate staging file has served its purpose once its bytes are
    // read (the publication writes its own temporary and renames); remove it
    // on both the success and failure paths so verification runs leave no
    // residue under the workflow directory.
    let _ = std::fs::remove_file(&temporary);
    published?;
    Ok((digest, run_status))
}

/// The after analysis's run status. A failed evidence warm (#13340) voids every
/// seam's evidence, so it outranks a seam cap or declined files; any value other
/// than `complete` types the movement `limited`, never an improvement.
fn after_analysis_run_status(
    evidence_failed: bool,
    seam_limit_applied: bool,
    declined_files: bool,
) -> &'static str {
    if evidence_failed {
        "limited_seam_evidence"
    } else if seam_limit_applied {
        "seam_limit_applied"
    } else if declined_files {
        crate::output::repo_exposure::GeneratedRustSkip::DECLINED_RUN_STATUS
    } else {
        "complete"
    }
}

/// One seam entry reduced to the fields the native-identity join and the
/// movement comparison read.
struct SeamEntry {
    seam_id: String,
    owner: String,
    expression: String,
    headline_eligible: bool,
    grip_class: String,
    best_oracle_rank: u8,
    best_oracle_strength: String,
}

fn parse_seams(snapshot: &Value, subject: &str) -> Result<Vec<SeamEntry>, String> {
    let seams = snapshot
        .get("seams")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            format!(
                "python repair verification: subject=`{subject}`: the analysis snapshot carries no seams array"
            )
        })?;
    let mut parsed = Vec::with_capacity(seams.len());
    for seam in seams {
        let object = as_object(seam, "seam entry")?;
        let related = object
            .get("related_tests")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut best_rank = 0u8;
        let mut best_strength = "none".to_string();
        for test in related {
            if let Some(strength) = test.get("oracle_strength").and_then(Value::as_str) {
                let rank = oracle_rank(strength);
                if rank > best_rank {
                    best_rank = rank;
                    best_strength = strength.to_string();
                }
            }
        }
        parsed.push(SeamEntry {
            seam_id: object
                .get("seam_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            owner: object
                .get("owner")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            expression: object
                .get("expression")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            headline_eligible: object
                .get("headline_eligible")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            grip_class: object
                .get("grip_class")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            best_oracle_rank: best_rank,
            best_oracle_strength: best_strength,
        });
    }
    Ok(parsed)
}

/// Oracle-strength rank over the analyzer's vocabulary (strong > medium >
/// weak > smoke > unknown > none). An unrecognized spelling ranks lowest so
/// an unrecognized oracle never counts as evidence of strength.
fn oracle_rank(strength: &str) -> u8 {
    match strength {
        "strong" => 5,
        "medium" => 4,
        "weak" => 3,
        "smoke" => 2,
        "unknown" => 1,
        _ => 0,
    }
}

fn join_seams<'a>(seams: &'a [SeamEntry], owner: &str, discriminator: &str) -> Vec<&'a SeamEntry> {
    seams
        .iter()
        .filter(|seam| seam.owner == owner && seam.expression == discriminator)
        .collect()
}

/// The movement comparison between the retained before snapshot and the
/// fresh after snapshot, joined on the exact native identity
/// (owner + discriminator). Zero and multiple joins fail closed to
/// `uncertain`; a before join that no longer names the packet's seam fails
/// closed to `stale`; a partial after analysis discloses `limited`.
/// Unrelated actionable movement stays visible in its own block either way.
struct MovementOutcome {
    state: &'static str,
    reason: Option<String>,
    before_seam_id: Option<String>,
    after_seam_id: Option<String>,
    before_grip_class: Option<String>,
    after_grip_class: Option<String>,
    before_oracle: Option<String>,
    after_oracle: Option<String>,
    before_headline: Option<bool>,
    after_headline: Option<bool>,
    unrelated_actionable_before: usize,
    unrelated_actionable_after: usize,
    unrelated_regressed: bool,
    unrelated_improved: bool,
}

fn compare_movement(
    before: &Value,
    after: &Value,
    after_run_status: &str,
    owner: &str,
    discriminator: &str,
    expected_seam_id: &str,
) -> Result<MovementOutcome, String> {
    let before_seams = parse_seams(before, "before snapshot")?;
    let after_seams = parse_seams(after, "after snapshot")?;

    let matches_identity =
        |seam: &SeamEntry| seam.owner == owner && seam.expression == discriminator;
    let unrelated_before = before_seams
        .iter()
        .filter(|seam| seam.headline_eligible && !matches_identity(seam))
        .count();
    let unrelated_after = after_seams
        .iter()
        .filter(|seam| seam.headline_eligible && !matches_identity(seam))
        .count();
    let mut outcome = MovementOutcome {
        state: "uncertain",
        reason: None,
        before_seam_id: None,
        after_seam_id: None,
        before_grip_class: None,
        after_grip_class: None,
        before_oracle: None,
        after_oracle: None,
        before_headline: None,
        after_headline: None,
        unrelated_actionable_before: unrelated_before,
        unrelated_actionable_after: unrelated_after,
        unrelated_regressed: unrelated_after > unrelated_before,
        unrelated_improved: unrelated_after < unrelated_before,
    };

    if owner.trim().is_empty() || discriminator.trim().is_empty() {
        outcome.reason = Some(
            "the binding's native identity carries an empty owner or discriminator; the before/after join would not be exact"
                .to_string(),
        );
        return Ok(outcome);
    }
    if after_run_status != "complete" {
        outcome.state = "limited";
        outcome.reason = Some(format!(
            "the after analysis was partial (run_status `{after_run_status}`); movement over a partial analysis is typed limited"
        ));
        return Ok(outcome);
    }

    // Before join: exactly one seam must carry the native identity, and it
    // must still be the seam the attempt's packet was generated for.
    let before_matches = join_seams(&before_seams, owner, discriminator);
    let before_seam = match before_matches.len() {
        0 => {
            outcome.reason = Some(
                "the native identity joins zero seams in the before analysis; the intended behavior cannot be located by native identity"
                    .to_string(),
            );
            return Ok(outcome);
        }
        1 => {
            let seam = before_matches[0];
            outcome.before_seam_id = Some(seam.seam_id.clone());
            outcome.before_grip_class = Some(seam.grip_class.clone());
            outcome.before_oracle = Some(seam.best_oracle_strength.clone());
            outcome.before_headline = Some(seam.headline_eligible);
            if seam.seam_id != expected_seam_id {
                outcome.state = "stale";
                outcome.reason = Some(format!(
                    "stale join: the native identity now resolves to seam `{}` but the attempt's packet names seam `{expected_seam_id}`; the identity moved",
                    seam.seam_id
                ));
                return Ok(outcome);
            }
            seam
        }
        _ => {
            outcome.reason = Some(format!(
                "the native identity joins {} seams in the before analysis; a multiple join is ambiguous",
                before_matches.len()
            ));
            return Ok(outcome);
        }
    };

    let after_matches = join_seams(&after_seams, owner, discriminator);
    let after_seam = match after_matches.len() {
        0 => {
            outcome.reason = Some(
                "the native identity joins zero seams in the after analysis; the post-edit evidence cannot be located by native identity"
                    .to_string(),
            );
            return Ok(outcome);
        }
        1 => after_matches[0],
        _ => {
            outcome.reason = Some(format!(
                "the native identity joins {} seams in the after analysis; a multiple join is ambiguous",
                after_matches.len()
            ));
            return Ok(outcome);
        }
    };
    outcome.after_seam_id = Some(after_seam.seam_id.clone());
    outcome.after_grip_class = Some(after_seam.grip_class.clone());
    outcome.after_oracle = Some(after_seam.best_oracle_strength.clone());
    outcome.after_headline = Some(after_seam.headline_eligible);

    use std::cmp::Ordering;
    outcome.state = match (
        before_seam.headline_eligible,
        after_seam.headline_eligible,
        after_seam
            .best_oracle_rank
            .cmp(&before_seam.best_oracle_rank),
    ) {
        (false, false, _) => "unchanged",
        (false, true, _) => "regressed",
        (true, false, _) => "closed",
        (true, true, Ordering::Greater) => "improved",
        (true, true, Ordering::Equal) => "unchanged",
        (true, true, Ordering::Less) => "regressed",
    };
    Ok(outcome)
}

// ---------------------------------------------------------------------------
// Rollback
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct RollbackOutcome {
    state: &'static str,
    reason: Option<String>,
    post_rollback_head: Option<String>,
}

/// Rolls the applied edit back through the bounded git rail and demonstrates
/// the result: after restoring the changed paths, the re-evaluated edit cage
/// must be compliant with NO changed paths left on the declared edit surface,
/// at the attempt's unchanged HEAD. Paths outside the cage (the driver's own
/// workflow artifacts) are not edit residue. Any failure is a typed `blocked`
/// disposition — never a silent skip.
///
/// The restore is refused BEFORE any destructive command when it would not
/// reproduce the baseline: `git checkout --` restores the index copy, so a
/// path the baseline records as already modified against its index entry (a
/// pre-attempt dirty target the cage deliberately tolerates) carries
/// pre-attempt worktree bytes that exist nowhere git can restore, and a
/// checkout would destroy them. The proof additionally requires the
/// post-rollback HEAD to equal `expected_head` — the head the revalidation
/// pinned — so a head moved mid-phase can never ride into a proved rollback.
fn run_rollback(
    root: &Path,
    changed_paths: &[String],
    allowed_paths: &std::collections::BTreeSet<String>,
    baseline: &crate::edit_cage::AttemptBaseline,
    expected_head: &str,
) -> RollbackOutcome {
    // Only the edit surface is restored: the applied edit is the surface
    // change set, while paths outside the cage are the driver's own workflow
    // artifacts and are never touched.
    let surface_paths: Vec<String> = changed_paths
        .iter()
        .filter(|path| allowed_paths.contains(*path))
        .cloned()
        .collect();
    let changed_paths: &[String] = &surface_paths;
    if changed_paths.is_empty() {
        return RollbackOutcome {
            state: "blocked",
            reason: Some(
                "the applied edit names no changed paths; there is nothing to restore and nothing to demonstrate"
                    .to_string(),
            ),
            post_rollback_head: None,
        };
    }
    // Destruction guard: verify per path that the index copy a checkout would
    // restore is exactly the baseline content. A guard that cannot complete
    // its check refuses the restore — an unverifiable restore is treated like
    // a destructive one.
    for path in changed_paths {
        if let Some(reason) = checkout_loss_reason(root, path, baseline) {
            return RollbackOutcome {
                state: "blocked",
                reason: Some(reason),
                post_rollback_head: None,
            };
        }
    }
    let mut args: Vec<&str> = Vec::with_capacity(changed_paths.len() + 2);
    args.push("checkout");
    args.push("--");
    for path in changed_paths {
        args.push(path);
    }
    let restored = match crate::git::run_git_output_with_deadline_and_limit(
        root,
        &args,
        Duration::from_mins(1),
        4 * 1024 * 1024,
    ) {
        Ok(output) => output,
        Err(error) => {
            return RollbackOutcome {
                state: "blocked",
                reason: Some(format!("git restore of the changed paths failed: {error}")),
                post_rollback_head: None,
            };
        }
    };
    if !restored.status.success() {
        return RollbackOutcome {
            state: "blocked",
            reason: Some(format!(
                "git restore of the changed paths failed: {}",
                String::from_utf8_lossy(&restored.stderr).trim()
            )),
            post_rollback_head: None,
        };
    }
    let proof = crate::edit_cage::evaluate_repository_edit_cage_with_delta(baseline);
    let head = crate::agent::artifact::current_git_head(root);
    // The proof reads the raw delta, not the cage verdict: after a successful
    // restore the selected target legitimately no longer differs from the
    // baseline, which the cage verdict alone would report as a violation.
    let surface_residue = match &proof {
        Ok((delta, _)) => {
            let changes = serde_json::to_value(&delta.changes).unwrap_or_default();
            changes
                .as_array()
                .map(|changes| {
                    changes
                        .iter()
                        .filter_map(|change| {
                            let raw = change.get("path")?.as_str()?;
                            let normalized = raw.replace(std::path::MAIN_SEPARATOR, "/");
                            allowed_paths.contains(&normalized).then_some(normalized)
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        }
        Err(_) => Vec::new(),
    };
    match (proof, head) {
        (Ok((delta, _)), Ok(head))
            if delta.comparable && surface_residue.is_empty() && head == expected_head =>
        {
            RollbackOutcome {
                state: "proved",
                reason: None,
                post_rollback_head: Some(head),
            }
        }
        (Ok((delta, _)), head_outcome) => {
            let head_note = match &head_outcome {
                Ok(head) if head == expected_head => format!("head {head}"),
                Ok(head) => format!(
                    "head {head} does not match the attempt's pinned head {expected_head}; a moved head can never prove a rollback"
                ),
                Err(error) => format!("head unreadable: {error}"),
            };
            RollbackOutcome {
                state: "blocked",
                reason: Some(format!(
                    "the worktree still carries edit residue after the restore: [{residue}] (comparable {comparable}, {head_note})",
                    residue = surface_residue.join(", "),
                    comparable = delta.comparable,
                )),
                // The blocked disposition carries no restored head; the head
                // observation rides in the reason text instead, matching the
                // offline validator's rollback contract.
                post_rollback_head: None,
            }
        }
        (Err(error), _) => RollbackOutcome {
            state: "blocked",
            reason: Some(format!(
                "the rollback proof could not re-check which files changed: {error}"
            )),
            post_rollback_head: None,
        },
    }
}

/// The destruction guard for one surface path: returns a typed refusal reason
/// when `git checkout -- <path>` would not reproduce the baseline content, or
/// `None` when the restore is exact. `git checkout --` restores the index
/// copy, so the guard requires the current index entry to still be the
/// baseline's entry and that entry's blob content to equal the baseline
/// worktree content (a path already modified against the index at baseline
/// carries pre-attempt bytes that exist nowhere git can restore).
fn checkout_loss_reason(
    root: &Path,
    path: &str,
    baseline: &crate::edit_cage::AttemptBaseline,
) -> Option<String> {
    let baseline_entry = match baseline.index_entry(path) {
        None => {
            return Some(format!(
                "rollback refuses to restore `{path}`: the baseline records no git index entry for it, so `git checkout --` cannot restore it; restore the exact pre-attempt content manually"
            ));
        }
        Some(entry) => entry.to_string(),
    };
    let baseline_digest = baseline.worktree_digest(path);
    let stage = match git_text_with_limit(root, &["ls-files", "--stage", "--", path]) {
        Ok(stage) => stage,
        Err(error) => {
            return Some(format!(
                "rollback refuses to restore `{path}`: the current git index entry could not be read ({error}); an unverifiable restore is treated like a destructive one"
            ));
        }
    };
    let current_entry = stage
        .split('\n')
        .next()
        .and_then(|line| line.split_once('\t'))
        .map(|(metadata, _)| metadata.trim().to_string())
        .unwrap_or_default();
    if current_entry != baseline_entry {
        return Some(format!(
            "rollback refuses to restore `{path}`: the git index moved since the baseline (baseline entry `{baseline_entry}`, current `{current_entry}`), so a checkout would restore something that is not the pre-edit state"
        ));
    }
    let Some(digest) = baseline_digest else {
        // The baseline worktree state was not a regular file (missing,
        // symlink, or unprobeable): nothing of it exists only in the
        // worktree, and the checkout restores the index copy.
        return None;
    };
    let Some(object) = baseline_entry.split_ascii_whitespace().nth(1) else {
        return Some(format!(
            "rollback refuses to restore `{path}`: the baseline index entry `{baseline_entry}` is malformed"
        ));
    };
    let blob = match git_bytes_with_limit(root, &["cat-file", "blob", object]) {
        Ok(blob) => blob,
        Err(error) => {
            return Some(format!(
                "rollback refuses to restore `{path}`: the baseline index blob `{object}` could not be read ({error}); an unverifiable restore is treated like a destructive one"
            ));
        }
    };
    if sha256_hex(&blob) != digest {
        return Some(format!(
            "rollback refuses to restore `{path}`: the baseline records the path as already modified against its index copy before the attempt, so the pre-attempt worktree content exists nowhere git can restore and a checkout would destroy it; restore the exact pre-attempt content manually"
        ));
    }
    None
}

fn git_text_with_limit(root: &Path, args: &[&str]) -> Result<String, String> {
    let command = args.first().copied().unwrap_or("git");
    let output = crate::git::run_git_output_with_deadline_and_limit(
        root,
        args,
        Duration::from_mins(1),
        4 * 1024 * 1024,
    )?;
    if !output.status.success() {
        return Err(format!(
            "git {command} failed: {}; check that `git {command}` runs in the repository root and the worktree is intact, then rerun the verify phase",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout)
        .map(|text| text.trim_end().to_string())
        .map_err(|error| format!("git {command} emitted non-UTF-8 output: {error}"))
}

fn git_bytes_with_limit(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let command = args.first().copied().unwrap_or("git");
    let output = crate::git::run_git_output_with_deadline_and_limit(
        root,
        args,
        Duration::from_mins(1),
        4 * 1024 * 1024,
    )?;
    if !output.status.success() {
        return Err(format!(
            "git {command} failed: {}; check that `git {command}` runs in the repository root and the worktree is intact, then rerun the verify phase",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

// ---------------------------------------------------------------------------
// Receipt
// ---------------------------------------------------------------------------

/// Renders the immutable candidate receipt. Execution and movement are
/// separate blocks end to end; the schema has no lifecycle field at all.
#[allow(
    clippy::too_many_arguments,
    reason = "the receipt restates every revalidated identity explicitly; grouping them would hide which field comes from which authority"
)]
fn render_receipt(
    attempt_id: &RepairAttemptId,
    revalidated: &RevalidatedAttempt,
    verified: &VerifiedSelection,
    authority: &str,
    execution: &ObservedExecution,
    movement: &MovementOutcome,
    after_snapshot_sha256: &str,
    after_run_status: &str,
    analyzer_binary_sha256: &str,
    rollback: &RollbackOutcome,
) -> Result<Value, String> {
    if !EXECUTION_STATES.contains(&execution.state) {
        return Err(format!(
            "python repair verification: execution state `{}` is outside the closed vocabulary",
            execution.state
        ));
    }
    if !MOVEMENT_STATES.contains(&movement.state) {
        return Err(format!(
            "python repair verification: movement state `{}` is outside the closed vocabulary",
            movement.state
        ));
    }
    if !ROLLBACK_STATES.contains(&rollback.state) {
        return Err(format!(
            "python repair verification: rollback state `{}` is outside the closed vocabulary",
            rollback.state
        ));
    }
    let execution_value = json!({
        "state": execution.state,
        "process_disposition": execution.process_disposition,
        "exit_status": execution.exit_status,
        "exit_signal": execution.exit_signal,
        "stdout_sha256": execution.stdout_sha256.clone(),
        "stderr_sha256": execution.stderr_sha256.clone(),
        "stdout_bytes": execution.stdout_bytes,
        "stderr_bytes": execution.stderr_bytes,
        "stdout_truncated": execution.stdout_truncated,
        "stderr_truncated": execution.stderr_truncated,
        "currentness": execution.currentness.clone(),
        "duration_ms": execution.duration_ms,
        "cancellation_requested": execution.cancellation_requested,
        "reason": execution.reason.clone(),
    });
    let movement_value = json!({
        "state": movement.state,
        "reason": movement.reason.clone(),
        "identity": {
            "family": verified.family.clone(),
            "owner": verified.owner.clone(),
            "discriminator": verified.discriminator.clone(),
            "relation": verified.relation.clone(),
            "oracle": verified.oracle.clone(),
        },
        "join": {
            "before_seam_id": movement.before_seam_id.clone(),
            "after_seam_id": movement.after_seam_id.clone(),
            "before_grip_class": movement.before_grip_class.clone(),
            "after_grip_class": movement.after_grip_class.clone(),
            "before_oracle_strength": movement.before_oracle.clone(),
            "after_oracle_strength": movement.after_oracle.clone(),
            "before_headline_eligible": movement.before_headline,
            "after_headline_eligible": movement.after_headline,
        },
        "unrelated": {
            "actionable_before": movement.unrelated_actionable_before,
            "actionable_after": movement.unrelated_actionable_after,
            "regressed": movement.unrelated_regressed,
            "improved": movement.unrelated_improved,
        },
        "after_snapshot_sha256": after_snapshot_sha256,
        "after_run_status": after_run_status,
    });
    Ok(json!({
        "schema_version": RECEIPT_SCHEMA_VERSION,
        "kind": RECEIPT_KIND,
        "spec": RECEIPT_SPEC,
        "phase": "verify",
        "durable_attempt_id": attempt_id.as_str(),
        "trust_attempt_id": verified.attempt_id.clone(),
        "seam_id": revalidated.manifest_seam_id.clone(),
        "repository_head": revalidated.repository_head.clone(),
        "target_path": verified.target_path.clone(),
        "identities": {
            "packet_sha256": revalidated.packet_sha256.clone(),
            "before_snapshot_sha256": revalidated.before_snapshot_sha256.clone(),
            "patch_sha256": revalidated.patch_sha256.clone(),
            "selection_manifest_sha256": verified.selection_manifest_sha256.clone(),
            "selection_digest": verified.selection_digest.clone(),
            "binding_artifact_sha256": revalidated.binding_artifact_sha256.clone(),
            "config_profile": revalidated.config_profile.clone(),
            "analyzer_binary_sha256": analyzer_binary_sha256,
        },
        "command": {
            "command_spec_sha256": revalidated.command_route.as_ref().map(|(digest, _)| digest.clone()),
            "display": revalidated.command_route.as_ref().map(|(_, display)| display.clone()),
            "authorization": {
                "status": VERIFY_AUTHORIZATION_STATUS,
                "authority": authority,
                "method": VERIFY_AUTHORIZATION_METHOD,
            },
        },
        "execution": execution_value,
        "movement": movement_value,
        "rollback": {
            "state": rollback.state,
            "reason": rollback.reason.clone(),
            "post_rollback_head": rollback.post_rollback_head.clone(),
        },
        "non_claims": VERIFICATION_NON_CLAIMS,
        "claim_boundary": CLAIM_BOUNDARY,
    }))
}

/// Runs the full verification phase and publishes the immutable candidate
/// receipt. Every identity drift refuses before execution; the receipt is
/// written last and refuses to overwrite an existing one. Returns the
/// receipt path.
pub(crate) fn run_verification_phase(options: VerificationOptions<'_>) -> Result<PathBuf, String> {
    let authority = options.authorization.verify()?;
    let root = options
        .root
        .canonicalize()
        .map_err(|error| format!("canonicalize verification root failed: {error}; check that `--root` names an existing readable directory"))?;
    let attempt_id = RepairAttemptId::parse(options.attempt_id.to_string())?;

    // One immutable candidate receipt: an existing receipt is never
    // overwritten or rewritten.
    let receipt_path = root.join(RECEIPT_COMPAT_PATH);
    if receipt_path.exists() {
        return Err(format!(
            "python repair verification refuses to run: the candidate receipt {} already exists; the receipt is immutable and a new verification requires removing it explicitly; to verify again, remove the receipt file and rerun the verify phase",
            receipt_path.display()
        ));
    }

    // 1. Revalidate every identity BEFORE anything runs.
    let revalidated = revalidate_for_verification(&root, options.store, &attempt_id, &authority)?;

    // 2-4. Execute the producer-owned typed route through the bounded rails
    // (cwd/root confinement, environment floor, timeout, bounded output,
    // owned-child termination, no-secret handling) and retain the typed
    // result plus the stdout/stderr commitments. A packet with no canonical
    // typed route runs nothing: the observation is typed unavailable.
    let execution = match &revalidated.command_route {
        Some(_) => execute_packet_route(&root, &revalidated.packet_path)?,
        None => unavailable_route_observation(),
    };

    // 5. Rerun the current analysis against the exact post-edit state,
    // binding the current binary/config/input identities.
    let (after_snapshot_sha256, after_run_status) = write_after_verification_snapshot(&root)?;
    let after_value: Value = {
        let path = root.join(AFTER_VERIFICATION_SNAPSHOT_REL);
        let bytes = crate::bounded_input::read_regular_bytes(&path)
            .map_err(|error| format!("read {} failed: {error}; check that the file exists and is readable, then rerun the verify phase", path.display()))?;
        serde_json::from_slice(&bytes).map_err(|error| {
            format!(
                "python repair verification: the after snapshot is not well-formed JSON: {error}"
            )
        })?
    };
    let before_value: Value = {
        let bytes = crate::bounded_input::read_regular_bytes(&revalidated.before_snapshot_path)
            .map_err(|error| {
                format!(
                    "read retained before snapshot {} failed: {error}",
                    revalidated.before_snapshot_path.display()
                )
            })?;
        serde_json::from_slice(&bytes).map_err(|error| {
            format!(
                "python repair verification: the before snapshot is not well-formed JSON: {error}"
            )
        })?
    };

    // 6. Compare the intended native behavior evidence before/after by exact
    // native identity, with zero/multiple/stale joins failing closed.
    let movement = compare_movement(
        &before_value,
        &after_value,
        &after_run_status,
        &revalidated.verified.owner,
        &revalidated.verified.discriminator,
        &revalidated.manifest_seam_id,
    )?;

    // 8. Rollback proof or an explicit blocked/not_run disposition. The proof
    // must land on the exact head the revalidation pinned.
    let rollback = if options.rollback {
        let baseline = load_baseline(
            &root,
            &load_repair_attempt_manifest_from(&root, options.store, &attempt_id)?,
            &attempt_id,
        )?;
        run_rollback(
            &root,
            &revalidated.changed_paths,
            &revalidated.allowed_surface,
            &baseline,
            &revalidated.repository_head,
        )
    } else {
        RollbackOutcome {
            state: "not_run",
            reason: Some("rollback was not requested on this verification run".to_string()),
            post_rollback_head: None,
        }
    };

    // Analyzer identity: the running binary's digest — the same real
    // producer the binding records.
    let driver_bytes = super::running_binary::read().map_err(|error| {
        format!("python repair verification could not read the running analyzer binary: {error}")
    })?;
    let analyzer_binary_sha256 = sha256_hex(&driver_bytes);

    // 7. One immutable candidate receipt; execution and movement stay
    // separate fields end to end.
    let receipt = render_receipt(
        &attempt_id,
        &revalidated,
        &revalidated.verified,
        &authority,
        &execution,
        &movement,
        &after_snapshot_sha256,
        &after_run_status,
        &analyzer_binary_sha256,
        &rollback,
    )?;
    let mut rendered = serde_json::to_vec_pretty(&receipt)
        .map_err(|error| format!("serialize verification receipt failed: {error}; this is a ripr bug, report it with the command you ran"))?;
    rendered.push(b'\n');
    replace_file_atomically(&receipt_path, &rendered)?;
    Ok(receipt_path)
}

#[cfg(test)]
#[path = "python_repair_verification/python_repair_verification_semantics_tests.rs"]
mod python_repair_verification_semantics;
