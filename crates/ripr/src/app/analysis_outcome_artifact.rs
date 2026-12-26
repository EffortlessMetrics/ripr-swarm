//! Shared validation for the producer-owned diff analysis artifact.
//!
//! Consumers may project this artifact, but they must not reconstruct its
//! completeness or identity from findings, packets, or exit status.

use crate::analysis_outcome::AnalysisOutcome;
use crate::app::CHECK_OUTPUT_SCHEMA_VERSION;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum AnalysisOutcomeArtifactError {
    Missing(String),
    Invalid(String),
}

impl AnalysisOutcomeArtifactError {
    pub(crate) fn status(&self) -> &'static str {
        match self {
            Self::Missing(_) => "missing",
            Self::Invalid(_) => "invalid",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AnalysisOutcomeUnavailableStatus {
    Missing,
    Invalid,
}

impl AnalysisOutcomeUnavailableStatus {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Invalid => "invalid",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AnalysisOutcomeProjection {
    pub(crate) status: &'static str,
    pub(crate) outcome: Value,
    pub(crate) error: Option<String>,
}

pub(crate) fn analysis_outcome_projection(
    analysis_outcome: Option<&AnalysisOutcome>,
    required: bool,
) -> AnalysisOutcomeProjection {
    let Some(analysis_outcome) = analysis_outcome else {
        return if required {
            AnalysisOutcomeProjection {
                status: "missing",
                outcome: Value::Null,
                error: Some(
                    "diff-scoped agent packet requires the producer AnalysisOutcome artifact"
                        .to_string(),
                ),
            }
        } else {
            AnalysisOutcomeProjection {
                status: "not_applicable",
                outcome: Value::Null,
                error: None,
            }
        };
    };

    let outcome_value = match serde_json::to_value(analysis_outcome) {
        Ok(value) => value,
        Err(error) => {
            return AnalysisOutcomeProjection {
                status: "invalid",
                outcome: Value::Null,
                error: Some(format!(
                    "serialize producer AnalysisOutcome failed: {error}"
                )),
            };
        }
    };
    let digest = match analysis_outcome.semantic_digest() {
        Ok(digest) => digest,
        Err(error) => {
            return AnalysisOutcomeProjection {
                status: "invalid",
                outcome: Value::Null,
                error: Some(format!(
                    "compute producer AnalysisOutcome digest failed: {error}"
                )),
            };
        }
    };

    AnalysisOutcomeProjection {
        status: if analysis_outcome.kind.is_complete() {
            "complete"
        } else {
            "incomplete"
        },
        outcome: serde_json::json!({
            "analysis_complete": analysis_outcome.kind.is_complete(),
            "outcome": outcome_value,
            "semantic_digest": digest,
        }),
        error: None,
    }
}

pub(crate) fn unavailable_analysis_outcome_projection(
    status: AnalysisOutcomeUnavailableStatus,
    reason: &str,
) -> AnalysisOutcomeProjection {
    AnalysisOutcomeProjection {
        status: status.as_str(),
        outcome: Value::Null,
        error: Some(reason.to_string()),
    }
}

impl std::fmt::Display for AnalysisOutcomeArtifactError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(reason) | Self::Invalid(reason) => formatter.write_str(reason),
        }
    }
}

pub(crate) fn read_analysis_outcome_artifact_at(
    root: &Path,
    root_display: &str,
    path: &Path,
) -> Result<AnalysisOutcome, AnalysisOutcomeArtifactError> {
    let text = crate::bounded_input::read_regular_artifact_text(path).map_err(|error| {
        let message = format!(
            "Analysis outcome artifact {} is unavailable: {error}.",
            path.display()
        );
        if error.kind() == std::io::ErrorKind::NotFound {
            AnalysisOutcomeArtifactError::Missing(message)
        } else {
            AnalysisOutcomeArtifactError::Invalid(message)
        }
    })?;
    let value = serde_json::from_str::<Value>(&text).map_err(|error| {
        AnalysisOutcomeArtifactError::Invalid(format!(
            "Analysis outcome artifact {} is malformed JSON: {error}.",
            path.display()
        ))
    })?;
    validate_analysis_outcome_artifact(root, root_display, &value)
}

pub(crate) fn analysis_outcome_artifact_path_for_verify(
    verify_path: &Path,
) -> Result<std::path::PathBuf, String> {
    verify_path
        .parent()
        .map(|parent| parent.join("analysis-outcome.json"))
        .ok_or_else(|| "agent verify path has no parent directory; pass the verify JSON as a file path inside a directory".to_string())
}

