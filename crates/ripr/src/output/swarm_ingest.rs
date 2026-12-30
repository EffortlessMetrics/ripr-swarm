use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

pub(crate) const SWARM_INGEST_SCHEMA_VERSION: &str = "0.1";

/// Closed set of machine-readable `reason` strings emitted by the outcome
/// classifier.  Every `unknown` outcome MUST carry one of these values.
/// Do not extend this set without updating `policy/output_contracts.txt` and
/// `docs/OUTPUT_SCHEMA.md`.
pub(crate) mod ingest_reason {
    /// The receipt claims a movement (improved / unchanged / regressed /
    /// resolved) but the before-artifact or after-artifact sha256 is absent
    /// from the provenance block.  Without snapshot provenance the movement
    /// claim cannot be validated; the classifier fails closed.
    pub(crate) const MOVEMENT_WITHOUT_SNAPSHOT_PROVENANCE: &str =
        "movement_without_snapshot_provenance";

    /// Verify evidence is absent or inconclusive.  The classifier cannot
    /// reach an improvement outcome without a passing verify signal.
    pub(crate) const MISSING_VERIFY: &str = "missing_verify";

    /// The input packet is marked stale.  Evidence from a stale packet is
    /// unreliable; the classifier fails closed rather than reporting any
    /// movement outcome.
    pub(crate) const STALE_PACKET: &str = "stale_packet";

