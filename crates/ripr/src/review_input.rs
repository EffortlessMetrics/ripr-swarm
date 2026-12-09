//! Typed, bounded input exchanged between the PR producer and review-comments.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;

/// Schema version of the producer-owned review input packet.
/// A renderer admits a review input only when it declares this version.
pub const REVIEW_INPUT_SCHEMA_VERSION: &str = "ripr.review_input.v1";
/// Name of the selection policy that orders projected findings.
/// The order is severity, then actionability, then stable ID, path, and line.
pub const REVIEW_INPUT_SELECTION_POLICY: &str = "severity_actionability_stable_id_path_line";
/// Version of the selection policy named by [`REVIEW_INPUT_SELECTION_POLICY`].
pub const REVIEW_INPUT_SELECTION_POLICY_VERSION: &str = "v1";
/// Maximum number of findings a bounded review projection may carry.
/// [`canonical_projection`] truncates to this limit; [`canonical_projection_all`]
/// does not apply it.
pub const REVIEW_INPUT_PROJECTION_LIMIT: u64 = 10;
/// Schema version of the canonical finding index packet.
/// [`canonical_projection_from_index`] rejects an index that declares another
/// schema version.
pub const REVIEW_INDEX_SCHEMA_VERSION: &str = "ripr.canonical_finding_index.v1";
/// Identifier of the analyzer generation that produced the reviewed evidence.
/// The PR evidence producer records it in the check subject receipt.
pub const REVIEW_ANALYZER_GENERATION: &str = "diff_scoped_classified_seams.v1";
/// Maximum number of entries a canonical finding index may carry.
/// [`canonical_projection_from_index`] rejects an index above this cap.
pub const REVIEW_INDEX_MAX_ENTRIES: usize = 4096;
// The index is bounded independently from the forensic check packet.  The
// 4,096-entry cap and 2 MiB byte cap accommodate the promotion-scale canary
// while keeping subject admission firmly in the compact evidence plane.
/// Maximum serialized byte size of a canonical finding index's entries.
/// The cap applies to the serialized `entries`, not to the whole index
/// structure; [`canonical_projection_from_index`] rejects an index whose
/// serialized entries exceed it.
pub const REVIEW_INDEX_MAX_BYTES: usize = 2 * 1024 * 1024;

/// Root identity shared by PR producers, review admission and review receipts.
/// Existing paths use native canonicalization. Windows verbatim prefixes are
/// representation details; POSIX backslashes remain filename characters.
/// Unavailable paths retain their spelling and do not gain existence authority.
pub fn canonical_root_identity(root: &Path) -> String {
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    review_root_spelling(&canonical.to_string_lossy(), cfg!(windows))
}

fn review_root_spelling(path: &str, windows: bool) -> String {
    if !windows {
        return path.to_string();
    }
    let normalized = path.replace('\\', "/");
    if let Some(unc) = normalized.strip_prefix("//?/UNC/") {
        return format!("//{unc}");
    }
    normalized
        .strip_prefix("//?/")
        .unwrap_or(&normalized)
        .to_string()
}

