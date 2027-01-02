use super::*;
use std::fmt::{Debug, Display};

#[test]
fn limitation_plain_labels_are_words_not_schema_tokens() {
    use AnalysisLimitationKind as K;
    use AnalysisRecoveryKind as R;
    use AnalysisStage as S;
    let labels = [
        K::CombinedHunkUnsupported.plain_label(),
        K::UnresolvedConflictMarkers.plain_label(),
        K::MalformedDiff.plain_label(),
        K::DiffScopeOversized.plain_label(),
        K::LanguageAdapterUnavailable.plain_label(),
        K::LanguageScopeUnsupported.plain_label(),
        K::ProducerTimeout.plain_label(),
        K::ProducerFailure.plain_label(),
        S::DiffLoad.plain_label(),
        S::DiffParse.plain_label(),
        S::LanguageAdapter.plain_label(),
        S::ProbeGeneration.plain_label(),
        S::FindingClassification.plain_label(),
        S::AnalysisPipeline.plain_label(),
        R::NarrowDiff.plain_label(),
        R::UseTwoWayDiff.plain_label(),
        R::ResolveConflicts.plain_label(),
        R::EnableLanguage.plain_label(),
        R::IncreaseConfiguredLimit.plain_label(),
        R::Retry.plain_label(),
        R::InspectFailure.plain_label(),
        R::VerifySeparately.plain_label(),
        R::EditSource.plain_label(),
        R::InspectUnindexedTests.plain_label(),
    ];
    for label in labels {
        assert!(!label.is_empty() && !label.contains('_'), "{label}");
    }
}

#[test]
fn workspace_discovery_and_diff_limits_have_distinct_labels() -> Result<(), String> {
    let discovery = AnalysisLimitation::new(
        AnalysisLimitationKind::DiffScopeOversized,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::IncreaseConfiguredLimit,
            TYPESCRIPT_DISCOVERY_LIMIT_RECOVERY,
        )?,
    );
    assert_eq!(
        discovery.plain_label(),
        "TypeScript workspace discovery reached its scan limit"
    );
    let diff = limitation(AnalysisLimitationKind::DiffScopeOversized)?;
    assert_eq!(
        diff.plain_label(),
        "the diff is larger than the configured limit"
    );
    Ok(())
}

/// #12416: the shared empty-scope wording is pinned byte-identically so
/// the MCP `empty_scope_hint` refactor to this owner cannot drift the
/// cause sentences or the verbatim retry routes.
#[test]
fn empty_scope_cause_sentences_and_mcp_routes_are_byte_stable() {
    let named = AnalysisOutcomeKind::NoScope.empty_scope_cause_sentence(
        Some("origin/main"),
        EmptyScopeDiffAuthority::CommittedSnapshot,
    );
    assert_eq!(
        named,
        "the committed diff against requested base `origin/main` holds no analyzable behavior change; this is not an all-clear for changes outside that diff"
    );
    let saved_named = AnalysisOutcomeKind::NoScope
        .empty_scope_cause_sentence(Some("origin/main"), EmptyScopeDiffAuthority::SavedWorktree);
    assert_eq!(
        saved_named,
        "the saved diff against requested base `origin/main` holds no analyzable behavior change; this is not an all-clear for changes outside that diff"
    );
    let default_empty = AnalysisOutcomeKind::NoScope
        .empty_scope_cause_sentence(None, EmptyScopeDiffAuthority::CommittedSnapshot);
    assert_eq!(
        default_empty,
        "no base was passed, so the default base was used; when it resolves to the analyzed commit (detached HEAD, or origin/HEAD pointing at HEAD) the diff is empty and nothing was analyzed. This is not an all-clear"
    );
    // `no_changed_lines` shares the default-base cause arm.
    assert_eq!(
        AnalysisOutcomeKind::NoChangedLines
            .empty_scope_cause_sentence(None, EmptyScopeDiffAuthority::CommittedSnapshot,),
        default_empty
    );
    assert_eq!(
        AnalysisOutcomeKind::NoBehavioralCandidates
            .empty_scope_cause_sentence(None, EmptyScopeDiffAuthority::CommittedSnapshot,),
        "no base was passed, so the default base was used; the diff has changed lines but none holds a behavior candidate to analyze (a different base may widen it). This is not an all-clear"
    );
    // Every kind with a requested base shares the one requested-base arm.
    for kind in [
        AnalysisOutcomeKind::NoScope,
        AnalysisOutcomeKind::NoChangedLines,
        AnalysisOutcomeKind::NoBehavioralCandidates,
    ] {
        assert_eq!(
            kind.empty_scope_cause_sentence(
                Some("origin/main"),
                EmptyScopeDiffAuthority::CommittedSnapshot,
            ),
            named
        );
        assert!(kind.is_empty_scope());
        assert!(
            !kind
                .empty_scope_cause_sentence(None, EmptyScopeDiffAuthority::CommittedSnapshot)
                .is_empty()
        );
    }
    // Complete outcomes are real answers: never empty-scope.
    assert!(!AnalysisOutcomeKind::CompleteNoFindings.is_empty_scope());
    assert!(!AnalysisOutcomeKind::CompleteWithFindings.is_empty_scope());
    assert_eq!(
        AnalysisOutcomeKind::EMPTY_SCOPE_MCP_BASE_RETRY_ROUTE,
        "retry ripr_refresh with `base` set to the revision your change branches from, for example {\"source\": \"committed\", \"base\": \"origin/main\"}"
    );
    assert_eq!(
        AnalysisOutcomeKind::EMPTY_SCOPE_MCP_WORKTREE_BASE_RETRY_ROUTE,
        "if the base already includes the production change (for example only tests changed after it), retry ripr_refresh with the same worktree source and `base` set to a commit before that change, for example {\"source\": \"worktree\", \"base\": \"HEAD~1\"}; the server does not infer this base"
    );
    assert_eq!(
        AnalysisOutcomeKind::EMPTY_SCOPE_MCP_SOURCE_RETRY_ROUTE,
        "for saved uncommitted tracked edits retry with {\"source\": \"worktree\"}; repair cards and readiness are offered only when the findings and the seam inventory are shown to have consumed the same source bytes, and are withheld with the cause otherwise"
    );
}

