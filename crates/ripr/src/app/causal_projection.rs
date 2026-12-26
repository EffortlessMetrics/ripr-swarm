//! Shared projection of the producer-owned canonical PR delta artifact.
//!
//! This module only reads the versioned artifact produced by the canonical PR comparison. It never infers causality from a path, line, class, or message.

use crate::domain::{CanonicalDelta, CanonicalEvidenceState, ComparisonCoverage};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::Duration;

pub(crate) const DEFAULT_CANONICAL_DELTA: &str = "target/ripr/pr/canonical-delta.json";
pub(crate) const DELTA_PRODUCER: &str =
    "`ripr pr-evidence --canonical-delta` from the affected workspace";
pub(crate) const DELTA_ALTERNATIVES: &str = "In the ripr source repository, `cargo xtask ripr-pr` also writes its delta. To omit the causal projection, remove `target/ripr/pr/canonical-delta.json`.";
pub(crate) const CANONICAL_DELTA_RECOVERY: &str = "Run `ripr pr-evidence --canonical-delta` from the affected workspace, or remove `target/ripr/pr/canonical-delta.json` to omit the causal projection.";
const SCHEMA_VERSION: &str = "0.1";
/// Bound on each revision probe that names the consuming run's subject, so an
/// editor refresh cannot hang on a wedged repository.
const SUBJECT_REVISION_DEADLINE: Duration = Duration::from_secs(10);

/// The run a canonical delta must describe before any consumer applies it
/// (#18061).
///
/// The artifact is a workspace file that outlives the run that wrote it: a
/// delta from another branch or an older head would otherwise be served as
/// causal authority for the current change, and every gap it does not list
/// would read as `comparison_unknown`. The head commit is always required.
/// A consumer that analyzes a named base also binds the base commit; a
/// consumer with no base of its own (repo inventory, editor, agent packets)
/// binds the head only.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CausalDeltaSubject {
    head_commit: String,
    base_commit: Option<String>,
}

impl CausalDeltaSubject {
    pub(crate) fn new(head_commit: impl Into<String>, base_commit: Option<String>) -> Self {
        Self {
            head_commit: head_commit.into(),
            base_commit,
        }
    }

    /// The checkout's `HEAD` commit, with no base claim. `None` when `root`
    /// is not in a Git checkout or `HEAD` has no commit, and when an
    /// inherited repository selector (`GIT_DIR` and friends) would answer
    /// for another repository than the one whose artifact is read: an
    /// unknown subject leaves the artifact unapplied.
    pub(crate) fn checkout_head(root: &Path) -> Option<Self> {
        if crate::git::inherited_repository_selector().is_some() {
            return None;
        }
        resolve_commit(root, "HEAD").map(|head| Self::new(head, None))
    }

    /// Both revisions resolved the way the review-comments run receipt
    /// resolves them (`<rev>^{commit}`). `None` when either does not resolve,
    /// so no artifact is applied to a run whose identity is unknown.
    pub(crate) fn resolve(root: &Path, base: &str, head: &str) -> Option<Self> {
        let base = resolve_commit(root, base)?;
        let head = resolve_commit(root, head)?;
        Some(Self::new(head, Some(base)))
    }

    fn describe(&self) -> String {
        match &self.base_commit {
            Some(base) => format!("head {} (base {base})", self.head_commit),
            None => format!("head {}", self.head_commit),
        }
    }
}

fn resolve_commit(root: &Path, revision: &str) -> Option<String> {
    let object = format!("{revision}^{{commit}}");
    crate::git::run_git_output_with_deadline(
        root,
        &["rev-parse", "--verify", "--quiet", &object],
        Some(SUBJECT_REVISION_DEADLINE),
    )
    .ok()
    .filter(|output| output.status.success())
    .and_then(|output| String::from_utf8(output.stdout).ok())
    .map(|value| value.trim().to_string())
    .filter(|value| !value.is_empty())
}

/// What reading the workspace canonical delta found for one run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum CanonicalDeltaLoad<T> {
    /// No artifact exists.
    Absent,
    /// An artifact exists but describes another run, or this run's identity
    /// is unknown. It is ignored; the message names both identities.
    NotApplicable(String),
    Loaded(T),
}

impl<T> CanonicalDeltaLoad<T> {
    pub(crate) fn loaded(self) -> Option<T> {
        match self {
            Self::Loaded(value) => Some(value),
            Self::Absent | Self::NotApplicable(_) => None,
        }
    }

    /// The applied artifact and the ignored-artifact notice, if any.
    pub(crate) fn into_parts(self) -> (Option<T>, Option<String>) {
        match self {
            Self::Loaded(value) => (Some(value), None),
            Self::Absent => (None, None),
            Self::NotApplicable(reason) => (None, Some(reason)),
        }
    }
}

