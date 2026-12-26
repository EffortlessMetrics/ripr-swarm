//! What an incomplete `analysis_outcome` leaves the gate able to judge
//! (#21568), read from the producer's typed limitation kinds.
//!
//! - **Out of scope**: a changed file in a language ripr has no adapter for,
//!   or a preview language that is not enabled or not built in. The rest of
//!   the change is judged and this never blocks by itself.
//! - **Unanalyzed**: a changed file in an enabled language ripr could not
//!   analyze. The rest is judged, the result is not a pass, and
//!   `calibrated-gate` blocks, as it does for an unparsed file (#14485).
//! - **Unusable**: anything else, including a combination this reader does
//!   not know. There is no usable denominator, so the gate refuses the input.

use crate::analysis_outcome::{AnalysisLimitation, AnalysisLimitationKind, AnalysisRecoveryKind};
use serde_json::Value;

/// Limitations named per warning.
const NAMED: usize = 3;

#[derive(Debug, Default)]
pub(super) struct AnalysisGaps {
    out_of_scope: Vec<AnalysisLimitation>,
    unanalyzed: Vec<AnalysisLimitation>,
}

#[derive(Clone, Copy)]
enum Class {
    OutOfScope,
    Unanalyzed,
    Unusable,
}

fn class(limitation: &AnalysisLimitation) -> Class {
    use AnalysisLimitationKind as Kind;
    use AnalysisRecoveryKind as Recovery;
    match (limitation.kind, limitation.recovery.kind) {
        (Kind::LanguageAdapterUnavailable, Recovery::EnableLanguage)
        | (Kind::LanguageScopeUnsupported, Recovery::VerifySeparately) => Class::OutOfScope,
        (Kind::LanguageAdapterUnavailable, Recovery::InspectFailure)
        | (
            Kind::LanguageScopeUnsupported,
            Recovery::EditSource
            | Recovery::Retry
            | Recovery::InspectFailure
            | Recovery::InspectUnindexedTests
            | Recovery::DeclareHandwrittenFiles
            | Recovery::DeclarePreviewExcludedPatterns
            | Recovery::RenameGeneratedMarkedSource,
        )
        | (Kind::ProducerFailure, Recovery::InspectFailure)
        | (Kind::ChangedFileAbsentFromWorktree, Recovery::Retry)
        | (Kind::UnevaluatedCondition, _) => Class::Unanalyzed,
        _ => Class::Unusable,
    }
}

impl AnalysisGaps {
    /// `Ok` with nothing recorded for a document that discloses a complete
    /// analysis, or none at all. `Err` when the disclosed analysis is
    /// unusable: not `partial_with_limitations`, a bounded document, or a
    /// limitation that is unreadable, unknown or of the unusable class.
    pub(super) fn read(value: &Value) -> Result<Self, ()> {
        if !super::discloses_incomplete_analysis_outcome(value) {
            return Ok(Self::default());
        }
        if super::discloses_bounded_analysis_document(value)
            || value
                .pointer("/analysis_outcome/outcome/kind")
                .and_then(Value::as_str)
                != Some("partial_with_limitations")
        {
            return Err(());
        }
        let limitations = value
            .pointer("/analysis_outcome/outcome/limitations")
            .and_then(Value::as_array)
            .ok_or(())?;
        let mut gaps = Self::default();
        for limitation in limitations {
            let limitation: AnalysisLimitation =
                serde_json::from_value(limitation.clone()).map_err(|_unknown| ())?;
            if limitation.kind.is_advisory_disclosure() {
                continue;
            }
            match class(&limitation) {
                Class::OutOfScope => gaps.out_of_scope.push(limitation),
                Class::Unanalyzed => gaps.unanalyzed.push(limitation),
                Class::Unusable => return Err(()),
            }
        }
        // Partial with nothing that says why is not a partial we understand.
        if gaps.out_of_scope.is_empty() && gaps.unanalyzed.is_empty() {
            return Err(());
        }
        Ok(gaps)
    }

    /// Whether these gaps are why the producer marked its run incomplete.
    pub(super) fn explains_incomplete(&self) -> bool {
        !self.out_of_scope.is_empty() || !self.unanalyzed.is_empty()
    }

    pub(super) fn has_unanalyzed(&self) -> bool {
        !self.unanalyzed.is_empty()
    }

    pub(super) fn warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        if !self.unanalyzed.is_empty() {
            warnings.push(format!(
                "analysis_outcome lists changes ripr could not analyze, so the absence of a \
                 gate candidate there is not evidence that they are tested. {}",
                named(&self.unanalyzed)
            ));
        }
        if !self.out_of_scope.is_empty() {
            warnings.push(format!(
                "analysis_outcome lists changes ripr does not analyze here; the gate judged \
                 the rest and does not block on these. {}",
                named(&self.out_of_scope)
            ));
        }
        warnings
    }

    /// Take the unanalyzed files out of the scope's analyzed production
    /// files, so a baselined gap in one reads as not evaluated, never
    /// resolved.
    pub(super) fn withdraw_unanalyzed_coverage(&self, scope: &mut Value) {
        let Some(files) = scope
            .get_mut("changed_production_files")
            .and_then(Value::as_array_mut)
        else {
            return;
        };
        files.retain(|file| {
            !self
                .unanalyzed
                .iter()
                .any(|limitation| limitation.path.as_deref() == file.as_str())
        });
    }
}

/// Each limitation's detail and next step, the first [`NAMED`] of them.
pub(super) fn named(limitations: &[AnalysisLimitation]) -> String {
    let mut text = limitations
        .iter()
        .take(NAMED)
        .map(|limitation| {
            let detail = limitation
                .bounded_detail
                .as_deref()
                .unwrap_or(limitation.kind.as_str());
            format!(
                "{}. Next step: {}",
                crate::terminal_text::prose_path_text(detail.trim_end_matches('.')),
                limitation.recovery.detail.trim_end_matches('.')
            )
        })
        .collect::<Vec<_>>()
        .join(". ");
    text.push('.');
    if limitations.len() > NAMED {
        text.push_str(&format!(
            " And {} more; `ripr check` for the same base lists them.",
            limitations.len() - NAMED
        ));
    }
    text
}
