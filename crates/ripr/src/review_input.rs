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
mod tests {
    use super::*;

    #[test]
    fn review_root_spelling_preserves_platform_identity() -> Result<(), String> {
        for (input, windows, expected) in [
            (r"\\?\C:\path\to\repo", true, "C:/path/to/repo"),
            (r"C:\path\to\repo", true, "C:/path/to/repo"),
            (r"\\?\UNC\server\share\repo", true, "//server/share/repo"),
            (r"\\server\share\repo", true, "//server/share/repo"),
            (r"/tmp/a\b", false, r"/tmp/a\b"),
            ("/tmp/a/b", false, "/tmp/a/b"),
        ] {
            let actual = review_root_spelling(input, windows);
            if actual != expected {
                return Err(format!(
                    "root spelling {input:?}: expected {expected:?}, got {actual:?}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn canonical_root_identity_preserves_existing_root_equivalence() -> Result<(), String> {
        let root = std::env::current_dir().map_err(|error| error.to_string())?;
        let canonical = root.canonicalize().map_err(|error| error.to_string())?;
        let expected = canonical_root_identity(&root);
        for alias in [&canonical, &root.join(".")] {
            if canonical_root_identity(alias) != expected {
                return Err(format!(
                    "existing alias {} changed root identity",
                    alias.display()
                ));
            }
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn canonical_root_identity_keeps_distinct_posix_backslash_roots() -> Result<(), String> {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let parent =
            std::env::temp_dir().join(format!("review-root-{}-{unique}", std::process::id()));
        let literal = parent.join(r"a\b");
        let nested = parent.join("a").join("b");
        let result = (|| {
            std::fs::create_dir_all(&literal).map_err(|error| error.to_string())?;
            std::fs::create_dir_all(&nested).map_err(|error| error.to_string())?;
            if canonical_root_identity(&literal) == canonical_root_identity(&nested) {
                return Err("distinct POSIX roots collapsed into one review identity".to_string());
            }
            Ok(())
        })();
        let cleanup = std::fs::remove_dir_all(&parent).map_err(|error| error.to_string());
        result.and(cleanup)
    }

    fn finding() -> Value {
        serde_json::json!({
            "id": "finding-1",
            "probe": {"file": "Cargo.toml", "line": 1},
            "severity": "warning",
            "classification": "exposed",
            "suggested_next_action": "Inspect the finding.",
            "related_tests": []
        })
    }

    #[test]
    fn canonical_projection_rejects_unprojectable_findings() -> Result<(), String> {
        let root = std::env::current_dir().map_err(|error| error.to_string())?;
        for (name, mutation) in [
            ("probe", serde_json::json!(null)),
            ("id", serde_json::json!(null)),
            ("severity", serde_json::json!(null)),
            ("classification", serde_json::json!(null)),
            ("related_tests", serde_json::json!("not-an-array")),
        ] {
            let mut value = finding();
            value[name] = mutation;
            if canonical_projection(&[value], &root).is_ok() {
                return Err(format!("{name} mutation was accepted"));
            }
        }
        Ok(())
    }

    #[test]
    fn canonical_index_rejects_duplicate_ids_and_projects_deterministically() -> Result<(), String>
    {
        let root = std::env::current_dir().map_err(|error| error.to_string())?;
        let entries = canonical_projection_all(&[finding()], &root)?;
        let encoded = serde_json::to_vec(&entries).map_err(|error| error.to_string())?;
        let index = CanonicalFindingIndexV1 {
            schema_version: REVIEW_INDEX_SCHEMA_VERSION.to_string(),
            total_finding_count: 1,
            index_sha256: format!("sha256:{:x}", Sha256::digest(&encoded)),
            entries: entries.clone(),
        };
        if canonical_projection_from_index(&index)? != entries {
            return Err("canonical index projection changed its ordering".to_string());
        }
        let mut duplicate = index;
        duplicate.total_finding_count = 2;
        duplicate.entries.push(entries[0].clone());
        let encoded = serde_json::to_vec(&duplicate.entries).map_err(|error| error.to_string())?;
        duplicate.index_sha256 = format!("sha256:{:x}", Sha256::digest(&encoded));
        if canonical_projection_from_index(&duplicate).is_ok() {
            return Err("duplicate canonical finding ID was accepted".to_string());
        }
        Ok(())
    }

    #[test]
    fn canonical_index_rejects_bad_schema_count_digest_and_size() -> Result<(), String> {
        let root = std::env::current_dir().map_err(|error| error.to_string())?;
        let entries = canonical_projection_all(&[finding()], &root)?;
        let encoded = serde_json::to_vec(&entries).map_err(|error| error.to_string())?;
        let valid = CanonicalFindingIndexV1 {
            schema_version: REVIEW_INDEX_SCHEMA_VERSION.to_string(),
            total_finding_count: 1,
            index_sha256: format!("sha256:{:x}", Sha256::digest(&encoded)),
            entries: entries.clone(),
        };
        let mut bad_schema = valid.clone();
        bad_schema.schema_version = "unknown".to_string();
        if canonical_projection_from_index(&bad_schema).is_ok() {
            return Err("unsupported index schema was accepted".to_string());
        }
        let mut bad_count = valid.clone();
        bad_count.total_finding_count = 2;
        if canonical_projection_from_index(&bad_count).is_ok() {
            return Err("contradictory index count was accepted".to_string());
        }
        let mut bad_digest = valid.clone();
        bad_digest.index_sha256 = "sha256:wrong".to_string();
        if canonical_projection_from_index(&bad_digest).is_ok() {
            return Err("wrong index digest was accepted".to_string());
        }
        let too_many = vec![entries[0].clone(); REVIEW_INDEX_MAX_ENTRIES + 1];
        let too_many_index = CanonicalFindingIndexV1 {
            schema_version: REVIEW_INDEX_SCHEMA_VERSION.to_string(),
            total_finding_count: too_many.len() as u64,
            index_sha256: String::new(),
            entries: too_many,
        };
        if canonical_projection_from_index(&too_many_index).is_ok() {
            return Err("oversized index entry count was accepted".to_string());
        }
        let oversized = ReviewFindingProjectionV1 {
            summary: "x".repeat(REVIEW_INDEX_MAX_BYTES),
            ..entries[0].clone()
        };
        let oversized_bytes = serde_json::to_vec(std::slice::from_ref(&oversized))
            .map_err(|error| error.to_string())?;
        let oversized_index = CanonicalFindingIndexV1 {
            schema_version: REVIEW_INDEX_SCHEMA_VERSION.to_string(),
            total_finding_count: 1,
            index_sha256: format!("sha256:{:x}", Sha256::digest(&oversized_bytes)),
            entries: vec![oversized],
        };
        if canonical_projection_from_index(&oversized_index).is_ok() {
            return Err("oversized index was accepted".to_string());
        }
        Ok(())
    }

    #[test]
    fn canonical_projection_rejects_malformed_related_tests_and_paths() -> Result<(), String> {
        let root = std::env::current_dir().map_err(|error| error.to_string())?;
        let mut related = finding();
        related["related_tests"] = serde_json::json!([{"name": "test", "file": "Cargo.toml"}]);
        if canonical_projection(&[related], &root).is_ok() {
            return Err("related test missing line was accepted".to_string());
        }
        let mut escaping = finding();
        escaping["probe"]["file"] = serde_json::json!("../outside");
        if canonical_projection(&[escaping], &root).is_ok() {
            return Err("path escaping the root was accepted".to_string());
        }
        Ok(())
    }

    #[test]
    fn projection_preserves_related_tests_and_summary_fallbacks() -> Result<(), String> {
        let root = std::env::current_dir().map_err(|error| error.to_string())?;
        let mut related = finding();
        related["suggested_next_action"] = Value::Null;
        related["recommended_next_step"] = serde_json::json!("Use the recommended step.");
        related["related_tests"] = serde_json::json!([{
            "name": "covers_finding",
            "file": "Cargo.toml",
            "line": 7
        }]);
        let projected = canonical_projection(&[related], &root)?;
        let first = projected
            .first()
            .ok_or_else(|| "expected one projected finding".to_string())?;
        if first.summary != "Use the recommended step." {
            return Err("recommended summary fallback was not preserved".to_string());
        }
        let test = first
            .related_test
            .as_ref()
            .ok_or_else(|| "related test projection was dropped".to_string())?;
        if test.name != "covers_finding" || test.file != "Cargo.toml" || test.line != 7 {
            return Err("related test projection changed".to_string());
        }

        let mut blank = finding();
        blank["suggested_next_action"] = serde_json::json!("  ");
        blank["recommended_next_step"] = serde_json::json!("\n");
        let blank_projection = canonical_projection(&[blank], &root)?;
        let blank_first = blank_projection
            .first()
            .ok_or_else(|| "expected blank-summary projection".to_string())?;
        if blank_first.summary != "Inspect the producer-owned review finding." {
            return Err("blank summary fallback was not used".to_string());
        }
        Ok(())
    }

    #[test]
    fn projection_order_covers_priority_buckets_and_cached_paths() -> Result<(), String> {
        let root = std::env::current_dir().map_err(|error| error.to_string())?;
        let severities = ["critical", "error", "warning", "note", "unknown"];
        let classes = ["exposed", "weakly_exposed", "weakly_gripped", "other"];
        let findings = severities
            .iter()
            .enumerate()
            .map(|(index, severity)| {
                let mut value = finding();
                value["id"] = serde_json::json!(format!("finding-{index}"));
                value["severity"] = serde_json::json!(severity);
                value["classification"] = serde_json::json!(classes[index % classes.len()]);
                value["probe"]["line"] = serde_json::json!(index + 1);
                value
            })
            .collect::<Vec<_>>();
        let projected = canonical_projection_all(&findings, &root)?;
        let first = projected
            .first()
            .ok_or_else(|| "expected priority projections".to_string())?;
        if projected.len() != findings.len() || first.severity != "critical" {
            return Err("priority ordering was not applied".to_string());
        }
        Ok(())
    }

    #[test]
    fn canonical_projection_rejects_each_malformed_finding_field() -> Result<(), String> {
        let root = std::env::current_dir().map_err(|error| error.to_string())?;
        let base = finding();
        let cases = [
            ("probe", serde_json::json!(null)),
            ("probe", serde_json::json!({"file": "Cargo.toml"})),
            (
                "probe",
                serde_json::json!({"file": "Cargo.toml", "line": "one"}),
            ),
            ("id", serde_json::json!(7)),
            ("severity", serde_json::json!(7)),
            ("classification", serde_json::json!(7)),
            ("related_tests", serde_json::json!("not-an-array")),
        ];
        for (field, value) in cases {
            let mut mutation = base.clone();
            mutation[field] = value;
            if canonical_projection_all(&[mutation], &root).is_ok() {
                return Err(format!("malformed {field} was accepted"));
            }
        }

        let mut malformed_related = base.clone();
        malformed_related["related_tests"] = serde_json::json!([{"name": "test"}]);
        if canonical_projection_all(&[malformed_related], &root).is_ok() {
            return Err("malformed related test was accepted".to_string());
        }

        let mut escaping = base;
        escaping["probe"]["file"] = serde_json::json!("../outside");
        if canonical_projection_all(&[escaping], &root).is_ok() {
            return Err("finding outside the repository was accepted".to_string());
        }
        Ok(())
    }
}
