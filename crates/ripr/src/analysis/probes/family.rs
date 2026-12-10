use super::super::facts::ProbeShapeKind;
use crate::domain::{DeltaKind, ProbeFamily};

pub fn family_for_probe_shape(kind: ProbeShapeKind) -> ProbeFamily {
    // Total: the closed kind vocabulary (#5415 step 1) cannot hold an
    // unknown string. Unknown wire strings fail at the decode boundary and
    // the cache entry takes the corrupt-entry quarantine path.
    match kind {
        ProbeShapeKind::Predicate => ProbeFamily::Predicate,
        ProbeShapeKind::ReturnValue => ProbeFamily::ReturnValue,
        ProbeShapeKind::ErrorPath => ProbeFamily::ErrorPath,
        ProbeShapeKind::CallDeletion => ProbeFamily::CallDeletion,
        ProbeShapeKind::FieldConstruction => ProbeFamily::FieldConstruction,
        ProbeShapeKind::SideEffect => ProbeFamily::SideEffect,
        ProbeShapeKind::MatchArm => ProbeFamily::MatchArm,
        ProbeShapeKind::UnsafeBoundary => ProbeFamily::StaticUnknown,
    }
}

pub fn delta_for_family(family: &ProbeFamily) -> DeltaKind {
    match family {
        ProbeFamily::Predicate | ProbeFamily::MatchArm => DeltaKind::Control,
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion => DeltaKind::Effect,
        ProbeFamily::ReturnValue | ProbeFamily::ErrorPath | ProbeFamily::FieldConstruction => {
            DeltaKind::Value
        }
        ProbeFamily::StaticUnknown => DeltaKind::Unknown,
    }
}

#[cfg(test)]
mod tests;
