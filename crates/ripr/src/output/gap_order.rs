//! Which gap a person should look at first (#21212).
//!
//! `check` (`Start here`, the findings kept under the JSON byte budget, the
//! rows kept in a long `Hidden` list) and the editor rank one kind of gap
//! first: a Rust line `ripr` finds no test path to, when the finding also names
//! no limit that could explain the missing path. `pilot`, `agent brief` and the
//! pull request comments keep their own order: they lead with a gap `ripr` can
//! start a repair for, and such a line usually has no start.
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
