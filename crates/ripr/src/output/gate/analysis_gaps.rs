//! What a `partial_with_limitations` `analysis_outcome` leaves the gate able
//! to judge (#21568), read from the producer's typed limitation fields.
//!
//! - **Unanalyzed**: a changed file in an enabled language ripr could not
//!   analyze. Every mode but `visible-only` blocks.
//! - **Out of scope**: a changed file left out by design or configuration (no
//!   adapter, language not enabled, generated or vendored skip, proof
//!   harness). Warns only.
//! - **Limited**: the limitation is not about a changed file (an unchanged
//!   file, the dependency graph) or is about test conditions. Warns only.
//! - **Unusable**: anything else, including a combination this reader does
//!   not know. There is no usable denominator, so the gate refuses the input.

use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecoveryKind, AnalysisStage,
};
use serde_json::Value;
use std::collections::BTreeSet;

/// Limitations named per warning.
const NAMED: usize = 3;

#[derive(Debug, Default)]
pub(super) struct AnalysisGaps {
    unanalyzed: Vec<AnalysisLimitation>,
    out_of_scope: Vec<AnalysisLimitation>,
    limited: Vec<AnalysisLimitation>,
    /// Scope notes a complete run also carries (`requested_scope_excluded`).
    excluded: Vec<AnalysisLimitation>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Unanalyzed,
    OutOfScope,
    Limited,
    Unusable,
}

/// `changed` is the guidance document's `diff_paths`; without it every named
/// path counts as changed.
fn class(limitation: &AnalysisLimitation, changed: Option<&BTreeSet<&str>>) -> Class {
    use AnalysisLimitationKind as Kind;
    use AnalysisRecoveryKind as Recovery;
    match (limitation.kind, limitation.recovery.kind) {
        (Kind::LanguageAdapterUnavailable, Recovery::EnableLanguage)
        | (
            Kind::LanguageScopeUnsupported,
            Recovery::VerifySeparately
            | Recovery::DeclareHandwrittenFiles
            | Recovery::RenameGeneratedMarkedSource,
        ) => return Class::OutOfScope,
        (Kind::UnevaluatedCondition, _)
        | (Kind::LanguageScopeUnsupported, Recovery::InspectUnindexedTests) => {
            return Class::Limited;
        }
        _ => {}
    }
    if matches!(
        limitation.kind,
        Kind::LanguageScopeUnsupported | Kind::ProducerFailure
    ) && (limitation.producer_stage == AnalysisStage::AnalysisPipeline
        || limitation
            .path
            .as_deref()
            .zip(changed)
            .is_some_and(|(path, changed)| !changed.contains(path)))
    {
        return Class::Limited;
    }
    match (limitation.kind, limitation.recovery.kind) {
        (Kind::LanguageAdapterUnavailable, Recovery::InspectFailure)
        | (
            Kind::LanguageScopeUnsupported,
            Recovery::EditSource
            | Recovery::Retry
            | Recovery::InspectFailure
            | Recovery::DeclarePreviewExcludedPatterns,
        )
        | (Kind::ProducerFailure, Recovery::InspectFailure)
        | (Kind::ChangedFileAbsentFromWorktree, Recovery::Retry) => Class::Unanalyzed,
        _ => Class::Unusable,
    }
}

fn diff_paths(value: &Value) -> Option<BTreeSet<&str>> {
    value
        .get("diff_paths")
        .and_then(Value::as_array)
        .map(|paths| paths.iter().filter_map(Value::as_str).collect())
}

fn limitation_values(value: &Value) -> Option<&Vec<Value>> {
    value
        .pointer("/analysis_outcome/outcome/limitations")
        .and_then(Value::as_array)
}

