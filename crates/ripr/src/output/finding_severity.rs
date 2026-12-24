//! The severity a finding is shown at, shared by every surface that turns a
//! configured severity into a reader-facing level: the human report, check JSON
//! `findings[].severity`, `ripr context` packets (#17794), GitHub annotations,
//! SARIF results (#17756) and LSP finding diagnostics.
//!
//! A configured `warning` reads as "you have a test gap". These kinds of
//! finding cannot support that claim, so they are shown at `note` instead:
//!
//! - base-side evidence (`base_deleted`, `moved_or_renamed`), which is never a
//!   candidate edit target (#9004);
//! - a reached-class finding (`weakly_exposed`, `reachable_unrevealed`) whose
//!   reach the evidence does not establish: a possible gap, not a confirmed
//!   one (#15336);
//! - an `infection_unknown` finding whose reach is not established. The class
//!   means "reachability exists, but input evidence is opaque"
//!   (`docs/STATIC_EXPOSURE_MODEL.md`), so without reach its premise does not
//!   hold, and its next step already says tests cannot close it (#18971);
//! - a TypeScript `weakly_exposed` finding whose related tests already hold a
//!   strong oracle the analyzer cannot tie to the changed line
//!   (`domain::is_untied_strong_oracle`): on the Stryker corpus these are
//!   missed at about the `exposed` rate, so they are possible gaps (#19531).
//!
//! A configured `off`, `info` or `note` is kept, so nothing is ever shown more
//! severely than configured. Classification and counts are unchanged.

use crate::config::{ConfigSeverity, RiprConfig};
use crate::domain::{CALLEE_ONLY_REACH_PREFIX, ExposureClass, Finding, RiprEvidence, StageState};

/// Whether the reach stage is callee-only evidence: every related test
/// exercises the seam's converted callee and none invokes the changed
/// owner. The summary prefix is the single-source marker shared with the
/// producer (`analysis::classify::reach`).
pub(crate) fn is_callee_only_reach(reach: &crate::domain::StageEvidence) -> bool {
    reach.summary.starts_with(CALLEE_ONLY_REACH_PREFIX)
}

/// True for a class whose name claims a reaching test (`weakly_exposed`,
/// `reachable_unrevealed`) when the reach stage does not establish one:
/// reach is not `yes`, or it is callee-only (#7003, #7330, #15336). The
/// human per-finding hint, the human Summary line and this severity all ask
/// this one question, so they cannot disagree (#15295).
pub(crate) fn reach_claim_is_unsupported(class: &ExposureClass, ripr: &RiprEvidence) -> bool {
    matches!(
        class,
        ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
    ) && (ripr.reach.state != StageState::Yes || is_callee_only_reach(&ripr.reach))
}

/// An `infection_unknown` finding whose reach stage is not `yes`: the class
/// premise (a test reaches the change) is not established (#18971). Kept out
/// of `reach_claim_is_unsupported`, whose other callers (the per-finding hint
/// and the human Summary) word reached classes specifically.
fn infection_unknown_without_reach(class: &ExposureClass, ripr: &RiprEvidence) -> bool {
    matches!(class, ExposureClass::InfectionUnknown) && ripr.reach.state != StageState::Yes
}

/// The configured severity for the finding's file and class, with a
/// configured `warning` lowered to `note` for base-side evidence, an
/// unsupported reach claim, an `infection_unknown` finding without reach and a
/// strong-but-untied TypeScript weak finding.
/// Never raises a severity.
pub(crate) fn effective_finding_severity(finding: &Finding, config: &RiprConfig) -> ConfigSeverity {
    lower_unsupported_warning(
        config
            .severity_for_file(&finding.probe.location.file)
            .for_exposure(&finding.class),
        finding,
    )
}

/// The lowering rule alone, for a surface that already resolved the
/// configured severity for the finding's file and class (the LSP diagnostic
/// receives a per-file `SeverityConfig`, not a `RiprConfig`).
pub(crate) fn lower_unsupported_warning(
    configured: ConfigSeverity,
    finding: &Finding,
) -> ConfigSeverity {
    if configured == ConfigSeverity::Warning
        && (finding.source_currentness.is_base_side()
            || reach_claim_is_unsupported(&finding.class, &finding.ripr)
            || infection_unknown_without_reach(&finding.class, &finding.ripr)
            || crate::domain::is_untied_strong_oracle(finding))
    {
        ConfigSeverity::Note
    } else {
        configured
    }
}
