//! Which kind of change is more often a real gap (#21212).
//!
//! `Start here` uses this only between possible gaps that tie on every key
//! before file path and line number. Those ties are common, and the line that
//! stands first in the first file used to win them.
//!
//! The rule is measured on merged pull requests of open source projects, by
//! breaking changed lines and running the projects' own tests. RIPR-SPEC-0122
//! records the counts, and the orders that were tried and dropped.

use crate::domain::{ExposureClass, Finding, ProbeFamily};

/// Whether `finding` is a possible gap at a changed field value. A finding
/// that names no possible gap does not qualify: only gaps were measured.
pub(super) fn is_changed_field_gap(finding: &Finding) -> bool {
    finding.probe.family == ProbeFamily::FieldConstruction
        && matches!(
            finding.class,
            ExposureClass::WeaklyExposed
                | ExposureClass::ReachableUnrevealed
                | ExposureClass::NoStaticPath
        )
}

#[cfg(test)]
mod tests;