/// Producer-owned review input exchanged between the PR producer and the
/// review-comments renderer.
///
/// The packet binds the reviewed head, the analyzed diff, and the bounded
/// finding projection a renderer may admit. It carries no finding bodies,
/// source text, AST, or seam state.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReviewInputV1 {
    /// Schema version of this packet. Producers stamp
    /// [`REVIEW_INPUT_SCHEMA_VERSION`].
    pub schema_version: String,
    /// Canonical identity of the analyzed workspace root, as produced by
    /// [`canonical_root_identity`].
    pub root_identity: String,
    /// Git commit object ID of the analyzed base revision.
    pub base_sha: String,
    /// Git commit object ID of the analyzed head revision.
    pub head_sha: String,
    /// Git tree object ID of the analyzed head revision.
    pub head_tree: String,
    /// SHA-256 digest of the producer's canonical check output bytes,
    /// prefixed with `sha256:`.
    pub check_sha256: String,
    /// SHA-256 digest of the canonical PR diff bytes, prefixed with `sha256:`.
    pub canonical_diff_sha256: String,
    /// The ripr analysis mode the producer ran, such as `draft` or `ready`.
    pub mode: String,
    /// Whether the producer reported a complete analysis. It is `false` when
    /// the producer supplied no completion status.
    pub analysis_complete: bool,
    /// Number of findings the producer emitted before the bounded projection
    /// was applied.
    pub total_finding_count: u64,
    /// Number of findings carried in the bounded projection.
    pub projected_finding_count: u64,
    /// The projection limit the producer applied, recorded as
    /// [`REVIEW_INPUT_PROJECTION_LIMIT`].
    pub projection_limit: u64,
    /// Whether the bounded projection dropped findings relative to
    /// `total_finding_count`.
    pub projection_truncated: bool,
    /// Name of the selection policy that ordered the projection, recorded as
    /// [`REVIEW_INPUT_SELECTION_POLICY`].
    pub projection_selection_policy: String,
    /// Version of the selection policy, recorded as
    /// [`REVIEW_INPUT_SELECTION_POLICY_VERSION`].
    pub projection_selection_policy_version: String,
    /// Number of findings the producer reviewed in this projection. It equals
    /// `projected_finding_count`.
    pub reviewed_count: u64,
    /// SHA-256 digest of the serialized projection bytes, prefixed with
    /// `sha256:`.
    pub projection_sha256: String,
    /// The bounded, ordered finding projection admitted for rendering.
    pub findings: Vec<ReviewFindingProjectionV1>,
    /// The producer's analysis outcome document, when the producer supplied
    /// one.
    ///
    /// The field is optional and carries `#[serde(default)]`, so a packet
    /// that omits it deserializes to `None`.
    #[serde(default)]
    pub analysis_outcome: Option<Value>,
}

/// One bounded finding in the review projection.
///
/// The projection carries only what a reviewer needs to locate and judge a
/// finding. Finding bodies, source text, AST, and seam state stay in the
/// producer's own evidence.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReviewFindingProjectionV1 {
    /// Producer-assigned stable identity of the finding. It anchors the
    /// finding across runs and must be unique within one index.
    pub stable_id: String,
    /// Root-relative path of the finding's probe, canonicalized against the
    /// analyzed root and written with forward slashes.
    pub file: String,
    /// Line of the finding's probe in `file`. Projections derived by this
    /// module always carry a line; `None` remains representable for packets
    /// read from elsewhere.
    pub line: Option<u64>,
    /// Severity the producer assigned to the finding.
    pub severity: String,
    /// Exposure class the producer assigned to the finding, such as
    /// `exposed` or `weakly_exposed`.
    pub finding_class: String,
    /// Reviewer-facing summary of the finding. It is the producer's
    /// `suggested_next_action`, falling back to `recommended_next_step` and
    /// then to a fixed default.
    pub summary: String,
    /// SHA-256 digest of the finding's `evidence` JSON, prefixed with
    /// `sha256:`. The evidence body itself stays with the producer.
    pub evidence_digest: String,
    /// The first related test the producer attached to the finding, when it
    /// supplied one.
    pub related_test: Option<ReviewRelatedTestProjectionV1>,
}

/// One related test carried alongside a projected finding.
///
/// Only the first related test of a finding is projected, and only as a
/// locator. The test's oracle and oracle strength stay in the producer's
/// evidence.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReviewRelatedTestProjectionV1 {
    /// Name of the related test.
    pub name: String,
    /// Path of the related test file as the producer spelled it. It is not
    /// canonicalized against the analyzed root.
    pub file: String,
    /// Line of the related test in its file.
    pub line: u64,
}

/// Bounded producer-owned authority for selecting the renderer projection.
/// This intentionally contains no finding bodies, source, AST, or seam state.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CanonicalFindingIndexV1 {
    /// Schema version of this index. Producers stamp
    /// [`REVIEW_INDEX_SCHEMA_VERSION`].
    pub schema_version: String,
    /// Number of findings the index carries. It must equal the length of
    /// `entries`.
    pub total_finding_count: u64,
    /// SHA-256 digest of the serialized `entries` bytes, prefixed with
    /// `sha256:`.
    pub index_sha256: String,
    /// The index entries, one per finding. The consumer re-orders them by the
    /// selection policy before projecting them.
    pub entries: Vec<ReviewFindingProjectionV1>,
}

