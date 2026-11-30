//! One sentence per examined test saying why it would not notice the change.
//!
//! The analyzer records the fact as a [`RelatedTestMiss`]; this module is the
//! single place that turns it into prose, so human, JSON, LSP and agent output
//! say the same thing about the same test.

use crate::domain::{
    Finding, LanguageId, ProbeFamily, RelatedTest, RelatedTestMiss, RelationReason,
};

/// Why a TypeScript or JavaScript assertion's observation stays unconfirmed.
const SCRIPT_OBSERVATION_UNCONFIRMED: &str =
    "the preview adapter could not confirm that this assertion observes the changed behavior";

/// Why a weak row whose assertion compares a value with its own copy misses.
const SELF_COMPARISON_NOT_ESTABLISHED: &str = "compares a value with its own copy; static analysis did not establish that this discriminates the changed behavior";

/// Strength-only row pick kept for non-script callers and legacy tests.
///
/// TypeScript/JavaScript preview surfaces must use
/// [`typescript_script_preview_related_test`] instead (#5505).
#[cfg(test)]
pub(crate) fn strongest_related_test(tests: &[RelatedTest]) -> Option<&RelatedTest> {
    let mut best: Option<&RelatedTest> = None;
    for test in tests {
        if best.is_none_or(|current| test.oracle_strength.rank() > current.oracle_strength.rank()) {
            best = Some(test);
        }
    }
    best
}

/// The row the human `Related test` headline names for one finding.
pub(crate) fn headline_related_test_for_finding(finding: &Finding) -> Option<&RelatedTest> {
    if matches!(
        finding.language,
        Some(LanguageId::TypeScript | LanguageId::JavaScript)
    ) {
        return typescript_script_preview_related_test(finding);
    }
    // #14027: a Python finding prefers a same-strength row in a test file the
    // diff changed over a later-sorting untouched file; otherwise first row.
    crate::domain::python_headline_related_test(finding)
}

/// Legacy entry point for table tests that only hold related-test rows.
///
/// Script findings should prefer [`headline_related_test_for_finding`] or
/// [`typescript_script_preview_related_test`].
#[cfg(test)]
pub(crate) fn headline_related_test(
    language: Option<LanguageId>,
    tests: &[RelatedTest],
) -> Option<&RelatedTest> {
    if matches!(
        language,
        Some(LanguageId::TypeScript | LanguageId::JavaScript)
    ) {
        return strongest_related_test(tests);
    }
    tests.first()
}

/// The one TypeScript/JavaScript preview related-test row shared by the check
/// headline, preview card, packet projection, JSON oracle summary and miss
/// explanation (#11228 tie-break, #5505 family-aware evidence).
pub(crate) fn typescript_script_preview_related_test(finding: &Finding) -> Option<&RelatedTest> {
    crate::domain::typescript_script_preview_related_test(finding)
}

/// Short reason the test misses the changed behavior, or `None` when the
/// analyzer did not establish one.
///
/// Row-specific detail comes only from the row's own
/// [`RelatedTest::miss_support`] and the finding's typed `family` (#5564);
/// this never reads the finding-wide `missing_discriminators`, so a fact the
/// producer did not attach to this row cannot be borrowed. Absent support
/// renders the generic wording.
pub(crate) fn related_test_miss_reason(test: &RelatedTest, family: &ProbeFamily) -> Option<String> {
    Some(match test.miss? {
        RelatedTestMiss::NoCallPath => match test.relation_reason.and_then(link_label) {
            Some(link) => {
                format!("no established call path to the changed code; linked by {link} only")
            }
            None => "no established call path to the changed code".to_string(),
        },
        RelatedTestMiss::NoAssertion => "has no assertion".to_string(),
        RelatedTestMiss::AssertionNotObserving => {
            "asserts, but not on the changed value".to_string()
        }
        RelatedTestMiss::AssertionNotCredited => {
            "assertion not credited: ripr could not establish that this assertion counts here"
                .to_string()
        }
        // #15337: the Rust producer names the construct the assertion sits
        // in when every refusal of the row agrees on it.
        RelatedTestMiss::AssertionInert => match &test.miss_support {
            Some(support) => format!(
                "assertion inert: this test's assertion is inside {}",
                one_line(&support.value)
            ),
            None => "assertion inert: this test's assertion has a shape that can keep it from running as a standard check here"
                .to_string(),
        },
        RelatedTestMiss::AssertionAdmissionUnproven => {
            "assertion admission unproven: ripr could not establish that this assertion counts here"
                .to_string()
        }
        // #13037 review: an equality between a value and its own copy is
        // capped by the analyzer because ripr did not establish that it
        // discriminates, not because the assertion was shown to be too
        // weak. A NaN payload can make it fail (#16227), so say only what
        // static analysis did not establish. Wording only: the grade stands.
        RelatedTestMiss::WeakAssertion
            if test
                .oracle
                .as_deref()
                .is_some_and(crate::analysis::compares_value_with_its_own_copy) =>
        {
            SELF_COMPARISON_NOT_ESTABLISHED.to_string()
        }
        RelatedTestMiss::WeakAssertion => {
            "assertion too weak to tell the old behavior from the new".to_string()
        }
        // #5508: an unknown observation edge, not an established miss. Only
        // `assertion_not_observing` claims the assertion observes something
        // else.
        RelatedTestMiss::ObservationUnconfirmed => {
            // #11229: a TypeScript or JavaScript row is read from file text by
            // the preview adapter, which never runs the code. Say why the
            // observation is unknown instead of repeating the generic
            // sentence. Wording only: the verdict and credit are unchanged.
            if is_script_file(&test.file) {
                SCRIPT_OBSERVATION_UNCONFIRMED.to_string()
            } else {
                "ripr could not confirm that this assertion observes the changed behavior"
                    .to_string()
            }
        }
        // The wording of `missing_input` follows the finding's typed probe
        // family, never the punctuation of the support value: a guard the
        // input never enters (side-effect or call-deletion), a predicate or
        // returned-comparison boundary the input never reaches, or an arm no
        // input selects. A family with no input reading keeps the generic
        // sentence even when support is present.
        RelatedTestMiss::MissingInput => {
            let value = test
                .miss_support
                .as_ref()
                .map(|support| one_line(&support.value));
            // A TypeScript or JavaScript row is read from one file's text, so
            // its input reading is "seen", never the absolute "no test input"
            // the Rust and Python producers can stand behind (#10040).
            if is_script_file(&test.file) {
                return Some(match (family, value) {
                    (ProbeFamily::SideEffect | ProbeFamily::CallDeletion, Some(value)) => {
                        format!("no input this test passes was seen entering `{value}`")
                    }
                    (ProbeFamily::Predicate | ProbeFamily::ReturnValue, Some(value)) => {
                        format!("no input this test passes was seen reaching `{value}`")
                    }
                    (ProbeFamily::MatchArm, Some(value)) => {
                        format!("no input this test passes was seen selecting arm `{value} =>`")
                    }
                    _ => "no input this test passes was seen reaching the changed boundary"
                        .to_string(),
                });
            }
            match (family, value) {
                (ProbeFamily::SideEffect | ProbeFamily::CallDeletion, Some(value)) => {
                    format!("no test input enters `{value}`")
                }
                (ProbeFamily::Predicate | ProbeFamily::ReturnValue, Some(value)) => {
                    format!("no test input reaches `{value}`")
                }
                (ProbeFamily::MatchArm, Some(value)) => {
                    format!("no test input selects arm `{value} =>`")
                }
                _ => "no test input reaches the changed boundary".to_string(),
            }
        }
        RelatedTestMiss::MissingExactAssertion => match test.miss_support.as_ref() {
            Some(support) => format!("no assertion pins `{}`", one_line(&support.value)),
            None => "no assertion pins the exact changed value".to_string(),
        },
    })
}

/// Whether a row's test file is TypeScript or JavaScript, which read a test
/// from a single file's text.
fn is_script_file(file: &std::path::Path) -> bool {
    file.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs"
            )
        })
}

