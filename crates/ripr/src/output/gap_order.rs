//! Which gap a person should look at first (#21212).
//!
//! `check` (`Start here`, the `Hidden` rows, the findings kept under the JSON
//! byte budget), the editor, `pilot`, `agent brief` and the pull request
//! comments rank one kind of gap first: a line `ripr` finds no test path to,
//! when the finding also names no limit that could explain the missing path.
//! The surfaces can still name different lines in one change. `pilot` ranks a
//! gap with a repair route first, and the comments a card a reader can act on;
//! this order decides inside those groups. `--format agent` keeps its own split
//! into gaps and limits and lists such a line as a limit.
//!
//! The rule is measured. Changed lines of released Rust crates were edited one
//! at a time and the crates' own tests were run. Such a line is a real gap far
//! more often than a weak or unrevealed one, because a test that is already
//! linked to a line usually notices more than the static evidence shows. A
//! missing path that `ripr` can explain (a call chain it cannot follow, an
//! integration path it cannot resolve) carries no such signal and keeps its
//! place. RIPR-SPEC-0122 records the counts.
//!
//! The order only decides which gap leads. It never changes a class, a count
//! or whether a gap is reported.

use crate::analysis::seams::SeamGripClass;
use crate::domain::{ExposureClass, Finding, SourceCurrentness};

/// Whether `finding` is a changed line with no test path and no named reason
/// why `ripr` might have missed one. Preview languages do not qualify: the
/// same measurement showed no reliable gain for Python or JavaScript.
pub(crate) fn is_unexplained_no_path(finding: &Finding) -> bool {
    finding.class == ExposureClass::NoStaticPath
        && finding.static_limit_kind.is_none()
        && finding.source_currentness == SourceCurrentness::CandidateCurrent
        && finding
            .language_status
            .is_none_or(|status| status.as_str() != "preview")
}

/// The same order for the seam classes that name a gap, lowest first. `None`
/// for every class that does not. `pilot` and `agent brief` withhold the seams
/// they read as limited before they rank, so `Ungripped` here is the closest
/// seam form of [`is_unexplained_no_path`]. A limit that only the finding
/// carries is not visible to them.
pub(crate) fn seam_gap_lead_rank(class: SeamGripClass) -> Option<u8> {
    match class {
        SeamGripClass::Ungripped => Some(0),
        SeamGripClass::WeaklyGripped => Some(1),
        SeamGripClass::ReachableUnrevealed => Some(2),
        SeamGripClass::ActivationUnknown
        | SeamGripClass::PropagationUnknown
        | SeamGripClass::ObservationUnknown
        | SeamGripClass::DiscriminationUnknown
        | SeamGripClass::Opaque
        | SeamGripClass::StronglyGripped
        | SeamGripClass::Intentional
        | SeamGripClass::Suppressed => None,
    }
}
