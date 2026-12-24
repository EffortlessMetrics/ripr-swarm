//! Portable test-evidence summary projected from the analyzer's internal
//! evidence types. Designed for consumption by cargo-allow's
//! requirement-relevance checks (#1658/#1679), the LSP's
//! `FixInstructionSummary` (#1752), and the shared witness migration (#3160).
//!
//! This is a RIPR-internal projection — the portable V1 JSON schema
//! (`TestGripSummaryV1`) waits on cargo-allow #2191 to freeze the
//! cross-tool contract. See #1783.

mod adapter;

pub use adapter::{RelatedTestEvidenceFacts, TestEvidenceSummaryAnchor};

use super::test_evidence_identity::{
    canonicalize_missing_discriminators, encode_missing_discriminators,
};

/// A per-related-test evidence summary entry.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TestEvidenceEntry {
    /// The test function name.
    pub test_name: String,
    /// The test file path (forward-slash normalized).
    pub file: String,
    /// The test source line.
    pub line: usize,
    /// The oracle kind (exact_value, broad_error, etc.).
    pub oracle_kind: String,
    /// The oracle strength (strong, weak, etc.).
    pub oracle_strength: String,
    /// The relation reason (direct_owner_call, weak_token_substring, etc.).
    pub relation_reason: String,
    /// Confidence in the producer relation (`high`, `medium`, `low`, `opaque`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub relation_confidence: String,
    /// Producer-owned normalized assertion/oracle shape label.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub assertion_shape: String,
    /// Exact assertion source text only when the producer retained it verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exact_assertion_text: Option<String>,
    /// Portable test-target identity when target authority exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_target_identity: Option<String>,
    /// True when a producer-owned test target identity exists.
    pub has_test_target: bool,
}

/// A summary of test-grip evidence for one behavior item, projected from the
/// analyzer's internal types. This is derived, not authoritative — the source
/// `Finding` or `TestGripEvidence` remains the source of truth.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TestEvidenceSummary {
    /// The canonical gap/seam identifier when available.
    pub seam_id: String,
    /// Changed-behavior family (`predicate_boundary`, `error_variant`, …).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub behavior_family: String,
    /// Expected observable sink for the seam.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub expected_sink: String,
    /// Owner symbol the seam names.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub owner: String,
    /// The related-test evidence entries, strongest first.
    pub related_tests: Vec<TestEvidenceEntry>,
    /// Canonical missing-discriminator identities retained on this seam.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_discriminators: Vec<String>,
    /// Count of distinct missing discriminators.
    pub missing_discriminator_count: usize,
    /// Named static limitations retained by the producer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limitations: Vec<String>,
    /// Producer-recorded analyzer input subject-set identity when available.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub input_subject_set: String,
    /// The strongest oracle strength among related tests, or "none".
    pub strongest_oracle: String,
    /// A semantic fingerprint that changes when assertion strength or the
    /// missing-discriminator set changes, but is stable under formatting,
    /// root spelling, test naming, duplicate profiles, and input ordering.
    pub fingerprint: String,
}

impl TestEvidenceSummary {
    /// Build the shared summary from producer-owned entries and discriminator
    /// identities.
    ///
    /// Adapters converging on this summary use this constructor so ordering,
    /// strongest-oracle selection, missing-fact normalization, and fingerprint
    /// semantics cannot drift between analysis paths.
    pub fn from_parts(
        seam_id: impl Into<String>,
        mut entries: Vec<TestEvidenceEntry>,
        missing_discriminators: &[String],
    ) -> Self {
        sort_entries(&mut entries);
        let missing = canonicalize_missing_discriminators(missing_discriminators);

        let base = Self::compute_fingerprint(&entries);
        let fingerprint = match missing.as_slice() {
            [] => base,
            [value] => format!("{base}|missing:{value}"),
            _ => format!(
                "{base}|missing-set:{}",
                encode_missing_discriminators(&missing)
            ),
        };

        let strongest_oracle = Self::strongest_oracle_from(&entries);
        Self {
            seam_id: seam_id.into(),
            behavior_family: String::new(),
            expected_sink: String::new(),
            owner: String::new(),
            missing_discriminators: missing.clone(),
            missing_discriminator_count: missing.len(),
            limitations: Vec::new(),
            input_subject_set: String::new(),
            strongest_oracle,
            fingerprint,
            related_tests: entries,
        }
    }

    /// Compute the related-test semantic fingerprint. The fingerprint captures
    /// the sorted set of `(oracle_kind, oracle_strength, relation_reason)`
    /// tuples. It changes when a test's assertion narrows or broadens, but is
    /// stable when test names, file paths, roots, duplicate rows, or ordering
    /// change.
    pub fn compute_fingerprint(entries: &[TestEvidenceEntry]) -> String {
        let mut profile: Vec<(String, String, String)> = entries
            .iter()
            .map(|entry| {
                (
                    entry.oracle_kind.clone(),
                    entry.oracle_strength.clone(),
                    entry.relation_reason.clone(),
                )
            })
            .collect();
        profile.sort();
        profile.dedup();
        let joined = profile
            .iter()
            .map(|(kind, strength, reason)| format!("{kind}:{strength}:{reason}"))
            .collect::<Vec<_>>()
            .join(";");
        format!("fp:{joined}")
    }

    /// Derive the strongest oracle strength from a list of entries.
    pub fn strongest_oracle_from(entries: &[TestEvidenceEntry]) -> String {
        if entries.is_empty() {
            return "none".to_string();
        }

        entries
            .iter()
            .map(|entry| oracle_strength_rank(&entry.oracle_strength))
            .max()
            .map(oracle_strength_for_rank)
            .unwrap_or("none")
            .to_string()
    }
}

fn sort_entries(entries: &mut [TestEvidenceEntry]) {
    entries.sort_by(|left, right| {
        oracle_strength_rank(&right.oracle_strength)
            .cmp(&oracle_strength_rank(&left.oracle_strength))
            .then_with(|| left.relation_reason.cmp(&right.relation_reason))
            .then_with(|| left.file.cmp(&right.file))
            .then_with(|| left.test_name.cmp(&right.test_name))
            .then_with(|| left.line.cmp(&right.line))
    });
}

fn oracle_strength_rank(strength: &str) -> u8 {
    match strength {
        "strong" => 6,
        "medium" => 5,
        "weak" => 4,
        "smoke" => 3,
        "unknown" => 2,
        "none" => 1,
        _ => 0,
    }
}

fn oracle_strength_for_rank(rank: u8) -> &'static str {
    match rank {
        6 => "strong",
        5 => "medium",
        4 => "weak",
        3 => "smoke",
        2 => "unknown",
        1 => "none",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests;