fn recovery() -> Result<AnalysisRecovery, String> {
    AnalysisRecovery::new(
        AnalysisRecoveryKind::InspectFailure,
        "Inspect the typed limitation before retrying.",
    )
}

fn limitation(kind: AnalysisLimitationKind) -> Result<AnalysisLimitation, String> {
    Ok(AnalysisLimitation::new(
        kind,
        AnalysisStage::DiffParse,
        recovery()?,
    ))
}

fn outcome(
    kind: AnalysisOutcomeKind,
    counts: AnalysisOutcomeCounts,
    limitations: Vec<AnalysisLimitation>,
) -> Result<AnalysisOutcome, String> {
    AnalysisOutcome::new(kind, AnalysisIdentity::default(), counts, limitations)
}

fn expect_error<T: Debug, E: Display>(result: Result<T, E>, expected: &str) -> Result<(), String> {
    match result {
        Ok(value) => Err(format!(
            "expected error containing `{expected}`, got success: {value:?}"
        )),
        Err(error) if error.to_string().contains(expected) => Ok(()),
        Err(error) => Err(format!(
            "expected error containing `{expected}`, got `{error}`"
        )),
    }
}

/// #16494: the editor's one-line incomplete-scope marker cannot let a
/// line-break file name print its tail as a separate line.
#[test]
fn incomplete_scope_sentence_spells_line_breaks_in_limitation_paths() -> Result<(), String> {
    const HOSTILE_PATH: &str = "src/x\n```\necho forged\n.rs";
    const ESCAPED_PATH: &str = "src/x\\n```\\necho forged\\n.rs";

    let limitation =
        limitation(AnalysisLimitationKind::DiffScopeOversized)?.with_path(HOSTILE_PATH)?;
    let outcome = outcome(
        AnalysisOutcomeKind::PartialWithLimitations,
        AnalysisOutcomeCounts::default(),
        vec![limitation],
    )?;
    let sentence = outcome
        .incomplete_scope_sentence()
        .ok_or("an incomplete outcome must produce a scope sentence")?;

    assert!(
        sentence.lines().all(|line| line != "echo forged"),
        "the path tail printed as its own line\n{sentence}"
    );
    assert!(
        sentence.contains(ESCAPED_PATH),
        "the sentence must spell the path on one line\n{sentence}"
    );
    Ok(())
}

