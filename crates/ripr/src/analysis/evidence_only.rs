//! The `evidence_only_change` disclosure (#18038, #18053, #18055): a run whose
//! changed source files in scope are all test code checked no production
//! behavior, and says so instead of reading as "checked and clean".
//!
//! Each language adapter decides which of its own changed files are test code
//! and builds its record here; the pipeline keeps the records only when every
//! analyzed changed source file in the run was vouched for this way
//! ([`retain_only_when_every_language_vouches`]).

use crate::analysis::language::LanguageId;
use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};

/// How one language describes the files it vouches for.
pub(crate) struct EvidenceOnlyWording {
    /// Language name in prose, e.g. `Rust` or `Python`.
    pub(crate) language: &'static str,
    /// Completes "Every changed {language} file in scope ...".
    pub(crate) every_file_is: &'static str,
    /// Completes "N changed {language} file(s) in scope ...".
    pub(crate) files_are: &'static str,
}

/// One aggregate advisory record naming the vouched files. `kinds` is the
/// per-role breakdown, already in display order, e.g. `["test: 2"]`.
pub(crate) fn evidence_only_limitation(
    wording: &EvidenceOnlyWording,
    paths: &[String],
    kinds: &[String],
) -> Result<Option<AnalysisLimitation>, String> {
    if paths.is_empty() {
        return Ok(None);
    }
    let listed = crate::analysis::pipeline::bounded_path_listing(paths);
    Ok(Some(
        AnalysisLimitation::new(
            AnalysisLimitationKind::EvidenceOnlyChange,
            AnalysisStage::ProbeGeneration,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::VerifySeparately,
                format!(
                    "Every changed {} file in scope {}, so ripr had no production behavior \
                     to check; it reads these files as test evidence. To check whether these \
                     tests notice a production change, rerun with a base before that change \
                     (`ripr check --base <commit before the change>`).",
                    wording.language, wording.every_file_is
                ),
            )?,
        )
        .with_affected_items(paths.len() as u64)?
        .with_detail(
            format!(
                "{} changed {} file(s) in scope {} ({}), so ripr checked no behavior in them: {listed}",
                paths.len(),
                wording.language,
                wording.files_are,
                kinds.join(", ")
            )
            .chars()
            .take(crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS)
            .collect::<String>(),
        )?,
    ))
}

/// Keep the `evidence_only_change` records only when each language with a
/// changed file (as an adapter counted it, or as the router routes it when no
/// adapter ran) also vouched that all of them are test code, and no
/// non-advisory limitation (an unanalyzed language, an excluded adapter, an
/// unread or skipped file) says part of the change went unseen, and
/// `other_unread_change` (a deleted source file) is false. A Python test
/// edit beside a Rust production edit, or a Rust test edit beside a Go file,
/// must not read as "only tests changed".
pub(crate) fn retain_only_when_every_language_vouches(
    limitations: &mut Vec<AnalysisLimitation>,
    changed_files_by_language: &[(&str, usize)],
    vouching_languages: &[LanguageId],
    other_unread_change: bool,
) {
    if !limitations
        .iter()
        .any(|limitation| limitation.kind == AnalysisLimitationKind::EvidenceOnlyChange)
    {
        return;
    }
    let unvouched_language = changed_files_by_language.iter().any(|(language, count)| {
        *count > 0
            && !vouching_languages
                .iter()
                .any(|vouching| vouching.as_str() == *language)
    });
    let unseen_change = limitations
        .iter()
        .any(|limitation| !limitation.kind.is_advisory_disclosure());
    if unvouched_language || unseen_change || other_unread_change {
        limitations
            .retain(|limitation| limitation.kind != AnalysisLimitationKind::EvidenceOnlyChange);
    }
}