    /// The agent edited at least one file on the packet's forbidden list.
    /// All movement claims are discarded regardless of verify or receipt
    /// evidence.
    pub(crate) const FORBIDDEN_EDIT: &str = "forbidden_edit";
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SwarmIngestFacts {
    gap_id: Option<String>,
    canonical_gap_id: Option<String>,
    agent_status: Option<String>,
    stop_reason: Option<String>,
    staleness_status: Option<String>,
    edited_files: Vec<String>,
    allowed_files: Vec<String>,
    forbidden_files: Vec<String>,
    edited_forbidden_files: Vec<String>,
    /// Edited path entries that do not resolve inside the selected root
    /// (#5984): absolute paths outside it or `..` climbs above it. Surfaced
    /// for review instead of silently passing the forbidden-edit guard.
    edited_files_outside_root: Vec<String>,
    verify_present: bool,
    verify_status: Option<String>,
    verify_exit_code: Option<i64>,
    verify_passed: bool,
    verify_failed: bool,
    receipt_present: bool,
    receipt_path: Option<String>,
    receipt_movement: Option<String>,
    /// sha256 of the before-artifact recorded in the receipt provenance block.
    /// Required before any movement claim (improved/unchanged/regressed/resolved)
    /// can be accepted.
    receipt_before_sha256: Option<String>,
    /// sha256 of the after-artifact recorded in the receipt provenance block.
    /// Required before any movement claim can be accepted.
    receipt_after_sha256: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SwarmIngestClassification {
    state: &'static str,
    outcome: &'static str,
    reason: &'static str,
    next_action: &'static str,
}

pub(crate) fn render_swarm_ingest_json(
    result_json: &str,
    result_path: &str,
    root: &Path,
) -> Result<String, String> {
    let value: Value = serde_json::from_str(result_json)
        .map_err(|err| format!("swarm ingest result {result_path} is not valid JSON ({err}); regenerate the input with the command that wrote it, then rerun"))?;
    let facts = swarm_ingest_facts(&value, root);
    let classification = classify_swarm_result(&facts);
    let rendered = serde_json::json!({
        "schema_version": SWARM_INGEST_SCHEMA_VERSION,
        "tool": "ripr",
        "report": "swarm-ingest",
        "scope": "agent_result",
        "source": "external_agent_result",
        "status": "advisory",
        "attempt_outcome": classification.outcome,
        "inputs": {
            "result": result_path,
        },
        "classification": {
            "state": classification.state,
            "outcome": classification.outcome,
            "reason": classification.reason,
            "gap_id": facts.gap_id.as_ref(),
            "canonical_gap_id": facts.canonical_gap_id.as_ref(),
        },
        "evidence": {
            "agent_status": facts.agent_status.as_ref(),
            "stop_reason": facts.stop_reason.as_ref(),
            "staleness_status": facts.staleness_status.as_ref(),
            "edited_files": &facts.edited_files,
            "allowed_files": &facts.allowed_files,
            "forbidden_files": &facts.forbidden_files,
            "edited_forbidden_files": &facts.edited_forbidden_files,
            "edited_files_outside_root": &facts.edited_files_outside_root,
            "verify": {
                "present": facts.verify_present,
                "status": facts.verify_status,
                "exit_code": facts.verify_exit_code,
                "passed": facts.verify_passed,
                "failed": facts.verify_failed,
            },
            "receipt": {
                "present": facts.receipt_present,
                "path": facts.receipt_path.as_ref(),
                "movement": facts.receipt_movement.as_ref(),
                "provenance": {
                    "before_sha256": facts.receipt_before_sha256.as_ref(),
                    "after_sha256": facts.receipt_after_sha256.as_ref(),
                    "snapshot_provenance_present": has_snapshot_provenance(&facts),
                },
            },
        },
        "safety": {
            "forbidden_edit_flagged": !facts.edited_forbidden_files.is_empty(),
            "requires_human_review": true,
            "trusted_success": false,
        },
        "next_action": {
            "kind": classification.state,
            "summary": classification.next_action,
        },
        "must_not_infer": [
            "do not trust agent-reported success without verify evidence",
            "do not treat missing verify output as closed",
            "do not ignore forbidden production-code edits",
            "do not run providers, generate tests, run mutation testing, or claim runtime proof from ingest",
        ],
    });
    super::json::render_pretty_with_newline(&rendered, "swarm ingest")
}

fn swarm_ingest_facts(value: &Value, root: &Path) -> SwarmIngestFacts {
    let forbidden_files = first_string_array(
        value,
        &[
            &["forbidden_files"],
            &["packet", "forbidden_files"],
            &["queue_packet", "forbidden_files"],
            &["agent_packet", "forbidden_files"],
            &["task", "forbidden_files"],
        ],
    );
    let edited_files = first_string_array(
        value,
        &[
            &["edited_files"],
            &["changed_files"],
            &["attempt", "edited_files"],
            &["attempt", "changed_files"],
            &["result", "edited_files"],
            &["result", "changed_files"],
            &["changes", "edited_files"],
        ],
    );
    let edited_forbidden_files = edited_forbidden_files(&edited_files, &forbidden_files, root);
    let outside_root = edited_files_outside_root(&edited_files, root);
    let verify_status = first_string(
        value,
        &[
            &["verify_status"],
            &["verify", "status"],
            &["verification", "status"],
            &["attempt", "verify", "status"],
            &["attempt", "verification", "status"],
            &["result", "verify", "status"],
            &["result", "verification", "status"],
        ],
    )
    // An agent receipt says `verification_not_run` (RIPR-SPEC-0135): nothing
    // ran, so it is no verify evidence at all, not an unreadable result.
    .filter(|status| !is_not_run_status(status));
    let verify_exit_code = first_i64(
        value,
        &[
            &["verify_exit_code"],
            &["verify", "exit_code"],
            &["verification", "exit_code"],
            &["attempt", "verify", "exit_code"],
            &["attempt", "verification", "exit_code"],
            &["result", "verify", "exit_code"],
            &["result", "verification", "exit_code"],
        ],
    );
    let verify_present = verify_status.is_some()
        || verify_exit_code.is_some()
        || first_string(
            value,
            &[
                &["verify", "output_path"],
                &["verify", "stdout"],
                &["verification", "output_path"],
                &["attempt", "verify", "output_path"],
                &["attempt", "verification", "output_path"],
            ],
        )
        .is_some();
    let verify_passed =
        verify_status.as_deref().is_some_and(is_success_status) || verify_exit_code == Some(0);
    let verify_failed = verify_status.as_deref().is_some_and(is_failure_status)
        || verify_exit_code.is_some_and(|code| code != 0);
    let receipt_path = first_string(
        value,
        &[
            &["receipt_path"],
            &["attempt", "receipt_path"],
            &["result", "receipt_path"],
            &["receipt", "path"],
            &["receipt", "artifact"],
            &["agent_receipt", "path"],
        ],
    );
    let receipt_movement = first_string(
        value,
        &[
            &["receipt_movement"],
            &["receipt", "movement"],
            &["receipt", "provenance", "movement"],
            &["receipt", "static_movement", "state"],
            &["receipt", "summary", "receipt_state"],
            &["agent_receipt", "provenance", "movement"],
            &["agent_receipt", "seam", "change"],
            &["provenance", "movement"],
            &["seam", "change"],
        ],
    );
    let receipt_present = receipt_path.is_some() || receipt_movement.is_some();
    let receipt_before_sha256 = first_string(
        value,
        &[
            &["receipt", "provenance", "before_artifact", "sha256"],
            &["receipt", "provenance", "before", "sha256"],
            &["agent_receipt", "provenance", "before_artifact", "sha256"],
            &["agent_receipt", "provenance", "before", "sha256"],
            &["provenance", "before_artifact", "sha256"],
        ],
    );
    let receipt_after_sha256 = first_string(
        value,
        &[
            &["receipt", "provenance", "after_artifact", "sha256"],
            &["receipt", "provenance", "after", "sha256"],
            &["agent_receipt", "provenance", "after_artifact", "sha256"],
            &["agent_receipt", "provenance", "after", "sha256"],
            &["provenance", "after_artifact", "sha256"],
        ],
    );
    SwarmIngestFacts {
        gap_id: first_string(
            value,
            &[
                &["gap_id"],
                &["packet", "gap_id"],
                &["queue_packet", "gap_id"],
                &["agent_packet", "gap_id"],
                &["task", "gap_id"],
                &["result", "gap_id"],
            ],
        ),
        canonical_gap_id: first_string(
            value,
            &[
                &["canonical_gap_id"],
                &["packet", "canonical_gap_id"],
                &["queue_packet", "canonical_gap_id"],
                &["agent_packet", "canonical_gap_id"],
                &["task", "canonical_gap_id"],
                &["result", "canonical_gap_id"],
            ],
        ),
        agent_status: first_string(
            value,
            &[
                &["agent_status"],
                &["attempt", "status"],
                &["result", "status"],
                &["status"],
            ],
        ),
        stop_reason: first_string(
            value,
            &[
                &["stop_reason"],
                &["attempt", "stop_reason"],
                &["result", "stop_reason"],
            ],
        ),
        staleness_status: first_string(
            value,
            &[
                &["staleness_status"],
                &["packet", "staleness_status"],
                &["queue_packet", "staleness_status"],
                &["agent_packet", "staleness_status"],
            ],
        ),
        edited_files,
        allowed_files: first_string_array(
            value,
            &[
                &["allowed_files"],
                &["allowed_edit_surface"],
                &["packet", "allowed_files"],
                &["packet", "allowed_edit_surface"],
                &["queue_packet", "allowed_files"],
                &["queue_packet", "allowed_edit_surface"],
                &["agent_packet", "allowed_files"],
                &["task", "allowed_files"],
            ],
        ),
        forbidden_files,
        edited_forbidden_files,
        edited_files_outside_root: outside_root,
        verify_present,
        verify_status,
        verify_exit_code,
        verify_passed,
        verify_failed,
        receipt_present,
        receipt_path,
        receipt_movement,
        receipt_before_sha256,
        receipt_after_sha256,
    }
}

fn classify_swarm_result(facts: &SwarmIngestFacts) -> SwarmIngestClassification {
    if !facts.edited_forbidden_files.is_empty() {
        return SwarmIngestClassification {
            state: "edited_forbidden_file",
            outcome: "unknown",
            reason: ingest_reason::FORBIDDEN_EDIT,
            next_action: "Reject or manually review the attempt before using any test repair.",
        };
    }
    if facts
        .staleness_status
        .as_deref()
        .is_some_and(is_stale_status)
    {
        return SwarmIngestClassification {
            state: "stale_packet",
            outcome: "unknown",
            reason: ingest_reason::STALE_PACKET,
            next_action: "Refresh the queue and reroute the gap before trusting the attempt.",
        };
    }
    if facts.agent_status.as_deref().is_some_and(is_stopped_status) || facts.stop_reason.is_some() {
        return SwarmIngestClassification {
            state: "stopped_by_agent",
            outcome: receipt_presence_outcome(facts),
            reason: ingest_reason::MISSING_VERIFY,
            next_action: "Record the stop reason and reroute only if the packet remains actionable.",
        };
    }
    if facts.verify_failed {
        return SwarmIngestClassification {
            state: "verify_failed",
            outcome: receipt_presence_outcome(facts),
            reason: ingest_reason::MISSING_VERIFY,
            next_action: "Inspect verify output before retrying or accepting the repair.",
        };
    }
    if !facts.verify_present {
        return SwarmIngestClassification {
            state: "uncertain",
            outcome: receipt_presence_outcome(facts),
            reason: ingest_reason::MISSING_VERIFY,
            next_action: "Run the packet verify command and attach the result before judging closure.",
        };
    }
    if !facts.verify_passed {
        return SwarmIngestClassification {
            state: "uncertain",
            outcome: receipt_presence_outcome(facts),
            reason: ingest_reason::MISSING_VERIFY,
            next_action: "Normalize the verify result or rerun the packet verify command.",
        };
    }
    // Verify passed.  Before accepting any movement claim (improved / unchanged /
    // regressed / resolved), require that the receipt provenance includes a
    // non-empty sha256 for both the before-artifact and the after-artifact.
    // Missing snapshot provenance means the movement cannot be validated; fail
    // closed rather than claiming an outcome from unverifiable evidence.
    // (RIPR-SPEC-0073 outcome-resolution rule 5; "resolved" / "new" movements
    // that represent one-sided changes still require at least the relevant
    // artifact sha256 — we enforce both here to be consistent and conservative.)
    let movement_normalized = facts.receipt_movement.as_deref().map(normalize_state);
    let movement_is_claimed = movement_normalized.as_deref().is_some_and(|m| {
        matches!(
            m,
            "closed"
                | "resolved"
                | "receipt_movement_resolved"
                | "improved"
                | "receipt_movement_improved"
                | "unchanged"
                | "receipt_movement_unchanged"
                | "unchanged_after_attempt"
                | "regressed"
                | "receipt_movement_regressed"
        )
    });
    if movement_is_claimed && !has_snapshot_provenance(facts) {
        return SwarmIngestClassification {
            state: "uncertain",
            outcome: "unknown",
            reason: ingest_reason::MOVEMENT_WITHOUT_SNAPSHOT_PROVENANCE,
            next_action: "Produce a receipt with before/after artifact sha256 provenance before judging movement.",
        };
    }
    match movement_normalized.as_deref() {
        Some("closed" | "resolved" | "receipt_movement_resolved") => SwarmIngestClassification {
            state: "closed",
            outcome: "resolved",
            reason: "Verify passed and receipt movement indicates the gap closed.",
            next_action: "Attach the receipt and keep the focused test repair.",
        },
        Some("improved" | "receipt_movement_improved") => SwarmIngestClassification {
            state: "partially_improved",
            outcome: "evidence_improved",
            reason: "Verify passed and receipt movement improved, but did not report closure.",
            next_action: "Keep the evidence and decide whether another focused repair is needed.",
        },
        Some("unchanged" | "receipt_movement_unchanged" | "unchanged_after_attempt") => {
            SwarmIngestClassification {
                state: "uncertain",
                outcome: "evidence_unchanged",
                reason: "Verify passed but receipt movement stayed unchanged.",
                next_action: "Strengthen the discriminator or reroute the remaining gap.",
            }
        }
        Some("regressed" | "receipt_movement_regressed") => SwarmIngestClassification {
            state: "uncertain",
            outcome: "evidence_regressed",
            reason: "Verify passed but receipt movement regressed.",
            next_action: "Reject or manually inspect the attempt before retrying.",
        },
        _ => SwarmIngestClassification {
            state: "uncertain",
            outcome: receipt_presence_outcome(facts),
            reason: "Verify passed but no recognized receipt movement was supplied.",
            next_action: "Produce a before/after receipt before judging closure.",
        },
    }
}

/// Return `true` if the receipt provenance block contains non-empty sha256
/// values for both the before-artifact and the after-artifact.  This is the
/// minimum provenance required before a movement claim is trusted.
fn has_snapshot_provenance(facts: &SwarmIngestFacts) -> bool {
    let before_ok = facts
        .receipt_before_sha256
        .as_deref()
        .is_some_and(|s| !s.is_empty());
    let after_ok = facts
        .receipt_after_sha256
        .as_deref()
        .is_some_and(|s| !s.is_empty());
    before_ok && after_ok
}

fn receipt_presence_outcome(facts: &SwarmIngestFacts) -> &'static str {
    if facts.receipt_present {
        "receipt_present"
    } else {
        "attempted_no_receipt"
    }
}

/// Canonical comparison key of one edited/forbidden path entry (#5984).
///
/// Raw string comparison missed ordinary spellings of the same file: a
/// different case (`SRC/PRICING.py` on a case-insensitive filesystem), an
/// absolute path under the selected root, or `..` segments — each evaded the
/// forbidden-edit guard and let the attempt classify as closed. The key
/// folds backslashes to `/`, resolves `.`/`..` segments lexically, makes
/// absolute paths under `root` root-relative, and compares ASCII
/// case-insensitively, so every spelling of one file produces the same key.
/// Windows is a supported platform and agent output arrives from
/// heterogeneous hosts, so the fold is unconditional; its failure direction
/// is over-flagging a match, which fails closed.
fn canonical_compare_key(path: &str, root: &Path, root_segments: Option<&[String]>) -> String {
    canonical_path(path, root, root_segments).key
}

struct CanonicalPath {
    /// Lowercased comparison key: root-relative when the path resolves
    /// inside the root, otherwise the resolved absolute or `..`-prefixed
    /// form.
    key: String,
    /// `false` when the path is absolute outside the root, climbs above it
    /// with `..`, or cannot be established to resolve inside it (a
    /// drive-relative spelling whose file does not exist here), so it cannot
    /// match a root-relative forbidden entry.
    under_root: bool,
}

fn canonical_path(path: &str, root: &Path, root_segments: Option<&[String]>) -> CanonicalPath {
    let unix = path.replace('\\', "/");
    // A path that names the filesystem directly — POSIX-absolute, a Windows
    // drive path, or drive-relative — resolves against the actual filesystem
    // when it exists, so symlinked roots, verbatim `\\?\` prefixes, and
    // drive-relative forms anchor to their real location under the
    // canonicalized root (PR review on #5984).
    let names_filesystem_directly = unix.starts_with('/') || has_windows_drive_prefix(&unix);
    if names_filesystem_directly {
        if let Some(segments) = std::fs::canonicalize(&unix)
            .ok()
            .and_then(|resolved| resolved_unix_segments(&resolved))
        {
            return anchor_under_root(segments, root_segments);
        }
        if let Some(segments) = absolute_unix_segments(&unix) {
            return anchor_under_root(segments, root_segments);
        }
        // Drive-relative `C:name`: its meaning depends on that drive's
        // current directory and it resolved to nothing here, so containment
        // in the root cannot be established. Surface it for review instead
        // of treating it as inside the root.
        return CanonicalPath {
            key: unix.to_ascii_lowercase(),
            under_root: false,
        };
    }
    let segments = lexical_segments(&unix, false);
    if segments.first().is_some_and(|first| first == "..") {
        // Root-relative climb (`../sibling/src/pricing.py`): entries are
        // root-relative by packet convention, so resolve the climb against
        // the root before anchoring — a climb that lands back inside the
        // root names the same file as its root-relative spelling (PR review
        // on #5984). A climb that stays above the root stays outside it.
        if let Some(root) = root_segments {
            let mut combined = root.to_vec();
            for segment in &segments {
                match segment.as_str() {
                    ".." => {
                        combined.pop();
                    }
                    "." => {}
                    other => combined.push(other.to_string()),
                }
            }
            return anchor_under_root(combined, Some(root));
        }
        return CanonicalPath {
            key: segments.join("/").to_ascii_lowercase(),
            under_root: false,
        };
    }
    // A bare root-relative entry that names an existing file resolves
    // against the selected root (never the process working directory), so a
    // symlinked test-file spelling anchors to the forbidden file it actually
    // writes through (PR review on #6289). A symlink target outside the
    // root anchors there and surfaces as outside-root evidence.
    let resolved = (!segments.is_empty())
        .then(|| std::fs::canonicalize(root.join(&unix)).ok())
        .flatten()
        .and_then(|resolved| resolved_unix_segments(&resolved));
    if let Some(segments) = resolved {
        return anchor_under_root(segments, root_segments);
    }
    CanonicalPath {
        key: segments.join("/").to_ascii_lowercase(),
        under_root: true,
    }
}

/// Anchor absolute segments to the resolved root: root-relative when the
/// root prefix matches (case-insensitive, component-wise), otherwise outside
/// the root.
fn anchor_under_root(segments: Vec<String>, root_segments: Option<&[String]>) -> CanonicalPath {
    if let Some(relative) = root_segments.and_then(|root| strip_segment_prefix(&segments, root)) {
        return CanonicalPath {
            key: relative.join("/").to_ascii_lowercase(),
            under_root: true,
        };
    }
    CanonicalPath {
        key: segments.join("/").to_ascii_lowercase(),
        under_root: false,
    }
}

fn edited_forbidden_files(
    edited_files: &[String],
    forbidden_files: &[String],
    root: &Path,
) -> Vec<String> {
    let root_segments = resolved_root_segments(root);
    let forbidden: BTreeSet<_> = forbidden_files
        .iter()
        .map(|file| canonical_compare_key(file, root, root_segments.as_deref()))
        .collect();
    dedup(
        edited_files
            .iter()
            .filter(|file| {
                forbidden.contains(&canonical_compare_key(file, root, root_segments.as_deref()))
            })
            .cloned()
            .collect(),
    )
}

/// Edited entries whose canonical form does not resolve inside the selected
/// root (#5984). They cannot equal a root-relative forbidden entry, so the
/// guard surfaces them as unmatched evidence instead of silently passing.
fn edited_files_outside_root(edited_files: &[String], root: &Path) -> Vec<String> {
    let root_segments = resolved_root_segments(root);
    dedup(
        edited_files
            .iter()
            .filter(|file| !canonical_path(file, root, root_segments.as_deref()).under_root)
            .cloned()
            .collect(),
    )
}

/// Segments of the selected root: filesystem-resolved when the root exists,
/// so a symlinked `--root` anchors edited paths to the same location the
/// CLI's canonicalized root names (PR review on #5984); lexical fallback for
/// a root that does not exist on this host.
fn resolved_root_segments(root: &Path) -> Option<Vec<String>> {
    if let Ok(resolved) = root.canonicalize() {
        return resolved_unix_segments(&resolved);
    }
    absolute_unix_segments(&root.to_string_lossy().replace('\\', "/"))
}

/// Segments of a path as [`std::fs::canonicalize`] returned it. On Windows
/// that form carries the verbatim prefix with backslash separators
/// (`\\?\C:\dir`), which reads as no absolute path until the separators are
/// folded; reading it unfolded made every filesystem-resolved edited path
/// fall back to its lexical spelling, so an 8.3 short name, a junction or a
/// trailing dot in it escaped the root and the forbidden-edit guard (#19665).
fn resolved_unix_segments(resolved: &Path) -> Option<Vec<String>> {
    absolute_unix_segments(&resolved.to_string_lossy().replace('\\', "/"))
}

/// `//server/share`, `/abs`, and drive-letter paths are absolute after
/// the backslash fold. A drive-relative drive-colon name stays relative.
fn is_absolute_unix_path(path: &str) -> bool {
    if path.starts_with('/') {
        return true;
    }
    has_windows_drive_prefix(path) && path.len() >= 3 && path.as_bytes()[2] == b'/'
}

/// A drive-letter prefix (one ASCII letter then a colon) — absolute or
/// drive-relative on Windows.
fn has_windows_drive_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Resolve `.` and `..` lexically. Relative paths keep leading `..` segments
/// (they climb above the root); absolute paths clamp at their root.
fn lexical_segments(unix: &str, absolute: bool) -> Vec<String> {
    let mut segments: Vec<String> = Vec::new();
    for segment in unix.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.last().map(String::as_str) == Some("..") {
                    segments.push("..".to_string());
                } else if !segments.is_empty() {
                    segments.pop();
                } else if !absolute {
                    segments.push("..".to_string());
                }
            }
            other => segments.push(other.to_string()),
        }
    }
    segments
}