/// The oracle phrase of a related-test row, after "uses". A strength of
/// `unknown` means the assertion was not graded against this probe (the
/// probe family has no typed oracle relationships), not that the assertion
/// itself is of unknown quality (#8388); `none` means the test has no oracle
/// at all (#8747).
pub(crate) fn oracle_projection(
    strength: &crate::domain::OracleStrength,
    kind: &crate::domain::OracleKind,
    has_assertion: bool,
) -> String {
    use crate::domain::{OracleKind, OracleStrength};
    match (strength, kind) {
        (OracleStrength::None, _) => "no oracle".to_string(),
        // A row with no selected assertion has no oracle to describe.
        (OracleStrength::Unknown, OracleKind::Unknown) if !has_assertion => "no oracle".to_string(),
        (OracleStrength::Unknown, OracleKind::Unknown) => {
            "an unclassified oracle, not graded against this probe".to_string()
        }
        (OracleStrength::Unknown, kind) => format!(
            "{} oracle, not graded against this probe",
            kind.as_str().replace('_', " ")
        ),
        (strength, kind) => format!(
            "{} oracle",
            crate::output::oracle_phrase::oracle_phrase(
                strength.as_str(),
                &kind.as_str().replace('_', " ")
            )
        ),
    }
}

/// The word placed before the reason. An unconfirmed observation is an
/// unknown, so it is not introduced as a miss (#5508).
pub(crate) fn related_test_miss_label(test: &RelatedTest) -> &'static str {
    match test.miss {
        Some(RelatedTestMiss::ObservationUnconfirmed) => "unconfirmed",
        _ => "misses",
    }
}

/// The assertion text a miss was judged by, on one line and without the
/// statement's trailing `;`, for quoting after the reason.
pub(crate) fn checked_assertion_text(oracle: &str) -> String {
    one_line(oracle)
        .trim_end_matches(';')
        .trim_end()
        .to_string()
}

fn link_label(reason: RelationReason) -> Option<&'static str> {
    match reason {
        RelationReason::SameTestFile => Some("file location"),
        RelationReason::SameModule => Some("module location"),
        RelationReason::OwnerNamedTest | RelationReason::WeakTokenSubstring => Some("name"),
        _ => None,
    }
}

/// Human-output spelling of assertion or value text that must stay on one
/// evidence row: text that spans lines (a snapshot body, a closure test
/// body, a multi-line string literal) collapses its whitespace the way the
/// `checked` row does; single-line text is returned byte-for-byte (#9165).
pub(crate) fn single_line_evidence_text(value: &str) -> String {
    if value.contains(['\n', '\r']) {
        one_line(value)
    } else {
        value.to_string()
    }
}

fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::DiscriminatorShape;
    use crate::domain::{
        MissingDiscriminatorFact, OracleKind, OracleStrength, RelatedTestMissSupport,
    };
    use crate::output::perl_preview_card::tests::sample_perl_finding as sample_finding;
    use std::path::PathBuf;

    #[test]
    fn oracle_projection_separates_ungraded_assertions_from_absent_ones() {
        let unknown = (&OracleStrength::Unknown, &OracleKind::Unknown);
        assert_eq!(
            oracle_projection(unknown.0, unknown.1, true),
            "an unclassified oracle, not graded against this probe"
        );
        assert_eq!(oracle_projection(unknown.0, unknown.1, false), "no oracle");
        assert_eq!(
            oracle_projection(&OracleStrength::Unknown, &OracleKind::ExactValue, true),
            "exact value oracle, not graded against this probe"
        );
        // A row with no oracle strength reads "no oracle" whatever its kind.
        assert_eq!(
            oracle_projection(&OracleStrength::None, &OracleKind::ExactValue, false),
            "no oracle"
        );
        // A kind that already leads with its strength word is not doubled.
        assert_eq!(
            oracle_projection(&OracleStrength::Smoke, &OracleKind::SmokeOnly, true),
            "smoke only oracle"
        );
        // A graded pair keeps the "<strength> <kind> oracle" spelling.
        assert_eq!(
            oracle_projection(&OracleStrength::Strong, &OracleKind::ExactValue, true),
            "strong exact value oracle"
        );
    }

    #[test]
    fn single_line_evidence_text_collapses_only_multi_line_text() {
        // #9165: a closure or snapshot oracle spans lines; the row keeps one.
        assert_eq!(
            single_line_evidence_text("scope(|scope| {\n    scope.spawn(f);\n})\n.unwrap();"),
            "scope(|scope| { scope.spawn(f); }) .unwrap();"
        );
        assert_eq!(single_line_evidence_text("a\r\nb"), "a b");
        // Negative controls: single-line text is untouched, including its
        // inner spacing and trailing `;`.
        assert_eq!(
            single_line_evidence_text("assert_eq!(a,  b);"),
            "assert_eq!(a,  b);"
        );
        assert_eq!(single_line_evidence_text(""), "");
    }

    /// #11228: two equally strong tests keep the first row (the one the
    /// headline names); a strictly stronger later row still wins.
    #[test]
    fn strongest_related_test_keeps_the_first_of_equal_strength() {
        let mut big = test_with(None, None);
        big.name = "big".to_string();
        big.line = 5;
        let mut small = test_with(None, None);
        small.name = "small".to_string();
        small.line = 6;
        let tied = [big.clone(), small.clone()];
        assert_eq!(
            strongest_related_test(&tied).map(|t| t.name.as_str()),
            Some("big")
        );
        // Discriminating negative: a strictly stronger later row wins.
        let mut weak = big.clone();
        weak.oracle_strength = OracleStrength::Weak;
        let mixed = [weak, small];
        assert_eq!(
            strongest_related_test(&mixed).map(|t| t.name.as_str()),
            Some("small")
        );
        assert!(strongest_related_test(&[]).is_none());
    }

    /// #11228 (mixed strengths): a weak direct row precedes a strong
    /// re-exported one. Script findings headline the strong row, as the card,
    /// packet and JSON summary do; other languages keep the first row.
    #[test]
    fn headline_related_test_follows_the_shared_rule_for_script_findings_only() {
        use crate::domain::LanguageId;
        let mut weak = test_with(None, None);
        weak.name = "direct weak".to_string();
        weak.oracle_strength = OracleStrength::Weak;
        let mut strong = test_with(None, None);
        strong.name = "barrel strong".to_string();
        let rows = [weak, strong];
        for language in [LanguageId::TypeScript, LanguageId::JavaScript] {
            assert_eq!(
                headline_related_test(Some(language), &rows).map(|t| t.name.as_str()),
                Some("barrel strong"),
                "{language:?}"
            );
        }
        for language in [Some(LanguageId::Rust), Some(LanguageId::Python), None] {
            assert_eq!(
                headline_related_test(language, &rows).map(|t| t.name.as_str()),
                Some("direct weak"),
                "{language:?}"
            );
        }
        assert!(headline_related_test(Some(LanguageId::TypeScript), &[]).is_none());
    }

    /// #5505: preview surfaces prefer a family-relevant producer oracle ref
    /// only when it matches the missing-check family; equal-strength later
    /// same-file refs cannot displace the first family-relevant row.
    #[test]
    fn typescript_script_preview_related_test_controls() {
        use crate::domain::{
            ActivationEvidence, Confidence, DeltaKind, ExposureClass, Finding, LanguageStatus,
            Probe, ProbeFamily, ProbeId, RevealEvidence, RiprEvidence, SourceLocation,
            StageEvidence, StageState,
        };

        fn stage(state: StageState) -> StageEvidence {
            StageEvidence {
                static_limit_kind: None,
                state,
                confidence: Confidence::Low,
                summary: String::new(),
            }
        }

        fn ts_finding(family: ProbeFamily, rows: Vec<RelatedTest>) -> Finding {
            Finding {
                analysis_scope: crate::domain::AnalysisScope::Diff,
                confidence_basis: Vec::new(),
                id: "probe:src/a.ts:typescript_preview:deadbeef".to_string(),
                canonical_gap: None,
                probe: Probe {
                    before_condition: None,
                    id: ProbeId("probe:src/a.ts:typescript_preview:deadbeef".to_string()),
                    family,
                    delta: DeltaKind::Control,
                    location: SourceLocation::new("src/a.ts", 1, 1),
                    expression: "if (x)".to_string(),
                    before: None,
                    after: Some("if (x)".to_string()),
                    owner: None,
                    expected_sinks: Vec::new(),
                    required_oracles: Vec::new(),
                },
                class: ExposureClass::WeaklyExposed,
                ripr: RiprEvidence {
                    reach: stage(StageState::Yes),
                    infect: stage(StageState::Unknown),
                    propagate: stage(StageState::Unknown),
                    reveal: RevealEvidence {
                        observe: stage(StageState::Weak),
                        discriminate: stage(StageState::Weak),
                    },
                },
                evidence: Vec::new(),
                missing: Vec::new(),
                activation: ActivationEvidence::default(),
                stop_reasons: Vec::new(),
                related_tests_matched_total: None,
                related_tests: rows,
                recommended_next_step: None,
                language: Some(LanguageId::TypeScript),
                language_status: Some(LanguageStatus::Preview),
                confidence: 0.4,
                flow_sinks: Vec::new(),
                owner_kind: None,
                source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
                base_line: None,
                static_limit_kind: None,
                changed_sink: None,
                observed_sink: None,
                oracle_alignment: None,
                alignment_reason: None,
            }
        }

        let mut wrong_family = test_with(None, None);
        wrong_family.name = "throw-only".to_string();
        wrong_family.oracle_strength = OracleStrength::Unknown;
        wrong_family.oracle_kind = OracleKind::Unknown;
        let mut family_match = test_with(None, None);
        family_match.name = "value".to_string();
        family_match.oracle_strength = OracleStrength::Weak;
        family_match.oracle_kind = OracleKind::ExactValue;
        let finding = ts_finding(
            ProbeFamily::Predicate,
            vec![wrong_family.clone(), family_match.clone()],
        );
        assert_eq!(
            typescript_script_preview_related_test(&finding).map(|row| row.name.as_str()),
            Some("value")
        );

        let mut first = family_match.clone();
        first.name = "first".to_string();
        let mut second = family_match.clone();
        second.name = "second".to_string();
        second.oracle_strength = OracleStrength::Strong;
        let tied = ts_finding(ProbeFamily::Predicate, vec![first, second.clone()]);
        assert_eq!(
            typescript_script_preview_related_test(&tied).map(|row| row.name.as_str()),
            Some("second")
        );

        let mut evidence_row = family_match.clone();
        evidence_row.name = "evidence".to_string();
        evidence_row.file = PathBuf::from("tests/discount.test.ts");
        evidence_row.line = 3;
        let mut stronger = family_match.clone();
        stronger.name = "stronger".to_string();
        stronger.oracle_strength = OracleStrength::Strong;
        let mut with_ref = ts_finding(ProbeFamily::Predicate, vec![stronger, evidence_row.clone()]);
        with_ref.activation.missing_discriminators = vec![MissingDiscriminatorFact {
            value: "amount == threshold".to_string(),
            reason: "changed TypeScript equality-boundary lacks a concrete preview discriminator"
                .to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Boundary,
            drafted_boundary: None,
        }];
        with_ref
            .evidence
            .push("typescript_oracle_observed: applyDiscount(100, 100)".to_string());
        with_ref
            .evidence
            .push("typescript_oracle_evidence_ref: tests/discount.test.ts:5".to_string());
        assert_eq!(
            typescript_script_preview_related_test(&with_ref).map(|row| row.name.as_str()),
            Some("evidence")
        );

        let only_unknown = ts_finding(ProbeFamily::ErrorPath, vec![wrong_family]);
        assert_eq!(
            typescript_script_preview_related_test(&only_unknown).map(|row| row.name.as_str()),
            Some("throw-only")
        );
    }

    /// `fixtures/typescript_strong_oracle`: missing check is `amount == threshold`.
    /// Producer oracle-ref points at the later far-from-boundary `toBe` row;
    /// preview must keep the first family/boundary-matching test.
    #[test]
    fn typescript_strong_oracle_preview_keeps_at_threshold_related_test() {
        use crate::domain::{
            ActivationEvidence, Confidence, DeltaKind, ExposureClass, Finding, LanguageStatus,
            Probe, ProbeFamily, ProbeId, RevealEvidence, RiprEvidence, SourceLocation,
            StageEvidence, StageState,
        };

        fn stage(state: StageState) -> StageEvidence {
            StageEvidence {
                static_limit_kind: None,
                state,
                confidence: Confidence::Low,
                summary: String::new(),
            }
        }

        let mut at_threshold = test_with(None, None);
        at_threshold.name = "at threshold discounts".to_string();
        at_threshold.file = PathBuf::from("tests/discount.test.ts");
        at_threshold.line = 5;
        at_threshold.oracle_strength = OracleStrength::Strong;
        at_threshold.oracle_kind = OracleKind::ExactValue;
        let mut above_threshold = at_threshold.clone();
        above_threshold.name = "above threshold discounts".to_string();
        above_threshold.line = 9;
        let mut finding = Finding {
            analysis_scope: crate::domain::AnalysisScope::Diff,
            confidence_basis: Vec::new(),
            id: "probe:src/discount.ts:typescript_preview:2396aec1".to_string(),
            canonical_gap: None,
            probe: Probe {
                before_condition: None,
                id: ProbeId(
                    "probe:src/discount.ts:typescript_preview:2396aec1".to_string(),
                ),
                family: ProbeFamily::Predicate,
                delta: DeltaKind::Control,
                location: SourceLocation::new("src/discount.ts", 2, 1),
                expression: "if (amount >= threshold)".to_string(),
                before: None,
                after: Some("if (amount >= threshold)".to_string()),
                owner: None,
                expected_sinks: Vec::new(),
                required_oracles: Vec::new(),
            },
            class: ExposureClass::WeaklyExposed,
            ripr: RiprEvidence {
                reach: stage(StageState::Yes),
                infect: stage(StageState::Unknown),
                propagate: stage(StageState::Unknown),
                reveal: RevealEvidence {
                    observe: stage(StageState::Weak),
                    discriminate: stage(StageState::Weak),
                },
            },
            evidence: vec![
                "typescript_oracle_observed: applyDiscount(10000, 100)".to_string(),
                "typescript_oracle_evidence_ref: tests/discount.test.ts:10".to_string(),
            ],
            missing: Vec::new(),
            activation: ActivationEvidence {
                observed_values: Vec::new(),
                missing_discriminators: vec![MissingDiscriminatorFact {
                    value: "amount == threshold".to_string(),
                    reason:
                        "changed TypeScript equality-boundary at line 2 lacks a concrete preview discriminator"
                            .to_string(),
                    flow_sink: None,
                    shape: DiscriminatorShape::Boundary,
                    drafted_boundary: None,
                }],
            },
            stop_reasons: Vec::new(),
            related_tests_matched_total: None,
            related_tests: vec![at_threshold, above_threshold],
            recommended_next_step: None,
            language: Some(LanguageId::TypeScript),
            language_status: Some(LanguageStatus::Preview),
            confidence: 0.4,
            flow_sinks: Vec::new(),
            owner_kind: None,
            source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
            base_line: None,
            static_limit_kind: None,
            changed_sink: None,
            observed_sink: None,
            oracle_alignment: None,
            alignment_reason: None,
        };

        let selected = typescript_script_preview_related_test(&finding);
        assert_eq!(selected.map(|row| row.line), Some(5));
        assert_eq!(
            selected.map(|row| row.name.as_str()),
            Some("at threshold discounts")
        );

        finding.language = Some(LanguageId::JavaScript);
        let selected = typescript_script_preview_related_test(&finding);
        assert_eq!(selected.map(|row| row.line), Some(5));
        assert_eq!(
            selected.map(|row| row.name.as_str()),
            Some("at threshold discounts")
        );
    }

    #[test]
    fn observation_unconfirmed_names_the_preview_adapter_only_for_script_files() {
        assert!(
            !SCRIPT_OBSERVATION_UNCONFIRMED.contains("branch")
                && !SCRIPT_OBSERVATION_UNCONFIRMED.contains("reaches"),
            "the unknown is observation, not reach or a branch"
        );
        // #11229: script rows explain why; Rust and Python keep the generic
        // sentence, and the verdict-carrying `miss` is untouched.
        for file in ["tests/a.test.ts", "web/a.spec.tsx", "t/a.mjs", "t/A.JS"] {
            let mut test = test_with(Some(RelatedTestMiss::ObservationUnconfirmed), None);
            test.file = PathBuf::from(file);
            // Predicate and side-effect rows say the same thing: the
            // unknown is observation, never reach or a branch.
            for family in [ProbeFamily::Predicate, ProbeFamily::SideEffect] {
                assert_eq!(
                    reason(&test, &family).as_deref(),
                    Some(SCRIPT_OBSERVATION_UNCONFIRMED),
                    "{file}"
                );
            }
            assert_eq!(test.miss, Some(RelatedTestMiss::ObservationUnconfirmed));
        }
        for file in ["tests/a.rs", "tests/test_a.py", "tests/a.pl"] {
            let mut test = test_with(Some(RelatedTestMiss::ObservationUnconfirmed), None);
            test.file = PathBuf::from(file);
            assert_eq!(
                reason(&test, &ProbeFamily::Predicate).as_deref(),
                Some("ripr could not confirm that this assertion observes the changed behavior"),
                "{file}"
            );
        }
    }

    fn test_with(miss: Option<RelatedTestMiss>, reason: Option<RelationReason>) -> RelatedTest {
        RelatedTest {
            name: "parses_ge".to_string(),
            file: PathBuf::from("tests/parse.rs"),
            line: 3,
            oracle: Some("assert_eq!(op(\">=1\"), Op::GreaterEq)".to_string()),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            relation_reason: reason,
            relation_confidence: None,
            miss,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }
    }

    fn python_finding(rows: Vec<RelatedTest>, evidence: Vec<String>) -> Finding {
        // The shared sample is a Perl finding; only the fields the Python
        // headline reads are replaced.
        let mut finding = sample_finding();
        finding.language = Some(LanguageId::Python);
        finding.related_tests = rows;
        finding.evidence = evidence;
        finding
    }

    fn python_row(file: &str, name: &str, line: usize) -> RelatedTest {
        let mut row = test_with(None, None);
        row.file = PathBuf::from(file);
        row.name = name.to_string();
        row.line = line;
        row
    }

    fn changed_stamp(file: &str, line: usize) -> String {
        format!(
            "{}{file}:{line}",
            crate::domain::RELATED_TEST_CHANGED_IN_DIFF_PREFIX
        )
    }

    /// #14027: a same-strength row in a test file the diff changed leads the
    /// Python headline over an untouched first row.
    #[test]
    fn python_headline_prefers_a_row_in_a_changed_test_file() {
        let rows = vec![
            python_row("tests/test_i18n.py", "test_naturaldelta", 135),
            python_row("tests/test_time.py", "test_naturaldelta", 140),
        ];
        let finding = python_finding(rows, vec![changed_stamp("tests/test_time.py", 140)]);
        let pick = headline_related_test_for_finding(&finding);
        assert_eq!(
            pick.map(|t| t.file.display().to_string()),
            Some("tests/test_time.py".to_string())
        );
        assert_eq!(pick.map(|t| t.line), Some(140));
    }

    /// #14027 negative: no changed row (or a stamp that names no row) keeps
    /// the first row.
    #[test]
    fn python_headline_keeps_the_first_row_without_a_changed_row() {
        let rows = vec![
            python_row("tests/test_i18n.py", "test_naturaldelta", 135),
            python_row("tests/test_time.py", "test_naturaldelta", 140),
        ];
        let plain = python_finding(rows.clone(), Vec::new());
        assert_eq!(
            headline_related_test_for_finding(&plain).map(|t| t.line),
            Some(135)
        );
        let stale = python_finding(rows, vec![changed_stamp("tests/test_time.py", 999)]);
        assert_eq!(
            headline_related_test_for_finding(&stale).map(|t| t.line),
            Some(135)
        );
    }

    /// #14027 tie: several changed rows resolve to the first of them in row
    /// order, and a changed row of another strength never displaces the first
    /// row's tier.
    #[test]
    fn python_headline_ties_and_strength_tiers_stay_deterministic() {
        let rows = vec![
            python_row("tests/test_a.py", "a", 1),
            python_row("tests/test_b.py", "b", 2),
            python_row("tests/test_c.py", "c", 3),
        ];
        let both = vec![
            changed_stamp("tests/test_c.py", 3),
            changed_stamp("tests/test_b.py", 2),
        ];
        let finding = python_finding(rows.clone(), both);
        assert_eq!(
            headline_related_test_for_finding(&finding).map(|t| t.name.as_str()),
            Some("b")
        );
        let mut weaker = rows;
        weaker[1].oracle_strength = OracleStrength::Weak;
        let finding = python_finding(weaker, vec![changed_stamp("tests/test_b.py", 2)]);
        assert_eq!(
            headline_related_test_for_finding(&finding).map(|t| t.name.as_str()),
            Some("a")
        );
    }

    /// #14483: the headline anchor is the first row of the best observation
    /// tier. A listed-first row that cannot observe the change gives way to
    /// one that can, a `no_call_path` row ranks below both, and a Python
    /// changed-file stamp never pulls the headline back to a row of a worse
    /// tier.
    #[test]
    fn headline_anchors_on_the_first_row_that_can_observe_the_change() {
        let mut rows = vec![
            python_row("tests/test_a.py", "a", 1),
            python_row("tests/test_b.py", "b", 2),
            python_row("tests/test_c.py", "c", 3),
        ];
        rows[0].miss = Some(RelatedTestMiss::NoCallPath);
        rows[1].miss = Some(RelatedTestMiss::AssertionNotObserving);
        let mut rust = python_finding(rows.clone(), Vec::new());
        rust.language = Some(LanguageId::Rust);
        assert_eq!(
            headline_related_test_for_finding(&rust).map(|t| t.name.as_str()),
            Some("c")
        );
        // The tier reads only the recorded miss, never the relation: a row
        // linked by file location may still reach the owner through a helper.
        // `no_assertion` ranks with the observing rows (a reaching test is
        // where the missing assertion goes), ahead of `assertion_not_observing`.
        let mut located = rust.clone();
        located.related_tests[1].relation_reason = Some(RelationReason::SameTestFile);
        located.related_tests[1].miss = Some(RelatedTestMiss::NoAssertion);
        located.related_tests[2].miss = Some(RelatedTestMiss::AssertionNotObserving);
        assert_eq!(
            headline_related_test_for_finding(&located).map(|t| t.name.as_str()),
            Some("b")
        );
        // An unknown-edge miss ranks with the observing rows too.
        let mut unknown = rust.clone();
        unknown.related_tests[2].miss = Some(RelatedTestMiss::ObservationUnconfirmed);
        assert_eq!(
            headline_related_test_for_finding(&unknown).map(|t| t.name.as_str()),
            Some("c")
        );
        rust.related_tests.truncate(2);
        assert_eq!(
            headline_related_test_for_finding(&rust).map(|t| t.name.as_str()),
            Some("b")
        );
        let stamped = python_finding(rows.clone(), vec![changed_stamp("tests/test_b.py", 2)]);
        assert_eq!(
            headline_related_test_for_finding(&stamped).map(|t| t.name.as_str()),
            Some("c")
        );
        // Control: with no recorded miss the listed-first row leads again.
        for row in &mut rows {
            row.miss = None;
        }
        rust.related_tests = rows;
        assert_eq!(
            headline_related_test_for_finding(&rust).map(|t| t.name.as_str()),
            Some("a")
        );
    }

    fn support(value: &str) -> RelatedTestMissSupport {
        RelatedTestMissSupport {
            value: value.to_string(),
            flow_sink: None,
        }
    }

    fn row_named(
        name: &str,
        miss: RelatedTestMiss,
        miss_support: Option<RelatedTestMissSupport>,
    ) -> RelatedTest {
        RelatedTest {
            name: name.to_string(),
            miss_support,
            ..test_with(Some(miss), None)
        }
    }

    fn reason(test: &RelatedTest, family: &ProbeFamily) -> Option<String> {
        related_test_miss_reason(test, family)
    }

    // #13037 review: a weak row whose assertion compares a value with its
    // own copy says what static analysis did not establish, not that the
    // assertion is too weak; another weak row keeps the generic sentence.
    #[test]
    fn self_comparison_weak_row_says_not_established() {
        let mut copy = test_with(Some(RelatedTestMiss::WeakAssertion), None);
        copy.oracle = Some("assert_eq!(b.0, b.0.clone());".to_string());
        let text = reason(&copy, &ProbeFamily::CallDeletion).unwrap_or_default();
        assert_eq!(text, SELF_COMPARISON_NOT_ESTABLISHED);
        assert!(!text.contains("too weak"), "{text}");

        let mut is_ok = test_with(Some(RelatedTestMiss::WeakAssertion), None);
        is_ok.oracle = Some("assert!(add(&mut v, 1).is_ok());".to_string());
        assert_eq!(
            reason(&is_ok, &ProbeFamily::CallDeletion).as_deref(),
            Some("assertion too weak to tell the old behavior from the new")
        );
    }

    #[test]
    fn an_inert_row_names_its_construct_only_from_its_own_support() {
        let family = ProbeFamily::ReturnValue;
        assert_eq!(
            reason(
                &row_named(
                    "loops",
                    RelatedTestMiss::AssertionInert,
                    Some(support("a `for` loop, which may run zero times")),
                ),
                &family,
            )
            .as_deref(),
            Some(
                "assertion inert: this test's assertion is inside a `for` loop, which may run zero times"
            )
        );
        // Without row-owned support the generic sentence stays.
        assert_eq!(
            reason(
                &row_named("loops", RelatedTestMiss::AssertionInert, None),
                &family
            )
            .as_deref(),
            Some(
                "assertion inert: this test's assertion has a shape that can keep it from running as a standard check here"
            )
        );
    }

    #[test]
    fn a_test_without_a_recorded_miss_gets_no_reason() {
        let mut test = test_with(None, None);
        // Support without a miss is not rendered.
        test.miss_support = Some(support("len == 0"));
        assert_eq!(reason(&test, &ProbeFamily::Predicate), None);
    }

    #[test]
    fn shared_wording_stays_language_neutral() -> Result<(), String> {
        let mut test = test_with(Some(RelatedTestMiss::AssertionNotCredited), None);
        let credited = related_test_miss_reason(&test, &ProbeFamily::ReturnValue)
            .ok_or("assertion_not_credited rendered no reason")?;
        assert!(!credited.contains("macro"), "{credited}");
        test.miss = Some(RelatedTestMiss::NoCallPath);
        test.relation_reason = None;
        let path = related_test_miss_reason(&test, &ProbeFamily::ReturnValue)
            .ok_or("no_call_path rendered no reason")?;
        assert!(!path.contains("found"), "{path}");
        assert!(path.starts_with("no established call path"), "{path}");
        Ok(())
    }

    #[test]
    fn each_miss_names_a_checkable_fact() {
        let cases = [
            (
                RelatedTestMiss::NoCallPath,
                Some(RelationReason::SameTestFile),
                "no established call path to the changed code; linked by file location only",
            ),
            (
                RelatedTestMiss::NoCallPath,
                Some(RelationReason::DirectOwnerCall),
                "no established call path to the changed code",
            ),
            (RelatedTestMiss::NoAssertion, None, "has no assertion"),
            (
                RelatedTestMiss::AssertionNotObserving,
                None,
                "asserts, but not on the changed value",
            ),
            (
                RelatedTestMiss::WeakAssertion,
                None,
                "assertion too weak to tell the old behavior from the new",
            ),
            (
                RelatedTestMiss::MissingInput,
                None,
                "no test input reaches `len == 0`",
            ),
            (
                RelatedTestMiss::ObservationUnconfirmed,
                None,
                "ripr could not confirm that this assertion observes the changed behavior",
            ),
        ];
        for (miss, relation, expected) in cases {
            let mut test = test_with(Some(miss), relation);
            test.miss_support = Some(support("len == 0"));
            assert_eq!(
                reason(&test, &ProbeFamily::Predicate).as_deref(),
                Some(expected),
                "{miss:?}"
            );
        }
    }

    /// #10040: a TypeScript or JavaScript row renders the hedged "seen"
    /// wording for every family, while the same miss on a Rust or Python row
    /// keeps the absolute wording byte for byte.
    #[test]
    fn missing_input_wording_is_language_aware() {
        let cases = [
            (
                ProbeFamily::Predicate,
                Some("len == 0"),
                "no input this test passes was seen reaching `len == 0`",
                "no test input reaches `len == 0`",
            ),
            (
                ProbeFamily::ReturnValue,
                Some("len == 0"),
                "no input this test passes was seen reaching `len == 0`",
                "no test input reaches `len == 0`",
            ),
            (
                ProbeFamily::SideEffect,
                Some("save()"),
                "no input this test passes was seen entering `save()`",
                "no test input enters `save()`",
            ),
            (
                ProbeFamily::MatchArm,
                Some("Op::Ge"),
                "no input this test passes was seen selecting arm `Op::Ge =>`",
                "no test input selects arm `Op::Ge =>`",
            ),
            (
                ProbeFamily::Predicate,
                None,
                "no input this test passes was seen reaching the changed boundary",
                "no test input reaches the changed boundary",
            ),
        ];
        for (family, value, script, absolute) in cases {
            for (file, expected) in [
                ("test/parse.test.ts", script),
                ("src/__tests__/parse.spec.tsx", script),
                ("tests/parse.test.js", script),
                ("tests/test_parse.py", absolute),
                ("tests/parse.rs", absolute),
            ] {
                let mut row = row_named("t", RelatedTestMiss::MissingInput, value.map(support));
                row.file = PathBuf::from(file);
                assert_eq!(
                    reason(&row, &family).as_deref(),
                    Some(expected),
                    "{file} {family:?}"
                );
            }
        }
    }

    /// Control 1: two rows, two predicate facts, each renders its own.
    #[test]
    fn two_rows_with_different_boundaries_each_render_their_own() {
        let a = row_named(
            "a",
            RelatedTestMiss::MissingInput,
            Some(support("amount == threshold")),
        );
        let b = row_named(
            "b",
            RelatedTestMiss::MissingInput,
            Some(support("qty == limit")),
        );
        assert_eq!(
            reason(&a, &ProbeFamily::Predicate).as_deref(),
            Some("no test input reaches `amount == threshold`")
        );
        assert_eq!(
            reason(&b, &ProbeFamily::Predicate).as_deref(),
            Some("no test input reaches `qty == limit`")
        );
    }

    /// Controls 2, 3, 6 and 10: a row without its own support never borrows
    /// the finding-wide fact that sits beside it.
    #[test]
    fn a_row_without_support_renders_generic_wording_not_a_finding_wide_fact() {
        let mut finding = sample_finding();
        finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
            value: "amount == threshold".to_string(),
            reason: "no related test passes the boundary".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Boundary,
            drafted_boundary: None,
        }];
        let owner = row_named(
            "misses",
            RelatedTestMiss::MissingInput,
            Some(support("amount == threshold")),
        );
        let bystander = row_named("hits", RelatedTestMiss::MissingInput, None);
        let family = &finding.probe.family;
        assert_eq!(
            reason(&owner, family).as_deref(),
            Some("no test input reaches `amount == threshold`")
        );
        for family in [&ProbeFamily::Predicate, &ProbeFamily::ReturnValue] {
            assert_eq!(
                reason(&bystander, family).as_deref(),
                Some("no test input reaches the changed boundary")
            );
        }
        let exact = row_named("exact", RelatedTestMiss::MissingExactAssertion, None);
        assert_eq!(
            reason(&exact, &ProbeFamily::ErrorPath).as_deref(),
            Some("no assertion pins the exact changed value")
        );
    }

    /// Control 4: a wrong-owner fact in the finding-wide list is ignored; the
    /// row renders its own support.
    #[test]
    fn a_wrong_owner_finding_wide_fact_is_ignored() {
        let mut finding = sample_finding();
        finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
            value: "other == wrong".to_string(),
            reason: "another row's fact".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Boundary,
            drafted_boundary: None,
        }];
        let row = row_named(
            "mine",
            RelatedTestMiss::MissingExactAssertion,
            Some(support("CalcError::TooLarge")),
        );
        assert_eq!(
            reason(&row, &finding.probe.family).as_deref(),
            Some("no assertion pins `CalcError::TooLarge`")
        );
    }

    /// Control 5: wording follows the typed family, not punctuation in the
    /// support value.
    #[test]
    fn wording_follows_the_typed_family_not_equality_punctuation() {
        let row = row_named(
            "r",
            RelatedTestMiss::MissingInput,
            Some(support("if x == 10")),
        );
        assert_eq!(
            reason(&row, &ProbeFamily::SideEffect).as_deref(),
            Some("no test input enters `if x == 10`")
        );
        assert_eq!(
            reason(&row, &ProbeFamily::CallDeletion).as_deref(),
            Some("no test input enters `if x == 10`")
        );
        // A family with no input reading never treats ` == ` as a boundary.
        for family in [
            ProbeFamily::ErrorPath,
            ProbeFamily::FieldConstruction,
            ProbeFamily::StaticUnknown,
        ] {
            assert_eq!(
                reason(&row, &family).as_deref(),
                Some("no test input reaches the changed boundary"),
                "{family:?}"
            );
        }
        // An exact-assertion value containing ` == ` is still pinned, not
        // read as an input boundary.
        let exact = row_named(
            "e",
            RelatedTestMiss::MissingExactAssertion,
            Some(support("out.total == 5")),
        );
        assert_eq!(
            reason(&exact, &ProbeFamily::FieldConstruction).as_deref(),
            Some("no assertion pins `out.total == 5`")
        );
    }

    #[test]
    fn an_unselected_arm_miss_names_the_arm_as_a_missing_input() {
        let row = row_named(
            "r",
            RelatedTestMiss::MissingInput,
            Some(support("Kind::Beta")),
        );
        assert_eq!(
            reason(&row, &ProbeFamily::MatchArm).as_deref(),
            Some("no test input selects arm `Kind::Beta =>`")
        );
    }

    /// Control 7: the reason follows the row, not its position.
    #[test]
    fn row_order_does_not_move_support_between_tests() {
        let mut rows = vec![
            row_named("a", RelatedTestMiss::MissingInput, Some(support("a == 1"))),
            row_named("b", RelatedTestMiss::MissingInput, Some(support("b == 2"))),
            row_named("c", RelatedTestMiss::MissingInput, None),
        ];
        let render = |rows: &[RelatedTest]| {
            let mut out: Vec<(String, Option<String>)> = rows
                .iter()
                .map(|row| (row.name.clone(), reason(row, &ProbeFamily::Predicate)))
                .collect();
            out.sort();
            out
        };
        let forward = render(&rows);
        rows.reverse();
        assert_eq!(render(&rows), forward);
        rows.swap(0, 1);
        assert_eq!(render(&rows), forward);
    }

    /// Control 8: support ownership survives a serde round trip, and legacy
    /// artifacts without the field deserialize to `None`.
    #[test]
    fn support_survives_serialization_and_legacy_artifacts_stay_absent() -> Result<(), String> {
        let row = row_named(
            "r",
            RelatedTestMiss::MissingInput,
            Some(RelatedTestMissSupport {
                value: "amount == threshold".to_string(),
                flow_sink: None,
            }),
        );
        let json = serde_json::to_value(&row).map_err(|error| error.to_string())?;
        assert_eq!(json["miss"], "missing_input");
        assert_eq!(json["miss_support"]["value"], "amount == threshold");
        assert!(json["miss_support"].get("flow_sink").is_none());
        let back: RelatedTest =
            serde_json::from_value(json.clone()).map_err(|error| error.to_string())?;
        assert_eq!(back, row);
        let mut legacy = json;
        legacy
            .as_object_mut()
            .ok_or("row is an object")?
            .remove("miss_support");
        let legacy: RelatedTest =
            serde_json::from_value(legacy).map_err(|error| error.to_string())?;
        assert_eq!(legacy.miss_support, None);
        assert_eq!(
            reason(&legacy, &ProbeFamily::Predicate).as_deref(),
            Some("no test input reaches the changed boundary")
        );
        // A row with no support omits the field entirely.
        let bare = serde_json::to_value(row_named("b", RelatedTestMiss::MissingInput, None))
            .map_err(|error| error.to_string())?;
        assert!(bare.get("miss_support").is_none());
        Ok(())
    }

    /// #5564: `from_fact` copies the fact's own sink; two rows keep their
    /// own sinks (no donation) and the sink survives serde.
    #[test]
    fn support_carries_its_own_sink_per_row_and_round_trips() -> Result<(), String> {
        use crate::domain::{FlowSinkFact, FlowSinkKind};
        let fact = |value: &str, text: &str, line: usize| {
            MissingDiscriminatorFact::equality_spelled(
                value.to_string(),
                "r".to_string(),
                Some(FlowSinkFact {
                    kind: FlowSinkKind::ReturnValue,
                    text: text.to_string(),
                    line,
                    owner: None,
                }),
            )
        };
        let fact_a = fact("a == 1", "return a", 3);
        let fact_b = fact("b == 2", "return b", 9);
        let a = row_named(
            "a",
            RelatedTestMiss::MissingInput,
            Some(RelatedTestMissSupport::from_fact(&fact_a)),
        );
        let b = row_named(
            "b",
            RelatedTestMiss::MissingInput,
            Some(RelatedTestMissSupport::from_fact(&fact_b)),
        );
        let sink = |row: &RelatedTest| row.miss_support.as_ref().and_then(|s| s.flow_sink.clone());
        assert_eq!(sink(&a), fact_a.flow_sink);
        assert_eq!(sink(&b), fact_b.flow_sink);
        assert_ne!(sink(&a), sink(&b));
        for row in [&a, &b] {
            let json = serde_json::to_value(row).map_err(|e| e.to_string())?;
            assert!(json["miss_support"]["flow_sink"].is_object());
            let back: RelatedTest = serde_json::from_value(json).map_err(|e| e.to_string())?;
            assert_eq!(&back, row);
        }
        Ok(())
    }

    #[test]
    fn probe_family_wire_tokens_round_trip() {
        for family in [
            ProbeFamily::Predicate,
            ProbeFamily::ReturnValue,
            ProbeFamily::ErrorPath,
            ProbeFamily::CallDeletion,
            ProbeFamily::FieldConstruction,
            ProbeFamily::SideEffect,
            ProbeFamily::MatchArm,
            ProbeFamily::StaticUnknown,
        ] {
            assert_eq!(ProbeFamily::from_wire(family.as_str()), Some(family));
        }
        assert_eq!(ProbeFamily::from_wire("nope"), None);
    }

    #[test]
    fn only_an_unconfirmed_observation_drops_the_misses_label() {
        let established = [
            RelatedTestMiss::NoCallPath,
            RelatedTestMiss::NoAssertion,
            RelatedTestMiss::AssertionNotObserving,
            RelatedTestMiss::AssertionNotCredited,
            RelatedTestMiss::WeakAssertion,
            RelatedTestMiss::MissingInput,
            RelatedTestMiss::MissingExactAssertion,
        ];
        for miss in established {
            assert_eq!(
                related_test_miss_label(&test_with(Some(miss), None)),
                "misses",
                "{miss:?}"
            );
        }
        assert_eq!(
            related_test_miss_label(&test_with(
                Some(RelatedTestMiss::ObservationUnconfirmed),
                None
            )),
            "unconfirmed"
        );
    }

    /// #5510: packet-backed Perl findings through every report surface this
    /// module's callers own. The findings come from frozen packets through
    /// the production Perl mapper (`analysis::perl_*` test exports).
    #[cfg(feature = "lang-perl")]
    mod perl_packet {
        use super::*;
        use crate::domain::Finding;

        fn report_with(findings: Vec<Finding>) -> crate::app::CheckOutput {
            crate::app::CheckOutput {
                value_origins: Default::default(),
                harness_projections: Vec::new(),
                schema_version: "0.2".to_string(),
                tool: "ripr".to_string(),
                mode: crate::app::Mode::Draft,
                root: PathBuf::from("."),
                base: None,
                summary: crate::domain::Summary::default(),
                findings,
                preview_language_advisories: Vec::new(),
                language_runs: Vec::new(),
                no_scope_provided: false,
                unanalyzed_working_tree: false,
                untracked_working_tree_source_paths: Vec::new(),
                ignored_working_tree_source_paths: Vec::new(),
                suppression: None,
                analysis_outcome: None,
                partial_scope: None,
                unlinked_python_tests: None,
                file_fact_cache: None,
                owner_opt_outs: Vec::new(),
                analyzed_revisions: None,
            }
        }

        /// The JSON row named `name` among `rows`.
        fn json_row<'a>(
            rows: &'a serde_json::Value,
            name: &str,
        ) -> Result<&'a serde_json::Map<String, serde_json::Value>, String> {
            rows.as_array()
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_object)
                .find(|row| row.get("name").and_then(serde_json::Value::as_str) == Some(name))
                .ok_or_else(|| format!("no JSON row for `{name}` in {rows}"))
        }

        /// The one line of `text` that names `name` and starts with `prefix`.
        fn line_naming<'a>(text: &'a str, prefix: &str, name: &str) -> Result<&'a str, String> {
            let mut lines = text
                .lines()
                .filter(|line| line.trim_start().starts_with(prefix) && line.contains(name));
            match (lines.next(), lines.next()) {
                (Some(line), None) => Ok(line),
                _ => Err(format!(
                    "expected one `{prefix}` line for `{name}` in:\n{text}"
                )),
            }
        }

        /// Surface parity: the finding rows, the check JSON, the context
        /// packet, `human-full` and `ripr explain` carry the same row, token
        /// and shared sentence; the advisory row carries none. The human
        /// digest, LSP and MCP checks sit beside their private projections.
        #[test]
        fn perl_packet_backed_rows_agree_across_report_surfaces() -> Result<(), String> {
            let finding = crate::analysis::perl_direct_and_advisory_finding()?;
            let [direct, advisory] = finding.related_tests.as_slice() else {
                return Err(format!("expected two rows: {:?}", finding.related_tests));
            };
            assert_eq!(direct.miss, Some(RelatedTestMiss::ObservationUnconfirmed));
            assert_eq!(advisory.miss, None);
            let why = related_test_miss_reason(direct, &finding.probe.family)
                .ok_or("the direct row should have a reason")?;
            assert_eq!(
                related_test_miss_reason(advisory, &finding.probe.family),
                None
            );
            let label = related_test_miss_label(direct);
            let output = report_with(vec![finding.clone()]);

            let json: serde_json::Value =
                serde_json::from_str(&crate::output::json::render(&output))
                    .map_err(|error| format!("parse check JSON: {error}"))?;
            let context: serde_json::Value =
                serde_json::from_str(&crate::output::json::render_context_packet(
                    &finding,
                    8,
                    &crate::config::RiprConfig::default(),
                    std::path::Path::new("."),
                ))
                .map_err(|error| format!("parse context packet: {error}"))?;
            for rows in [
                &json["findings"][0]["related_tests"],
                &context["related_tests"],
            ] {
                let row = json_row(rows, &direct.name)?;
                assert_eq!(
                    row.get("miss").and_then(serde_json::Value::as_str),
                    Some("observation_unconfirmed")
                );
                assert_eq!(
                    row.get("why").and_then(serde_json::Value::as_str),
                    Some(why.as_str())
                );
                let row = json_row(rows, &advisory.name)?;
                assert!(!row.contains_key("miss") && !row.contains_key("why"));
            }

            let full = crate::render_check(&output, &crate::OutputFormat::HumanFull)?;
            let explain = crate::output::human::render_finding_with_context_command(
                &finding,
                &crate::config::RiprConfig::default(),
                "ripr explain probe",
                std::path::Path::new("."),
            );
            let (evidence, verdict) = explain
                .split_once("Why this verdict")
                .ok_or("explain should add the verdict section")?;
            // The verdict block keeps the label and points at the Evidence
            // rows (which carry the shared sentence) instead of repeating it.
            for (text, prefix, expected_suffix) in [
                (full.as_str(), "- related test", format!("; {label}: {why}")),
                (evidence, "- related test", format!("; {label}: {why}")),
                (
                    verdict,
                    "- t/app.t",
                    format!(": {label} (see Evidence above)"),
                ),
            ] {
                let line = line_naming(text, prefix, &direct.name)?;
                assert!(line.ends_with(&expected_suffix), "{line}");
                let line = line_naming(text, prefix, &advisory.name)?;
                assert!(
                    !line.contains(&why) && !line.contains(&format!("{label}:")),
                    "{line}"
                );
            }
            Ok(())
        }

        /// Verdict invariance, consumer side: across the packet-backed
        /// matrix, clearing every row's miss leaves each projected decision
        /// unchanged — the check JSON and context packet once `miss`/`why`
        /// are dropped, the diagnostic witness (fix site), preview
        /// actionability and card, the reconciled next step, the oracle rows,
        /// and `human-full` once the shared reason suffix is removed. This
        /// proves these consumers do not read `miss`; strict actionability
        /// reads the packet, not the finding, and is not covered here. The
        /// producer side is the Perl test
        /// `perl_related_test_miss_is_the_only_field_the_rule_writes`.
        #[test]
        fn perl_packet_backed_miss_changes_no_projected_decision() -> Result<(), String> {
            fn without_miss_keys(value: &mut serde_json::Value) {
                match value {
                    serde_json::Value::Object(map) => {
                        map.remove("miss");
                        map.remove("why");
                        map.values_mut().for_each(without_miss_keys);
                    }
                    serde_json::Value::Array(items) => items.iter_mut().for_each(without_miss_keys),
                    _ => {}
                }
            }
            fn decisions(finding: &Finding) -> Result<String, String> {
                let mut report: serde_json::Value =
                    serde_json::from_str(&crate::output::json::render(&report_with(vec![
                        finding.clone(),
                    ])))
                    .map_err(|error| format!("parse check JSON: {error}"))?;
                without_miss_keys(&mut report);
                let mut context: serde_json::Value =
                    serde_json::from_str(&crate::output::json::render_context_packet(
                        finding,
                        8,
                        &crate::config::RiprConfig::default(),
                        std::path::Path::new("."),
                    ))
                    .map_err(|error| format!("parse context packet: {error}"))?;
                without_miss_keys(&mut context);
                // The currentness-filtered projections (#6586): SARIF results,
                // GitHub annotations and the diff badge only see
                // candidate-current findings.
                let output = report_with(vec![finding.clone()]);
                let config = crate::config::RiprConfig::default();
                let mut sarif: serde_json::Value = serde_json::from_str(
                    &crate::output::sarif::render_findings_sarif(&output, &config, &[]),
                )
                .map_err(|error| format!("parse SARIF: {error}"))?;
                without_miss_keys(&mut sarif);
                Ok(format!(
                    "{report}\n{context}\n{sarif}\n{}\n{:?}\n{:?}\n{:?}\n{:?}\n{}\n{:?}",
                    crate::output::github::render_with_config(&output, &config),
                    crate::output::badge::ripr_badge_summary(
                        &output,
                        crate::output::badge::BadgePolicy::default()
                    ),
                    crate::domain::DiagnosticWitness::from_finding(finding),
                    crate::output::preview_actionability::preview_actionability_for(finding),
                    crate::output::perl_preview_card::perl_preview_card_json(finding),
                    crate::output::next_step::reconcile_next_step(finding),
                    finding
                        .oracle_related_tests()
                        .map(|test| &test.name)
                        .collect::<Vec<_>>(),
                ))
            }
            let mut explained_rows = 0;
            // Every matrix finding is checked as the fixture-only unknown and
            // as the candidate-current finding an observed change produces.
            let findings = crate::analysis::perl_miss_matrix_findings()?;
            let current = findings.iter().cloned().map(|mut finding| {
                finding.source_currentness = crate::domain::SourceCurrentness::CandidateCurrent;
                finding
            });
            let findings = findings
                .clone()
                .into_iter()
                .chain(current)
                .collect::<Vec<_>>();
            for finding in findings {
                let mut cleared = finding.clone();
                for row in &mut cleared.related_tests {
                    row.miss = None;
                }
                assert_eq!(decisions(&finding)?, decisions(&cleared)?);
                // Not vacuous: the currentness-filtered SARIF projection emits a
                // result exactly for the candidate-current copies.
                let sarif: serde_json::Value =
                    serde_json::from_str(&crate::output::sarif::render_findings_sarif(
                        &report_with(vec![finding.clone()]),
                        &crate::config::RiprConfig::default(),
                        &[],
                    ))
                    .map_err(|error| format!("parse SARIF: {error}"))?;
                let results = sarif["runs"][0]["results"]
                    .as_array()
                    .map_or(0, |results| results.len());
                assert_eq!(results > 0, finding.is_candidate_actionable(), "{sarif}");

                let mut full = crate::output::human::render_finding(&finding);
                for row in &finding.related_tests {
                    if let Some(why) = related_test_miss_reason(row, &finding.probe.family) {
                        explained_rows += 1;
                        full =
                            full.replace(&format!("; {}: {why}", related_test_miss_label(row)), "");
                    }
                }
                assert_eq!(full, crate::output::human::render_finding(&cleared));
            }
            // Not vacuous: five of the six findings carry one explained row,
            // checked under both currentness values.
            assert_eq!(explained_rows, 10);
            Ok(())
        }
    }

    /// #5496: production-classified Python findings through every report
    /// surface this module's callers own.
    #[cfg(feature = "lang-python")]
    mod python_production {
        use super::*;

        fn report_with(findings: Vec<crate::domain::Finding>) -> crate::app::CheckOutput {
            crate::app::CheckOutput {
                value_origins: Default::default(),
                harness_projections: Vec::new(),
                schema_version: "0.2".to_string(),
                tool: "ripr".to_string(),
                mode: crate::app::Mode::Draft,
                root: PathBuf::from("."),
                base: None,
                summary: crate::domain::Summary::default(),
                findings,
                preview_language_advisories: Vec::new(),
                language_runs: Vec::new(),
                no_scope_provided: false,
                unanalyzed_working_tree: false,
                untracked_working_tree_source_paths: Vec::new(),
                ignored_working_tree_source_paths: Vec::new(),
                suppression: None,
                analysis_outcome: None,
                partial_scope: None,
                unlinked_python_tests: None,
                file_fact_cache: None,
                owner_opt_outs: Vec::new(),
                analyzed_revisions: None,
            }
        }

        fn json_row<'a>(
            rows: &'a serde_json::Value,
            name: &str,
        ) -> Result<&'a serde_json::Map<String, serde_json::Value>, String> {
            rows.as_array()
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_object)
                .find(|row| row.get("name").and_then(serde_json::Value::as_str) == Some(name))
                .ok_or_else(|| format!("no JSON row for `{name}` in {rows}"))
        }

        fn line_naming<'a>(text: &'a str, prefix: &str, name: &str) -> Result<&'a str, String> {
            let mut lines = text
                .lines()
                .filter(|line| line.trim_start().starts_with(prefix) && line.contains(name));
            match (lines.next(), lines.next()) {
                (Some(line), None) => Ok(line),
                _ => Err(format!(
                    "expected one `{prefix}` line for `{name}` in:\n{text}"
                )),
            }
        }

        #[test]
        fn python_production_rows_agree_across_report_surfaces() -> Result<(), String> {
            let finding = crate::analysis::python_direct_and_advisory_finding()?;
            let explained = finding
                .related_tests
                .iter()
                .find(|row| row.miss.is_some())
                .ok_or("expected one explained row")?;
            let withheld = finding
                .related_tests
                .iter()
                .find(|row| row.miss.is_none())
                .ok_or("expected one withheld row")?;
            let why = related_test_miss_reason(explained, &finding.probe.family)
                .ok_or("the explained row should have a reason")?;
            assert_eq!(
                related_test_miss_reason(withheld, &finding.probe.family),
                None
            );
            let label = related_test_miss_label(explained);
            let output = report_with(vec![finding.clone()]);

            let json: serde_json::Value =
                serde_json::from_str(&crate::output::json::render(&output))
                    .map_err(|error| format!("parse check JSON: {error}"))?;
            let context: serde_json::Value =
                serde_json::from_str(&crate::output::json::render_context_packet(
                    &finding,
                    8,
                    &crate::config::RiprConfig::default(),
                    std::path::Path::new("."),
                ))
                .map_err(|error| format!("parse context packet: {error}"))?;
            for rows in [
                &json["findings"][0]["related_tests"],
                &context["related_tests"],
            ] {
                let row = json_row(rows, &explained.name)?;
                let miss_token = explained
                    .miss
                    .ok_or("explained row should carry a miss token")?
                    .as_str();
                assert_eq!(
                    row.get("miss").and_then(serde_json::Value::as_str),
                    Some(miss_token)
                );
                assert_eq!(
                    row.get("why").and_then(serde_json::Value::as_str),
                    Some(why.as_str())
                );
                let row = json_row(rows, &withheld.name)?;
                assert!(!row.contains_key("miss") && !row.contains_key("why"));
            }

            let full = crate::render_check(&output, &crate::OutputFormat::HumanFull)?;
            let explain = crate::output::human::render_finding_with_context_command(
                &finding,
                &crate::config::RiprConfig::default(),
                "ripr explain probe",
                std::path::Path::new("."),
            );
            let (evidence, verdict) = explain
                .split_once("Why this verdict")
                .ok_or("explain should add the verdict section")?;
            for (text, prefix, separator) in [
                (full.as_str(), "- related test", "; "),
                (evidence, "- related test", "; "),
            ] {
                let line = line_naming(text, prefix, &explained.name)?;
                assert!(
                    line.ends_with(&format!("{separator}{label}: {why}")),
                    "{line}"
                );
                let line = line_naming(text, prefix, &withheld.name)?;
                assert!(
                    !line.contains(&why) && !line.contains(&format!("{label}:")),
                    "{line}"
                );
            }
            // #13307: the explain verdict block keeps the verdict label and
            // points at the Evidence row instead of re-listing the reason
            // there; the Evidence section above still carries `{label}: {why}`.
            {
                let line = line_naming(verdict, "- tests/test_subject.py", &explained.name)?;
                assert!(
                    line.ends_with(&format!(": {label} (see Evidence above)")),
                    "{line}"
                );
                let line = line_naming(verdict, "- tests/test_subject.py", &withheld.name)?;
                assert!(
                    !line.contains(&why) && !line.contains(&format!("{label}:")),
                    "{line}"
                );
            }
            Ok(())
        }

        #[test]
        fn python_production_miss_changes_no_projected_decision() -> Result<(), String> {
            use crate::domain::Finding;

            fn without_miss_keys(value: &mut serde_json::Value) {
                match value {
                    serde_json::Value::Object(map) => {
                        map.remove("miss");
                        map.remove("why");
                        map.values_mut().for_each(without_miss_keys);
                    }
                    serde_json::Value::Array(items) => items.iter_mut().for_each(without_miss_keys),
                    _ => {}
                }
            }
            fn decisions(finding: &Finding) -> Result<String, String> {
                let output = report_with(vec![finding.clone()]);
                let config = crate::config::RiprConfig::default();
                let mut report: serde_json::Value =
                    serde_json::from_str(&crate::output::json::render(&output))
                        .map_err(|error| format!("parse check JSON: {error}"))?;
                without_miss_keys(&mut report);
                let mut context: serde_json::Value =
                    serde_json::from_str(&crate::output::json::render_context_packet(
                        finding,
                        8,
                        &config,
                        std::path::Path::new("."),
                    ))
                    .map_err(|error| format!("parse context packet: {error}"))?;
                without_miss_keys(&mut context);
                let mut sarif: serde_json::Value = serde_json::from_str(
                    &crate::output::sarif::render_findings_sarif(&output, &config, &[]),
                )
                .map_err(|error| format!("parse SARIF: {error}"))?;
                without_miss_keys(&mut sarif);
                Ok(format!(
                    "{report}\n{context}\n{sarif}\n{}\n{:?}\n{:?}\n{:?}\n{:?}\n{}\n{:?}",
                    crate::output::github::render_with_config(&output, &config),
                    crate::output::badge::ripr_badge_summary(
                        &output,
                        crate::output::badge::BadgePolicy::default()
                    ),
                    crate::domain::DiagnosticWitness::from_finding(finding),
                    crate::output::preview_actionability::preview_actionability_for(finding),
                    crate::output::python_repair_card::python_repair_card(finding),
                    crate::output::next_step::reconcile_next_step(finding),
                    finding
                        .oracle_related_tests()
                        .map(|test| &test.name)
                        .collect::<Vec<_>>(),
                ))
            }
            let mut explained_rows = 0;
            let findings = crate::analysis::python_miss_matrix_findings()?;
            let current = findings.iter().cloned().map(|mut finding| {
                finding.source_currentness = crate::domain::SourceCurrentness::CandidateCurrent;
                finding
            });
            let findings = findings
                .clone()
                .into_iter()
                .chain(current)
                .collect::<Vec<_>>();
            for finding in findings {
                let mut cleared = finding.clone();
                for row in &mut cleared.related_tests {
                    row.miss = None;
                    row.miss_support = None;
                }
                assert_eq!(decisions(&finding)?, decisions(&cleared)?);
                let mut full = crate::output::human::render_finding(&finding);
                for row in &finding.related_tests {
                    if let Some(why) = related_test_miss_reason(row, &finding.probe.family) {
                        explained_rows += 1;
                        full =
                            full.replace(&format!("; {}: {why}", related_test_miss_label(row)), "");
                    }
                }
                assert_eq!(full, crate::output::human::render_finding(&cleared));
            }
            assert!(explained_rows > 0, "matrix should explain at least one row");
            Ok(())
        }
    }
}