impl AnalysisGaps {
    /// `Ok` with only scope notes for a document that discloses a complete
    /// analysis, or none at all. `Err` when the disclosed analysis is
    /// unusable: not `partial_with_limitations`, a bounded document, or a
    /// limitation that is unreadable, unknown or of the unusable class.
    pub(super) fn read(value: &Value) -> Result<Self, ()> {
        let mut gaps = Self::default();
        if !super::discloses_incomplete_analysis_outcome(value) {
            gaps.excluded = limitation_values(value)
                .into_iter()
                .flatten()
                .filter_map(|limitation| {
                    serde_json::from_value::<AnalysisLimitation>(limitation.clone()).ok()
                })
                .filter(|limitation| limitation.kind.is_requested_scope_note())
                .collect();
            return Ok(gaps);
        }
        if super::discloses_bounded_analysis_document(value)
            || value
                .pointer("/analysis_outcome/outcome/kind")
                .and_then(Value::as_str)
                != Some("partial_with_limitations")
        {
            return Err(());
        }
        let changed = diff_paths(value);
        for limitation in limitation_values(value).ok_or(())? {
            let limitation: AnalysisLimitation =
                serde_json::from_value(limitation.clone()).map_err(|_unknown| ())?;
            if limitation.kind.is_requested_scope_note() {
                gaps.excluded.push(limitation);
                continue;
            }
            if limitation.kind.is_advisory_disclosure() {
                continue;
            }
            match class(&limitation, changed.as_ref()) {
                Class::Unanalyzed => gaps.unanalyzed.push(limitation),
                Class::OutOfScope => gaps.out_of_scope.push(limitation),
                Class::Limited => gaps.limited.push(limitation),
                Class::Unusable => return Err(()),
            }
        }
        // Partial with nothing that says why is not a partial we understand.
        if !gaps.explains_incomplete() {
            return Err(());
        }
        Ok(gaps)
    }

    /// Whether these gaps are why the producer marked its run incomplete.
    pub(super) fn explains_incomplete(&self) -> bool {
        !(self.unanalyzed.is_empty() && self.out_of_scope.is_empty() && self.limited.is_empty())
    }

    pub(super) fn has_unanalyzed(&self) -> bool {
        !self.unanalyzed.is_empty()
    }

    pub(super) fn warnings(&self) -> Vec<String> {
        let mut left_out = self.out_of_scope.clone();
        left_out.extend(self.excluded.iter().cloned());
        [
            (
                "analysis_outcome lists changes ripr could not analyze, so the absence of a \
                 gate candidate there is not evidence that they are tested.",
                &self.unanalyzed,
            ),
            (
                "analysis_outcome lists changes left out by design or configuration; they do \
                 not block by themselves.",
                &left_out,
            ),
            (
                "analysis_outcome lists limits on the evidence from unchanged files or test \
                 conditions; they do not block.",
                &self.limited,
            ),
        ]
        .into_iter()
        .filter(|(_, limitations)| !limitations.is_empty())
        .map(|(lead, limitations)| format!("{lead} {}", named(limitations)))
        .collect()
    }

    /// Take the unanalyzed files out of the scope's analyzed production
    /// files, so a baselined gap in one reads as not evaluated, never
    /// resolved. A limitation with no path cannot say which file, so then no
    /// file counts as analyzed.
    pub(super) fn withdraw_unanalyzed_coverage(&self, scope: &mut Value) {
        let Some(files) = scope
            .get_mut("changed_production_files")
            .and_then(Value::as_array_mut)
        else {
            return;
        };
        if self
            .unanalyzed
            .iter()
            .any(|limitation| limitation.path.is_none())
        {
            files.clear();
        }
        files.retain(|file| {
            !self
                .unanalyzed
                .iter()
                .any(|limitation| limitation.path.as_deref() == file.as_str())
        });
    }
}

/// The document's readable limitations, the unusable ones first.
pub(super) fn unusable_first(value: &Value) -> Vec<AnalysisLimitation> {
    let changed = diff_paths(value);
    let mut limitations = limitation_values(value)
        .into_iter()
        .flatten()
        .filter_map(|limitation| {
            serde_json::from_value::<AnalysisLimitation>(limitation.clone()).ok()
        })
        .collect::<Vec<_>>();
    limitations.sort_by_key(|limitation| {
        limitation.kind.is_advisory_disclosure()
            || class(limitation, changed.as_ref()) != Class::Unusable
    });
    limitations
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
