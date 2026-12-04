//! Portable `TestEvidenceSummary` projection for repo-seam grip evidence (#1658).
//!
//! Reuses analyzer-owned `TestGripEvidence` facts without inventing targets,
//! oracle strength, or missing-discriminator identities.

use super::{RelatedTestGrip, TestGripEvidence};
use crate::domain::{TestEvidenceEntry, TestEvidenceSummary, normalize_transport_path};

impl TestGripEvidence {
    /// Project this seam's related-test and discriminator facts into the shared
    /// portable summary used by cargo-allow relevance checks and witness parity.
    pub(crate) fn test_evidence_summary(&self) -> TestEvidenceSummary {
        let entries = self
            .related_tests
            .iter()
            .map(|test| related_test_entry(test.as_ref()))
            .collect::<Vec<_>>();
        let missing = self
            .missing_discriminators
            .iter()
            .map(|fact| fact.value.clone())
            .collect::<Vec<_>>();

        TestEvidenceSummary::from_parts(self.seam_id.as_str(), entries, &missing)
    }
}

fn related_test_entry(test: &RelatedTestGrip) -> TestEvidenceEntry {
    TestEvidenceEntry {
        test_name: test.test_name.clone(),
        file: normalize_transport_path(&test.file.to_string_lossy()),
        line: test.line,
        oracle_kind: test.oracle_kind.as_str().to_string(),
        oracle_strength: test.oracle_strength.as_str().to_string(),
        relation_reason: test.relation_reason.as_str().to_string(),
        has_test_target: test.test_target.is_some(),
    }
}

/// Keep the repo-seam summary projection on the production inventory path
/// without changing public seam or cache bytes.
pub(crate) fn retain_test_grip_summary(evidence: &TestGripEvidence) {
    let summary = evidence.test_evidence_summary();
    debug_assert_eq!(
        summary.seam_id,
        evidence.seam_id.as_str(),
        "test evidence summary must stay bound to its producer seam"
    );
}

#[cfg(test)]
mod tests;