#[test]
fn closed_outcome_kinds_round_trip() -> Result<(), String> {
    let cases = [
        outcome(
            AnalysisOutcomeKind::NoScope,
            AnalysisOutcomeCounts::default(),
            Vec::new(),
        )?,
        outcome(
            AnalysisOutcomeKind::NoChangedLines,
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                ..AnalysisOutcomeCounts::default()
            },
            Vec::new(),
        )?,
        outcome(
            AnalysisOutcomeKind::NoBehavioralCandidates,
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 2,
                ..AnalysisOutcomeCounts::default()
            },
            Vec::new(),
        )?,
        outcome(
            AnalysisOutcomeKind::CompleteNoFindings,
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 1,
                candidate_line_count: 1,
                probe_count: 1,
                finding_count: 0,
            },
            Vec::new(),
        )?,
        outcome(
            AnalysisOutcomeKind::CompleteWithFindings,
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 1,
                candidate_line_count: 1,
                probe_count: 1,
                finding_count: 1,
            },
            Vec::new(),
        )?,
        outcome(
            AnalysisOutcomeKind::PartialWithLimitations,
            AnalysisOutcomeCounts::default(),
            vec![limitation(AnalysisLimitationKind::DiffScopeOversized)?],
        )?,
        outcome(
            AnalysisOutcomeKind::UnsupportedInput,
            AnalysisOutcomeCounts::default(),
            vec![limitation(AnalysisLimitationKind::CombinedHunkUnsupported)?],
        )?,
        outcome(
            AnalysisOutcomeKind::AnalysisFailed,
            AnalysisOutcomeCounts::default(),
            vec![limitation(AnalysisLimitationKind::ProducerFailure)?],
        )?,
    ];

    for expected in cases {
        let json = serde_json::to_string(&expected)
            .map_err(|error| format!("serialize outcome fixture failed: {error}"))?;
        let actual: AnalysisOutcome = serde_json::from_str(&json)
            .map_err(|error| format!("parse outcome fixture failed: {error}"))?;
        assert_eq!(actual, expected);
    }
    Ok(())
}

/// Wildcard-free match: a new `AnalysisLimitationKind` is a compile error
/// until this test lists its wire token.
fn exhaustive_limitation_wire_token(kind: AnalysisLimitationKind) -> &'static str {
    match kind {
        AnalysisLimitationKind::CombinedHunkUnsupported => "combined_hunk_unsupported",
        AnalysisLimitationKind::UnresolvedConflictMarkers => "unresolved_conflict_markers",
        AnalysisLimitationKind::MalformedDiff => "malformed_diff",
        AnalysisLimitationKind::DiffScopeOversized => "diff_scope_oversized",
        AnalysisLimitationKind::LanguageAdapterUnavailable => "language_adapter_unavailable",
        AnalysisLimitationKind::LanguageScopeUnsupported => "language_scope_unsupported",
        AnalysisLimitationKind::ChangedFileAbsentFromWorktree => {
            "changed_file_absent_from_worktree"
        }
        AnalysisLimitationKind::ProducerTimeout => "producer_timeout",
        AnalysisLimitationKind::ProducerFailure => "producer_failure",
        AnalysisLimitationKind::EolOnlyChurn => "eol_only_churn",
        AnalysisLimitationKind::VerificationOnlyChange => "verification_only_change",
        AnalysisLimitationKind::UnevaluatedCondition => "unevaluated_condition",
        AnalysisLimitationKind::RequestedScopeExcluded => "requested_scope_excluded",
        AnalysisLimitationKind::EvidenceOnlyChange => "evidence_only_change",
        AnalysisLimitationKind::DeletedSourceFiles => "deleted_source_files",
    }
}

const ALL_ANALYSIS_LIMITATION_KINDS: [AnalysisLimitationKind; 15] = [
    AnalysisLimitationKind::CombinedHunkUnsupported,
    AnalysisLimitationKind::UnresolvedConflictMarkers,
    AnalysisLimitationKind::MalformedDiff,
    AnalysisLimitationKind::DiffScopeOversized,
    AnalysisLimitationKind::LanguageAdapterUnavailable,
    AnalysisLimitationKind::LanguageScopeUnsupported,
    AnalysisLimitationKind::ChangedFileAbsentFromWorktree,
    AnalysisLimitationKind::ProducerTimeout,
    AnalysisLimitationKind::ProducerFailure,
    AnalysisLimitationKind::EolOnlyChurn,
    AnalysisLimitationKind::VerificationOnlyChange,
    AnalysisLimitationKind::UnevaluatedCondition,
    AnalysisLimitationKind::RequestedScopeExcluded,
    AnalysisLimitationKind::EvidenceOnlyChange,
    AnalysisLimitationKind::DeletedSourceFiles,
];

/// Fails to compile when an ordinal has no slot in
/// `ALL_ANALYSIS_LIMITATION_KINDS`, so a new kind cannot take the next
/// ordinal without joining the list.
const fn listed_limitation_ordinal(ordinal: usize) -> usize {
    assert!(ordinal < ALL_ANALYSIS_LIMITATION_KINDS.len());
    ordinal
}

