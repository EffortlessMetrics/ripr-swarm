//! Which kind of change is more often a real gap (#21212).
//!
//! `Start here` uses this only between possible gaps that tie on every key
//! before file path and line number. Those ties are common, and the line that
//! stands first in the first file used to win them.
//!
//! The rule is measured on merged pull requests of open source projects, by
//! breaking changed lines and running the projects' own tests. A changed field
//! value is a real gap more often than the other kinds. A removed call or
//! another changed effect is one less often, because later code usually fails
//! without it. RIPR-SPEC-0122 records the counts.

use crate::domain::{ExposureClass, Finding, ProbeFamily};

/// Lowest first. A finding that names no possible gap keeps the middle rank,
/// because only possible gaps were measured.
pub(super) fn change_kind_rank(finding: &Finding) -> u8 {
    if !matches!(
        finding.class,
        ExposureClass::WeaklyExposed
            | ExposureClass::ReachableUnrevealed
            | ExposureClass::NoStaticPath
    ) {
        return 1;
    }
    match finding.probe.family {
        ProbeFamily::FieldConstruction => 0,
        ProbeFamily::CallDeletion | ProbeFamily::SideEffect => 2,
        ProbeFamily::Predicate
        | ProbeFamily::ReturnValue
        | ProbeFamily::ErrorPath
        | ProbeFamily::MatchArm
        | ProbeFamily::StaticUnknown => 1,
    }
}

#[cfg(test)]
mod tests;
