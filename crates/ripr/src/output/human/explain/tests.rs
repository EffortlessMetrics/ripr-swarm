#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::domain::DiscriminatorShape;
use crate::domain::{MissingDiscriminatorFact, OracleKind};
use crate::output::perl_gap_record_projection::tests::complete_perl_finding as sample_perl_finding;
use std::path::PathBuf;

#[test]
fn limited_journey_explain_names_the_analysis_boundary_instead_of_a_test_recipe() {
    let mut finding = sample_perl_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.static_limit_kind = Some(crate::domain::StaticLimitKind::RustTransitiveReachUnresolved);
    finding.evidence =
        vec!["limitation_first_unresolved_edge: entry `outer` -> owner `inner`".to_string()];
    finding.recommended_next_step = Some("call inner directly".to_string());
    finding.related_tests.clear();
    let text = render_verdict_explanation(&finding, None);
    assert!(
        !text.contains("To change the verdict, a test needs to:"),
        "{text}"
    );
    // The boundary is named once, by the `Next step` section
    // (`reconcile_next_step`); the verdict block points there.
    let step = crate::output::next_step::reconcile_next_step(&finding);
    assert!(
        step.contains("Tests through the public API cannot close this static-analysis limitation"),
        "{step}"
    );
    assert!(step.contains("entry `outer` -> owner `inner`"), "{step}");
    assert!(
        text.contains("Next step above says what to do about it"),
        "{text}"
    );
    assert!(
        !text.contains("Tests through the public API cannot close this static-analysis limitation"),
        "{text}"
    );
}

#[test]
fn no_path_verdict_with_an_untraced_reach_path_does_not_claim_no_related_test() {
    let mut finding = sample_perl_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.related_tests.clear();
    finding.stop_reasons = vec![StopReason::TransitiveReachUnresolved];
    let text = render_verdict_explanation(&finding, None);
    assert!(
        text.contains(
            "ripr linked no test to this change; a test may reach it through a call path ripr does not trace."
        ),
        "{text}"
    );
    assert!(
        !text.contains("ripr found no test related to this change"),
        "{text}"
    );

    // Discriminating control: without an untraced-reach stop reason the
    // finding keeps the plain no-related-test line.
    finding.stop_reasons.clear();
    let text = render_verdict_explanation(&finding, None);
    assert!(
        text.contains("ripr found no test related to this change."),
        "{text}"
    );
}