fn analysis_limitation_kind_ordinal(kind: AnalysisLimitationKind) -> usize {
    match kind {
        AnalysisLimitationKind::CombinedHunkUnsupported => const { listed_limitation_ordinal(0) },
        AnalysisLimitationKind::UnresolvedConflictMarkers => const { listed_limitation_ordinal(1) },
        AnalysisLimitationKind::MalformedDiff => const { listed_limitation_ordinal(2) },
        AnalysisLimitationKind::DiffScopeOversized => const { listed_limitation_ordinal(3) },
        AnalysisLimitationKind::LanguageAdapterUnavailable => {
            const { listed_limitation_ordinal(4) }
        }
        AnalysisLimitationKind::LanguageScopeUnsupported => const { listed_limitation_ordinal(5) },
        AnalysisLimitationKind::ChangedFileAbsentFromWorktree => {
            const { listed_limitation_ordinal(6) }
        }
        AnalysisLimitationKind::ProducerTimeout => const { listed_limitation_ordinal(7) },
        AnalysisLimitationKind::ProducerFailure => const { listed_limitation_ordinal(8) },
        AnalysisLimitationKind::EolOnlyChurn => const { listed_limitation_ordinal(9) },
        AnalysisLimitationKind::VerificationOnlyChange => const { listed_limitation_ordinal(10) },
        AnalysisLimitationKind::UnevaluatedCondition => const { listed_limitation_ordinal(11) },
        AnalysisLimitationKind::RequestedScopeExcluded => const { listed_limitation_ordinal(12) },
        AnalysisLimitationKind::EvidenceOnlyChange => const { listed_limitation_ordinal(13) },
        AnalysisLimitationKind::DeletedSourceFiles => const { listed_limitation_ordinal(14) },
    }
}

