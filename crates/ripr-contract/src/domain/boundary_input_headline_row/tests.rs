use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, ExposureClass, Finding, LanguageId, OracleKind,
    OracleStrength, Probe, ProbeFamily, ProbeId, RelatedTest, RelatedTestMiss, RelatedTestRole,
    RevealEvidence, RiprEvidence, SourceCurrentness, SourceLocation, StageEvidence, StageState,
    ValueContext, ValueFact,
};
use std::path::PathBuf;

const BELOW: &str = "assert_eq!(discounted_total(9_999), 9_999);";
const ABOVE: &str = "assert_eq!(discounted_total(10_001), 9_501);";
const AT: &str = "assert_eq!(discounted_total(10_000), 9_500);";

fn row(name: &str, line: usize, oracle: &str) -> RelatedTest {
    RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("tests/pricing.rs"),
        line,
        oracle: Some(oracle.to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: RelatedTestRole::Contributing,
    }
}

/// The three rows of the Rust starter example in producer order: the
/// boundary test is last.
fn rows() -> Vec<RelatedTest> {
    vec![
        row("above_threshold_is_discounted", 9, ABOVE),
        row("below_threshold_is_unchanged", 4, BELOW),
        row("exactly_at_threshold_is_discounted", 14, AT),
    ]
}

fn fact(line: usize, text: &str, value: &str, context: ValueContext) -> ValueFact {
    ValueFact {
        line,
        text: text.to_string(),
        value: value.to_string(),
        context,
    }
}

fn boundary_fact(line: usize, statement: &str) -> ValueFact {
    fact(
        line,
        &format!("{statement} | exact input subtotal = 10_000; constant T = 10_000"),
        "subtotal == T",
        ValueContext::FunctionArgument,
    )
}

fn finding(
    language: Option<LanguageId>,
    related_tests: Vec<RelatedTest>,
    observed_values: Vec<ValueFact>,
) -> Finding {
    let stage = || StageEvidence::new(StageState::Yes, Confidence::Medium, "fixture");
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "finding:boundary".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:boundary".to_string()),
            location: SourceLocation::new("src/lib.rs", 5, 5),
            owner: None,
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: None,
            expression: "subtotal >= T".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::Exposed,
        ripr: RiprEvidence {
            reach: stage(),
            infect: stage(),
            propagate: stage(),
            reveal: RevealEvidence {
                observe: stage(),
                discriminate: stage(),
            },
        },
        confidence: 1.0,
        evidence: Vec::new(),
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence {
            observed_values,
            missing_discriminators: Vec::new(),
        },
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests,
        recommended_next_step: None,
        language,
        language_status: None,
        owner_kind: None,
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: SourceCurrentness::CandidateCurrent,
        base_line: None,
        base_file: None,
    }
}

fn headline(finding: &Finding) -> Option<&str> {
    finding.headline_related_test().map(|row| row.name.as_str())
}

/// Plain `name = value` readings every row contributes.
fn plain_facts() -> Vec<ValueFact> {
    vec![
        fact(5, BELOW, "subtotal = 9_999", ValueContext::FunctionArgument),
        fact(
            10,
            ABOVE,
            "subtotal = 10_001",
            ValueContext::FunctionArgument,
        ),
        fact(15, AT, "subtotal = 10_000", ValueContext::FunctionArgument),
        fact(15, AT, "9_500", ValueContext::AssertionArgument),
    ]
}

#[test]
fn the_row_supplying_the_boundary_input_leads_equal_rust_rows() {
    for language in [None, Some(LanguageId::Rust)] {
        let mut facts = plain_facts();
        // Control: with only plain readings, producer order stands.
        assert_eq!(
            headline(&finding(language, rows(), facts.clone())),
            Some("above_threshold_is_discounted"),
            "{language:?}"
        );
        facts.push(boundary_fact(15, AT));
        assert_eq!(
            headline(&finding(language, rows(), facts)),
            Some("exactly_at_threshold_is_discounted"),
            "{language:?}"
        );
    }
    // A fact whose text is the bare statement names the same row.
    let bare = fact(15, AT, "subtotal == T", ValueContext::FunctionArgument);
    assert_eq!(
        headline(&finding(None, rows(), vec![bare])),
        Some("exactly_at_threshold_is_discounted")
    );
}

