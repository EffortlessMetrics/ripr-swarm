#![cfg(not(ripr_lib_test_skip = "output"))]
use super::plain;
use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};

fn limitation(
    kind: AnalysisLimitationKind,
    recovery: AnalysisRecoveryKind,
    step: &str,
    count: u64,
    detail: &str,
) -> Result<AnalysisLimitation, String> {
    AnalysisLimitation::new(
        kind,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(recovery, step)?,
    )
    .with_affected_items(count)?
    .with_detail(detail)
}

const UNINDEXED: &str = "Some test files (affected items) register tests in shapes the TypeScript extractor does not index; the JSON limitation detail names samples. Check whether they exercise the changed code";

#[test]
fn a_counted_cause_replaces_the_label_and_the_restated_opening() -> Result<(), String> {
    let line = plain(&limitation(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisRecoveryKind::InspectUnindexedTests,
        UNINDEXED,
        12,
        "typescript_test_extraction_partial: 12 test file(s) register tests the extractor does not index; e.g. a at b.js:1 (+9 more)",
    )?);
    assert_eq!(
        line,
        "  Limitation: 12 test file(s) register tests the extractor does not index; e.g. a at b.js:1 (+9 more)\n  What to do: Check whether they exercise the changed code.\n"
    );
    Ok(())
}

/// Negative control: one file's cause does not say what is wrong with it, so
/// the label and the recovery's explanation both stay.
#[test]
fn one_file_keeps_the_label_and_the_explanation() -> Result<(), String> {
    let line = plain(
        &limitation(
            AnalysisLimitationKind::LanguageScopeUnsupported,
            AnalysisRecoveryKind::InspectUnindexedTests,
            UNINDEXED,
            1,
            "template-literal title at a.test.ts:4",
        )?
        .with_path("a.test.ts")?,
    );
    assert_eq!(
        line,
        "  Limitation: some files were not fully analyzed; file: a.test.ts; template-literal title at a.test.ts:4\n  What to do: Some test files (affected items) register tests in shapes the TypeScript extractor does not index. Check whether they exercise the changed code.\n"
    );
    Ok(())
}

/// A cause that does not give the count, or whose label adds a fact, keeps
/// both.
#[test]
fn an_uncounted_cause_keeps_the_count_and_a_label_with_its_own_fact_stays() -> Result<(), String> {
    let line = plain(&limitation(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisRecoveryKind::Retry,
        "Retry it.",
        3,
        "the reader stopped early",
    )?);
    assert_eq!(
        line,
        "  Limitation: some files were not fully analyzed; the reader stopped early (3 affected)\n  What to do: Retry it.\n"
    );
    let line = plain(&limitation(
        AnalysisLimitationKind::VerificationOnlyChange,
        AnalysisRecoveryKind::VerifySeparately,
        "Run the verifier.",
        1,
        "1 changed line(s) are verification-only text",
    )?);
    assert!(
        line.contains("ripr does not evaluate it; 1 changed line(s)"),
        "{line}"
    );
    Ok(())
}