/// Segments of an absolute backslash-folded path, unwrapping the verbatim
/// prefix Windows canonicalization produces (`//?/C:/dir`,
/// `//?/UNC/server/share`). `None` when the path is not absolute.
fn absolute_unix_segments(unix: &str) -> Option<Vec<String>> {
    let unix = if let Some(rest) = unix.strip_prefix("//?/UNC/") {
        format!("//{rest}")
    } else if let Some(rest) = unix.strip_prefix("//?/") {
        rest.to_string()
    } else {
        unix.to_string()
    };
    if !is_absolute_unix_path(&unix) {
        return None;
    }
    Some(lexical_segments(&unix, true))
}

/// Case-insensitive, component-wise prefix strip. Returns the remainder when
/// every root segment matches, else `None`.
fn strip_segment_prefix<'a>(segments: &'a [String], root: &[String]) -> Option<&'a [String]> {
    if root.len() > segments.len() {
        return None;
    }
    for (segment, root_segment) in segments.iter().zip(root) {
        if !segment.eq_ignore_ascii_case(root_segment) {
            return None;
        }
    }
    Some(&segments[root.len()..])
}

fn first_string(value: &Value, paths: &[&[&str]]) -> Option<String> {
    paths
        .iter()
        .find_map(|path| path_value(value, path).and_then(Value::as_str))
        .map(ToOwned::to_owned)
}