fn canonical_relative_file(
    file: &str,
    root: &Path,
    canonical_files: &mut HashMap<String, String>,
) -> Result<String, String> {
    if let Some(relative_file) = canonical_files.get(file) {
        return Ok(relative_file.clone());
    }
    let file_path = Path::new(file);
    let absolute_file = if file_path.is_absolute() {
        file_path.to_path_buf()
    } else {
        root.join(file_path)
    };
    let relative_file = absolute_file
        .canonicalize()
        .map_err(|error| format!("canonicalize producer finding file: {error}"))?
        .strip_prefix(root)
        .map_err(|error| format!("producer finding file escapes root: {error}"))?
        .display()
        .to_string()
        .replace('\\', "/");
    canonical_files.insert(file.to_string(), relative_file.clone());
    Ok(relative_file)
}

fn finding_evidence_digest(finding: &Value) -> Result<String, String> {
    let evidence = finding.get("evidence").cloned().unwrap_or(Value::Null);
    let bytes = serde_json::to_vec(&evidence)
        .map_err(|error| format!("serialize finding evidence digest: {error}"))?;
    Ok(format!("sha256:{:x}", Sha256::digest(bytes)))
}

/// Derive the only projection that may be admitted for review-comments.
/// The admitted projection is truncated to [`REVIEW_INPUT_PROJECTION_LIMIT`].
/// Missing or malformed producer fields are errors; they are never silently
/// filtered out of the bounded packet.
pub fn canonical_projection(
    findings: &[Value],
    root: &Path,
) -> Result<Vec<ReviewFindingProjectionV1>, String> {
    let mut projected = canonical_projection_all(findings, root)?;
    projected.truncate(REVIEW_INPUT_PROJECTION_LIMIT as usize);
    Ok(projected)
}