#[test]
fn a_fact_no_row_assertion_owns_keeps_producer_order() {
    let anchor = Some("above_threshold_is_discounted");
    for facts in [
        // The owner call sat in a `let`, not in a retained assertion.
        vec![boundary_fact(15, "let total = discounted_total(10_000);")],
        // A longer statement that merely starts with a row's assertion text.
        vec![fact(
            15,
            &format!("{AT} extra"),
            "subtotal == T",
            ValueContext::FunctionArgument,
        )],
        // The statement precedes the test that retains the same text.
        vec![boundary_fact(13, AT)],
        // An equality seen as an assertion argument is not a supplied input.
        vec![fact(
            15,
            AT,
            "subtotal == T",
            ValueContext::AssertionArgument,
        )],
    ] {
        assert_eq!(
            headline(&finding(None, rows(), facts.clone())),
            anchor,
            "{facts:?}"
        );
    }
}

#[test]
fn a_supplying_row_never_displaces_a_better_ranked_row() {
    // Weaker grade.
    let mut weaker = rows();
    weaker[2].oracle_strength = OracleStrength::Weak;
    // A recorded miss.
    let mut missed = rows();
    missed[2].miss = Some(RelatedTestMiss::AssertionNotObserving);
    // Listed only as an examined test.
    let mut examined = rows();
    examined[2].role = RelatedTestRole::ExaminedOnly;
    // No established call path.
    let mut pathless = rows();
    pathless[2].miss = Some(RelatedTestMiss::NoCallPath);
    for related in [weaker, missed, examined, pathless] {
        assert_eq!(
            headline(&finding(None, related, vec![boundary_fact(15, AT)])),
            Some("above_threshold_is_discounted")
        );
    }
}

#[test]
fn python_and_script_headlines_do_not_take_the_tie_break() {
    for language in [
        LanguageId::Python,
        LanguageId::TypeScript,
        LanguageId::JavaScript,
    ] {
        let facts = vec![boundary_fact(15, AT)];
        let with = finding(Some(language), rows(), facts);
        let without = finding(Some(language), rows(), Vec::new());
        assert_eq!(headline(&with), headline(&without), "{language:?}");
    }
}

#[test]
fn a_statement_two_rows_retain_decides_nothing() {
    // Both tests bind locals and assert with the same text; only the later
    // one binds the boundary. Its fact line follows both test starts.
    const SHARED: &str = "assert_eq!(discounted_total(n), expected);";
    let shared_rows = |second_strength| {
        let mut second = row("at_threshold_is_discounted", 10, SHARED);
        second.oracle_strength = second_strength;
        vec![row("above_threshold_is_discounted", 4, SHARED), second]
    };
    for strength in [OracleStrength::Strong, OracleStrength::Weak] {
        // A row with its own statement is listed first. The fact cannot say
        // which shared-text test it came from, so it must not move the
        // headline to the earlier one, which does not bind the boundary.
        let mut related = vec![row("below_threshold_is_unchanged", 20, BELOW)];
        related.extend(shared_rows(strength.clone()));
        assert_eq!(
            headline(&finding(None, related, vec![boundary_fact(13, SHARED)])),
            Some("below_threshold_is_unchanged"),
            "{strength:?}"
        );
    }
    // Control: a fact only one row can own (it precedes the second test)
    // still names that row, and a distinct statement still wins the tie.
    let mut distinct = shared_rows(OracleStrength::Strong);
    distinct.push(row("exactly_at_threshold_is_discounted", 16, AT));
    assert_eq!(
        headline(&finding(
            None,
            distinct,
            vec![boundary_fact(13, SHARED), boundary_fact(17, AT)]
        )),
        Some("exactly_at_threshold_is_discounted")
    );
}