pub(crate) fn validate_analysis_outcome_artifact(
    root: &Path,
    root_display: &str,
    value: &Value,
) -> Result<AnalysisOutcome, AnalysisOutcomeArtifactError> {
    if value.get("tool").and_then(Value::as_str) != Some("ripr") {
        return Err(invalid(
            "Analysis outcome artifact has an unknown producer tool.",
        ));
    }
    if value.get("schema_version").and_then(Value::as_str) != Some(CHECK_OUTPUT_SCHEMA_VERSION) {
        return Err(invalid(format!(
            "Analysis outcome artifact has unsupported schema_version; expected {}.",
            CHECK_OUTPUT_SCHEMA_VERSION
        )));
    }
    if !recorded_root_matches(
        root,
        root_display,
        value.get("root").and_then(Value::as_str),
    ) {
        return Err(invalid(
            "Analysis outcome artifact root does not match the review root.",
        ));
    }
    let Some(envelope) = value.get("analysis_outcome") else {
        return Err(invalid(
            "Analysis outcome artifact is missing the analysis_outcome envelope.",
        ));
    };
    let Some(declared_complete) = envelope.get("analysis_complete").and_then(Value::as_bool) else {
        return Err(invalid(
            "Analysis outcome artifact is missing boolean analysis_complete.",
        ));
    };
    // #9010: the production command builder redirects `ripr check --format
    // json` into this artifact, so a findings-bounded check document can
    // arrive here. It holds only a prefix of the findings and is not a
    // complete analysis outcome, whatever `analysis_complete` says.
    // Both disclosure shapes refuse: the `document_complete` flag (present
    // non-`true` included) and the legacy `run_limitations[]` bound.
    if crate::output::gate::discloses_limited_findings_bound(value)
        || crate::output::gate::discloses_bounded_analysis_document(value)
    {
        return Err(invalid(
            "Analysis outcome artifact is a findings-bounded check document (document_complete is not true or run_limitations names limited_findings_bound); re-run with RIPR_CHECK_FINDINGS_BYTES=0 for the full set.",
        ));
    }
    let Some(outcome) = envelope.get("outcome") else {
        return Err(invalid(
            "Analysis outcome artifact is missing the typed outcome.",
        ));
    };
    let outcome = serde_json::from_value::<AnalysisOutcome>(outcome.clone()).map_err(|error| {
        invalid(format!(
            "Analysis outcome artifact has an invalid typed outcome: {error}."
        ))
    })?;
    if declared_complete != outcome.kind.is_complete() {
        return Err(invalid(
            "Analysis outcome artifact completeness disagrees with its typed outcome.",
        ));
    }
    let declared_base = value.get("base").and_then(Value::as_str);
    if declared_base.is_some_and(|base| base.starts_with('-')) {
        return Err(invalid(
            "Analysis outcome artifact base must not begin with '-'.",
        ));
    }
    if outcome.identity.base_revision.as_deref() != declared_base {
        return Err(invalid(
            "Analysis outcome artifact base does not match its typed identity.",
        ));
    }
    if outcome.kind.is_complete()
        && !matches!(
            outcome.kind,
            crate::analysis_outcome::AnalysisOutcomeKind::NoScope
        )
    {
        // RIPR-SPEC-0116 amendment: a check run on a dirty tree reads the
        // working tree by default and records `head.source: "working_tree"`;
        // re-derive the same diff source it analyzed, or a valid working-tree
        // artifact would be compared with the committed diff.
        let working_tree = value
            .pointer("/head/source")
            .and_then(Value::as_str)
            .is_some_and(|source| source == "working_tree");
        let loaded = if working_tree {
            crate::analysis::load_worktree_diff(root, declared_base, None)
        } else {
            crate::analysis::load_diff(root, declared_base, None, None)
        };
        let diff = loaded.map_err(|error| {
            invalid(format!(
                "Current analysis input could not be established: {error}."
            ))
        })?;
        let digest = Sha256::digest(diff.as_bytes());
        let expected_input_identity = format!("sha256:{}", digest_hex(digest.as_ref()));
        if outcome.identity.input_identity.as_deref() != Some(expected_input_identity.as_str()) {
            return Err(invalid(
                "Analysis outcome artifact input identity does not match the current diff.",
            ));
        }
    }
    Ok(outcome)
}

/// #15239: the artifact records the producer's spelling of the root and the
/// reviewer passes its own, so `--root .` and `--root "$PWD"` name the same
/// directory with different strings. The producer writes `root` through the
/// stable path encoder (`output::path::display_path`, `%` as `%25`), so the
/// recorded text is decoded once with its own decoder before any comparison;
/// the raw encoded text is never matched, since a literal `100%25x`
/// directory and an encoded `100%x` root share one spelling. After decoding,
/// accept the reviewer's own spelling, or a spelling that canonicalizes to
/// the same existing directory (a relative spelling resolves against the
/// process working directory, as the CLI resolves `--root`). A missing root,
/// or one that canonicalizes elsewhere, still fails closed.
fn recorded_root_matches(root: &Path, root_display: &str, recorded: Option<&str>) -> bool {
    recorded.is_some_and(|recorded| {
        let decoded = crate::analysis::decode_stable_path_text(recorded);
        decoded == Path::new(root_display)
            || crate::output::gap_source_subject::same_root(root, &decoded)
    })
}

fn invalid(reason: impl Into<String>) -> AnalysisOutcomeArtifactError {
    AnalysisOutcomeArtifactError::Invalid(reason.into())
}

fn digest_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

#[cfg(test)]
mod tests;