/// Derive the complete canonical projection for the given producer findings.
/// Unlike [`canonical_projection`], this does not apply the bounded projection
/// limit; every supplied finding is projected.
/// Missing or malformed producer fields are errors; they are never silently
/// filtered out of the projection. The returned findings are ordered by the
/// selection policy.
pub fn canonical_projection_all(
    findings: &[Value],
    root: &Path,
) -> Result<Vec<ReviewFindingProjectionV1>, String> {
    let root = root
        .canonicalize()
        .map_err(|error| format!("canonicalize review input root: {error}"))?;
    let mut canonical_files = HashMap::new();
    let mut projected = findings
        .iter()
        .map(|finding| {
            let probe = finding
                .get("probe")
                .and_then(Value::as_object)
                .ok_or_else(|| "producer finding probe must be an object; re-run `ripr check --format json` to regenerate the producer output".to_string())?;
            let file = probe
                .get("file")
                .and_then(Value::as_str)
                .ok_or_else(|| "producer finding probe.file must be a string; re-run `ripr check --format json` to regenerate the producer output".to_string())?;
            let line = probe
                .get("line")
                .and_then(Value::as_u64)
                .ok_or_else(|| "producer finding probe.line must be an integer; re-run `ripr check --format json` to regenerate the producer output".to_string())?;
            let stable_id = finding
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| "producer finding id must be a string; re-run `ripr check --format json` to regenerate the producer output".to_string())?;
            let severity = finding
                .get("severity")
                .and_then(Value::as_str)
                .ok_or_else(|| "producer finding severity must be a string; re-run `ripr check --format json` to regenerate the producer output".to_string())?;
            let finding_class = finding
                .get("classification")
                .and_then(Value::as_str)
                .ok_or_else(|| "producer finding classification must be a string; re-run `ripr check --format json` to regenerate the producer output".to_string())?;
            let related_test = match finding.get("related_tests") {
                None | Some(Value::Null) => None,
                Some(Value::Array(tests)) => tests.first().map(|test| {
                    Ok::<ReviewRelatedTestProjectionV1, String>(ReviewRelatedTestProjectionV1 {
                        name: test
                            .get("name")
                            .and_then(Value::as_str)
                            .ok_or_else(|| "related test name must be a string; re-run `ripr check --format json` to regenerate the producer output".to_string())?
                            .to_string(),
                        file: test
                            .get("file")
                            .and_then(Value::as_str)
                            .ok_or_else(|| "related test file must be a string; re-run `ripr check --format json` to regenerate the producer output".to_string())?
                            .to_string(),
                        line: test
                            .get("line")
                            .and_then(Value::as_u64)
                            .ok_or_else(|| "related test line must be an integer; re-run `ripr check --format json` to regenerate the producer output".to_string())?,
                    })
                }),
                Some(_) => {
                    return Err("producer finding related_tests must be an array; re-run `ripr check --format json` to regenerate the producer output".to_string());
                }
            }
            .transpose()?;
            let relative_file = canonical_relative_file(file, &root, &mut canonical_files)?;
            let evidence_digest = finding_evidence_digest(finding)?;
            Ok(ReviewFindingProjectionV1 {
                stable_id: stable_id.to_string(),
                file: relative_file,
                line: Some(line),
                severity: severity.to_string(),
                finding_class: finding_class.to_string(),
                summary: projection_summary(finding).to_string(),
                evidence_digest,
                related_test,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    projected.sort_by_key(projection_order);
    Ok(projected)
}

/// Derive the admitted projection from a canonical finding index.
/// The index is validated before it is projected. Its schema version must be
/// [`REVIEW_INDEX_SCHEMA_VERSION`], its entry count must stay within
/// [`REVIEW_INDEX_MAX_ENTRIES`] and must agree with `total_finding_count`,
/// its serialized entries must stay within [`REVIEW_INDEX_MAX_BYTES`], its
/// digest must match those serialized entries, and its stable IDs must be
/// unique. The validated entries are then ordered by the selection policy and
/// truncated to [`REVIEW_INPUT_PROJECTION_LIMIT`].
pub fn canonical_projection_from_index(
    index: &CanonicalFindingIndexV1,
) -> Result<Vec<ReviewFindingProjectionV1>, String> {
    if index.schema_version != REVIEW_INDEX_SCHEMA_VERSION {
        return Err("canonical finding index schema is unsupported; regenerate the PR evidence packet with `ripr pr-evidence`".to_string());
    }
    if index.entries.len() > REVIEW_INDEX_MAX_ENTRIES {
        return Err("canonical finding index exceeds entry limit; regenerate the PR evidence packet with `ripr pr-evidence`".to_string());
    }
    if index.entries.len() as u64 != index.total_finding_count {
        return Err("canonical finding index count is contradictory".to_string());
    }
    let encoded = serde_json::to_vec(&index.entries)
        .map_err(|error| format!("serialize canonical finding index: {error}"))?;
    if encoded.len() > REVIEW_INDEX_MAX_BYTES {
        return Err("canonical finding index exceeds byte limit; regenerate the PR evidence packet with `ripr pr-evidence`".to_string());
    }
    let expected = format!("sha256:{:x}", Sha256::digest(&encoded));
    if index.index_sha256 != expected {
        return Err("canonical finding index digest does not match entries; regenerate the PR evidence packet with `ripr pr-evidence`".to_string());
    }
    let mut entries = index.entries.clone();
    let mut ids = std::collections::HashSet::new();
    if entries
        .iter()
        .any(|entry| !ids.insert(entry.stable_id.clone()))
    {
        return Err("canonical finding index contains duplicate stable IDs".to_string());
    }
    entries.sort_by_key(projection_order);
    let limit = REVIEW_INPUT_PROJECTION_LIMIT as usize;
    entries.truncate(limit);
    Ok(entries)
}

/// Choose the reviewer-facing summary of a producer finding.
/// The producer's `suggested_next_action` is used when it is a non-blank
/// string. Otherwise the producer's `recommended_next_step` is used. A fixed
/// default summary is returned when neither is available.
pub fn projection_summary(finding: &Value) -> &str {
    finding
        .get("suggested_next_action")
        .and_then(Value::as_str)
        .filter(|summary| !summary.trim().is_empty())
        .or_else(|| {
            finding
                .get("recommended_next_step")
                .and_then(Value::as_str)
                .filter(|summary| !summary.trim().is_empty())
        })
        .unwrap_or("Inspect the producer-owned review finding.")
}

fn projection_order(value: &ReviewFindingProjectionV1) -> (u8, u8, String, String, u64) {
    let severity = match value.severity.as_str() {
        "critical" => 0,
        "error" => 1,
        "warning" => 2,
        "note" => 3,
        _ => 4,
    };
    let actionability = match value.finding_class.as_str() {
        "exposed" => 0,
        "weakly_exposed" | "weakly_gripped" => 1,
        _ => 2,
    };
    (
        severity,
        actionability,
        value.stable_id.clone(),
        value.file.clone(),
        value.line.unwrap_or(u64::MAX),
    )
}

#[cfg(test)]
mod tests;