#[test]
fn typed_limitation_tokens_match_the_wire_contract() -> Result<(), String> {
    use std::collections::BTreeSet;

    const LIMITATION_KIND_COUNT: usize = 15;
    assert_eq!(ALL_ANALYSIS_LIMITATION_KINDS.len(), LIMITATION_KIND_COUNT);
    let ordinals: Vec<usize> = ALL_ANALYSIS_LIMITATION_KINDS
        .iter()
        .copied()
        .map(analysis_limitation_kind_ordinal)
        .collect();
    assert_eq!(
        ordinals,
        (0..ALL_ANALYSIS_LIMITATION_KINDS.len()).collect::<Vec<_>>(),
        "ALL_ANALYSIS_LIMITATION_KINDS must list every variant once"
    );

    let mut producer_tokens = BTreeSet::new();
    for kind in ALL_ANALYSIS_LIMITATION_KINDS {
        let expected = exhaustive_limitation_wire_token(kind);
        assert_eq!(kind.as_str(), expected, "{kind:?}");
        producer_tokens.insert(expected);
    }

    // Every wire token the producer can emit must be accepted by the
    // published review-comments schema, so a new limitation kind cannot
    // reach `check-output-contracts`/PR evidence as a schema violation.
    let schema_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../schemas/ripr/review-comments.schema.json");
    let schema_text = std::fs::read_to_string(&schema_path)
        .map_err(|error| format!("read {} failed: {error}", schema_path.display()))?;
    let schema: serde_json::Value = serde_json::from_str(&schema_text)
        .map_err(|error| format!("parse review-comments schema failed: {error}"))?;
    let schema_kind_enum = schema["$defs"]["analysis_limitation"]["properties"]["kind"]["enum"]
        .as_array()
        .ok_or_else(|| "analysis_limitation.kind enum missing".to_string())?;
    let mut schema_kind_strings = Vec::with_capacity(schema_kind_enum.len());
    for (index, value) in schema_kind_enum.iter().enumerate() {
        let token = value.as_str().ok_or_else(|| {
            format!("analysis_limitation.kind enum entry {index} is not a string")
        })?;
        schema_kind_strings.push(token);
    }
    let schema_tokens: BTreeSet<&str> = schema_kind_strings.iter().copied().collect();
    if schema_tokens.len() != schema_kind_strings.len() {
        return Err(format!(
            "analysis_limitation.kind enum contains duplicate tokens: {schema_kind_strings:?}"
        ));
    }
    let missing_from_schema: Vec<&str> = producer_tokens
        .iter()
        .copied()
        .filter(|token| !schema_tokens.contains(token))
        .collect();
    let extra_in_schema: Vec<&str> = schema_tokens
        .iter()
        .copied()
        .filter(|token| !producer_tokens.contains(token))
        .collect();
    if !missing_from_schema.is_empty() || !extra_in_schema.is_empty() {
        return Err(format!(
            "analysis_limitation.kind enum mismatch: missing from schema: {missing_from_schema:?}; extra in schema: {extra_in_schema:?}"
        ));
    }

    // The single owner of advisory-disclosure membership: only the two
    // change-shape disclosures and the requested-scope and evidence-only
    // notes leave an outcome complete.
    for kind in ALL_ANALYSIS_LIMITATION_KINDS {
        let advisory = matches!(
            kind,
            AnalysisLimitationKind::EolOnlyChurn
                | AnalysisLimitationKind::VerificationOnlyChange
                | AnalysisLimitationKind::RequestedScopeExcluded
                | AnalysisLimitationKind::EvidenceOnlyChange
                | AnalysisLimitationKind::DeletedSourceFiles
        );
        assert_eq!(kind.is_advisory_disclosure(), advisory, "{kind:?}");
    }

    let stages = [
        (AnalysisStage::DiffLoad, "diff_load"),
        (AnalysisStage::DiffParse, "diff_parse"),
        (AnalysisStage::LanguageAdapter, "language_adapter"),
        (AnalysisStage::ProbeGeneration, "probe_generation"),
        (
            AnalysisStage::FindingClassification,
            "finding_classification",
        ),
        (AnalysisStage::AnalysisPipeline, "analysis_pipeline"),
    ];
    for (stage, expected) in stages {
        assert_eq!(stage.as_str(), expected);
    }

    let recovery_ordinals: Vec<usize> = ALL_ANALYSIS_RECOVERY_KINDS
        .iter()
        .copied()
        .map(analysis_recovery_kind_ordinal)
        .collect();
    assert_eq!(
        recovery_ordinals,
        (0..ALL_ANALYSIS_RECOVERY_KINDS.len()).collect::<Vec<_>>(),
        "ALL_ANALYSIS_RECOVERY_KINDS must list every variant once"
    );
    let mut producer_recoveries = BTreeSet::new();
    for recovery in ALL_ANALYSIS_RECOVERY_KINDS {
        let expected = exhaustive_recovery_wire_token(recovery);
        assert_eq!(recovery.as_str(), expected, "{recovery:?}");
        producer_recoveries.insert(expected);
    }

    // Every recovery token the producer can emit must be accepted by the
    // published review-comments schema. The pipeline emits the three preview
    // skip recoveries; a schema that lacks them refuses the review-comments
    // document in PR evidence.
    let recovery_enum = schema["$defs"]["analysis_recovery"]["properties"]["kind"]["enum"]
        .as_array()
        .ok_or_else(|| "analysis_recovery.kind enum missing".to_string())?;
    let mut schema_recoveries = BTreeSet::new();
    for (index, value) in recovery_enum.iter().enumerate() {
        let token = value
            .as_str()
            .ok_or_else(|| format!("analysis_recovery.kind enum entry {index} is not a string"))?;
        if !schema_recoveries.insert(token) {
            return Err(format!("analysis_recovery.kind enum repeats {token}"));
        }
    }
    if producer_recoveries != schema_recoveries {
        return Err(format!(
            "analysis_recovery.kind enum mismatch: producer {producer_recoveries:?}; schema {schema_recoveries:?}"
        ));
    }
    Ok(())
}

/// Wildcard-free match: a new `AnalysisRecoveryKind` is a compile error
/// until this test lists its wire token. Then give it the next ordinal below
/// and add it to `ALL_ANALYSIS_RECOVERY_KINDS`, `RECOVERY_KIND_COUNT` and the
/// review-comments schema.
fn exhaustive_recovery_wire_token(kind: AnalysisRecoveryKind) -> &'static str {
    match kind {
        AnalysisRecoveryKind::NarrowDiff => "narrow_diff",
        AnalysisRecoveryKind::UseTwoWayDiff => "use_two_way_diff",
        AnalysisRecoveryKind::ResolveConflicts => "resolve_conflicts",
        AnalysisRecoveryKind::EnableLanguage => "enable_language",
        AnalysisRecoveryKind::IncreaseConfiguredLimit => "increase_configured_limit",
        AnalysisRecoveryKind::Retry => "retry",
        AnalysisRecoveryKind::InspectFailure => "inspect_failure",
        AnalysisRecoveryKind::DeclareHandwrittenFiles => "declare_handwritten_files",
        AnalysisRecoveryKind::DeclarePreviewExcludedPatterns => "declare_preview_excluded_patterns",
        AnalysisRecoveryKind::RenameGeneratedMarkedSource => "rename_generated_marked_source",
        AnalysisRecoveryKind::VerifySeparately => "verify_separately",
        AnalysisRecoveryKind::EditSource => "edit_source",
        AnalysisRecoveryKind::InspectUnindexedTests => "inspect_unindexed_tests",
    }
}