fn row(oracle: &str, strength: OracleStrength, miss: RelatedTestMiss) -> RelatedTest {
    RelatedTest {
        name: "parses_empty".to_string(),
        file: PathBuf::from("tests/parse.rs"),
        line: 7,
        oracle: Some(oracle.to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: strength,
        relation_reason: None,
        relation_confidence: None,
        miss: Some(miss),
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

fn unknown_sink() -> crate::domain::FlowSinkFact {
    crate::domain::FlowSinkFact {
        kind: crate::domain::FlowSinkKind::Unknown,
        text: "unknown sink".to_string(),
        line: 3,
        owner: None,
    }
}

/// A matched row (no miss reason), with assertion retention controlled by
/// the caller — `oracle: None` is the retention fact #8746 glosses.
fn matched_row(oracle: Option<&str>, strength: OracleStrength) -> RelatedTest {
    RelatedTest {
        name: "parses_empty".to_string(),
        file: PathBuf::from("tests/parse.rs"),
        line: 7,
        oracle: oracle.map(str::to_string),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: strength,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

#[test]
fn legacy_refusal_adds_no_recipe_to_an_independent_weak_assertion() {
    let mut finding = sample_perl_finding();
    finding.related_tests = vec![row(
        "assert!(value.is_some())",
        OracleStrength::Weak,
        RelatedTestMiss::WeakAssertion,
    )];
    let weak_recipe = verdict_changers(&finding, None);
    assert!(weak_recipe.iter().any(|need| need.contains("exact value")));

    finding.related_tests.push(row(
        "assert_eq!(value, expected)",
        OracleStrength::None,
        RelatedTestMiss::AssertionNotCredited,
    ));
    assert_eq!(verdict_changers(&finding, None), weak_recipe);
}

#[test]
fn unresolved_reach_edge_recipe_does_not_promise_a_direct_call_closes_it() {
    let mut finding = sample_perl_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.recommended_next_step = Some("add a test that calls the owner".to_string());
    finding.related_tests = Vec::new();
    finding.stop_reasons = vec![StopReason::TransitiveReachUnresolved];

    let text = render_verdict_explanation(&finding, None);
    assert!(text.contains("directly if tests can name it"), "{text}");
    assert!(
        text.contains("can stay unresolved even with an exact assertion"),
        "{text}"
    );
    assert!(!text.contains("directly or through a helper"), "{text}");
    assert!(text.contains("; assert on its result"), "{text}");

    // The same rule holds for a related test with no call path and a
    // retained static limitation instead of a stop reason.
    finding.stop_reasons = Vec::new();
    finding.static_limit_kind = Some(StaticLimitKind::RustIntegrationPublicApiPathUnresolved);
    finding.related_tests = vec![row(
        "assert_eq!(outer(3, 3), 0)",
        OracleStrength::Strong,
        RelatedTestMiss::NoCallPath,
    )];
    let limited = render_verdict_explanation(&finding, None);
    assert!(
        limited.contains("directly if tests can name it"),
        "{limited}"
    );
    assert!(
        !limited.contains("directly or through a helper"),
        "{limited}"
    );

    finding.static_limit_kind = None;
    let plain = render_verdict_explanation(&finding, None);
    assert!(plain.contains("directly or through a helper"), "{plain}");
    assert!(!plain.contains("if tests can name it"), "{plain}");
}

#[test]
fn tests_examined_line_counts_assertions_and_discloses_the_window() {
    assert_eq!(
        tests_examined_line(1, 1, 1, 1),
        "  Tests examined: 1 (1 assertion)\n"
    );
    assert_eq!(
        tests_examined_line(1, 3, 3, 3),
        "  Tests examined: 1 (3 assertions)\n"
    );
    // An assertion-free test keeps one row with no recorded assertion;
    // that row is not an assertion.
    assert_eq!(
        tests_examined_line(1, 0, 1, 1),
        "  Tests examined: 1 (no assertion recorded)\n"
    );
    assert_eq!(
        tests_examined_line(2, 2, 3, 9),
        "  Tests examined: 2 listed (2 assertions; showing 3 of 9 matched rows, ripr keeps the most closely related)\n"
    );
}

/// The finding block's `Stop reasons:` section already renders each
/// stop reason with its sentence and Next line; the verdict block must
/// not print the list a second time.
#[test]
fn verdict_block_does_not_repeat_stop_reasons() {
    let mut finding = sample_perl_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.stop_reasons = vec![StopReason::HelperIdentityUnresolved];

    let text = render_verdict_explanation(&finding, None);
    assert!(!text.contains("Stop reasons"), "{text}");
    assert!(
        !text.contains(StopReason::HelperIdentityUnresolved.next_step()),
        "{text}"
    );
}

#[test]
fn verdict_recipe_respects_build_script_and_assertion_helper_guidance() {
    let mut finding = sample_perl_finding();
    finding.related_tests.clear();
    finding.class = ExposureClass::NoStaticPath;
    finding.recommended_next_step = Some("Add a test that calls the changed code.".to_string());

    let ordinary = render_verdict_explanation(&finding, Some("main()"));
    assert!(
        ordinary.contains("  - call `main()` and assert on its result\n"),
        "{ordinary}"
    );

    for (class, step, signature) in [
        (
            ExposureClass::NoStaticPath,
            BUILD_SCRIPT_NO_STATIC_PATH_NEXT_STEP,
            "main()",
        ),
        (
            ExposureClass::NoStaticPath,
            ASSERTION_SHAPED_NO_STATIC_PATH_NEXT_STEP,
            "assert_expected(value: u16)",
        ),
        (
            ExposureClass::ReachableUnrevealed,
            ASSERTION_SHAPED_REACHABLE_UNREVEALED_NEXT_STEP,
            "assert_expected(value: u16)",
        ),
        (
            ExposureClass::WeaklyExposed,
            ASSERTION_SHAPED_WEAKLY_EXPOSED_NEXT_STEP,
            "assert_expected(value: u16)",
        ),
    ] {
        finding.class = class;
        finding.recommended_next_step = Some(step.to_string());
        let text = render_verdict_explanation(&finding, Some(signature));
        assert!(text.contains("Why this verdict"), "{text}");
        assert!(
            !text.contains("To change the verdict, a test needs to:"),
            "{text}"
        );
        assert_eq!(
            crate::output::next_step::reconcile_next_step(&finding),
            step
        );
    }
}

#[test]
fn verdict_change_recipe_carries_the_observed_call_shape_when_known() {
    let mut finding = sample_perl_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.recommended_next_step = Some("add a test that calls the owner".to_string());
    finding.related_tests = Vec::new();

    let with_shape = render_verdict_explanation(&finding, Some("greet(name: &str) -> String"));
    assert!(
        with_shape.contains("  - call `greet(name: &str) -> String` and assert on its result\n"),
        "{with_shape}"
    );

    let without_shape = render_verdict_explanation(&finding, None);
    assert!(
        without_shape.contains("  To change the verdict, a test needs to:\n"),
        "{without_shape}"
    );
}

/// #20254: an assertion shown ungraded checks another behavior, so the recipe
/// names only the exact check to add; without one it keeps the general advice.
#[test]
fn an_ungraded_assertion_leaves_the_recipe_to_the_named_exact_check() {
    let mut finding = sample_perl_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.recommended_next_step = Some("add an exception assertion".to_string());
    finding.probe.family = ProbeFamily::ErrorPath;
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "raises TypeError".to_string(),
        reason: "no related assertion observes the exception".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    let by_name = "assert on the changed value itself, by name";
    for (strength, general) in [
        (OracleStrength::Unknown, false),
        (OracleStrength::Strong, true),
    ] {
        finding.related_tests = vec![row(
            "assert clamp(1) == 1",
            strength,
            RelatedTestMiss::ObservationUnconfirmed,
        )];
        let text = render_verdict_explanation(&finding, None);
        assert!(
            text.contains("assert the exact `raises TypeError`"),
            "{text}"
        );
        assert_eq!(text.contains(by_name), general, "{text}");
    }
    finding.activation.missing_discriminators.clear();
    finding.related_tests[0].oracle_strength = OracleStrength::Unknown;
    let text = render_verdict_explanation(&finding, None);
    assert!(text.contains(by_name), "{text}");
}

#[test]
fn base_side_finding_gets_no_test_recipe() {
    // #15271: base-side evidence recommends no test change, so the
    // verdict block must not ask a test to call deleted code. The same
    // finding on the candidate side keeps its recipe (the control).
    use crate::domain::SourceCurrentness;
    let mut finding = sample_perl_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.recommended_next_step = Some("add a test that calls the owner".to_string());
    finding.related_tests = Vec::new();
    let current = render_verdict_explanation(&finding, None);
    assert!(
        current.contains("  To change the verdict, a test needs to:\n"),
        "{current}"
    );
    for side in [
        SourceCurrentness::BaseDeleted,
        SourceCurrentness::MovedOrRenamed,
    ] {
        finding.source_currentness = side;
        let text = render_verdict_explanation(&finding, None);
        assert!(!text.contains("To change the verdict"), "{text}");
        assert!(!text.contains("assert on its result"), "{text}");
    }
}

#[test]
fn weakness_does_not_restate_a_discriminator_the_missing_sentence_already_carries() {
    // #11926: a `missing` sentence that already holds the discriminator's
    // value and full reason must not be echoed on a second bullet; a
    // discriminator whose reason is not yet stated still gets its bullet.
    let mut finding = sample_perl_finding();
    finding.missing =
        vec!["no related test passes len == 0: no related test passes an empty input".to_string()];
    finding.activation.missing_discriminators = vec![
        MissingDiscriminatorFact {
            value: "len == 0".to_string(),
            reason: "no related test passes an empty input".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Boundary,
            drafted_boundary: None,
        },
        MissingDiscriminatorFact {
            value: "len == 1".to_string(),
            reason: "no related test passes a single element".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Boundary,
            drafted_boundary: None,
        },
    ];
    let lines = super::super::evidence_lines::weakness_lines(&finding);
    let joined = lines.join("\n");
    assert_eq!(
        joined
            .matches("no related test passes an empty input")
            .count(),
        1,
        "{joined}"
    );
    assert!(
        joined.contains("missing discriminator len == 1: no related test passes a single element"),
        "{joined}"
    );
}

#[test]
fn weakness_keeps_distinct_discriminators_that_share_a_reason_or_a_value_prefix() {
    // #11926 review: a bullet this loop pushed must not suppress the next
    // one, and `n == 1` is not stated by a sentence that only holds `n == 10`.
    let mut finding = sample_perl_finding();
    finding.missing = vec!["no related test passes n == 10: shared reason".to_string()];
    finding.activation.missing_discriminators = ["n == 10", "n == 1", "n == 2"]
        .into_iter()
        .map(|value| {
            MissingDiscriminatorFact::equality_spelled(
                value.to_string(),
                "shared reason".to_string(),
                None,
            )
        })
        .collect();
    let joined = super::super::evidence_lines::weakness_lines(&finding).join("\n");
    assert!(
        !joined.contains("missing discriminator n == 10:"),
        "{joined}"
    );
    assert!(
        joined.contains("missing discriminator n == 1: shared reason"),
        "{joined}"
    );
    assert!(
        joined.contains("missing discriminator n == 2: shared reason"),
        "{joined}"
    );
}

#[test]
fn a_test_is_judged_by_its_strongest_assertion_not_its_first_row() {
    let mut finding = sample_perl_finding();
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "len == 0".to_string(),
        reason: "no related test passes an empty input".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }];
    finding.probe.family = crate::domain::ProbeFamily::Predicate;
    let mut strong = row(
        "assert_eq!(parse(\"a\"), Ok(1));",
        OracleStrength::Strong,
        RelatedTestMiss::MissingInput,
    );
    // #5564: the boundary is the row's own support, not the finding list.
    strong.miss_support = Some(crate::domain::RelatedTestMissSupport {
        value: "len == 0".to_string(),
        flow_sink: None,
    });
    finding.related_tests = vec![
        row(
            "assert!(parse(\"a\").is_ok());",
            OracleStrength::Weak,
            RelatedTestMiss::WeakAssertion,
        ),
        strong,
    ];
    let text = render_verdict_explanation(&finding, None);
    // The lead row is the strong assertion; its miss sentence and both
    // rows' assertions live in the Evidence rows (stated once), so the
    // verdict block keeps the label and references them.
    assert!(
        text.contains("  - tests/parse.rs:7 parses_empty: misses (see Evidence above)\n"),
        "{text}"
    );
    assert!(
        !text.contains("      checked: "),
        "in-window rows must not re-list assertions: {text}"
    );
    assert!(!text.contains("no test input reaches `len == 0`"), "{text}");
}
#[test]
fn an_unselected_arm_is_an_input_to_select_not_an_assertion_to_make() {
    let mut finding = sample_perl_finding();
    finding.probe.family = ProbeFamily::MatchArm;
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "Kind::Beta".to_string(),
        reason:
            "No related test call selects arm `Kind::Beta =>`; observed `k` values: `Kind::Alpha`"
                .to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    let text = render_verdict_explanation(&finding, None);
    assert!(
        text.contains("use an input that selects arm `Kind::Beta =>`"),
        "{text}"
    );
    assert!(!text.contains("assert the exact `Kind::Beta`"), "{text}");
}

#[test]
fn helper_identity_unresolved_explain_uses_domain_describe() {
    let reason = StopReason::HelperIdentityUnresolved;
    assert!(
        reason.describe().contains("workspace function")
            && reason.describe().contains("not unique"),
        "{}",
        reason.describe()
    );
    assert!(
        !reason.describe().contains("probe"),
        "{}",
        reason.describe()
    );
}

/// #5508: a Perl row whose observation ripr could not confirm is an
/// unknown, so the explanation does not introduce it as a miss. The
/// reason sentence itself lives in the Evidence row (stated once per
/// test); the verdict block keeps the label and references it.
#[test]
fn an_unconfirmed_observation_is_not_labelled_a_miss() {
    let mut finding = sample_perl_finding();
    finding.related_tests = vec![row(
        "is(My::App::discount(100), 10, 'discount threshold')",
        OracleStrength::Strong,
        RelatedTestMiss::ObservationUnconfirmed,
    )];
    let text = render_verdict_explanation(&finding, None);
    assert!(
        text.contains("  - tests/parse.rs:7 parses_empty: unconfirmed (see Evidence above)\n"),
        "{text}"
    );
    assert!(!text.contains("misses: ripr could not confirm"), "{text}");
    assert!(
        !text.contains("unconfirmed: ripr could not confirm"),
        "{text}"
    );
}

#[test]
fn unknown_sink_only_recipe_is_qualified_as_provisional() {
    // #8744: when the only flow-sink evidence says the sink is
    // unclassified, the verdict-change recipe must not read as a settled
    // assertion target.
    let mut finding = sample_perl_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.recommended_next_step = Some("add an exact assertion".to_string());
    finding.related_tests = Vec::new();
    finding.flow_sinks = vec![unknown_sink()];

    let text = render_verdict_explanation(&finding, None);

    assert!(
        text.contains("treat the assertion target as provisional"),
        "{text}"
    );
}

#[test]
fn classified_sink_recipe_is_not_qualified() {
    let mut finding = sample_perl_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.recommended_next_step = Some("add an exact assertion".to_string());
    finding.related_tests = Vec::new();
    finding.flow_sinks = vec![crate::domain::FlowSinkFact {
        kind: crate::domain::FlowSinkKind::ReturnValue,
        text: "amount - 10".to_string(),
        line: 3,
        owner: None,
    }];

    let text = render_verdict_explanation(&finding, None);

    assert!(!text.contains("provisional"), "{text}");
}

#[test]
fn unrecorded_assertion_row_names_the_retention_limit() {
    // #8746: "no oracle row" is producer vocabulary and under-describes
    // the situation — the test may assert something ripr did not keep.
    let mut finding = sample_perl_finding();
    finding.related_tests = vec![matched_row(None, OracleStrength::Strong)];

    let text = render_verdict_explanation(&finding, None);

    assert!(
        text.contains("  - tests/parse.rs:7 parses_empty: assertion not recorded\n"),
        "{text}"
    );
    assert!(!text.contains("no oracle row"), "{text}");
}

#[test]
fn bare_fallback_suppressed_when_sibling_row_printed_an_assertion() {
    // #8746: when the same test's other rows printed an assertion, the
    // bare fallback contradicts them and is suppressed entirely.
    let mut finding = sample_perl_finding();
    finding.related_tests = vec![
        matched_row(None, OracleStrength::Strong),
        matched_row(
            Some("assert_eq!(parse(\"a\"), Ok(1))"),
            OracleStrength::Weak,
        ),
    ];

    let text = render_verdict_explanation(&finding, None);

    assert!(
        text.contains("  - tests/parse.rs:7 parses_empty\n"),
        "{text}"
    );
    assert!(!text.contains("assertion not recorded"), "{text}");
    // Both rows are inside the Evidence window, so the sibling's
    // assertion and verdict stay in the Evidence rows; nothing is
    // re-listed here.
    assert!(
        !text.contains("      checked: "),
        "in-window rows must not re-list assertions: {text}"
    );
}

/// A second distinct test identity, so a finding can carry more than one
/// examined test.
fn row_for(
    name: &str,
    line: usize,
    oracle: &str,
    strength: OracleStrength,
    miss: RelatedTestMiss,
) -> RelatedTest {
    RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("tests/parse.rs"),
        line,
        oracle: Some(oracle.to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: strength,
        relation_reason: None,
        relation_confidence: None,
        miss: Some(miss),
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

/// The full `ripr explain` render (finding sections plus the verdict
/// explanation), the surface the agent-efficiency study (Nov 2-4) measured.
fn full_explain_render(finding: &Finding) -> String {
    crate::output::human::render_finding_with_context_command_and_files(
        finding,
        &crate::config::RiprConfig::default(),
        crate::output::human::ExplainCommands {
            context: "ripr context --at probe:test",
            full_record: "ripr check --format human-full",
        },
        std::path::Path::new("."),
        None,
    )
}

/// Agent-efficiency study (Nov 2-4): the explain context triple-rendered
/// each related test's assertion (Evidence row + `checked:` re-list) and
/// repeated the observation hedge once per mention. The needed-subset
/// contract: every fact appears exactly once — assertions live in the
/// Evidence rows, the verdict block references them, and a hedge that
/// neighbouring tests share is stated once, with each later row pointing at it
/// (#20589).
#[test]
fn explain_states_each_assertion_and_shared_hedge_once() {
    const HEDGE: &str = "ripr could not confirm that this assertion observes the changed behavior";
    let mut finding = sample_perl_finding();
    finding.related_tests = vec![
        row_for(
            "discount_below_threshold",
            7,
            "is(My::App::discount(100), 10, 'below')",
            OracleStrength::Strong,
            RelatedTestMiss::ObservationUnconfirmed,
        ),
        row_for(
            "discount_far_above",
            12,
            "is(My::App::discount(10_000), 1_000, 'above')",
            OracleStrength::Strong,
            RelatedTestMiss::ObservationUnconfirmed,
        ),
    ];

    let rendered = full_explain_render(&finding);

    assert_eq!(
        rendered.matches(HEDGE).count(),
        1,
        "a hedge two neighbouring tests share must be stated once: {rendered}"
    );
    assert_eq!(
        rendered
            .matches("unconfirmed: same reason as above")
            .count(),
        1,
        "the second test must keep its own label: {rendered}"
    );
    assert_eq!(
        rendered
            .matches("is(My::App::discount(100), 10, 'below')")
            .count(),
        1,
        "each assertion must render exactly once (in Evidence): {rendered}"
    );
    assert_eq!(
        rendered
            .matches("is(My::App::discount(10_000), 1_000, 'above')")
            .count(),
        1,
        "each assertion must render exactly once (in Evidence): {rendered}"
    );
    assert!(
        !rendered.contains("      checked: "),
        "in-window assertions must not be re-listed in Why this verdict: {rendered}"
    );
}

/// Rows beyond the Evidence window have no Evidence row to reference, so
/// their full verdict and checked assertion must survive in the verdict
/// block — they are the only copy of those facts.
#[test]
fn explain_keeps_the_full_verdict_for_rows_outside_the_evidence_window() {
    const HEDGE: &str = "ripr could not confirm that this assertion observes the changed behavior";
    let mut finding = sample_perl_finding();
    let mut rows = (0..5)
        .map(|index| {
            row_for(
                &format!("in_window_{index}"),
                7 + index,
                &format!("is(My::App::discount({index}), 10, 'row {index}')"),
                OracleStrength::Strong,
                RelatedTestMiss::ObservationUnconfirmed,
            )
        })
        .collect::<Vec<_>>();
    rows.push(row_for(
        "beyond_window",
        42,
        "is(My::App::discount(50), 5, 'beyond')",
        OracleStrength::Strong,
        RelatedTestMiss::ObservationUnconfirmed,
    ));
    finding.related_tests = rows;

    let rendered = full_explain_render(&finding);

    // The Evidence rows state the shared hedge once and point at it four
    // times; the sixth test has no Evidence row, so its verdict line carries
    // the sentence itself.
    assert_eq!(
        rendered.matches(HEDGE).count(),
        2,
        "one hedge in Evidence, one for the test outside it: {rendered}"
    );
    assert_eq!(
        rendered
            .matches("unconfirmed: same reason as above")
            .count(),
        4,
        "{rendered}"
    );
    assert_eq!(
        rendered
            .matches("is(My::App::discount(50), 5, 'beyond')")
            .count(),
        1,
        "the out-of-window assertion renders once, in its checked line: {rendered}"
    );
    assert!(
        rendered.contains("      checked: is(My::App::discount(50), 5, 'beyond')"),
        "the out-of-window row keeps its full verdict and checked assertion: {rendered}"
    );
}

/// A test judged by several retained assertion rows states the shared
/// miss reason once, not once per assertion row.
#[test]
fn evidence_states_a_repeated_miss_reason_once_per_test() {
    const HEDGE: &str = "ripr could not confirm that this assertion observes the changed behavior";
    let mut finding = sample_perl_finding();
    finding.related_tests = vec![
        row_for(
            "parses_empty",
            7,
            "is(My::App::discount(1), 0, 'first row')",
            OracleStrength::Strong,
            RelatedTestMiss::ObservationUnconfirmed,
        ),
        row_for(
            "parses_empty",
            7,
            "is(My::App::discount(2), 0, 'second row')",
            OracleStrength::Strong,
            RelatedTestMiss::ObservationUnconfirmed,
        ),
    ];

    let rendered = full_explain_render(&finding);

    assert_eq!(
        rendered.matches(HEDGE).count(),
        1,
        "one miss sentence per test across the whole explain render: {rendered}"
    );
    assert_eq!(
        rendered
            .matches("is(My::App::discount(1), 0, 'first row')")
            .count(),
        1,
        "each assertion still renders exactly once: {rendered}"
    );
    assert_eq!(
        rendered
            .matches("is(My::App::discount(2), 0, 'second row')")
            .count(),
        1,
        "each assertion still renders exactly once: {rendered}"
    );
}

/// #20589: tests the Evidence rows cover are counted by verdict, and a test
/// past that window is still named with its own reason and assertion.
#[test]
fn covered_tests_are_counted_and_later_tests_are_named() {
    let mut finding = sample_perl_finding();
    finding.related_tests = (0..6)
        .map(|index| {
            row_for(
                &format!("case_{index}"),
                10 + index,
                &format!("assert_eq!(parse({index}), 1)"),
                OracleStrength::Strong,
                if index == 1 {
                    RelatedTestMiss::ObservationUnconfirmed
                } else {
                    RelatedTestMiss::NoCallPath
                },
            )
        })
        .collect();

    let text = render_verdict_explanation(&finding, None);

    assert!(
        text.contains("  - 4 tests listed under Evidence above: misses\n"),
        "{text}"
    );
    // A verdict only one test has keeps its name.
    assert!(
        text.contains("  - tests/parse.rs:11 case_1: unconfirmed (see Evidence above)\n"),
        "{text}"
    );
    assert!(
        text.contains("  - tests/parse.rs:15 case_5: misses: no established call path")
            && text.contains("      checked: assert_eq!(parse(5), 1)\n"),
        "{text}"
    );
    assert!(!text.contains("case_0"), "{text}");
}
