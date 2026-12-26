use crate::app::causal_projection::{
    CanonicalDeltaLoad, CausalDeltaSubject, DEFAULT_CANONICAL_DELTA, DELTA_ALTERNATIVES,
    DELTA_PRODUCER, canonical_delta_subject_mismatch,
};
use crate::domain::DeltaAttribution;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// The gate's narrow authority view over the producer-owned canonical delta.
///
/// This deliberately does not infer attribution from a candidate's path, line,
/// class, or prose. An artifact with incomplete coverage is useful context but
/// cannot authorize a causal gate count.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CausalDeltaAuthority {
    by_gap_id: BTreeMap<String, DeltaAttribution>,
    complete: bool,
    ambiguous_items: usize,
    unknown_items: usize,
}

impl CausalDeltaAuthority {
    /// Load the artifact only when it describes `subject` (#18061). A stale
    /// artifact is `NotApplicable`: attribution then falls back to what it is
    /// with no artifact, so a leftover file can never relax a blocker.
    pub(super) fn load(
        root: &Path,
        subject: Option<&CausalDeltaSubject>,
    ) -> Result<CanonicalDeltaLoad<Self>, String> {
        let path = super::input::contained_input_path(root, Path::new(DEFAULT_CANONICAL_DELTA))
            .map_err(|reason| {
                format!(
                    "read canonical delta failed: it {reason}. Check the link, then rerun. {DELTA_ALTERNATIVES}"
                )
            })?;
        let text = match crate::bounded_input::read_repository_artifact(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(CanonicalDeltaLoad::Absent);
            }
            Err(error) => {
                return Err(format!(
                    "read canonical delta failed: {error}. Check that the file is readable. {DELTA_ALTERNATIVES}"
                ));
            }
        };
        let value: Value = serde_json::from_str(&text).map_err(|error| {
            format!(
                "parse canonical delta failed: {error}. Run {DELTA_PRODUCER}. {DELTA_ALTERNATIVES}"
            )
        })?;
        let schema_version = value
            .get("schema_version")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("canonical delta missing schema_version. Run {DELTA_PRODUCER}. {DELTA_ALTERNATIVES}"))?;
        if schema_version != "0.1" {
            return Err(format!(
                "unsupported canonical delta schema_version `{schema_version}`. Run {DELTA_PRODUCER}. {DELTA_ALTERNATIVES}"
            ));
        }
        let coverage = value.get("coverage").ok_or_else(|| {
            format!("canonical delta missing coverage. Run {DELTA_PRODUCER}. {DELTA_ALTERNATIVES}")
        })?;
        let mut ambiguous_items = coverage
            .get("ambiguous_items")
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("canonical delta coverage missing ambiguous_items. Run {DELTA_PRODUCER}. {DELTA_ALTERNATIVES}"))?
            as usize;
        let mut unknown_items = coverage
            .get("unknown_items")
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("canonical delta coverage missing unknown_items. Run {DELTA_PRODUCER}. {DELTA_ALTERNATIVES}"))?
            as usize;
        let producer_claimed_complete = coverage
            .get("complete")
            .and_then(Value::as_bool)
            .unwrap_or(ambiguous_items == 0 && unknown_items == 0);
        let mut by_gap_id = BTreeMap::new();
        for delta in value
            .get("deltas")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("canonical delta missing deltas array. Run {DELTA_PRODUCER}. {DELTA_ALTERNATIVES}"))?
        {
            let Some(gap_id) = delta
                .get("canonical_gap_id")
                .and_then(Value::as_str)
                .filter(|gap_id| !gap_id.trim().is_empty())
            else {
                unknown_items += 1;
                continue;
            };
            let (attribution, recognized) = parse_attribution(
                delta
                    .get("delta_attribution")
                    .and_then(Value::as_str)
                    .unwrap_or("comparison_unknown"),
            );
            if !recognized {
                unknown_items += 1;
            }
            if let Some(previous) = by_gap_id.insert(gap_id.to_string(), attribution)
                && previous != attribution
            {
                ambiguous_items += 1;
                by_gap_id.insert(gap_id.to_string(), DeltaAttribution::ComparisonUnknown);
            }
        }
        let complete = producer_claimed_complete && ambiguous_items == 0 && unknown_items == 0;
        // A well-formed artifact applies only to the run it describes
        // (#18061). Payload validation runs first so a malformed file stays a
        // load error rather than passing as a stale one.
        if let Some(reason) = canonical_delta_subject_mismatch(&value, subject) {
            return Ok(CanonicalDeltaLoad::NotApplicable(reason));
        }
        Ok(CanonicalDeltaLoad::Loaded(Self {
            by_gap_id,
            complete,
            ambiguous_items,
            unknown_items,
        }))
    }

    pub(super) fn attribution_for(&self, canonical_gap_id: Option<&str>) -> DeltaAttribution {
        if !self.complete {
            return DeltaAttribution::ComparisonUnknown;
        }
        canonical_gap_id
            .and_then(|gap_id| self.by_gap_id.get(gap_id).copied())
            .unwrap_or(DeltaAttribution::ComparisonUnknown)
    }

    pub(super) fn allows_blocking(attribution: DeltaAttribution) -> bool {
        matches!(
            attribution,
            DeltaAttribution::IntroducedByChange
                | DeltaAttribution::WeakenedByChange
                | DeltaAttribution::ReintroducedByChange
        )
    }

    pub(super) fn is_complete(&self) -> bool {
        self.complete
    }

    pub(super) fn disclosure(&self) -> String {
        if self.complete {
            "canonical delta comparison is complete".to_string()
        } else {
            format!(
                "canonical delta comparison is incomplete; {} ambiguous and {} unknown items remain",
                self.ambiguous_items, self.unknown_items
            )
        }
    }
}

fn parse_attribution(value: &str) -> (DeltaAttribution, bool) {
    match value {
        "introduced_by_change" => (DeltaAttribution::IntroducedByChange, true),
        "weakened_by_change" => (DeltaAttribution::WeakenedByChange, true),
        "reintroduced_by_change" => (DeltaAttribution::ReintroducedByChange, true),
        "resolved_by_change" => (DeltaAttribution::ResolvedByChange, true),
        "changed_surface_existing" => (DeltaAttribution::ChangedSurfaceExisting, true),
        "adjacent_preexisting" => (DeltaAttribution::AdjacentPreexisting, true),
        "baseline_existing" => (DeltaAttribution::BaselineExisting, true),
        "comparison_unknown" => (DeltaAttribution::ComparisonUnknown, true),
        _ => (DeltaAttribution::ComparisonUnknown, false),
    }
}

#[cfg(test)]
mod tests;
