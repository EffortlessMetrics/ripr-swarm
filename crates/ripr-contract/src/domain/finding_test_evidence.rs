//! Producer-backed `TestEvidenceSummary` projection for diff findings.
//!
//! This is a bounded convergence seam for #1658/#3160. It gives the
//! diff path a portable summary while preserving the authority boundary that
//! a `Finding` does not carry repo-seam `TestTargetEvidence`.

use super::Finding;
use crate::domain::{
    AnalysisScope, RelatedTestEvidenceFacts, TestEvidenceEntry, TestEvidenceSummary,
    TestEvidenceSummaryAnchor,
};

impl Finding {
    /// Project this finding's related-test and discriminator facts into the
    /// shared portable test-evidence summary.
    ///
    /// The canonical gap ID is preferred when available. Related-test paths
    /// are normalized for transport, and no test target is invented from a
    /// name/path/line tuple: `has_test_target` remains false until a producer
    /// with target authority supplies that identity.
    pub fn test_evidence_summary(&self) -> TestEvidenceSummary {
        let seam_id = self
            .canonical_gap
            .as_ref()
            .map(|gap| gap.id.clone())
            .unwrap_or_else(|| self.id.clone());
        let entries = self
            .related_tests
            .iter()
            .map(related_test_entry)
            .collect::<Vec<TestEvidenceEntry>>();
        let missing = self
            .activation
            .missing_discriminators
            .iter()
            .map(|fact| fact.value.clone())
            .collect::<Vec<_>>();
        let anchor = finding_anchor(self);

        TestEvidenceSummary::from_producer_parts(seam_id, anchor, entries, &missing)
    }
}

impl Finding {
    /// Related tests in the order a bounded projection keeps them: the
    /// headline test first, then the producer's order.
    pub fn related_tests_headline_first(
        &self,
    ) -> impl Iterator<Item = &crate::domain::RelatedTest> {
        let headline = self.headline_related_test();
        headline.into_iter().chain(
            self.related_tests
                .iter()
                .filter(move |row| !headline.is_some_and(|chosen| std::ptr::eq(chosen, *row))),
        )
    }

    /// The evidence lines without the per-test lines of related tests that
    /// `retained` leaves out, and how many lines were dropped.
    ///
    /// A preview producer writes several lines per candidate test, each ending
    /// in ` (<test name>)`; with `drop_located_lines` the lines ending in
    /// ` (<test name>) at <file>:<line>` count too. A line is dropped only when
    /// that name belongs to an omitted row and no retained row shares it; every
    /// other line, and the order, is kept as produced. Display bounding only:
    /// no class, readiness or credit reads this projection.
    pub fn evidence_for_related_tests(
        &self,
        retained: &[&crate::domain::RelatedTest],
        drop_located_lines: bool,
    ) -> (Vec<String>, usize) {
        let dropped: std::collections::BTreeSet<&str> = self
            .related_tests
            .iter()
            .filter(|row| !retained.iter().any(|kept| std::ptr::eq(*kept, *row)))
            .map(|row| row.name.as_str())
            .filter(|name| !retained.iter().any(|kept| kept.name == *name))
            .collect();
        if dropped.is_empty() {
            return (self.evidence.clone(), 0);
        }
        let per_omitted_test = |line: &str| {
            let line = match line.rsplit_once(" at ") {
                Some((head, _)) if drop_located_lines && head.ends_with(')') => head,
                _ => line,
            };
            line.strip_suffix(')')
                .and_then(|body| body.rsplit_once(" ("))
                .is_some_and(|(_, name)| dropped.contains(name))
        };
        let kept: Vec<String> = self
            .evidence
            .iter()
            .filter(|line| !per_omitted_test(line))
            .cloned()
            .collect();
        let omitted = self.evidence.len() - kept.len();
        (kept, omitted)
    }
}

#[cfg(test)]
mod tests;

