use crate::domain::{Finding, Summary};

pub(crate) fn summarize_findings(changed_rust_files: usize, findings: &[Finding]) -> Summary {
    let mut summary = Summary {
        changed_rust_files,
        probes: findings.len(),
        findings: findings.len(),
        ..Summary::default()
    };

    for finding in findings {
        summary.increment_exposure_class(&finding.class);
    }
    summary.conflicting_expressions = conflicting_expression_count(findings.iter());
    summary.proof_harness_only = proof_harness_only_count(findings.iter());

    summary
}

/// Findings (#12921) a proof harness reaches but ripr does not evaluate. Takes
/// an iterator so a caller can exclude suppressed findings.
pub(crate) fn proof_harness_only_count<'a>(findings: impl Iterator<Item = &'a Finding>) -> usize {
    findings
        .filter(|finding| finding.is_proof_harness_only())
        .count()
}

/// Expressions (file, line, text) whose findings carry more than one class
/// (#11554). Takes an iterator so a caller can exclude suppressed findings.
pub(crate) fn conflicting_expression_count<'a>(
    findings: impl Iterator<Item = &'a Finding>,
) -> usize {
    let mut classes_by_expression: std::collections::BTreeMap<
        _,
        Vec<&crate::domain::ExposureClass>,
    > = std::collections::BTreeMap::new();
    for finding in findings {
        let classes = classes_by_expression
            .entry(finding.expression_key())
            .or_default();
        if !classes.contains(&&finding.class) {
            classes.push(&finding.class);
        }
    }
    classes_by_expression
        .values()
        .filter(|classes| classes.len() > 1)
        .count()
}

#[cfg(test)]
mod tests;