/// Why the parsed artifact does not describe `subject`, or `None` when it
/// does. Shared by every loader so the gate authority and the rendered
/// projections cannot disagree about which file applies.
pub(crate) fn canonical_delta_subject_mismatch(
    value: &Value,
    subject: Option<&CausalDeltaSubject>,
) -> Option<String> {
    let recorded_head = recorded_commit(value, "head");
    let recorded_base = recorded_commit(value, "base");
    let recorded = match (recorded_head, recorded_base) {
        (Some(head), Some(base)) => format!("head {head} (base {base})"),
        (Some(head), None) => format!("head {head} (no base commit)"),
        (None, _) => "no head commit".to_string(),
    };
    // Identities lead; surfaces with a separate recovery field show the
    // repair there, and the seam warning puts its recovery first.
    let ignored = format!("canonical delta {DEFAULT_CANONICAL_DELTA} ignored");
    let short_repair = "regenerate it with `ripr pr-evidence --canonical-delta` (add `--base <rev>` if no default base resolves), or delete it";
    let Some(subject) = subject else {
        return Some(format!(
            "{ignored}: it records {recorded}; this run's own base/head commit could not be resolved; {short_repair}"
        ));
    };
    let head_matches = recorded_head == Some(subject.head_commit.as_str());
    let base_matches = match &subject.base_commit {
        Some(base) => recorded_base == Some(base.as_str()),
        None => true,
    };
    if head_matches && base_matches {
        return None;
    }
    // A run with its own base needs a delta for that base: the bare command
    // compares against the default base and would be ignored again.
    let repair = match &subject.base_commit {
        Some(base) => format!(
            "regenerate it with `ripr pr-evidence --canonical-delta --base {base} --head {}`, or delete it",
            subject.head_commit
        ),
        None => short_repair.to_string(),
    };
    Some(format!(
        "{ignored}: it records {recorded}; this run analyzes {}; {repair}",
        subject.describe()
    ))
}

