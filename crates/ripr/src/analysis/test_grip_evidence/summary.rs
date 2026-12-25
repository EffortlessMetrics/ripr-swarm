//! Portable `TestEvidenceSummary` projection for repo-seam grip evidence (#1658).
//!
//! Reuses analyzer-owned `TestGripEvidence` facts without inventing targets,
//! oracle strength, or missing-discriminator identities.

use super::{RelatedTestGrip, TestGripEvidence};
use crate::analysis::seams::RepoSeam;
use crate::analysis::witness::SubjectSet;
use crate::domain::{
    RelatedTestEvidenceFacts, StageEvidence, TestEvidenceEntry, TestEvidenceSummary,
    TestEvidenceSummaryAnchor,
};

impl TestGripEvidence {
    /// Project this seam's related-test and discriminator facts into the shared
    /// portable summary used by cargo-allow relevance checks and witness parity.
    /// `subject_set` is the input scope the caller declared; the evidence does
    /// not carry it, so it is never inferred here.
    pub(crate) fn test_evidence_summary(
        &self,
        seam: &RepoSeam,
        subject_set: SubjectSet,
    ) -> TestEvidenceSummary {
        let entries = self
            .related_tests
            .iter()
            .map(|test| related_test_entry(test.as_ref()))
            .collect::<Vec<TestEvidenceEntry>>();
        let missing = self
            .missing_discriminators
            .iter()
            .map(|fact| fact.value.clone())
            .collect::<Vec<_>>();
        let anchor = TestEvidenceSummaryAnchor {
            behavior_family: seam.kind().as_str().to_string(),
            expected_sink: seam.expected_sink().as_str().to_string(),
            owner: seam.owner().to_string(),
            limitations: collect_limitations(self),
            input_subject_set: subject_set.as_str().to_string(),
        };

        TestEvidenceSummary::from_producer_parts(seam.id().as_str(), anchor, entries, &missing)
    }
}

fn related_test_entry(test: &RelatedTestGrip) -> TestEvidenceEntry {
    RelatedTestEvidenceFacts {
        test_name: test.test_name.clone(),
        file: test.file.to_string_lossy().into_owned(),
        line: test.line,
        oracle_kind: test.oracle_kind.as_str().to_string(),
        oracle_strength: test.oracle_strength.as_str().to_string(),
        relation_reason: test.relation_reason.as_str().to_string(),
        relation_confidence: test.relation_confidence.as_str().to_string(),
        assertion_shape: test.evidence_summary.clone(),
        exact_assertion_text: None,
        test_target_identity: test
            .test_target
            .as_ref()
            .map(|target| target.workspace_identity().to_string()),
        has_test_target: test.test_target.is_some(),
    }
    .into_entry()
}

fn collect_limitations(evidence: &TestGripEvidence) -> Vec<String> {
    let mut limitations = Vec::new();
    if let Some(limit) = evidence.unresolved_reach_limit {
        limitations.push(limit.as_str().to_string());
    }
    for stage in [
        &evidence.reach,
        &evidence.activate,
        &evidence.propagate,
        &evidence.observe,
        &evidence.discriminate,
    ] {
        push_stage_limitation(stage, &mut limitations);
    }
    limitations.sort();
    limitations.dedup();
    limitations
}

fn push_stage_limitation(stage: &StageEvidence, limitations: &mut Vec<String>) {
    if let Some(kind) = stage.static_limit_kind {
        let label = kind.as_str().to_string();
        if !limitations.iter().any(|existing| existing == &label) {
            limitations.push(label);
        }
    }
}

/// Keep the repo-seam summary projection on the production inventory path
/// without changing public seam or cache bytes.
pub(crate) fn retain_test_grip_summary(
    seam: &RepoSeam,
    evidence: &TestGripEvidence,
    subject_set: SubjectSet,
) {
    let summary = evidence.test_evidence_summary(seam, subject_set);
    debug_assert_eq!(
        summary.seam_id,
        evidence.seam_id.as_str(),
        "test evidence summary must stay bound to its producer seam"
    );
}

#[cfg(test)]
mod corpus_tests;
#[cfg(test)]
mod tests;
