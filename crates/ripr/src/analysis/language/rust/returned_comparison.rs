//! One edit of a returned comparison gets one answer.
//!
//! `n >= limit` as the returned value yields two findings on one line: the
//! comparison and the value it returns. The comparison is the value, so tests
//! that tell the old comparison from the new one tell the old value from the
//! new one. With a literal on the right both findings say so. With a parameter
//! or a field there the returned value lost its sink and read "cannot tell",
//! which is the finding shown first (RIPR-SPEC-0186).

use crate::analysis::classify::is_bare_returned_comparison;
use crate::domain::{ExposureClass, Finding, ProbeFamily};

/// Gives a returned value the reading of the comparison it consists of, when
/// that comparison is exposed and the value alone stopped at propagation. A
/// weaker comparison hands over nothing: its own finding names the input that
/// is missing.
pub(super) fn read_value_as_its_comparison(findings: &mut [Finding]) {
    for index in 0..findings.len() {
        let value = &findings[index];
        if value.class != ExposureClass::PropagationUnknown
            || value.static_limit_kind.is_some()
            || !consists_of_a_comparison(value)
        {
            continue;
        }
        let mut comparisons = findings
            .iter()
            .filter(|finding| finding.probe.family == ProbeFamily::Predicate)
            .filter(|finding| is_the_same_edit(finding, value));
        // Two comparisons with one text on one line cannot be told apart here.
        let (Some(comparison), None) = (comparisons.next(), comparisons.next()) else {
            continue;
        };
        if comparison.class != ExposureClass::Exposed {
            continue;
        }
        let read = Finding {
            id: value.id.clone(),
            canonical_gap: value.canonical_gap.clone(),
            probe: value.probe.clone(),
            ..comparison.clone()
        };
        findings[index] = read;
    }
}

/// Whether the value was one comparison before the edit and is one after it.
fn consists_of_a_comparison(value: &Finding) -> bool {
    value.probe.family == ProbeFamily::ReturnValue
        && is_bare_returned_comparison(&value.probe.expression)
        && value
            .probe
            .before
            .as_deref()
            .is_some_and(is_bare_returned_comparison)
}

fn is_the_same_edit(comparison: &Finding, value: &Finding) -> bool {
    let (left, right) = (&comparison.probe, &value.probe);
    left.owner.is_some()
        && left.owner == right.owner
        && left.location == right.location
        && left.before.is_some()
        && left.before == right.before
        && left.expression == right.expression
}