fn recorded_commit<'a>(value: &'a Value, side: &str) -> Option<&'a str> {
    value
        .get(side)
        .and_then(|side| side.get("commit"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|commit| !commit.is_empty())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CausalComparisonCoverage {
    pub(crate) counts: ComparisonCoverage,
    pub(crate) complete: bool,
    pub(crate) low_coverage_disclosed: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CausalDeltaArtifact {
    pub(crate) coverage: CausalComparisonCoverage,
    deltas: BTreeMap<String, CanonicalDelta>,
}

impl CausalDeltaArtifact {
    pub(crate) fn load_optional(
        root: &Path,
        subject: Option<&CausalDeltaSubject>,
    ) -> (Option<Self>, Option<String>) {
        match Self::load(root, subject) {
            Ok(load) => load.into_parts(),
            Err(error) => (
                None,
                Some(format!(
                    "causal comparison artifact omitted from projection: {error}"
                )),
            ),
        }
    }

    pub(crate) fn load(
        root: &Path,
        subject: Option<&CausalDeltaSubject>,
    ) -> Result<CanonicalDeltaLoad<Self>, String> {
        Self::read(root, subject).map_err(|error| format!("{error}. {DELTA_ALTERNATIVES}"))
    }

    // The LSP carries the recovery text in its own typed outcome field.
    pub(crate) fn read(
        root: &Path,
        subject: Option<&CausalDeltaSubject>,
    ) -> Result<CanonicalDeltaLoad<Self>, String> {
        let path = root.join(DEFAULT_CANONICAL_DELTA);
        // A FIFO at the report path would block the open (#20526).
        let text = match crate::bounded_input::refuse_special_cache_file(&path)
            .and_then(|()| fs::read_to_string(&path))
        {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(CanonicalDeltaLoad::Absent);
            }
            Err(error) => {
                return Err(format!(
                    "read canonical delta failed: {error}. Check that the file is readable"
                ));
            }
        };
        let value: Value = serde_json::from_str(&text).map_err(|error| {
            format!("parse canonical delta failed: {error}. Run {DELTA_PRODUCER}")
        })?;
        let schema_version = value
            .get("schema_version")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                format!("canonical delta missing schema_version. Run {DELTA_PRODUCER}")
            })?;
        if schema_version != SCHEMA_VERSION {
            return Err(format!(
                "unsupported canonical delta schema_version `{schema_version}`; this ripr reads `{SCHEMA_VERSION}`. Run {DELTA_PRODUCER}"
            ));
        }
        let coverage_value = value
            .get("coverage")
            .ok_or_else(|| format!("canonical delta missing coverage. Run {DELTA_PRODUCER}"))?;
        let counts = ComparisonCoverage {
            base_items: required_count(coverage_value, "base_items")?,
            head_items: required_count(coverage_value, "head_items")?,
            matched_items: required_count(coverage_value, "matched_items")?,
            ambiguous_items: required_count(coverage_value, "ambiguous_items")?,
            unknown_items: required_count(coverage_value, "unknown_items")?,
        };
        let claimed_complete = coverage_value
            .get("complete")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| counts.is_complete());
        let complete = claimed_complete && counts.is_complete();
        let low_coverage_disclosed = coverage_value
            .get("low_coverage_disclosed")
            .and_then(Value::as_bool)
            .unwrap_or(!complete)
            || !complete;

        let mut deltas = BTreeMap::new();
        for value in value
            .get("deltas")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("canonical delta missing deltas array. Run {DELTA_PRODUCER}"))?
        {
            let delta: CanonicalDelta = serde_json::from_value(value.clone()).map_err(|error| {
                format!("canonical delta contains invalid delta: {error}. Run {DELTA_PRODUCER}")
            })?;
            if delta.canonical_gap_id.trim().is_empty() {
                return Err(format!(
                    "canonical delta contains an empty canonical_gap_id. Run {DELTA_PRODUCER}"
                ));
            }
            if deltas
                .insert(delta.canonical_gap_id.clone(), delta)
                .is_some()
            {
                return Err(format!(
                    "canonical delta contains duplicate canonical_gap_id. Run {DELTA_PRODUCER}"
                ));
            }
        }

        // A well-formed artifact applies only to the run it describes
        // (#18061). Payload validation runs first so a malformed file stays a
        // load error rather than passing as a stale one.
        if let Some(reason) = canonical_delta_subject_mismatch(&value, subject) {
            return Ok(CanonicalDeltaLoad::NotApplicable(reason));
        }
        Ok(CanonicalDeltaLoad::Loaded(Self {
            coverage: CausalComparisonCoverage {
                counts,
                complete,
                low_coverage_disclosed,
            },
            deltas,
        }))
    }

    pub(crate) fn delta_for(&self, canonical_gap_id: Option<&str>) -> Option<&CanonicalDelta> {
        canonical_gap_id.and_then(|id| self.deltas.get(id))
    }

    /// Add the producer-owned typed result without changing its vocabulary or
    /// deriving a replacement from presentation fields.
    pub(crate) fn insert_delta_fields(
        &self,
        object: &mut Map<String, Value>,
        canonical_gap_id: Option<&str>,
    ) {
        let Some(delta) = self.delta_for(canonical_gap_id) else {
            return;
        };
        insert_canonical_delta_fields(object, delta);
    }

    pub(crate) fn insert_comparison_fields(&self, object: &mut Map<String, Value>) {
        object.insert("causal_comparison".to_string(), self.comparison_json());
    }

    pub(crate) fn comparison_json(&self) -> Value {
        json!({
            "available": true,
            "coverage": {
                "base_items": self.coverage.counts.base_items,
                "head_items": self.coverage.counts.head_items,
                "matched_items": self.coverage.counts.matched_items,
                "ambiguous_items": self.coverage.counts.ambiguous_items,
                "unknown_items": self.coverage.counts.unknown_items,
                "complete": self.coverage.complete,
                "low_coverage_disclosed": self.coverage.low_coverage_disclosed,
            },
        })
    }
}

pub(crate) fn insert_canonical_delta_fields(
    object: &mut Map<String, Value>,
    delta: &CanonicalDelta,
) {
    object.insert(
        "delta_attribution".to_string(),
        Value::String(delta.delta_attribution.as_str().to_string()),
    );
    object.insert(
        "base_state".to_string(),
        evidence_state_json(delta.base_state.as_ref()),
    );
    object.insert(
        "head_state".to_string(),
        evidence_state_json(delta.head_state.as_ref()),
    );
    object.insert(
        "attribution_basis".to_string(),
        json!(
            delta
                .attribution_basis
                .iter()
                .map(|basis| basis.as_str())
                .collect::<Vec<_>>()
        ),
    );
    object.insert(
        "comparison_confidence".to_string(),
        Value::String(delta.comparison_confidence.as_str().to_string()),
    );
}

fn required_count(value: &Value, field: &str) -> Result<usize, String> {
    value
        .get(field)
        .and_then(Value::as_u64)
        .map(|value| value as usize)
        .ok_or_else(|| format!("canonical delta coverage missing {field}. Run {DELTA_PRODUCER}"))
}

fn evidence_state_json(state: Option<&CanonicalEvidenceState>) -> Value {
    state
        .map(|state| {
            json!({
                "canonical_owner": state.canonical_owner,
                "behavior_identity": state.behavior_identity,
                "discriminator_identity": state.discriminator_identity,
                "gap_state": state.gap_state.as_str(),
                "oracle_strength": state.oracle_strength.as_str(),
            })
        })
        .unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests;