const RECOVERY_KIND_COUNT: usize = 13;

const ALL_ANALYSIS_RECOVERY_KINDS: [AnalysisRecoveryKind; RECOVERY_KIND_COUNT] = [
    AnalysisRecoveryKind::NarrowDiff,
    AnalysisRecoveryKind::UseTwoWayDiff,
    AnalysisRecoveryKind::ResolveConflicts,
    AnalysisRecoveryKind::EnableLanguage,
    AnalysisRecoveryKind::IncreaseConfiguredLimit,
    AnalysisRecoveryKind::Retry,
    AnalysisRecoveryKind::InspectFailure,
    AnalysisRecoveryKind::DeclareHandwrittenFiles,
    AnalysisRecoveryKind::DeclarePreviewExcludedPatterns,
    AnalysisRecoveryKind::RenameGeneratedMarkedSource,
    AnalysisRecoveryKind::VerifySeparately,
    AnalysisRecoveryKind::EditSource,
    AnalysisRecoveryKind::InspectUnindexedTests,
];

/// Fails to compile when an ordinal has no slot in
/// `ALL_ANALYSIS_RECOVERY_KINDS`, so a new kind cannot take the next
/// ordinal without joining the list.
const fn listed_recovery_ordinal(ordinal: usize) -> usize {
    assert!(ordinal < ALL_ANALYSIS_RECOVERY_KINDS.len());
    ordinal
}

fn analysis_recovery_kind_ordinal(kind: AnalysisRecoveryKind) -> usize {
    match kind {
        AnalysisRecoveryKind::NarrowDiff => const { listed_recovery_ordinal(0) },
        AnalysisRecoveryKind::UseTwoWayDiff => const { listed_recovery_ordinal(1) },
        AnalysisRecoveryKind::ResolveConflicts => const { listed_recovery_ordinal(2) },
        AnalysisRecoveryKind::EnableLanguage => const { listed_recovery_ordinal(3) },
        AnalysisRecoveryKind::IncreaseConfiguredLimit => const { listed_recovery_ordinal(4) },
        AnalysisRecoveryKind::Retry => const { listed_recovery_ordinal(5) },
        AnalysisRecoveryKind::InspectFailure => const { listed_recovery_ordinal(6) },
        AnalysisRecoveryKind::DeclareHandwrittenFiles => const { listed_recovery_ordinal(7) },
        AnalysisRecoveryKind::DeclarePreviewExcludedPatterns => {
            const { listed_recovery_ordinal(8) }
        }
        AnalysisRecoveryKind::RenameGeneratedMarkedSource => const { listed_recovery_ordinal(9) },
        AnalysisRecoveryKind::VerifySeparately => const { listed_recovery_ordinal(10) },
        AnalysisRecoveryKind::EditSource => const { listed_recovery_ordinal(11) },
        AnalysisRecoveryKind::InspectUnindexedTests => const { listed_recovery_ordinal(12) },
    }
}

#[test]
fn no_behavioral_candidates_requires_positive_producer_facts() -> Result<(), String> {
    expect_error(
        outcome(
            AnalysisOutcomeKind::NoBehavioralCandidates,
            AnalysisOutcomeCounts::default(),
            Vec::new(),
        ),
        "requires changed lines",
    )?;

    let valid = outcome(
        AnalysisOutcomeKind::NoBehavioralCandidates,
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 3,
            ..AnalysisOutcomeCounts::default()
        },
        Vec::new(),
    )?;
    assert_eq!(valid.kind, AnalysisOutcomeKind::NoBehavioralCandidates);
    Ok(())
}

#[test]
fn complete_outcome_cannot_hide_a_limitation() -> Result<(), String> {
    expect_error(
        outcome(
            AnalysisOutcomeKind::CompleteNoFindings,
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 1,
                candidate_line_count: 1,
                probe_count: 1,
                finding_count: 0,
            },
            vec![limitation(AnalysisLimitationKind::CombinedHunkUnsupported)?],
        ),
        "cannot carry incomplete-analysis limitations",
    )
}