fn first_i64(value: &Value, paths: &[&[&str]]) -> Option<i64> {
    paths
        .iter()
        .find_map(|path| path_value(value, path).and_then(Value::as_i64))
}

fn first_string_array(value: &Value, paths: &[&[&str]]) -> Vec<String> {
    paths
        .iter()
        .find_map(|path| {
            let values = string_array_at(value, path);
            (!values.is_empty()).then_some(values)
        })
        .unwrap_or_default()
}

fn string_array_at(value: &Value, path: &[&str]) -> Vec<String> {
    let Some(array) = path_value(value, path).and_then(Value::as_array) else {
        return Vec::new();
    };
    dedup(
        array
            .iter()
            .filter_map(|item| {
                item.as_str()
                    .map(ToOwned::to_owned)
                    .or_else(|| {
                        item.get("path")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned)
                    })
                    .or_else(|| {
                        item.get("file")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned)
                    })
            })
            .collect(),
    )
}

fn path_value<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    Some(current)
}

fn dedup(values: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut deduped = Vec::new();
    for value in values {
        if seen.insert(value.clone()) {
            deduped.push(value);
        }
    }
    deduped
}

fn normalize_state(state: &str) -> String {
    state.trim().to_ascii_lowercase()
}

fn is_success_status(status: &str) -> bool {
    matches!(
        normalize_state(status).as_str(),
        "pass" | "passed" | "success" | "succeeded" | "ok"
    )
}

fn is_failure_status(status: &str) -> bool {
    matches!(
        normalize_state(status).as_str(),
        "fail" | "failed" | "failure" | "error" | "errored"
    )
}

fn is_not_run_status(status: &str) -> bool {
    matches!(
        normalize_state(status).as_str(),
        "verification_not_run" | "not_run"
    )
}

fn is_stale_status(status: &str) -> bool {
    matches!(normalize_state(status).as_str(), "stale" | "stale_packet")
}

fn is_stopped_status(status: &str) -> bool {
    matches!(
        normalize_state(status).as_str(),
        "stopped" | "stopped_by_agent" | "blocked" | "aborted"
    )
}

#[cfg(test)]
mod tests;