fn related_test_entry(test: &crate::domain::RelatedTest) -> TestEvidenceEntry {
    let relation_reason = test
        .relation_reason
        .as_ref()
        .map_or("unknown", |reason| reason.as_str());
    let relation_confidence = test
        .relation_confidence
        .as_ref()
        .map_or("opaque", |confidence| confidence.as_str());
    RelatedTestEvidenceFacts {
        test_name: test.name.clone(),
        file: test.file.to_string_lossy().into_owned(),
        line: test.line,
        oracle_kind: test.oracle_kind.as_str().to_string(),
        oracle_strength: test.oracle_strength.as_str().to_string(),
        relation_reason: relation_reason.to_string(),
        relation_confidence: relation_confidence.to_string(),
        assertion_shape: assertion_shape_for(test),
        exact_assertion_text: exact_assertion_text_for(test),
        test_target_identity: None,
        has_test_target: false,
    }
    .into_entry()
}

fn assertion_shape_for(test: &crate::domain::RelatedTest) -> String {
    if test.oracle_strength == crate::domain::OracleStrength::None {
        "no oracle in test body".to_string()
    } else {
        format!("producer_oracle:{}", test.oracle_kind.as_str())
    }
}

fn exact_assertion_text_for(test: &crate::domain::RelatedTest) -> Option<String> {
    if !carries_verbatim_assertion_text(&test.oracle_kind) {
        return None;
    }
    let text = test.oracle.as_deref()?;
    let trimmed = text.trim();
    if trimmed.is_empty() || is_synthetic_oracle_template(trimmed) {
        return None;
    }
    Some(trimmed.to_string())
}

/// Analyzer-built oracle summaries that must not masquerade as source excerpts.
fn is_synthetic_oracle_template(text: &str) -> bool {
    text.ends_with("{ return Err(..) }")
}

/// Producer oracle kinds that may carry a source-excerpt assertion string.
///
/// Synthetic shapes such as guarded `Result` matches are built by the analyzer
/// and must not populate `exact_assertion_text`.
fn carries_verbatim_assertion_text(kind: &crate::domain::OracleKind) -> bool {
    matches!(
        kind,
        crate::domain::OracleKind::ExactValue
            | crate::domain::OracleKind::ExactErrorVariant
            | crate::domain::OracleKind::WholeObjectEquality
            | crate::domain::OracleKind::Snapshot
            | crate::domain::OracleKind::RelationalCheck
    )
}

fn finding_anchor(finding: &Finding) -> TestEvidenceSummaryAnchor {
    let (behavior_family, owner) = if let Some(gap) = &finding.canonical_gap {
        (gap.behavior_kind.clone(), gap.owner.clone())
    } else {
        let owner = finding
            .probe
            .owner
            .as_ref()
            .map(|symbol| symbol.0.clone())
            // An absent owner stays empty and is named in `limitations`; the
            // probe expression is not an owner symbol.
            .unwrap_or_default();
        (finding.probe.family.as_str().to_string(), owner)
    };
    let expected_sink = finding
        .probe
        .expected_sinks
        .first()
        .cloned()
        .unwrap_or_default();
    let limitations = collect_finding_limitations(finding, owner.is_empty());

    TestEvidenceSummaryAnchor {
        behavior_family,
        expected_sink,
        owner,
        limitations,
        input_subject_set: match finding.analysis_scope {
            AnalysisScope::Diff => "diff_only_subject_set".to_string(),
            // Repo-mode findings do not carry discovery completeness; do not
            // infer `workspace_complete` from the analysis mode alone.
            AnalysisScope::Repo => String::new(),
        },
    }
}

fn collect_finding_limitations(finding: &Finding, unresolved_owner: bool) -> Vec<String> {
    let mut limitations: Vec<String> = finding
        .stop_reasons
        .iter()
        .map(|reason| reason.as_str().to_string())
        .collect();
    if let Some(kind) = finding.static_limit_kind {
        limitations.push(kind.as_str().to_string());
    }
    if unresolved_owner {
        limitations.push("unresolved_owner".to_string());
    }
    limitations.sort();
    limitations.dedup();
    limitations
}