#[test]
fn complete_no_findings_requires_a_behavioral_subject() -> Result<(), String> {
    expect_error(
        outcome(
            AnalysisOutcomeKind::CompleteNoFindings,
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 2,
                ..AnalysisOutcomeCounts::default()
            },
            Vec::new(),
        ),
        "requires a behavioral candidate or probe subject",
    )
}

#[test]
fn limitations_are_sorted_deduplicated_and_digest_stable() -> Result<(), String> {
    let combined = limitation(AnalysisLimitationKind::CombinedHunkUnsupported)?
        .with_path("src\\lib.rs")?
        .with_affected_items(1)?;
    let conflicts = limitation(AnalysisLimitationKind::UnresolvedConflictMarkers)?
        .with_path("./src/lib.rs")?
        .with_affected_items(2)?;
    let left = outcome(
        AnalysisOutcomeKind::UnsupportedInput,
        AnalysisOutcomeCounts::default(),
        vec![conflicts.clone(), combined.clone(), combined.clone()],
    )?;
    let right = outcome(
        AnalysisOutcomeKind::UnsupportedInput,
        AnalysisOutcomeCounts::default(),
        vec![combined, conflicts],
    )?;
    assert_eq!(left.limitations, right.limitations);
    assert_eq!(left.semantic_digest()?, right.semantic_digest()?);
    assert_eq!(left.limitations[0].path.as_deref(), Some("src/lib.rs"));
    Ok(())
}

#[test]
fn adding_a_limitation_changes_semantic_identity() -> Result<(), String> {
    let one = outcome(
        AnalysisOutcomeKind::UnsupportedInput,
        AnalysisOutcomeCounts::default(),
        vec![limitation(AnalysisLimitationKind::CombinedHunkUnsupported)?],
    )?;
    let two = outcome(
        AnalysisOutcomeKind::UnsupportedInput,
        AnalysisOutcomeCounts::default(),
        vec![
            limitation(AnalysisLimitationKind::CombinedHunkUnsupported)?,
            limitation(AnalysisLimitationKind::UnresolvedConflictMarkers)?,
        ],
    )?;
    assert_ne!(one.semantic_digest()?, two.semantic_digest()?);
    Ok(())
}

#[test]
fn unsupported_input_and_producer_failure_remain_distinct() -> Result<(), String> {
    let unsupported = outcome(
        AnalysisOutcomeKind::UnsupportedInput,
        AnalysisOutcomeCounts::default(),
        vec![limitation(AnalysisLimitationKind::CombinedHunkUnsupported)?],
    )?;
    let failed = outcome(
        AnalysisOutcomeKind::AnalysisFailed,
        AnalysisOutcomeCounts::default(),
        vec![limitation(AnalysisLimitationKind::ProducerFailure)?],
    )?;
    assert_ne!(unsupported.kind, failed.kind);
    assert_ne!(unsupported.semantic_digest()?, failed.semantic_digest()?);
    Ok(())
}

#[test]
fn portable_paths_reject_absolute_and_parent_traversal() -> Result<(), String> {
    expect_error(
        normalize_portable_analysis_path("/tmp/file.rs"),
        "repository-relative",
    )?;
    expect_error(
        normalize_portable_analysis_path("../file.rs"),
        "parent traversal",
    )?;
    let windows_absolute = ["C:", "tmp", "file.rs"].join("\\");
    expect_error(
        normalize_portable_analysis_path(&windows_absolute),
        "repository-relative",
    )?;
    let normalized = normalize_portable_analysis_path("src\\module\\file.rs")?;
    assert_eq!(normalized, "src/module/file.rs");
    Ok(())
}

#[test]
fn limitation_paths_preserve_whitespace_identity_through_round_trip() -> Result<(), String> {
    let paths = [
        "leading.py",
        " leading.py",
        "trailing.py ",
        " spaced/discount.py",
        "\tfile.rs",
        " ",
    ];
    let limitations = paths
        .iter()
        .map(|path| {
            limitation(AnalysisLimitationKind::ChangedFileAbsentFromWorktree)?.with_path(path)
        })
        .collect::<Result<Vec<_>, _>>()?;
    for (path, limitation) in paths.iter().zip(&limitations) {
        assert_eq!(limitation.path.as_deref(), Some(*path));
    }
    let value = outcome(
        AnalysisOutcomeKind::PartialWithLimitations,
        AnalysisOutcomeCounts::default(),
        limitations,
    )?;
    assert_eq!(
        value.limitations.len(),
        paths.len(),
        "different file names must not deduplicate"
    );
    let json = serde_json::to_string(&value).map_err(|error| error.to_string())?;
    let restored: AnalysisOutcome =
        serde_json::from_str(&json).map_err(|error| error.to_string())?;
    assert_eq!(restored, value);
    assert_eq!(restored.semantic_digest()?, value.semantic_digest()?);
    let spaced = outcome(
        AnalysisOutcomeKind::PartialWithLimitations,
        AnalysisOutcomeCounts::default(),
        vec![
            limitation(AnalysisLimitationKind::ChangedFileAbsentFromWorktree)?
                .with_path(" leading.py")?,
        ],
    )?;
    let plain = outcome(
        AnalysisOutcomeKind::PartialWithLimitations,
        AnalysisOutcomeCounts::default(),
        vec![
            limitation(AnalysisLimitationKind::ChangedFileAbsentFromWorktree)?
                .with_path("leading.py")?,
        ],
    )?;
    assert_ne!(spaced.semantic_digest()?, plain.semantic_digest()?);
    assert_eq!(
        normalize_portable_analysis_path("./ spaced\\file.rs ")?,
        " spaced/file.rs "
    );
    Ok(())
}

