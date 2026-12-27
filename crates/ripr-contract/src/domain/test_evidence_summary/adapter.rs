//! Shared projection from producer-owned related-test facts into
//! [`TestEvidenceEntry`] without re-parsing source (#1893 / #1658).

use super::{TestEvidenceEntry, TestEvidenceSummary};
use crate::domain::normalize_transport_path;

/// Producer-owned per-related-test facts both analysis paths can supply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelatedTestEvidenceFacts {
    /// Test function name from the producer index.
    pub test_name: String,
    /// Test file path before transport normalization.
    pub file: String,
    /// Test definition line.
    pub line: usize,
    /// Oracle kind wire word.
    pub oracle_kind: String,
    /// Oracle strength wire word.
    pub oracle_strength: String,
    /// Relation reason wire word.
    pub relation_reason: String,
    /// Relation confidence wire word.
    pub relation_confidence: String,
    /// Normalized assertion / oracle shape from the producer (not renderer text).
    pub assertion_shape: String,
    /// Exact assertion source text only when the producer retained it verbatim.
    pub exact_assertion_text: Option<String>,
    /// Portable test-target identity when a producer owns target authority.
    pub test_target_identity: Option<String>,
    /// Whether producer-owned target authority exists.
    pub has_test_target: bool,
}

impl RelatedTestEvidenceFacts {
    /// Project these facts into the shared portable entry.
    pub fn into_entry(self) -> TestEvidenceEntry {
        TestEvidenceEntry {
            test_name: self.test_name,
            file: normalize_transport_path(&self.file),
            line: self.line,
            oracle_kind: self.oracle_kind,
            oracle_strength: self.oracle_strength,
            relation_reason: self.relation_reason,
            relation_confidence: self.relation_confidence,
            assertion_shape: self.assertion_shape,
            exact_assertion_text: self.exact_assertion_text,
            test_target_identity: self.test_target_identity,
            has_test_target: self.has_test_target,
        }
    }
}

/// Seam-level producer context carried beside related-test rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TestEvidenceSummaryAnchor {
    /// Seam kind / behavior family wire word.
    pub behavior_family: String,
    /// Expected observable sink wire word.
    pub expected_sink: String,
    /// Owner symbol for the changed behavior.
    pub owner: String,
    /// Named static limitations retained by the producer.
    pub limitations: Vec<String>,
    /// Analyzer input completeness/currentness when the producer records it.
    pub input_subject_set: String,
}

impl TestEvidenceSummary {
    /// Build a summary from producer-owned seam anchor, entries, and discriminators.
    pub fn from_producer_parts(
        seam_id: impl Into<String>,
        anchor: TestEvidenceSummaryAnchor,
        entries: Vec<TestEvidenceEntry>,
        missing_discriminators: &[String],
    ) -> Self {
        let mut summary = Self::from_parts(seam_id, entries, missing_discriminators);
        summary.behavior_family = anchor.behavior_family;
        summary.expected_sink = anchor.expected_sink;
        summary.owner = anchor.owner;
        summary.limitations = anchor.limitations;
        summary.input_subject_set = anchor.input_subject_set;
        summary
    }
}
