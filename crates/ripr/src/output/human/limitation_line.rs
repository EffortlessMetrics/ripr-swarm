//! A `Limitation:` on the default screen: what happened on one line, what to
//! do on the next (#23528).
//!
//! `human-full` keeps the exhaustive line with the stage, the count and the
//! recovery kind. Here a part that only repeats another one is left out. The
//! producer's cause and recovery are never cut, so nothing a reader needs in
//! order to act is lost. Names stay on one row each (#16455, #17514).

use crate::analysis_outcome::{AnalysisLimitation, AnalysisLimitationKind, AnalysisRecoveryKind};
use crate::output::path::prose_path_text;

/// The end of a recovery opening that a counted cause already gives.
const UNINDEXED_TESTS_RESTATED: &str = "; the JSON limitation detail names samples. ";
const ONLY_TEST_CODE_RESTATED: &str =
    ", so ripr had no production behavior to check; it reads these files as test evidence. ";

pub(super) fn plain(limitation: &AnalysisLimitation) -> String {
    let detail = limitation
        .bounded_detail
        .as_deref()
        .map(|detail| super::plain_limitation_detail(detail, limitation.path.as_deref()));
    let counted = limitation
        .affected_items
        .is_some_and(|count| detail.is_some_and(|detail| detail.starts_with(&format!("{count} "))));
    let mut parts: Vec<String> = Vec::new();
    // A project-wide cause that opens with its own count is a whole sentence;
    // the generic label in front of it says the same with less.
    if !(counted && limitation.path.is_none() && cause_covers_label(limitation.kind)) {
        parts.push(limitation.plain_label().to_string());
    }
    if let Some(path) = &limitation.path {
        parts.push(format!("file: {}", prose_path_text(path)));
    }
    if let Some(detail) = detail {
        parts.push(prose_path_text(detail).to_string());
    }
    let mut line = format!("  Limitation: {}", parts.join("; "));
    if let Some(count) = limitation.affected_items.filter(|count| *count > 1)
        && !counted
    {
        line.push_str(&format!(" ({count} affected)"));
    }
    let recovery = limitation.recovery.detail.trim_end_matches('.');
    let restated = match (limitation.recovery.kind, limitation.kind) {
        (AnalysisRecoveryKind::InspectUnindexedTests, _) => Some(UNINDEXED_TESTS_RESTATED),
        (_, AnalysisLimitationKind::EvidenceOnlyChange) => Some(ONLY_TEST_CODE_RESTATED),
        _ => None,
    };
    // One file's cause is only its shape and place, so there the opening stays
    // and just the pointer to the JSON goes: the line above names the sample.
    let step = match restated.and_then(|end| recovery.split_once(end)) {
        Some((_, step)) if counted => step.to_string(),
        Some((opening, step)) if detail.is_some() => format!("{opening}. {step}"),
        _ => recovery.to_string(),
    };
    format!("{line}\n  What to do: {}.\n", prose_path_text(&step))
}

fn cause_covers_label(kind: AnalysisLimitationKind) -> bool {
    matches!(
        kind,
        AnalysisLimitationKind::LanguageScopeUnsupported
            | AnalysisLimitationKind::EvidenceOnlyChange
            | AnalysisLimitationKind::UnevaluatedCondition
            | AnalysisLimitationKind::ProducerFailure
    )
}

#[cfg(test)]
mod tests;