#[test]
fn limitation_text_and_affected_counts_are_bounded() -> Result<(), String> {
    let too_long = "x".repeat(MAX_ANALYSIS_LIMITATION_DETAIL_CHARS + 1);
    expect_error(
        AnalysisRecovery::new(AnalysisRecoveryKind::Retry, too_long.clone()),
        "maximum",
    )?;
    // #22854: a producer's long detail is cut, because it can quote the user's
    // code. The same text in a serialized outcome is still refused.
    let unit = "\u{e9}";
    for (length, cut) in [
        (MAX_ANALYSIS_LIMITATION_DETAIL_CHARS, false),
        (MAX_ANALYSIS_LIMITATION_DETAIL_CHARS + 1, true),
        (MAX_ANALYSIS_LIMITATION_DETAIL_CHARS * 40, true),
    ] {
        let stored = limitation(AnalysisLimitationKind::ProducerFailure)?
            .with_detail(format!(" {} ", unit.repeat(length)))?;
        let detail = stored.bounded_detail.clone().unwrap_or_default();
        assert_eq!(detail.chars().count(), MAX_ANALYSIS_LIMITATION_DETAIL_CHARS);
        assert!(detail.starts_with(unit), "{detail}");
        assert_eq!(detail.ends_with("..."), cut, "{length}: {detail}");
        outcome(
            AnalysisOutcomeKind::PartialWithLimitations,
            AnalysisOutcomeCounts::default(),
            vec![stored],
        )?;
    }
    let mut unbounded = limitation(AnalysisLimitationKind::ProducerFailure)?;
    unbounded.bounded_detail = Some(too_long);
    expect_error(
        outcome(
            AnalysisOutcomeKind::PartialWithLimitations,
            AnalysisOutcomeCounts::default(),
            vec![unbounded],
        ),
        "maximum",
    )?;
    expect_error(
        limitation(AnalysisLimitationKind::ProducerFailure)?.with_affected_items(0),
        "must be positive",
    )?;
    Ok(())
}

#[test]
fn deserialization_revalidates_schema_claims_and_paths() -> Result<(), String> {
    let valid = outcome(
        AnalysisOutcomeKind::UnsupportedInput,
        AnalysisOutcomeCounts::default(),
        vec![limitation(AnalysisLimitationKind::CombinedHunkUnsupported)?],
    )?;
    let mut value = serde_json::to_value(valid)
        .map_err(|error| format!("serialize outcome value failed: {error}"))?;
    value["schema_version"] = serde_json::json!("9.9");
    expect_error(
        serde_json::from_value::<AnalysisOutcome>(value),
        "schema_version must be",
    )?;

    let malformed = serde_json::json!({
        "schema_version": ANALYSIS_OUTCOME_SCHEMA_VERSION,
        "kind": "unsupported_input",
        "identity": {},
        "counts": {
            "changed_file_count": 0,
            "changed_line_count": 0,
            "candidate_line_count": 0,
            "probe_count": 0,
            "finding_count": 0
        },
        "limitations": [{
            "kind": "combined_hunk_unsupported",
            "producer_stage": "diff_parse",
            "path": "../outside.rs",
            "affected_items": 1,
            "bounded_detail": null,
            "recovery": {
                "kind": "use_two_way_diff",
                "detail": "Use a two-way diff."
            }
        }],
        "claim_boundary": ANALYSIS_OUTCOME_CLAIM_BOUNDARY
    });
    expect_error(
        serde_json::from_value::<AnalysisOutcome>(malformed),
        "parent traversal",
    )
}
