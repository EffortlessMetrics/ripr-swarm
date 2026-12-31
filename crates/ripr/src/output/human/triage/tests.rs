#![cfg(not(ripr_lib_test_skip = "output"))]
/// #14682: a grouped row names the lines its members are on. Gaps show,
/// runs collapse, and beyond three runs the span carries a line count.
#[test]
fn grouped_line_text_names_runs_not_a_covering_range() {
    for (lines, expected) in [
        (vec![3, 5], "3, 5"),
        (vec![5, 3, 5], "3, 5"),
        (vec![10, 11, 12], "10-12"),
        (vec![7, 7], "7"),
        (vec![10, 11, 12, 15], "10-12, 15"),
        (vec![1, 3, 5], "1, 3, 5"),
        (vec![1, 3, 5, 7], "1-7 (4 distinct lines)"),
        (
            vec![1078, 1079, 1100, 1200, 1241],
            "1078-1241 (5 distinct lines)",
        ),
    ] {
        assert_eq!(
            grouped_line_text(lines.clone().into_iter()),
            expected,
            "{lines:?}"
        );
    }
}

#[test]
fn hidden_finding_reason_words_a_match_arm_limit_like_hover_and_mcp() -> Result<(), String> {
    // #11821: `describe()` and `describe_for_family()` differ only for this
    // kind on a match arm; the hidden-finding line must use the family form.
    let mut finding = crate::mcp::gaps::test_finding()?;
    finding.probe.family = crate::domain::ProbeFamily::MatchArm;
    finding.static_limit_kind =
        Some(crate::domain::StaticLimitKind::RustAssertionContextUnresolved);
    let reason = hidden_finding_reason(&finding);
    assert!(
        reason.contains("`assert!`") && !reason.contains("`assert_eq!`"),
        "a hidden match-arm limit must read the family wording: {reason}"
    );
    finding.probe.family = crate::domain::ProbeFamily::Predicate;
    let other = hidden_finding_reason(&finding);
    assert!(
        other.contains("`assert_eq!`"),
        "a non-match-arm limit keeps the standard wording: {other}"
    );
    Ok(())
}
use super::*;
use crate::app::Mode;
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, FindingCanonicalGap, LanguageStatus,
    NextActionClass, Probe, ProbeFamily, ProbeId, RevealEvidence, RiprEvidence, SourceCurrentness,
    SourceLocation, StageEvidence, StageState, Summary, SymbolId,
};
use std::path::PathBuf;

pub(super) fn test_finding(id: &str) -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: id.to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId(id.to_string()),
            location: SourceLocation::new("src/lib.rs", 1, 1),
            owner: None,
            family: ProbeFamily::StaticUnknown,
            delta: DeltaKind::Unknown,
            before: None,
            after: None,
            expression: "unknown syntax".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        },
        class: ExposureClass::StaticUnknown,
        ripr: RiprEvidence {
            reach: StageEvidence::new(StageState::Unknown, Confidence::Low, "reach"),
            infect: StageEvidence::new(StageState::Unknown, Confidence::Low, "infect"),
            propagate: StageEvidence::new(StageState::Unknown, Confidence::Low, "propagate"),
            reveal: RevealEvidence {
                observe: StageEvidence::new(StageState::Unknown, Confidence::Low, "observe"),
                discriminate: StageEvidence::new(
                    StageState::Unknown,
                    Confidence::Low,
                    "discriminate",
                ),
            },
        },
        confidence: 0.2,
        evidence: vec![],
        missing: vec![],
        flow_sinks: vec![],
        activation: ActivationEvidence::default(),
        stop_reasons: vec![],
        related_tests_matched_total: None,
        related_tests: vec![],
        recommended_next_step: None,
        language: None,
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

pub(super) fn test_output(findings: Vec<Finding>) -> CheckOutput {
    CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: Some("HEAD~1".to_string()),
        summary: Summary::default(),
        findings,
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        outside_root_changes: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        analysis_outcome: None,
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    }
}

#[test]
fn agent_next_line_is_withheld_for_a_candidate_tree_subject() {
    let output = test_output(Vec::new());
    let live = FindingDrillIn::Commands(crate::app::FindingNavigation::legacy());
    let line = super::super::agent::explain_next_line("finding:top", &output, Some(&live));
    assert!(
        line.as_deref()
            .is_some_and(|line| line.starts_with("next=ripr explain")),
        "control: a live subject names the explain route: {line:?}"
    );
    let withheld = FindingDrillIn::Commands(
        crate::app::FindingNavigation::legacy().with_finding_routes_withheld(),
    );
    assert_eq!(
        super::super::agent::explain_next_line("finding:top", &output, Some(&withheld)),
        None,
        "a candidate-tree subject cannot be replayed by explain"
    );
}

/// #13502: a run whose `explain` command is withheld prints no hint that
/// tells the reader to reuse it.
#[test]
fn hidden_rows_name_the_explain_command_only_when_it_is_printed() {
    let mut top = super::super::tests::sample_finding();
    top.id = "finding:top".to_string();
    top.probe.location = SourceLocation::new("src/other.rs", 42, 1);
    let mut hidden = super::super::tests::sample_finding();
    hidden.id = "finding:hidden".to_string();
    hidden.probe.id = ProbeId("finding:hidden".to_string());
    let output = test_output(vec![top, hidden]);
    let render = |navigation| {
        super::super::render_bounded_with_config_and_navigation(
            &output,
            &RiprConfig::default(),
            Some(&FindingDrillIn::Commands(navigation)),
            CheckDiffProvenance::CommittedHistory,
        )
    };
    let live = render(crate::app::FindingNavigation::legacy());
    let withheld = render(crate::app::FindingNavigation::legacy().with_finding_routes_withheld());
    for (text, printed) in [(&live, true), (&withheld, false)] {
        assert!(text.contains("    - src/sample.rs:7 (weak)\n"), "{text}");
        assert_eq!(text.contains("\n  ripr explain "), printed, "{text}");
        assert_eq!(
            text.contains("run the `explain` command above"),
            printed,
            "{text}"
        );
    }
}

/// Two findings of one function that each get a test stub keep a row each, so
/// each row can carry its own `Test id`.
#[test]
fn hidden_rows_keep_findings_with_a_test_stub_apart() {
    let mut first = super::super::tests::sample_finding();
    first.probe.owner = Some(SymbolId("src/sample.rs::sample".to_string()));
    let mut second = first.clone();
    second.id = "finding:second".to_string();
    second.probe.location = SourceLocation::new("src/sample.rs", 9, 1);
    assert!(offers_test_stub(&first) && offers_test_stub(&second));
    assert_eq!(hidden_rows(&[&first, &second]), vec![vec![0], vec![1]]);
}

#[test]
fn limited_journey_hidden_rows_name_kind_and_reason() {
    let top = super::super::tests::sample_finding();
    let mut hidden = test_finding("finding:hidden");
    hidden.probe.family = ProbeFamily::Predicate;
    hidden.probe.location = SourceLocation::new("src/lib.rs", 42, 1);
    hidden.class = ExposureClass::InfectionUnknown;
    hidden.missing = vec!["No detected boundary input for the changed predicate".to_string()];
    // With nothing omitted on current code, each row keeps its reason (#21212).
    hidden.source_currentness = SourceCurrentness::UnresolvedSubject;
    let mut output = test_output(vec![top, hidden]);
    output.summary.probes = 2;
    output.summary.findings = 2;
    output.summary.weakly_exposed = 1;
    output.summary.infection_unknown = 1;
    let rendered = super::super::render(&output);
    let row = rendered
        .lines()
        .find(|line| line.contains("    - src/lib.rs:42"));
    assert!(
        row.is_some_and(|line| line.contains("kind: predicate")
            && line.contains("reason: No detected boundary input")),
        "{rendered}"
    );
}

/// #20283: the stub block names the inputs the stub already holds, under
/// the stub command's own label, above the command; a stub that derived no
/// input prints the command alone.
#[test]
fn stub_block_names_the_inputs_the_stub_already_holds() {
    use crate::app::test_stub::{StubPreview, StubRoute, StubRouteDecision};
    let mut top = test_finding("finding:top-stub");
    top.class = ExposureClass::WeaklyExposed;
    top.probe.family = ProbeFamily::Predicate;
    top.probe.location.line = 42;
    top.recommended_next_step = Some("inspect the boundary".to_string());
    assert!(offers_test_stub(&top), "eligible selected subject");
    let output = test_output(vec![top.clone()]);
    let triage = HumanTriage {
        state: HumanTriageState::TopGap,
        selected: Some(&top),
        omitted: Vec::new(),
    };
    let render = |derived_inputs: Vec<String>| {
        let navigation =
            crate::app::FindingNavigation::legacy().with_stub_routes(vec![StubRoute {
                finding_id: top.id.clone(),
                decision: StubRouteDecision::Stub {
                    file: "src/lib.rs".to_string(),
                    line: 42,
                    kind: "predicate",
                    preview: StubPreview { derived_inputs },
                    was: None,
                },
            }]);
        let drill_in = FindingDrillIn::Commands(navigation);
        let mut text = String::new();
        render_human_triage(
            &mut text,
            &triage,
            &output,
            &RiprConfig::default(),
            Some(&drill_in),
            CheckDiffProvenance::CommittedHistory,
        );
        text
    };
    let named = render(vec![
        "amount = 100".to_string(),
        "label = \"a\u{202e}b\nc\"".to_string(),
    ]);
    let block = named
        .split_once("If no existing test covers it, start one:\n")
        .map(|(_, block)| block)
        .unwrap_or_default();
    let mut lines = block.lines();
    assert_eq!(
        lines.next(),
        Some("  Inputs from the changed code: amount = 100, label = \"a\\u{202e}b\\u{0a}c\""),
        "{named}"
    );
    assert!(
        lines
            .next()
            .is_some_and(|line| line.starts_with("  ripr agent stub ")
                && line.contains("--at src/lib.rs:42 --kind predicate")),
        "{named}"
    );
    let bare = render(Vec::new());
    assert!(
        bare.contains("If no existing test covers it, start one:\n  ripr agent stub "),
        "{bare}"
    );
    assert!(!bare.contains("Inputs from the changed code"), "{bare}");
}

#[test]
fn limited_journey_hidden_unique_route_is_not_rendered() {
    use crate::app::test_stub::{StubRoute, StubRouteDecision};
    let top = super::super::tests::sample_finding();
    let mut hidden = test_finding("finding:hidden-unique");
    hidden.class = ExposureClass::WeaklyExposed;
    hidden.probe.family = ProbeFamily::Predicate;
    hidden.probe.location.line = 42;
    hidden.recommended_next_step = Some("inspect the boundary".to_string());
    assert!(offers_test_stub(&hidden), "eligible hidden subject");
    let render = |hidden: &Finding, decision| {
        let output = test_output(vec![top.clone(), hidden.clone()]);
        let triage = HumanTriage {
            state: HumanTriageState::TopGap,
            selected: Some(&top),
            omitted: vec![hidden],
        };
        let ambiguous = matches!(decision, StubRouteDecision::Ambiguous { .. });
        let navigation =
            crate::app::FindingNavigation::legacy().with_stub_routes(vec![StubRoute {
                finding_id: hidden.id.clone(),
                decision,
            }]);
        if ambiguous {
            assert!(
                finding_routes_json(&navigation, hidden)
                    .get("stub_command")
                    .is_none()
            );
        }
        let drill_in = FindingDrillIn::Commands(navigation);
        let mut text = String::new();
        render_human_triage(
            &mut text,
            &triage,
            &output,
            &RiprConfig::default(),
            Some(&drill_in),
            CheckDiffProvenance::CommittedHistory,
        );
        text
    };
    let unique = render(
        &hidden,
        StubRouteDecision::Stub {
            file: "src/lib.rs".to_string(),
            line: 42,
            kind: "predicate",
            preview: crate::app::test_stub::StubPreview::default(),
            was: None,
        },
    );
    let hidden_block = unique
        .split_once("Hidden:")
        .map(|(_, block)| block)
        .unwrap_or_default();
    assert!(hidden_block.contains("src/lib.rs:42"));
    assert!(!hidden_block.contains("ripr agent stub"), "{unique}");
    let choice = |was: &str| StubChoice {
        was: Some(was.to_string()),
        known_preview: Some(StubPreview {
            derived_inputs: vec!["v = 9".to_string()],
        }),
    };
    let routes = |first| StubRouteDecision::Ambiguous {
        reason: "choose the intended predicate".to_string(),
        choices: vec![
            ("0123456789abcdef".to_string(), first),
            ("fedcba9876543210".to_string(), choice("v < 9")),
        ],
    };
    let was = crate::agent::loop_commands::shell_arg("v < 9");
    let changed = render(&hidden, routes(StubChoice::default()));
    let conditional = "Finding id: finding:hidden-unique\n      If no existing test covers it, start one:\n        Inputs from the changed code: v = 9\n";
    assert!(changed.contains(conditional), "{changed}");
    assert!(changed.contains(&format!("--seam-id fedcba9876543210 --was {was}\n")));
    assert!(!changed.contains("0123456789abcdef") && !changed.contains("Choose a test-stub spot"));
    // Like guard_operand_added_deciding_row, the hidden predicate alone
    // is limited. Its heading cannot inherit the lead's assessment.
    let mut limited = hidden.clone();
    limited.class = ExposureClass::InfectionUnknown;
    let uncertain = render(&limited, routes(StubChoice::default()));
    assert!(uncertain.contains(conditional), "{uncertain}");
    limited.recommended_next_step =
        Some(crate::domain::NO_INDEXED_RUST_TESTS_NEXT_STEP.to_string());
    let first = render(&limited, routes(StubChoice::default()));
    assert!(first.contains("Finding id: finding:hidden-unique\n      Write a test for it:\n        Inputs from the changed code: v = 9\n"), "{first}");
    let ambiguous = render(&hidden, routes(choice("true")));
    assert!(ambiguous.contains(&format!("--seam-id fedcba9876543210 --was {was}\n")));
    assert!(ambiguous.contains("--seam-id 0123456789abcdef --was true\n"));
    assert!(ambiguous.contains("Choose a test-stub spot for finding:hidden-unique:"));
    assert!(ambiguous.contains("--seam-id 0123456789abcdef"));
    assert!(ambiguous.contains("--seam-id fedcba9876543210"));
    assert!(ambiguous.contains("Each command below produces a stub"));
    assert!(!ambiguous.contains("may refuse"));
    // The shared stub reason keeps `seam`; only this render swaps the noun.
    assert_eq!(
        plain_stub_reason(
            "a.rs:3 holds more than one predicate_boundary seam, so --at cannot pick one"
        ),
        "a.rs:3 holds more than one predicate_boundary spot, so --at cannot pick one"
    );
}

/// #10710 review: the hand-written step must not ask for something the
/// refusal says is impossible.
#[test]
fn hand_written_step_respects_the_stub_refusal() {
    let mut finding = test_finding("hand-written");
    finding.probe.family = ProbeFamily::FieldConstruction;
    let not_returned =
        hand_written_test_step(&finding, TestStubRefusal::FieldNotReturned.reason(), true);
    assert!(
        not_returned.contains("match the wrapper") && not_returned.contains("`Err`"),
        "{not_returned}"
    );
    assert!(!not_returned.contains("changed field on what it returns"));
    // #11398: a field write in a method names the receiver, not a wrapper.
    let written = hand_written_test_step(
        &finding,
        TestStubRefusal::FieldWrittenInMethod.reason(),
        true,
    );
    assert!(
        written.contains("the value you called it on")
            && !written.contains("`Err`")
            && !written.contains("by value"),
        "{written}"
    );
    // #12061: a by-value receiver writes a moved copy, so the step reads
    // the call's result and never promises the called-on binding.
    let by_value = hand_written_test_step(
        &finding,
        TestStubRefusal::FieldWrittenByValue.reason(),
        true,
    );
    assert!(
        by_value.contains("on the value the call returns")
            && by_value.contains("moved copy")
            && !by_value.contains("the value you called it on"),
        "{by_value}"
    );

    finding.probe.family = ProbeFamily::Predicate;
    let unit = hand_written_test_step(&finding, TestStubRefusal::NoReturnValue.reason(), true);
    assert!(
        unit.contains("returns nothing to compare") && !unit.contains("exact result"),
        "{unit}"
    );

    let plain = hand_written_test_step(&finding, TestStubRefusal::ObserverRequired.reason(), true);
    assert!(plain.contains("exact result each time"), "{plain}");
    let formatter =
        hand_written_test_step(&finding, TestStubRefusal::FormatterParameter.reason(), true);
    assert!(
        formatter.contains("`Display::fmt`")
            && formatter.contains("exact text")
            && !formatter.contains("exact result"),
        "{formatter}"
    );
    // #19004 review: a formatter owner keeps the predicate's input-pair
    // advice; an ordering change needs the values around its limit.
    finding.probe.expression = "n > 16".to_string();
    let ordering =
        hand_written_test_step(&finding, TestStubRefusal::FormatterParameter.reason(), true);
    assert!(
        ordering.contains("`Display::fmt`")
            && ordering.contains("just below, exactly on, and just above the changed limit"),
        "{ordering}"
    );
    finding.probe.expression = "kind == Kind::Long".to_string();
    let equality =
        hand_written_test_step(&finding, TestStubRefusal::FormatterParameter.reason(), true);
    assert!(
        equality.contains("compared values are equal") && !equality.contains("just below"),
        "{equality}"
    );
    let async_step = hand_written_test_step(&finding, TestStubRefusal::OwnerAsync.reason(), true);
    assert!(async_step.contains("await it"), "{async_step}");
    finding.ripr.reach = StageEvidence::new(StageState::Yes, Confidence::High, "reaches test");
    let routed =
        hand_written_test_step(&finding, TestStubRefusal::ObserverRequired.reason(), false);
    assert!(
        routed.starts_with("Write this test by hand:") && !routed.contains("no repair route"),
        "{routed}"
    );
}

#[test]
fn same_output_refusal_does_not_offer_the_rejected_boundary_test() -> Result<(), String> {
    let mut finding = test_finding("same-output");
    finding.probe.family = ProbeFamily::Predicate;
    let step = hand_written_test_step(&finding, TestStubRefusal::SameBoundaryOutput.reason(), true);
    if !step.contains("if you find an input or observable side effect")
        || step.contains("Write this test by hand")
    {
        return Err(step);
    }
    Ok(())
}

/// #2379: without confirmed reach, the hand-written step checks the existing
/// tests first and makes the new test conditional; confirmed reach (and only
/// that, not callee-only reach) keeps the direct instruction.
#[test]
fn hand_written_step_checks_existing_tests_first_without_confirmed_reach() {
    let mut finding = test_finding("hand-written-unconfirmed");
    finding.probe.family = ProbeFamily::ReturnValue;
    let reason = TestStubRefusal::ObserverRequired.reason();
    for (state, summary) in [
        (StageState::Unknown, "reach".to_string()),
        (
            StageState::Weak,
            "No test is seen calling f; tests share only a name token".to_string(),
        ),
        (
            StageState::No,
            "No static test path found for the changed owner".to_string(),
        ),
        (
            StageState::Yes,
            format!("{}f", crate::domain::CALLEE_ONLY_REACH_PREFIX),
        ),
    ] {
        finding.ripr.reach = StageEvidence::new(state.clone(), Confidence::Low, summary);
        for no_route in [true, false] {
            let step = hand_written_test_step(&finding, reason, no_route);
            assert!(
                step.starts_with("Check the existing tests first: ripr could not confirm")
                    && step
                        .contains("If none checks it, write this test by hand: call the function")
                    && !step.contains("Write this test by hand")
                    && !step.contains("add the test, then rerun"),
                "{state:?} {no_route}: {step}"
            );
        }
    }
    finding.ripr.reach = StageEvidence::new(StageState::Yes, Confidence::High, "reaches test");
    let confirmed = hand_written_test_step(&finding, reason, true);
    assert!(
        confirmed.starts_with("Write this test by hand: call the function")
            && confirmed.contains("add the test, then rerun `ripr check`")
            && !confirmed.contains("Check the existing tests first"),
        "{confirmed}"
    );
}

/// #14349: the hand-written predicate step names inputs that fit the
/// changed predicate: a limit for an ordering comparison, equal and
/// different values for an equality, true and false for a plain condition.
#[test]
fn hand_written_predicate_step_matches_the_predicate_shape() {
    let mut finding = test_finding("predicate-shape");
    finding.probe.family = ProbeFamily::Predicate;
    let refusal = TestStubRefusal::ObserverRequired.reason();
    for (expression, expected, absent) in [
        (
            "if len(text) <= max_length:",
            "just below, exactly on, and just above",
            "equal",
        ),
        (
            "amount > limit",
            "just below, exactly on, and just above",
            "equal",
        ),
        (
            "self.key.get() == other.key.get()",
            "compared values are equal",
            "just below",
        ),
        ("left != right", "compared values differ", "just below"),
        (
            "if enabled && ready",
            "condition true and once with one that makes it false",
            "just below",
        ),
        ("Some(x) => x.is_empty()", "condition true", "just below"),
        ("flags >> 2 == 0", "compared values are equal", "just below"),
        ("x === limit", "compared values are equal", "just below"),
        (
            "if s == \"<none>\":",
            "compared values are equal",
            "just below",
        ),
        ("tag !== `<br>`", "compared values differ", "just below"),
        ("if '\"' == ch", "compared values are equal", "just below"),
        ("c != '<'", "compared values differ", "just below"),
        // A mixed predicate keeps the limit wording.
        ("a == b && c < d", "just below", "compared values"),
        // A generic argument keeps the boundary wording (fail toward it).
        ("v.is::<u8>() == true", "just below", "compared values"),
    ] {
        finding.probe.expression = expression.to_string();
        let step = hand_written_test_step(&finding, refusal, true);
        assert!(step.contains(expected), "{expression}: {step}");
        assert!(!step.contains(absent), "{expression}: {step}");
        assert!(
            step.contains("exact result each time"),
            "{expression}: {step}"
        );
    }
}

/// #20899: an FFI or binding finding tells the reader to check the other
/// language's tests, so no Rust stub is offered beside it, in text or JSON.
#[test]
fn a_cross_language_limited_finding_offers_no_rust_stub() {
    let mut finding = super::super::tests::sample_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.probe.family = ProbeFamily::Predicate;
    assert!(
        offers_test_stub(&finding),
        "control: a plain gap offers one"
    );
    let navigation = crate::app::FindingNavigation::legacy().with_stub_routes(vec![
        crate::app::test_stub::StubRoute {
            finding_id: finding.id.clone(),
            decision: crate::app::test_stub::StubRouteDecision::Stub {
                file: "src/lib.rs".to_string(),
                line: 3,
                kind: "predicate",
                preview: crate::app::test_stub::StubPreview::default(),
                was: None,
            },
        },
    ]);
    let stub_command = |finding: &Finding| {
        finding_routes_json(&navigation, finding)
            .get("stub_command")
            .is_some()
    };
    assert!(stub_command(&finding));

    finding.static_limit_kind = Some(StaticLimitKind::CrossLanguageOracleVisibilityUnresolved);
    assert!(!offers_test_stub(&finding));
    assert!(!stub_command(&finding));
}

/// #10710 review: render the selected finding with a stub decision and a
/// repair refusal, and return the screen.
fn render_with_refusal(
    decision: crate::app::test_stub::StubRouteDecision,
    refusal: Option<RepairRouteRefusal>,
) -> String {
    use crate::app::test_stub::StubRoute;
    let mut top = super::super::tests::sample_finding();
    top.class = ExposureClass::WeaklyExposed;
    top.probe.family = ProbeFamily::Predicate;
    assert!(offers_test_stub(&top), "eligible selected finding");
    let output = test_output(vec![top.clone()]);
    let triage = HumanTriage {
        state: HumanTriageState::TopGap,
        selected: Some(&top),
        omitted: Vec::new(),
    };
    let mut navigation =
        crate::app::FindingNavigation::legacy().with_stub_routes(vec![StubRoute {
            finding_id: top.id.clone(),
            decision,
        }]);
    if let Some(refusal) = refusal {
        navigation =
            navigation.with_repair_route_outcome(crate::app::CheckRepairRoute::Refused(refusal));
    }
    let drill_in = FindingDrillIn::Commands(navigation);
    let mut text = String::new();
    render_human_triage(
        &mut text,
        &triage,
        &output,
        &RiprConfig::default(),
        Some(&drill_in),
        CheckDiffProvenance::CommittedHistory,
    );
    text
}

/// The hand-written step claims "no repair route" only beside a repair
/// advisory that also says there is none; refusals that name a route or a
/// recovery keep the step without that claim.
#[test]
fn hand_written_step_never_denies_a_route_the_advisory_names() {
    use crate::app::task_first::RefusalKind;
    let refused = || crate::app::test_stub::StubRouteDecision::Refused {
        reason: TestStubRefusal::OwnerGeneric.reason().to_string(),
    };
    let naming = vec![
        RepairRouteRefusal::SeveralBindingSeams,
        RepairRouteRefusal::Ineligible {
            reason: "route not ready".to_string(),
            kind: RefusalKind::RouteNotReady,
            missing: Vec::new(),
            boundary_input_observed: false,
        },
        RepairRouteRefusal::SeamLimit,
        RepairRouteRefusal::ClassificationFailed,
        RepairRouteRefusal::LookupBudgetSpent,
        RepairRouteRefusal::NoBindingSeam { seams_in_file: 3 },
        // #15157: a tie on the changed line is a choice ripr will not
        // make, not a missing route.
        RepairRouteRefusal::SeveralSpotsOnChangedLine {
            spots: vec!["a < b".to_string(), "c == d".to_string()],
        },
        RepairRouteRefusal::GapRouteUnavailable { reason: "no base" },
        RepairRouteRefusal::ConfigUnreadable,
    ];
    for refusal in naming {
        let text = render_with_refusal(refused(), Some(refusal.clone()));
        assert!(
            text.contains("Write this test by hand:"),
            "{refusal:?}\n{text}"
        );
        assert!(!text.contains("no repair route"), "{refusal:?}\n{text}");
    }
    let none = render_with_refusal(
        refused(),
        Some(RepairRouteRefusal::NoBindingSeam { seams_in_file: 0 }),
    );
    assert!(none.contains("ripr has no repair route"), "{none}");
}

/// Withheld ambiguity prints a plain reason with no seam IDs and no
/// command; a not-a-gap stub target no longer contradicts the headline.
#[test]
fn withheld_and_not_a_gap_stub_decisions_render_plainly() {
    let withheld = render_with_refusal(
        crate::app::test_stub::StubRouteDecision::Withheld {
            reason: "src/lib.rs:12 holds more than one predicate seam, so --at cannot pick one; ripr could not check which of them your change touches".to_string(),
        },
        Some(RepairRouteRefusal::NoBindingSeam { seams_in_file: 0 }),
    );
    assert!(
        withheld.contains("No test stub here: src/lib.rs:12 holds more than one"),
        "{withheld}"
    );
    assert!(
        !withheld.contains("pass one of") && !withheld.contains("--seam-id"),
        "{withheld}"
    );
    let not_a_gap = render_with_refusal(
        crate::app::test_stub::StubRouteDecision::Refused {
            reason: TestStubRefusal::NotAGap.reason().to_string(),
        },
        Some(RepairRouteRefusal::NoBindingSeam { seams_in_file: 0 }),
    );
    assert!(
        not_a_gap.contains("strengthen the assertion"),
        "{not_a_gap}"
    );
    assert!(
        !not_a_gap.contains("Write this test by hand"),
        "{not_a_gap}"
    );
    assert!(
        !not_a_gap.contains("No test stub here: the seam is not a reported gap"),
        "{not_a_gap}"
    );
}

#[test]
fn limited_journey_hidden_stub_candidates_preserve_currentness_and_window() {
    let mut rows = (0..21)
        .map(|index| {
            let mut finding = test_finding(&format!("hidden:{index}"));
            finding.class = ExposureClass::WeaklyExposed;
            finding.probe.family = ProbeFamily::Predicate;
            finding.source_currentness = match index % 3 {
                0 => SourceCurrentness::BaseDeleted,
                1 => SourceCurrentness::MovedOrRenamed,
                _ => SourceCurrentness::UnresolvedSubject,
            };
            finding
        })
        .collect::<Vec<_>>();
    rows[20].source_currentness = SourceCurrentness::CandidateCurrent;
    let candidates = |rows: &[Finding]| {
        let triage = HumanTriage {
            state: HumanTriageState::NoActionableGap,
            selected: None,
            omitted: rows.iter().collect(),
        };
        hidden_stub_route_findings(&triage)
            .iter()
            .map(|finding| finding.id.clone())
            .collect::<Vec<_>>()
    };
    // #14233: the one candidate-current row sorts last in report order,
    // and the display window keeps it ahead of the non-candidate rows.
    assert!(
        hidden_window(&rows.iter().collect::<Vec<_>>())
            .iter()
            .any(|finding| finding.id == "hidden:20"),
        "the displayed Hidden: window keeps the candidate-current row"
    );
    // #14687: stub selection is decoupled from that priority window and
    // reads the first 20 rows in report order instead.
    assert!(
        candidates(&rows).is_empty(),
        "the candidate-current row at index 20 is outside the first 20 rows"
    );
    // Eligibility is separately filtered inside the first 20 report-order
    // rows: with 21 candidate-current rows, the one that ranks last (no
    // recommended next step) still offers a stub route despite being
    // excluded from the displayed Hidden: window.
    let mut all_current = rows.clone();
    for (index, row) in all_current.iter_mut().enumerate() {
        row.source_currentness = SourceCurrentness::CandidateCurrent;
        if index != 7 {
            row.recommended_next_step = Some("inspect".to_string());
        }
    }
    let windowed = candidates(&all_current);
    assert_eq!(windowed.len(), 20, "{windowed:?}");
    assert!(
        windowed.contains(&"hidden:7".to_string()),
        "stub eligibility filters within the first 20 rows, independently of the display window: {windowed:?}"
    );
    rows[20].source_currentness = SourceCurrentness::BaseDeleted;
    assert!(candidates(&rows).is_empty());
    rows[0].source_currentness = SourceCurrentness::CandidateCurrent;
    assert_eq!(candidates(&rows), vec!["hidden:0"]);
    rows[0].static_limit_kind = Some(StaticLimitKind::RustAssertionContextUnresolved);
    assert!(candidates(&rows).is_empty());
    rows[0].static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    rows[0].recommended_next_step = Some("inspect".to_string());
    rows[0].evidence =
        vec!["limitation_first_unresolved_edge: entry `outer` -> owner `inner`".to_string()];
    assert!(candidates(&rows).is_empty());
    rows[0].static_limit_kind = None;
    rows[0]
        .stop_reasons
        .push(crate::domain::StopReason::TransitiveReachUnresolved);
    assert!(candidates(&rows).is_empty());
    // A gap the admission policy withheld claims no missing test, so it
    // offers no stub or hand-written test step either; the same row without
    // that stop reason stays a candidate (the control).
    let mut withheld = rows[2].clone();
    withheld.source_currentness = SourceCurrentness::CandidateCurrent;
    assert_eq!(candidates(&[withheld.clone()]), vec!["hidden:2"]);
    withheld
        .stop_reasons
        .push(crate::domain::StopReason::GapEvidenceUnresolved);
    assert!(candidates(&[withheld]).is_empty());
}

#[test]
fn check_cases_mirror_the_triage_states() {
    let top = test_finding("finding:top");
    let omitted = test_finding("finding:omitted");
    let output = test_output(vec![top.clone(), omitted.clone()]);
    let rows = vec![
        (
            HumanTriage {
                state: HumanTriageState::TopGap,
                selected: Some(&top),
                omitted: vec![&omitted],
            },
            NextActionCheckCase::TopGap,
        ),
        (
            HumanTriage {
                state: HumanTriageState::NoActionableGap,
                selected: None,
                omitted: vec![&omitted],
            },
            NextActionCheckCase::CandidateFilterHidAll,
        ),
        (
            HumanTriage {
                state: HumanTriageState::NoActionableGap,
                selected: None,
                omitted: Vec::new(),
            },
            NextActionCheckCase::SuppressedByPolicy,
        ),
        (
            HumanTriage {
                state: HumanTriageState::NoActionableGap,
                selected: Some(&top),
                omitted: Vec::new(),
            },
            NextActionCheckCase::NoDiffFinding,
        ),
        (
            HumanTriage {
                state: HumanTriageState::StaticLimited,
                selected: Some(&top),
                omitted: Vec::new(),
            },
            NextActionCheckCase::StaticLimited,
        ),
        (
            HumanTriage {
                state: HumanTriageState::PreviewLimited,
                selected: Some(&top),
                omitted: Vec::new(),
            },
            NextActionCheckCase::PreviewAdvisory,
        ),
        (
            HumanTriage {
                state: HumanTriageState::MissingScope,
                selected: None,
                omitted: Vec::new(),
            },
            NextActionCheckCase::ScopeMissing,
        ),
    ];
    for (triage, case) in &rows {
        assert_eq!(check_case_for_triage(triage, &output), *case);
    }
    // Empty findings with no selection is the no-diff case, not a
    // suppression claim.
    let empty = test_output(Vec::new());
    let triage = HumanTriage {
        state: HumanTriageState::NoActionableGap,
        selected: None,
        omitted: Vec::new(),
    };
    assert_eq!(
        check_case_for_triage(&triage, &empty),
        NextActionCheckCase::NoDiffFinding
    );
}

#[test]
fn check_adapter_binds_the_ranked_winner_with_bounded_alternatives() -> Result<(), String> {
    let top = test_finding("finding:top");
    let second = test_finding("finding:second");
    let third = test_finding("finding:third");
    let fourth = test_finding("finding:fourth");
    let output = test_output(vec![top.clone()]);
    let triage = HumanTriage {
        state: HumanTriageState::TopGap,
        selected: Some(&top),
        omitted: vec![&second, &third, &fourth],
    };
    let navigation = crate::app::FindingNavigation::legacy();
    let drill_in = FindingDrillIn::Commands(navigation);
    let action = canonical_next_action_for_triage(
        &triage,
        &output,
        Some(&drill_in),
        CheckDiffProvenance::CommittedHistory,
    )?;
    if action.action_class() != NextActionClass::InspectDetails {
        return Err("top gap must inspect its details".to_string());
    }
    if action.subject().item.as_deref() != Some("finding:top") {
        return Err("adapter bound the wrong finding".to_string());
    }
    // Rank losers are bounded subordinate alternatives, never silent.
    if action.alternatives().len() != 2 {
        return Err(format!(
            "expected two bounded alternatives, got {}",
            action.alternatives().len()
        ));
    }
    if !action.alternatives()[0].route.contains("finding:second") {
        return Err("omitted alternative lost its identity".to_string());
    }
    match action.stop() {
        Some(NextActionStop::CheckTriage {
            case, detail_route, ..
        }) if *case == NextActionCheckCase::TopGap => {
            if !detail_route.contains("finding:top") {
                return Err(format!(
                    "top gap must carry the selected inspect route, got {detail_route}"
                ));
            }
        }
        other => return Err(format!("top gap stop is wrong: {other:?}")),
    }
    Ok(())
}

/// #14266: the considered-finding alternates are chosen by the shared
/// render priority, not report order. Report order puts two `exposed`
/// findings first; the gap after them must lead the alternates, and the
/// control with every row `exposed` keeps report order.
#[test]
fn check_adapter_alternates_follow_the_shared_priority_not_report_order() -> Result<(), String> {
    let top = test_finding("finding:top");
    let mut noticed_a = test_finding("finding:noticed-a");
    noticed_a.class = ExposureClass::Exposed;
    let mut noticed_b = test_finding("finding:noticed-b");
    noticed_b.class = ExposureClass::Exposed;
    let mut gap = test_finding("finding:gap");
    gap.class = ExposureClass::ReachableUnrevealed;
    let output = test_output(vec![top.clone()]);
    let alternate_ids = |omitted: Vec<&Finding>| -> Result<Vec<String>, String> {
        let triage = HumanTriage {
            state: HumanTriageState::TopGap,
            selected: Some(&top),
            omitted,
        };
        let action = canonical_next_action_for_triage(
            &triage,
            &output,
            None,
            CheckDiffProvenance::CommittedHistory,
        )?;
        Ok(action
            .alternatives()
            .iter()
            .map(|alternative| alternative.route.clone())
            .collect())
    };
    let ranked = alternate_ids(vec![&noticed_a, &noticed_b, &gap])?;
    if ranked != ["finding:gap", "finding:noticed-a"] {
        return Err(format!("alternates must lead with the gap, got {ranked:?}"));
    }
    let mut late = test_finding("finding:late");
    late.class = ExposureClass::Exposed;
    let control = alternate_ids(vec![&noticed_a, &noticed_b, &late])?;
    if control != ["finding:noticed-a", "finding:noticed-b"] {
        return Err(format!(
            "equal priority must keep report order, got {control:?}"
        ));
    }
    Ok(())
}

/// #7384: a TypeScript finding carrying a named limitation evidence line
/// must name that limitation in "Safe next action" (the surfacing Python
/// preview findings get for their static limitations), not fall through
/// to generic packet-contract jargon.
#[test]
fn typescript_named_limitation_is_named_in_safe_next_action() -> Result<(), String> {
    let mut finding = test_finding("finding:ts-helper-gated");
    finding.language = Some(LanguageId::TypeScript);
    finding.class = ExposureClass::WeaklyExposed;
    finding.evidence.push(
        "typescript_limitation_why: typescript_oracle_helper_gated — the test calls              assertion helper `assertPriceBoundary(...)` around owner `computePrice`; the              adapter cannot inspect the helper body or establish its oracle semantics from              the test call site"
            .to_string(),
    );
    let output = test_output(vec![finding.clone()]);
    let triage = HumanTriage {
        state: HumanTriageState::PreviewLimited,
        selected: Some(&finding),
        omitted: Vec::new(),
    };
    let mut out = String::new();
    render_human_triage(
        &mut out,
        &triage,
        &output,
        &crate::config::RiprConfig::default(),
        None,
        CheckDiffProvenance::CommittedHistory,
    );
    if !out.contains("typescript_oracle_helper_gated") {
        return Err(format!(
            "safe next action must name the limitation, got:
{out}"
        ));
    }
    if out.contains("complete the missing repair-packet fields") {
        return Err(format!(
            "generic packet jargon must not shadow the named limitation, got:
{out}"
        ));
    }
    Ok(())
}

#[test]
fn check_adapter_names_scope_without_navigation() -> Result<(), String> {
    let output = test_output(Vec::new());
    let triage = HumanTriage {
        state: HumanTriageState::MissingScope,
        selected: None,
        omitted: Vec::new(),
    };
    let action = canonical_next_action_for_triage(
        &triage,
        &output,
        None,
        CheckDiffProvenance::CommittedHistory,
    )?;
    if action.action_class() != NextActionClass::SatisfyPrerequisite {
        return Err("missing scope must satisfy its prerequisite".to_string());
    }
    if action.subject().item.as_deref() != Some("base:HEAD~1") {
        return Err(format!(
            "scope descriptor is wrong: {:?}",
            action.subject().item
        ));
    }
    // No navigation: the restart route replays the bound root.
    match action.stop() {
        Some(NextActionStop::CheckTriage {
            case, detail_route, ..
        }) if *case == NextActionCheckCase::ScopeMissing => {
            if !detail_route.is_empty() {
                return Err(format!(
                    "missing scope must not publish a scope label as an inspect route, got {detail_route}"
                ));
            }
        }
        other => return Err(format!("scope stop is wrong: {other:?}")),
    }
    Ok(())
}

/// #7730: `canonical_next_action.subject.root` must use the same
/// slash-stable renderer as the top-level JSON `root`, not raw
/// `Path::display()`. A backslash-typed spaced argv spelling must not
/// survive into the subject; a `.` root stays `.` so the JSON consumer
/// that matches `subject.root == "."` still holds.
#[test]
fn check_adapter_subject_root_uses_display_path_not_raw_display() -> Result<(), String> {
    let triage = HumanTriage {
        state: HumanTriageState::MissingScope,
        selected: None,
        omitted: Vec::new(),
    };

    let mut backslash_root = test_output(Vec::new());
    // Join at runtime so the source does not contain a drive-letter
    // machine path (`check-local-context`), while the constructed
    // argv spelling still matches the #7730 Windows report.
    backslash_root.root = PathBuf::from(["C:", "tmp", "probe win space"].join(r"\"));
    let raw = backslash_root.root.display().to_string();
    // Independent slash-stable contract: forward-slash join of the
    // same components, not `display_path` output. On Unix the backslash
    // is a file-name byte, spelled `%5C` (#15908).
    let expected = ["C:", "tmp", "probe win space"].join(if cfg!(unix) { "%5C" } else { "/" });
    if raw == expected {
        return Err(format!(
            "fixture lost its discriminator: raw display {raw:?} already matches {expected:?}"
        ));
    }
    if !raw.contains('\\') {
        return Err(format!(
            "fixture must keep a backslash argv spelling, got {raw:?}"
        ));
    }
    let action = canonical_next_action_for_triage(
        &triage,
        &backslash_root,
        None,
        CheckDiffProvenance::CommittedHistory,
    )?;
    if action.subject().root != expected {
        return Err(format!(
            "subject.root must be {expected:?}, got {:?}",
            action.subject().root
        ));
    }
    if action.subject().root == raw {
        return Err(format!("subject.root kept the raw argv spelling {raw:?}"));
    }
    let encoded = serde_json::to_value(&action).map_err(|error| error.to_string())?;
    if encoded["subject"]["root"] != expected {
        return Err(format!(
            "serialized subject.root must be {expected:?}, got {}",
            encoded["subject"]["root"]
        ));
    }

    // Verbatim Windows prefix: never `\\?\` in JSON identity (#5996). On
    // Windows it folds to the plain drive spelling, as every printed path
    // does (#9660); on Unix `\` is a filename byte, spelled `%5C`
    // (#15908).
    let mut verbatim = test_output(Vec::new());
    verbatim.root = PathBuf::from(["\\\\?", "C:", "tmp", "probe"].join(r"\"));
    let verbatim_raw = verbatim.root.display().to_string();
    let verbatim_expected = if cfg!(windows) {
        ["C:", "tmp", "probe"].join("/")
    } else {
        ["%5C%5C?", "C:", "tmp", "probe"].join("%5C")
    };
    if verbatim_raw == verbatim_expected {
        return Err(format!(
            "verbatim fixture lost its discriminator: raw {verbatim_raw:?} already matches {verbatim_expected:?}"
        ));
    }
    let action = canonical_next_action_for_triage(
        &triage,
        &verbatim,
        None,
        CheckDiffProvenance::CommittedHistory,
    )?;
    if action.subject().root != verbatim_expected {
        return Err(format!(
            "verbatim subject.root must be {verbatim_expected:?}, got {:?}",
            action.subject().root
        ));
    }
    if action.subject().root.contains('\\') {
        return Err(format!(
            "verbatim subject.root must not retain backslashes, got {:?}",
            action.subject().root
        ));
    }

    // A `.` root stays `.`, so consumers that treat
    // `subject.root == "."` still match after this change.
    let mut dot_root = test_output(Vec::new());
    dot_root.root = PathBuf::from(".");
    let action = canonical_next_action_for_triage(
        &triage,
        &dot_root,
        None,
        CheckDiffProvenance::CommittedHistory,
    )?;
    if action.subject().root != "." {
        return Err(format!(
            "dot root must stay '.', got {:?}",
            action.subject().root
        ));
    }
    let encoded = serde_json::to_value(&action).map_err(|error| error.to_string())?;
    if encoded["subject"]["root"] != "." {
        return Err(format!(
            "serialized dot root must stay '.', got {}",
            encoded["subject"]["root"]
        ));
    }
    Ok(())
}

#[test]
fn scope_missing_names_the_probed_base_candidate_when_base_is_head() -> Result<(), String> {
    // The stdout Safe next action and the stderr hedge must name the
    // same probed `--base` candidate, not divergent remediations.
    let dir = std::env::temp_dir().join(format!("ripr-triage-empty-diff-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let git = |args: &[&str]| -> Result<(), String> {
        let output = crate::git::run_git_output_with_deadline_and_env(
            &dir,
            args,
            &[("GIT_CONFIG_NOSYSTEM", std::ffi::OsStr::new("1"))],
            None,
        )
        .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!("git {args:?} failed"))
        }
    };
    let setup = (|| -> Result<(), String> {
        git(&["init", "-b", "master"])?;
        git(&["config", "user.email", "ripr@example.invalid"])?;
        git(&["config", "user.name", "ripr test"])?;
        std::fs::write(dir.join("README"), "init").map_err(|e| e.to_string())?;
        git(&["add", "."])?;
        git(&["commit", "-m", "init"])?;
        git(&["branch", "base-candidate"])?;
        git(&["checkout", "-q", "--detach"])?;
        std::fs::write(dir.join("README"), "second").map_err(|e| e.to_string())?;
        git(&["add", "."])?;
        git(&["commit", "-m", "second"])?;
        Ok(())
    })();
    if let Err(error) = setup {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(error);
    }
    let mut output = test_output(Vec::new());
    output.root = dir.clone();
    output.base = Some("master".to_string());
    output.no_scope_provided = true;
    output.analyzed_revisions = Some(crate::analysis::AnalyzedRevisions {
        base_ref: "master".to_string(),
        base_commit: Some("abc".to_string()),
        merge_base_commit: None,
        loaded_diff_origin: None,
        head_commit: Some("abc".to_string()),
        working_tree: false,
        ..Default::default()
    });
    let triage = HumanTriage {
        state: HumanTriageState::MissingScope,
        selected: None,
        omitted: Vec::new(),
    };
    let mut out = String::new();
    render_human_triage(
        &mut out,
        &triage,
        &output,
        &crate::config::RiprConfig::default(),
        None,
        CheckDiffProvenance::CommittedHistory,
    );
    let _ = std::fs::remove_dir_all(&dir);
    if !out.contains("pass `--base base-candidate`") {
        return Err(format!(
            "safe next action must name the probed candidate, got:\n{out}"
        ));
    }
    if out.contains("commit a change and re-run") {
        return Err(format!(
            "divergent commit remediation must not shadow the candidate, got:\n{out}"
        ));
    }
    Ok(())
}

#[test]
fn head_is_on_branch_matches_only_the_checked_out_branch() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-triage-on-base-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let git = |args: &[&str]| -> Result<(), String> {
        let output = crate::git::run_git_output_with_deadline_and_env(
            &dir,
            args,
            &[("GIT_CONFIG_NOSYSTEM", std::ffi::OsStr::new("1"))],
            None,
        )
        .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!("git {args:?} failed"))
        }
    };
    let result = (|| -> Result<(), String> {
        git(&["init", "-b", "master"])?;
        git(&["config", "user.email", "ripr@example.invalid"])?;
        git(&["config", "user.name", "ripr test"])?;
        std::fs::write(dir.join("README"), "init").map_err(|e| e.to_string())?;
        git(&["add", "."])?;
        git(&["commit", "-m", "init"])?;
        if !head_is_on_branch(&dir, "master") {
            return Err("HEAD on master must match base master".to_string());
        }
        if head_is_on_branch(&dir, "main") {
            return Err("HEAD on master must not match base main".to_string());
        }
        git(&["checkout", "-q", "--detach"])?;
        if head_is_on_branch(&dir, "master") {
            return Err("a detached HEAD is not on the base branch".to_string());
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[test]
fn check_adapter_binds_limitations_and_scope_modes() -> Result<(), String> {
    let mut output = test_output(Vec::new());
    output.base = None;
    output.unanalyzed_working_tree = true;
    output.no_scope_provided = true;
    let triage = HumanTriage {
        state: HumanTriageState::MissingScope,
        selected: None,
        omitted: Vec::new(),
    };
    let action =
        canonical_next_action_for_triage(&triage, &output, None, CheckDiffProvenance::Worktree)?;
    if action.subject().item.as_deref() != Some("working_tree") {
        return Err("working-tree scope mislabeled".to_string());
    }
    if action.limitations().is_empty() {
        return Err("working-tree edits limitation lost".to_string());
    }
    match &action.subject().diff_source {
        NextActionDiffSource::WorkingTree { .. } => {}
        other => return Err(format!("diff mode flipped: {other:?}")),
    }

    let mut scoped = test_output(Vec::new());
    scoped.base = None;
    scoped.no_scope_provided = true;
    let action = canonical_next_action_for_triage(
        &triage,
        &scoped,
        None,
        CheckDiffProvenance::CommittedHistory,
    )?;
    if action.subject().item.as_deref() != Some("no_scope") {
        return Err("missing scope mislabeled".to_string());
    }
    Ok(())
}

#[test]
fn check_adapter_binds_diff_source_from_provenance_not_base() -> Result<(), String> {
    // Base presence identifies neither mode: a `--worktree` run
    // resolves a base yet analyzes the live tree, while a supplied
    // scope has no base yet is fixed replayable content.
    let top = test_finding("finding:top");
    let triage = HumanTriage {
        state: HumanTriageState::TopGap,
        selected: Some(&top),
        omitted: Vec::new(),
    };
    // Worktree with a resolved base stays the live tree.
    let output = test_output(vec![top.clone()]);
    let action =
        canonical_next_action_for_triage(&triage, &output, None, CheckDiffProvenance::Worktree)?;
    match &action.subject().diff_source {
        NextActionDiffSource::WorkingTree { .. } => {}
        other => return Err(format!("worktree run mislabeled: {other:?}")),
    }
    // A supplied scope without a base is fixed content, not the tree.
    let mut supplied = test_output(vec![top.clone()]);
    supplied.base = None;
    let action = canonical_next_action_for_triage(
        &triage,
        &supplied,
        None,
        CheckDiffProvenance::SuppliedScope,
    )?;
    match &action.subject().diff_source {
        NextActionDiffSource::Committed {
            base: None,
            head: None,
        } => {}
        other => return Err(format!("supplied scope mislabeled: {other:?}")),
    }
    // Committed history carries the compared base.
    let action = canonical_next_action_for_triage(
        &triage,
        &output,
        None,
        CheckDiffProvenance::CommittedHistory,
    )?;
    match &action.subject().diff_source {
        NextActionDiffSource::Committed {
            base: Some(base),
            head: None,
        } if base == "HEAD~1" => {}
        other => return Err(format!("committed run mislabeled: {other:?}")),
    }
    Ok(())
}

/// #7257: the pre-fix producer chose provenance from
/// `worktree_explicitly_provided`. A dirty-default run has that flag
/// false and `worktree_run` true; the adapter must not hide that the
/// flag-only selector yields committed history.
#[test]
fn worktree_flag_selector_misattributes_dirty_default_as_committed_history() -> Result<(), String> {
    let worktree_explicitly_provided = false;
    let worktree_run = true;
    let supplied_scope = false;
    let flag_only = if worktree_explicitly_provided {
        CheckDiffProvenance::Worktree
    } else if supplied_scope {
        CheckDiffProvenance::SuppliedScope
    } else {
        CheckDiffProvenance::CommittedHistory
    };
    if flag_only != CheckDiffProvenance::CommittedHistory {
        return Err("flag-only selector must still misattribute the dirty default".to_string());
    }
    let effective = CheckDiffProvenance::from_effective_source(worktree_run, supplied_scope);
    if effective != CheckDiffProvenance::Worktree {
        return Err("effective source must be the working tree".to_string());
    }

    let top = test_finding("finding:top");
    let triage = HumanTriage {
        state: HumanTriageState::TopGap,
        selected: Some(&top),
        omitted: Vec::new(),
    };
    let output = test_output(vec![top.clone()]);
    let misattributed = canonical_next_action_for_triage(&triage, &output, None, flag_only)?;
    match &misattributed.subject().diff_source {
        NextActionDiffSource::Committed { .. } => {}
        other => {
            return Err(format!(
                "flag-only provenance must claim committed history: {other:?}"
            ));
        }
    }
    let bound = canonical_next_action_for_triage(&triage, &output, None, effective)?;
    match &bound.subject().diff_source {
        NextActionDiffSource::WorkingTree { .. } => {}
        other => {
            return Err(format!(
                "effective provenance must claim the working tree: {other:?}"
            ));
        }
    }
    if bound.subject().item != misattributed.subject().item {
        return Err("item identity must not depend on provenance".to_string());
    }
    Ok(())
}

#[test]
fn check_adapter_never_fails_a_triage_state() -> Result<(), String> {
    // The renderer's defensive fallback exists only for producer bugs:
    // every triage state projects, so the canonical path decides.
    let top = test_finding("finding:top");
    let output = test_output(vec![top.clone()]);
    for state in [
        HumanTriageState::TopGap,
        HumanTriageState::NoActionableGap,
        HumanTriageState::StaticLimited,
        HumanTriageState::PreviewLimited,
        HumanTriageState::MissingScope,
    ] {
        let triage = HumanTriage {
            state,
            selected: Some(&top),
            omitted: Vec::new(),
        };
        let action = canonical_next_action_for_triage(
            &triage,
            &output,
            None,
            CheckDiffProvenance::CommittedHistory,
        )
        .map_err(|error| format!("{} must project: {error}", state.as_str()))?;
        let fallback = check_case_for_triage(&triage, &output);
        match action.stop() {
            Some(NextActionStop::CheckTriage { case, .. }) if *case == fallback => {}
            other => {
                return Err(format!(
                    "{} projection disagrees with its case: {other:?}",
                    state.as_str()
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn hidden_bullets_label_currentness_when_categories_mix() {
    // #7643: the count line names the mix; each bullet must connect to
    // its clause so a base-side row is not mistaken for an outranked
    // candidate.
    let top = super::super::tests::sample_finding();
    let mut base_side = super::super::tests::sample_finding();
    base_side.id = "finding:base".to_string();
    base_side.probe.id = ProbeId("finding:base".to_string());
    base_side.probe.location = SourceLocation::new("src/lib.rs", 26, 1);
    base_side.source_currentness = SourceCurrentness::BaseDeleted;
    let mut unresolved = super::super::tests::sample_finding();
    unresolved.id = "finding:unresolved".to_string();
    unresolved.probe.id = ProbeId("finding:unresolved".to_string());
    unresolved.probe.location = SourceLocation::new("src/lib.rs", 31, 1);
    unresolved.source_currentness = SourceCurrentness::UnresolvedSubject;
    let output =
        super::super::tests::bounded_output_with_findings(vec![top, base_side, unresolved]);
    let rendered = super::super::render(&output);
    assert!(
        rendered.contains("    - src/lib.rs:26 (weak, base-side); kind:"),
        "{rendered}"
    );
    assert!(
        rendered.contains("    - src/lib.rs:31 (weak, unresolved currentness); kind:"),
        "{rendered}"
    );
}

fn finding_at(id: &str, file: &str, class: ExposureClass) -> Finding {
    let mut finding = test_finding(id);
    finding.probe.location = SourceLocation::new(file, 1, 1);
    finding.class = class;
    finding
}

/// #9346 (same-owner): a production finding on a named owner/function,
/// in the producer's `<file>::<owner>` identity shape.
fn finding_for_owner(
    id: &str,
    file: &str,
    line: usize,
    class: ExposureClass,
    owner: &str,
) -> Finding {
    let mut finding = finding_at(id, file, class);
    finding.probe.location = SourceLocation::new(file, line, 1);
    finding.probe.owner = Some(SymbolId(format!("{file}::{owner}")));
    finding
}

/// #20297: a constant above the changed function has no next step, so it does
/// not lead the function by line number. A stronger key still decides first.
#[test]
fn start_here_prefers_the_equal_finding_with_a_next_step() {
    let file = "app/fee.py";
    let constant = finding_for_owner("constant", file, 3, ExposureClass::NoStaticPath, "<module>");
    let mut function = finding_for_owner("function", file, 9, ExposureClass::NoStaticPath, "fee");
    function.recommended_next_step = Some("add a test that calls `fee(`".to_string());
    let output = test_output(vec![constant.clone(), function.clone()]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("function")
    );

    let mut surer = constant;
    surer.confidence = function.confidence + 0.2;
    let output = test_output(vec![surer, function]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("constant")
    );
}

/// #9346: a decisive production verdict must lead Start here ahead of
/// an unknown probe seeded by a test-file edit. The unknown is listed
/// first so insertion order cannot masquerade as ranking.
#[test]
fn start_here_prefers_exposed_production_over_unknown_test_file() {
    let test_unknown = finding_at(
        "finding:test-unknown",
        "tests/pricing.rs",
        ExposureClass::StaticUnknown,
    );
    let production = finding_at("finding:production", "src/lib.rs", ExposureClass::Exposed);
    let output = test_output(vec![test_unknown, production]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:production")
    );
    assert_eq!(triage.state, HumanTriageState::NoActionableGap);
    let mut out = String::new();
    render_human_triage(
        &mut out,
        &triage,
        &output,
        &RiprConfig::default(),
        None,
        CheckDiffProvenance::CommittedHistory,
    );
    assert!(
        !out.contains("ripr cannot tell from reading the code"),
        "{out}"
    );
    assert!(out.contains("src/lib.rs"), "{out}");
}

const TOP_GAP_NO_POINTER: &str = "  Safe next action: look at the reason and related test below before changing a test; this is static advisory evidence only";

/// Render `Start here` for one selected gap finding.
fn render_top_gap(gap: Finding) -> String {
    let output = test_output(vec![gap]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(triage.state, HumanTriageState::TopGap);
    let mut out = String::new();
    render_human_triage(
        &mut out,
        &triage,
        &output,
        &RiprConfig::default(),
        None,
        CheckDiffProvenance::CommittedHistory,
    );
    out
}

/// #20589: a selected gap's `Next step` is the action line. It sits directly
/// under `State:`, above `File:`, it is printed once, and no line points at
/// an instruction further down.
#[test]
fn top_gap_next_step_is_the_action_line_and_is_printed_once() {
    const STEP: &str = "  Next step: Add an exact assertion for the changed value";
    let mut gap = finding_at("finding:gap", "src/lib.rs", ExposureClass::WeaklyExposed);
    gap.recommended_next_step = Some("Add an exact assertion for the changed value".to_string());
    let out = render_top_gap(gap);
    let lines: Vec<&str> = out.lines().collect();
    let state = lines.iter().position(|line| line.starts_with("  State: "));
    let step = lines.iter().position(|line| *line == STEP);
    let file = lines.iter().position(|line| line.starts_with("  File: "));
    assert!(state.is_some() && file.is_some(), "{out}");
    assert_eq!(step, state.map(|index| index + 1), "{out}");
    assert!(step < file, "{out}");
    assert_eq!(out.matches("Next step").count(), 1, "{out}");
    assert!(!out.contains("Safe next action"), "{out}");
    assert!(!out.contains("non-exposed"), "{out}");
}

/// #14173, #20589 negative control: a gap whose digest prints no `Next step`
/// keeps the action line that names the lines to read, and gains no
/// `Next step` line.
#[test]
fn top_gap_without_a_next_step_keeps_the_look_at_action_line() {
    let mut gap = finding_at("finding:gap", "src/lib.rs", ExposureClass::WeaklyExposed);
    gap.recommended_next_step = None;
    let out = render_top_gap(gap);
    assert!(!out.contains("Next step"), "{out}");
    assert_eq!(
        out.lines()
            .find(|line| line.starts_with("  Safe next action: ")),
        Some(TOP_GAP_NO_POINTER),
        "{out}"
    );
    assert_eq!(
        top_gap_action::NO_NEXT_STEP_LINE.trim_end_matches('\n'),
        TOP_GAP_NO_POINTER
    );
}

/// #14080: a complete-with-findings outcome for `finding_count` findings.
fn complete_outcome(
    finding_count: u64,
) -> Result<crate::analysis_outcome::AnalysisOutcome, String> {
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisOutcome, AnalysisOutcomeCounts, AnalysisOutcomeKind,
    };
    AnalysisOutcome::new(
        AnalysisOutcomeKind::CompleteWithFindings,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: finding_count,
            candidate_line_count: finding_count,
            probe_count: finding_count,
            finding_count,
        },
        Vec::new(),
    )
}

/// #14080: the `Start here` State and Safe next action lines of `output`.
fn start_here_lines(output: &CheckOutput) -> (String, String) {
    let triage = select_human_triage(output, &RiprConfig::default());
    let mut out = String::new();
    render_human_triage(
        &mut out,
        &triage,
        output,
        &RiprConfig::default(),
        None,
        CheckDiffProvenance::CommittedHistory,
    );
    let line = |prefix: &str| {
        out.lines()
            .find(|line| line.starts_with(prefix))
            .unwrap_or_default()
            .to_string()
    };
    (line("  State: "), line("  Safe next action: "))
}

const ALL_CLEAR_STATE: &str = "  State: no test gap found";
const ALL_CLEAR_ACTION: &str = "  Safe next action: none needed; tests appear to notice every changed behavior ripr checked. This is a static reading of the code, not a test run";
const NARROW_STATE: &str = "  State: no gap selected for repair";
const NARROW_ACTION: &str = "  Safe next action: none for this change; a test appears to notice it. This is a static reading of the code, not a test run";

/// #14080: a complete run whose every finding reads `exposed` answers the
/// reader in plain words: no gap, nothing needed, static evidence only.
#[test]
fn all_clear_start_here_says_no_gap_and_nothing_needed() -> Result<(), String> {
    let mut output = test_output(vec![
        finding_at("finding:a", "src/lib.rs", ExposureClass::Exposed),
        finding_at("finding:b", "src/pricing.rs", ExposureClass::Exposed),
    ]);
    output.analysis_outcome = Some(complete_outcome(2)?);
    let (state, action) = start_here_lines(&output);
    assert_eq!(state, ALL_CLEAR_STATE);
    assert_eq!(action, ALL_CLEAR_ACTION);
    Ok(())
}

/// #15313: the plain Summary never says `found` over a `State:` that says
/// `no test gap found`, and names the candidate-line count when two checks
/// share one edited line so "2 changed behaviors" matches the one-line edit.
#[test]
fn summary_agrees_with_state_and_names_shared_candidate_lines() -> Result<(), String> {
    // The real bounded render, with the same navigation and provenance as
    // `start_here_lines`, so Summary and State come from one decision path.
    let summary_of = |output: &CheckOutput| {
        crate::output::human::render_bounded_with_config_and_navigation(
            output,
            &RiprConfig::default(),
            None,
            CheckDiffProvenance::CommittedHistory,
        )
        .lines()
        .find(|line| line.starts_with("Summary: "))
        .unwrap_or_default()
        .to_string()
    };
    // All clear: two probes on one candidate line, every finding exposed.
    let mut clear = test_output(vec![
        finding_at("finding:a", "src/lib.rs", ExposureClass::Exposed),
        finding_at("finding:b", "src/lib.rs", ExposureClass::Exposed),
    ]);
    let mut outcome = complete_outcome(2)?;
    outcome.counts.candidate_line_count = 1;
    clear.analysis_outcome = Some(outcome);
    clear.summary = Summary {
        probes: 2,
        findings: 2,
        exposed: 2,
        ..Summary::default()
    };
    let (state, _) = start_here_lines(&clear);
    assert_eq!(state, ALL_CLEAR_STATE);
    let line = summary_of(&clear);
    assert!(
        line.starts_with("Summary: 2 changed behaviors checked on 1 candidate line: "),
        "shared line must be named; got: {line}"
    );
    assert!(
        line.ends_with(". No test gap") && !line.contains("found"),
        "all-clear Summary must not say found; got: {line}"
    );
    // Preview language: every finding reads noticed, but State keeps its
    // advisory wording, so the Summary must keep `found` too (review of
    // #15593: the first cut said "No test gap" here).
    let mut preview = clear.clone();
    for finding in &mut preview.findings {
        finding.language_status = Some(LanguageStatus::Preview);
    }
    let (state, _) = start_here_lines(&preview);
    assert_ne!(state, ALL_CLEAR_STATE);
    let line = summary_of(&preview);
    assert!(
        line.ends_with(": 2 appear noticed by tests"),
        "preview Summary must not claim the all-clear State withholds; got: {line}"
    );
    // Gap: the same shape with one finding not noticed keeps `found` and
    // State does not claim the all-clear.
    let mut gap = test_output(vec![
        finding_at("finding:a", "src/lib.rs", ExposureClass::WeaklyExposed),
        finding_at("finding:b", "src/lib.rs", ExposureClass::Exposed),
    ]);
    let mut outcome = complete_outcome(2)?;
    outcome.counts.candidate_line_count = 2;
    gap.analysis_outcome = Some(outcome);
    gap.summary = Summary {
        probes: 2,
        findings: 2,
        exposed: 1,
        weakly_exposed: 1,
        ..Summary::default()
    };
    let (state, _) = start_here_lines(&gap);
    assert_ne!(state, ALL_CLEAR_STATE);
    let line = summary_of(&gap);
    assert!(
        line.starts_with("Summary: 2 changed behaviors checked: ")
            && line.contains(": 1 appear noticed by tests, 1 partly noticed")
            && !line.contains("No test gap"),
        "gap Summary omits the all-clear words and the line note; got: {line}"
    );
    Ok(())
}

/// #14080 negative control: one finding of another class, even one that is
/// never selected (base-side evidence), withholds the all-clear wording
/// and is counted on the action line.
#[test]
fn all_clear_wording_is_withheld_when_another_finding_is_not_noticed() -> Result<(), String> {
    let mut base_side = finding_at(
        "finding:base",
        "src/lib.rs",
        ExposureClass::ReachableUnrevealed,
    );
    base_side.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    let mut unknown_base = finding_at(
        "finding:base-unknown",
        "src/lib.rs",
        ExposureClass::StaticUnknown,
    );
    unknown_base.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    let mut output = test_output(vec![
        finding_at("finding:a", "src/lib.rs", ExposureClass::Exposed),
        base_side,
    ]);
    output.analysis_outcome = Some(complete_outcome(2)?);
    let (state, action) = start_here_lines(&output);
    assert_eq!(state, NARROW_STATE);
    assert_eq!(
        action,
        "  Safe next action: none for this change; a test appears to notice it. 1 other finding did not read as noticed; see below. This is a static reading of the code, not a test run"
    );

    output.findings.push(unknown_base);
    output.analysis_outcome = Some(complete_outcome(3)?);
    let (state, action) = start_here_lines(&output);
    assert_eq!(state, NARROW_STATE);
    assert_eq!(
        action,
        "  Safe next action: none for this change; a test appears to notice it. 2 other findings did not read as noticed; see below. This is a static reading of the code, not a test run"
    );
    Ok(())
}

/// #14080 negative control: the all-clear wording needs a complete
/// analysis outcome. An absent or incomplete one keeps the narrow wording
/// even when every finding reads `exposed`.
#[test]
fn all_clear_wording_needs_a_complete_analysis_outcome() -> Result<(), String> {
    let mut output = test_output(vec![finding_at(
        "finding:a",
        "src/lib.rs",
        ExposureClass::Exposed,
    )]);
    assert_eq!(
        start_here_lines(&output),
        (NARROW_STATE.to_string(), NARROW_ACTION.to_string())
    );

    let mut incomplete = complete_outcome(1)?;
    incomplete.kind = crate::analysis_outcome::AnalysisOutcomeKind::PartialWithLimitations;
    output.analysis_outcome = Some(incomplete);
    assert_eq!(
        start_here_lines(&output),
        (NARROW_STATE.to_string(), NARROW_ACTION.to_string())
    );

    output.analysis_outcome = Some(complete_outcome(1)?);
    assert_eq!(
        start_here_lines(&output),
        (ALL_CLEAR_STATE.to_string(), ALL_CLEAR_ACTION.to_string())
    );
    Ok(())
}

/// #14080 negative control: the all-clear wording follows the shared
/// verification owner, so a working tree ripr did not analyze withholds
/// it even when every finding reads `exposed`.
#[test]
fn all_clear_wording_follows_the_shared_verification_verdict() -> Result<(), String> {
    let mut output = test_output(vec![finding_at(
        "finding:a",
        "src/lib.rs",
        ExposureClass::Exposed,
    )]);
    output.analysis_outcome = Some(complete_outcome(1)?);
    output.unanalyzed_working_tree = true;
    assert!(!output.verification().is_complete());
    assert_eq!(
        start_here_lines(&output),
        (NARROW_STATE.to_string(), NARROW_ACTION.to_string())
    );
    output.unanalyzed_working_tree = false;
    assert!(output.verification().is_complete());
    assert_eq!(
        start_here_lines(&output),
        (ALL_CLEAR_STATE.to_string(), ALL_CLEAR_ACTION.to_string())
    );
    Ok(())
}

/// #14080 negative control: a finding withheld by an owner opt-out was not
/// judged, so the run is not an all-clear even when every finding class
/// reads `exposed`.
#[test]
fn all_clear_wording_is_withheld_when_a_finding_is_withheld() -> Result<(), String> {
    let mut output = test_output(vec![
        finding_at("finding:a", "src/lib.rs", ExposureClass::Exposed),
        finding_at("finding:withheld", "src/pricing.rs", ExposureClass::Exposed),
    ]);
    output.analysis_outcome = Some(complete_outcome(2)?);
    output.owner_opt_outs = vec![crate::analysis::owner_opt_out::OwnerOptOut {
        finding_id: "finding:withheld".to_string(),
        owner: "shipping_cents".to_string(),
        reason: crate::analysis::owner_opt_out::OwnerOptOutReason::MutantsSkip,
        scope: crate::analysis::owner_opt_out::OwnerOptOutScope::Fn,
        scope_label: String::new(),
    }];
    assert_eq!(
        start_here_lines(&output),
        (NARROW_STATE.to_string(), NARROW_ACTION.to_string())
    );
    Ok(())
}

/// #14266: two candidates equal on every evidence key through
/// confidence order by exposure class, not by file path. The weaker
/// class sorts first by path and is listed first, so neither path order
/// nor insertion order can masquerade as ranking.
#[test]
fn start_here_breaks_an_evidence_tie_by_class_before_path() {
    let mut weak = finding_at(
        "finding:weak",
        "src/a_analysis.rs",
        ExposureClass::WeaklyExposed,
    );
    let mut gap = finding_at(
        "finding:unrevealed",
        "src/z_provider.rs",
        ExposureClass::ReachableUnrevealed,
    );
    for finding in [&mut weak, &mut gap] {
        finding.recommended_next_step = Some("inspect the related test".to_string());
        finding.confidence = 0.66;
    }
    let output = test_output(vec![weak.clone(), gap.clone()]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:unrevealed")
    );

    // Discriminating control: a higher-confidence weak gap still leads,
    // so class only breaks a tie and does not override earlier keys.
    weak.confidence = 0.9;
    let output = test_output(vec![gap, weak]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:weak")
    );
}

/// #14266 item 2: an advisory next step on a static-limited finding is
/// not a repair route (the screen never prints one for it), so it does
/// not lift the unknown over a gap that has no route either. The unknown
/// sorts first by path, is listed first and has the higher confidence.
#[test]
fn start_here_does_not_rank_an_unprintable_route_as_a_repair_route() {
    let mut unknown = finding_at(
        "finding:unknown",
        "src/a_analysis.rs",
        ExposureClass::PropagationUnknown,
    );
    unknown.recommended_next_step =
        Some("The indexed related tests do not establish a call".to_string());
    unknown.confidence = 0.9;
    let mut gap = finding_at(
        "finding:unrevealed",
        "src/z_provider.rs",
        ExposureClass::ReachableUnrevealed,
    );
    gap.confidence = 0.5;
    let output = test_output(vec![unknown.clone(), gap.clone()]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:unrevealed")
    );

    // Discriminating control: a next step on a finding that is not
    // static-limited still counts as a route and still leads.
    let mut routed = finding_at(
        "finding:routed-weak",
        "src/a_analysis.rs",
        ExposureClass::WeaklyExposed,
    );
    routed.recommended_next_step = Some("strengthen the assertion".to_string());
    routed.confidence = 0.9;
    let output = test_output(vec![routed, gap]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:routed-weak")
    );
}

/// A related test with the given relation, in the decision set.
fn related_by(
    name: &str,
    reason: crate::domain::RelationReason,
    confidence: Option<crate::domain::RelationConfidence>,
) -> crate::domain::RelatedTest {
    crate::domain::RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("tests/version.rs"),
        line: 10,
        oracle: None,
        oracle_kind: crate::domain::OracleKind::Unknown,
        oracle_strength: crate::domain::OracleStrength::Unknown,
        relation_reason: Some(reason),
        relation_confidence: confidence,
        miss: Some(crate::domain::RelatedTestMiss::NoCallPath),
        role: crate::domain::RelatedTestRole::Contributing,
        miss_support: None,
    }
}

/// #14734 (semver `ce1fef1`): a related test linked only by a shared
/// name token is advisory, so it does not lift a lower-confidence
/// unknown over the diff's higher-confidence one. The weakly linked
/// finding is listed first so insertion order cannot pass for ranking.
#[test]
fn start_here_does_not_rank_a_name_token_link_as_a_related_test() {
    use crate::domain::{RelationConfidence, RelationReason};
    let mut literal = finding_at(
        "finding:literal",
        "src/error.rs",
        ExposureClass::StaticUnknown,
    );
    literal.confidence = 0.3;
    literal.related_tests = vec![related_by(
        "test_digit_after_wildcard",
        RelationReason::WeakTokenSubstring,
        Some(RelationConfidence::Low),
    )];
    let mut predicate = finding_at(
        "finding:predicate",
        "src/error.rs",
        ExposureClass::InfectionUnknown,
    );
    predicate.confidence = 0.43;
    for finding in [&mut literal, &mut predicate] {
        finding.recommended_next_step = Some("inspect the change".to_string());
    }
    let selected = |findings: Vec<Finding>| {
        let output = test_output(findings);
        select_human_triage(&output, &RiprConfig::default())
            .selected
            .map(|finding| finding.id.clone())
    };
    assert_eq!(
        selected(vec![literal.clone(), predicate.clone()]),
        Some("finding:predicate".to_string())
    );

    // Fixture-helper affinity is the other `Low` relation and is advisory
    // too.
    literal.related_tests = vec![related_by(
        "test_digit_after_wildcard",
        RelationReason::FixtureOwnerAffinity,
        Some(RelationConfidence::Low),
    )];
    assert_eq!(
        selected(vec![literal.clone(), predicate.clone()]),
        Some("finding:predicate".to_string())
    );

    // `Opaque` ranks below `Low`, so a stored row carrying it does not
    // count either.
    literal.related_tests = vec![related_by(
        "test_digit_after_wildcard",
        RelationReason::SameTestFile,
        Some(RelationConfidence::Opaque),
    )];
    assert_eq!(
        selected(vec![literal.clone(), predicate.clone()]),
        Some("finding:predicate".to_string())
    );

    // A `Medium` relation (same test file) still counts as a related test.
    literal.related_tests = vec![related_by(
        "test_digit_after_wildcard",
        RelationReason::SameTestFile,
        Some(RelationConfidence::Medium),
    )];
    assert_eq!(
        selected(vec![predicate.clone(), literal.clone()]),
        Some("finding:literal".to_string())
    );

    // Discriminating control: a test the analyzer links through a call
    // keeps its lead over a higher-confidence finding with no test.
    literal.related_tests = vec![related_by(
        "test_digit_after_wildcard",
        RelationReason::HelperOwnerCall,
        Some(RelationConfidence::High),
    )];
    assert_eq!(
        selected(vec![predicate.clone(), literal.clone()]),
        Some("finding:literal".to_string())
    );

    // A row from an older artifact carries no relation confidence and
    // still counts, as before.
    literal.related_tests = vec![related_by(
        "test_digit_after_wildcard",
        RelationReason::WeakTokenSubstring,
        None,
    )];
    assert_eq!(
        selected(vec![predicate, literal]),
        Some("finding:literal".to_string())
    );
}

/// #21212: a line with no test path and no named limit leads a routed weak
/// gap with better evidence. With a named limit, among preview findings or as a
/// base-side row the weak gap keeps the lead.
#[test]
fn start_here_leads_with_an_unexplained_no_path_line() {
    let mut weak = finding_at(
        "finding:weak",
        "src/a_analysis.rs",
        ExposureClass::WeaklyExposed,
    );
    weak.recommended_next_step = Some("strengthen the assertion".to_string());
    weak.confidence = 0.9;
    assert!(has_ranked_repair_route(&weak));
    let mut no_path = finding_at(
        "finding:no-path",
        "src/z_provider.rs",
        ExposureClass::NoStaticPath,
    );
    no_path.confidence = 0.3;
    let selected_over = |weak: &Finding, no_path: &Finding| {
        let output = test_output(vec![weak.clone(), no_path.clone()]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        triage.selected.map(|finding| finding.id.clone())
    };
    let selected = |no_path: &Finding| selected_over(&weak, no_path);
    assert_eq!(selected(&no_path).as_deref(), Some("finding:no-path"));
    let rendered = |finding: &Finding| {
        let output = test_output(vec![finding.clone()]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(triage.state, HumanTriageState::StaticLimited);
        let mut out = String::new();
        render_human_triage(
            &mut out,
            &triage,
            &output,
            &RiprConfig::default(),
            None,
            CheckDiffProvenance::CommittedHistory,
        );
        out
    };
    let named = "State: a possible test gap (no test path found)";
    assert!(rendered(&no_path).contains(named));

    let mut limited = no_path.clone();
    limited.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    assert_eq!(selected(&limited).as_deref(), Some("finding:weak"));
    assert!(!rendered(&limited).contains(named));

    let mut base_side = no_path.clone();
    base_side.source_currentness = SourceCurrentness::BaseDeleted;
    assert_eq!(selected(&base_side).as_deref(), Some("finding:weak"));

    // Both rows are preview findings, so the preview key cannot decide.
    let preview = |finding: &Finding| {
        let mut finding = finding.clone();
        finding.language = Some(LanguageId::TypeScript);
        finding.language_status = Some(LanguageStatus::Preview);
        finding
    };
    assert_eq!(
        selected_over(&preview(&weak), &preview(&no_path)).as_deref(),
        Some("finding:weak")
    );
}

/// #21212: the order of two rows does not turn a run that holds a gap into a
/// limited one, and Rust tests ripr could not read keep the undecided words.
#[test]
fn an_unexplained_no_path_lead_keeps_the_run_state_and_yields_to_unread_tests() -> Result<(), String>
{
    use crate::analysis_outcome::AnalysisOutcomeKind::{
        CompleteWithFindings, PartialWithLimitations,
    };
    let no_path = finding_at(
        "finding:no-path",
        "src/z_provider.rs",
        ExposureClass::NoStaticPath,
    );
    let other = |class| finding_at("finding:other", "src/a_analysis.rs", class);
    let run = |kind, other: Finding| -> Result<_, String> {
        let output =
            crate::output::human::agent_tests::outcome_output(kind, vec![other, no_path.clone()])?;
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:no-path")
        );
        let mut out = String::new();
        render_human_triage(
            &mut out,
            &triage,
            &output,
            &RiprConfig::default(),
            None,
            CheckDiffProvenance::CommittedHistory,
        );
        Ok((triage.state, out))
    };
    let possible = "State: a possible test gap (no test path found)";
    let action = "Safe next action: look at the reason below and the existing tests";

    let (state, out) = run(CompleteWithFindings, other(ExposureClass::WeaklyExposed))?;
    assert_eq!(state, HumanTriageState::TopGap);
    assert!(out.contains(possible) && out.contains(action), "{out}");

    let (state, out) = run(CompleteWithFindings, other(ExposureClass::StaticUnknown))?;
    assert_eq!(state, HumanTriageState::StaticLimited);
    assert!(out.contains(possible) && out.contains(action), "{out}");

    let (_, out) = run(PartialWithLimitations, other(ExposureClass::WeaklyExposed))?;
    assert!(!out.contains(possible), "{out}");
    assert!(
        out.contains("State: ripr cannot tell from reading the code"),
        "{out}"
    );
    Ok(())
}

/// #14266 item 2: static-limited findings share one tier, so the
/// evidence keys still order them among themselves. A `no_static_path`
/// finding sorts first by path, is listed first and has the better class
/// rank, but the unknown carries a gap identity and wins on that key.
#[test]
fn start_here_orders_static_limited_findings_by_evidence_not_class() {
    let mut no_path = finding_at(
        "finding:no-path",
        "src/a_display.rs",
        ExposureClass::NoStaticPath,
    );
    no_path.recommended_next_step = Some("Tests cannot close this limitation".to_string());
    no_path.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    let mut unknown = finding_at(
        "finding:unknown-with-gap",
        "src/z_impls.rs",
        ExposureClass::InfectionUnknown,
    );
    unknown.recommended_next_step = Some("Open the related test".to_string());
    unknown.canonical_gap = Some(FindingCanonicalGap {
        id: "gap:rust:src/z_impls.rs:cmp:return_value".to_string(),
        language: "rust".to_string(),
        file: "src/z_impls.rs".to_string(),
        owner: "cmp".to_string(),
        behavior_kind: "return_value".to_string(),
        probe_kind: "return_value".to_string(),
        normalized_discriminator: "let_some_rhs".to_string(),
    });
    for finding in [&mut no_path, &mut unknown] {
        finding.confidence = 0.45;
    }
    let output = test_output(vec![no_path.clone(), unknown.clone()]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:unknown-with-gap")
    );

    // Control: with equal evidence the class tie-break still puts the
    // no-path finding first, so the tier does not reverse class order.
    unknown.canonical_gap = None;
    let output = test_output(vec![unknown, no_path]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:no-path")
    );
}

/// #21212: a change ripr could not classify carries a gap
/// identity, a weak finding behind a named limit does not. The weak finding
/// still leads, because it names a possible gap.
#[test]
fn start_here_prefers_a_limited_weak_finding_over_an_unclassified_change() {
    let mut unclassified = finding_at(
        "finding:unclassified-let",
        "src/a_prefix.rs",
        ExposureClass::StaticUnknown,
    );
    unclassified.confidence = 0.30;
    unclassified.canonical_gap = Some(FindingCanonicalGap {
        id: "gap:rust:src/a_prefix.rs:prefix_matches:static_unknown".to_string(),
        language: "rust".to_string(),
        file: "src/a_prefix.rs".to_string(),
        owner: "prefix_matches".to_string(),
        behavior_kind: "static_unknown".to_string(),
        probe_kind: "static_unknown".to_string(),
        normalized_discriminator: "let_mut_path".to_string(),
    });
    let mut weak = finding_at(
        "finding:limited-weak",
        "src/z_prefix.rs",
        ExposureClass::WeaklyExposed,
    );
    weak.confidence = 0.66;
    weak.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);

    let output = test_output(vec![unclassified.clone(), weak.clone()]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:limited-weak")
    );

    // Control: `no_static_path` behind a named limit names no gap either, so
    // between it and the unknown the evidence keys still decide.
    let mut no_path = weak;
    no_path.id = "finding:no-path".to_string();
    no_path.class = ExposureClass::NoStaticPath;
    let output = test_output(vec![no_path, unclassified]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:unclassified-let")
    );
}

/// #9346: the same preference covers a weak production gap.
#[test]
fn start_here_prefers_weak_production_over_unknown_test_file() {
    let test_unknown = finding_at(
        "finding:test-unknown",
        "tests/pricing.rs",
        ExposureClass::StaticUnknown,
    );
    let production = finding_at(
        "finding:production",
        "src/lib.rs",
        ExposureClass::WeaklyExposed,
    );
    let output = test_output(vec![test_unknown, production]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:production")
    );
    assert_eq!(triage.state, HumanTriageState::TopGap);
}

/// #9346: with no decisive production verdict the limitation headline
/// stays: a production unknown is selected over a test-file unknown,
/// and a lone test-file unknown still leads.
#[test]
fn start_here_keeps_static_limited_when_all_probes_are_unknown() {
    let test_unknown = finding_at(
        "finding:test-unknown",
        "tests/pricing.rs",
        ExposureClass::StaticUnknown,
    );
    let production_unknown = finding_at(
        "finding:production-unknown",
        "src/lib.rs",
        ExposureClass::StaticUnknown,
    );
    let output = test_output(vec![test_unknown, production_unknown]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:production-unknown")
    );
    assert_eq!(triage.state, HumanTriageState::StaticLimited);

    let output = test_output(vec![finding_at(
        "finding:test-unknown",
        "tests/pricing.rs",
        ExposureClass::StaticUnknown,
    )]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(triage.state, HumanTriageState::StaticLimited);
}

/// #9346: file role leads the ranking, so a production unknown is
/// never demoted below a decisive test-file finding.
#[test]
fn start_here_does_not_demote_production_unknown_below_test_decisive() {
    let test_decisive = finding_at(
        "finding:test-decisive",
        "tests/pricing.rs",
        ExposureClass::WeaklyExposed,
    );
    let production_unknown = finding_at(
        "finding:production-unknown",
        "src/lib.rs",
        ExposureClass::StaticUnknown,
    );
    let output = test_output(vec![test_decisive, production_unknown]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:production-unknown")
    );
    assert_eq!(triage.state, HumanTriageState::StaticLimited);
}

/// #19572 pair: a `let` unknown at line 9 and an `exposed` finding of
/// `family` at `decisive_line`, both in `version`. The unknown is listed
/// first so insertion order cannot masquerade as ranking.
fn prefix_let_and_exposed(
    let_statement: &str,
    family: ProbeFamily,
    decisive_line: usize,
) -> Vec<Finding> {
    prefix_let_and_exposed_field(let_statement, family, decisive_line, "minor: k + 1")
}

/// [`prefix_let_and_exposed`] with the exposed finding's own expression.
fn prefix_let_and_exposed_field(
    let_statement: &str,
    family: ProbeFamily,
    decisive_line: usize,
    field_expression: &str,
) -> Vec<Finding> {
    let mut unknown = finding_for_owner(
        "finding:let-unknown",
        "src/lib.rs",
        9,
        ExposureClass::StaticUnknown,
        "version",
    );
    unknown.probe.expression = let_statement.to_string();
    unknown.probe.before = Some("let k = 5;".to_string());
    unknown.probe.after = Some(let_statement.to_string());
    let mut decisive = finding_for_owner(
        "finding:field-exposed",
        "src/lib.rs",
        decisive_line,
        ExposureClass::Exposed,
        "version",
    );
    decisive.probe.family = family;
    decisive.probe.expression = field_expression.to_string();
    vec![unknown, decisive]
}

fn selected_id(findings: Vec<Finding>) -> Option<String> {
    let output = test_output(findings);
    let triage = select_human_triage(&output, &RiprConfig::default());
    triage.selected.map(|finding| finding.id.clone())
}

/// #19572: a closed prefix `let` (literals, names, arithmetic) with a
/// real before/after edit stays behind an `exposed` field construction
/// below it on the same owner, so Start here keeps a plain gap id.
#[test]
fn start_here_prefers_exposed_field_over_closed_prefix_let_static_unknown() {
    for let_statement in [
        "let k = 2;",
        "let k: u64 = major + 2;",
        "    let mut k = minor * 3 - 1;",
    ] {
        let output = test_output(prefix_let_and_exposed(
            let_statement,
            ProbeFamily::FieldConstruction,
            12,
        ));
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:field-exposed"),
            "{let_statement}"
        );
        assert_eq!(triage.state, HumanTriageState::NoActionableGap);
        let mut out = String::new();
        render_human_triage(
            &mut out,
            &triage,
            &output,
            &RiprConfig::default(),
            None,
            CheckDiffProvenance::CommittedHistory,
        );
        assert!(!out.contains("static_unknown"), "{out}");
    }
}

/// #19572 control: a prefix `let` whose initializer runs other code is
/// an independent edit and keeps its unknown headline beside an
/// `exposed` field construction (the `infect_value_returned` shape).
#[test]
fn start_here_keeps_open_prefix_let_unknown_beside_exposed_field() {
    for let_statement in [
        "let result = helper(amount * MULTIPLIER);",
        "let k = values[0];",
        "let k = input.len();",
        "let k = config.minor;",
        "let k = vec![1];",
        "let k = { 2 };",
        "let k = major as u8;",
        "let k = &minor;",
        "let k = if major > 1 { 2 } else { 3 };",
        "let k = 2; helper();",
        "let k = 2",
        "let k;",
        "k = 2;",
        "let _ = 2;",
        "let (k, j) = 2;",
        "let Some(k) = 2;",
    ] {
        assert_eq!(
            selected_id(prefix_let_and_exposed(
                let_statement,
                ProbeFamily::FieldConstruction,
                12
            ))
            .as_deref(),
            Some("finding:let-unknown"),
            "{let_statement}"
        );
    }
}

/// #19572 control: only an `exposed` field construction below the `let`
/// covers it. Another exposed family, or a field above the `let`, is a
/// second edit in the same function.
#[test]
fn start_here_keeps_closed_prefix_let_unknown_beside_other_exposed_edits() {
    for (family, decisive_line) in [
        (ProbeFamily::ReturnValue, 12),
        (ProbeFamily::Predicate, 12),
        (ProbeFamily::FieldConstruction, 8),
        (ProbeFamily::FieldConstruction, 9),
    ] {
        assert_eq!(
            selected_id(prefix_let_and_exposed(
                "let k = 2;",
                family.clone(),
                decisive_line
            ))
            .as_deref(),
            Some("finding:let-unknown"),
            "{family:?} at line {decisive_line}"
        );
    }
}

/// #19572 control: an `exposed` field that does not read the `let`
/// binding leaves the `let` as a second edit with its own headline. Both
/// shapes are green under the old `let` in a real test run: the binding
/// feeds only an unasserted field or an untaken early return, while the
/// exposed field is a literal edit of its own.
#[test]
fn start_here_keeps_closed_prefix_let_unknown_beside_a_field_that_does_not_read_it() {
    for field_expression in [
        "minor: 8",
        "minor: 7 + 1",
        "minor",
        "minor: kk",
        "minor: k2 + 1",
        "k: minor",
        "minor: other.k",
        "minor: k(1)",
        "minor: k::MAX",
        "minor: limits::k",
    ] {
        assert_eq!(
            selected_id(prefix_let_and_exposed_field(
                "let k = 6;",
                ProbeFamily::FieldConstruction,
                13,
                field_expression
            ))
            .as_deref(),
            Some("finding:let-unknown"),
            "{field_expression}"
        );
    }
}

/// #19572: shorthand and typed bindings still tie the field to its `let`.
#[test]
fn start_here_prefers_exposed_field_that_reads_the_prefix_let_binding() {
    for (let_statement, field_expression) in [
        ("let minor = 6;", "minor"),
        ("let mut k: u64 = 6;", "minor: k"),
        ("let k = 6;", "minor: major * k"),
    ] {
        assert_eq!(
            selected_id(prefix_let_and_exposed_field(
                let_statement,
                ProbeFamily::FieldConstruction,
                13,
                field_expression
            ))
            .as_deref(),
            Some("finding:field-exposed"),
            "{let_statement} / {field_expression}"
        );
    }
}

/// #9346 (same-owner): the live witness shape — a whole-function
/// `static_unknown` at the signature line and a decisive predicate
/// probe on the next line, both for the same production function.
/// The decisive probe leads; the unknown is listed first so insertion
/// order cannot masquerade as ranking.
#[test]
fn start_here_prefers_same_owner_exposed_over_production_static_unknown() {
    let unknown = finding_for_owner(
        "finding:fn-unknown",
        "src/lib.rs",
        1,
        ExposureClass::StaticUnknown,
        "discount_cents",
    );
    let decisive = finding_for_owner(
        "finding:line-decisive",
        "src/lib.rs",
        2,
        ExposureClass::Exposed,
        "discount_cents",
    );
    let output = test_output(vec![unknown, decisive]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:line-decisive")
    );
    assert_eq!(triage.state, HumanTriageState::NoActionableGap);
    let mut out = String::new();
    render_human_triage(
        &mut out,
        &triage,
        &output,
        &RiprConfig::default(),
        None,
        CheckDiffProvenance::CommittedHistory,
    );
    assert!(
        !out.contains("ripr cannot tell from reading the code"),
        "{out}"
    );
    assert!(out.contains("src/lib.rs"), "{out}");
}

/// #9346 (same-owner): every unknown class is shadowed by a weak
/// decisive sibling on the same owner.
#[test]
fn start_here_prefers_same_owner_weak_over_production_unknowns() {
    for unknown_class in [
        ExposureClass::StaticUnknown,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
    ] {
        let unknown = finding_for_owner(
            "finding:fn-unknown",
            "src/lib.rs",
            1,
            unknown_class.clone(),
            "discount_cents",
        );
        let decisive = finding_for_owner(
            "finding:line-decisive",
            "src/lib.rs",
            2,
            ExposureClass::WeaklyExposed,
            "discount_cents",
        );
        let output = test_output(vec![unknown, decisive]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:line-decisive"),
            "{unknown_class:?} must be shadowed by its same-owner weak sibling"
        );
        assert_eq!(triage.state, HumanTriageState::TopGap);
    }
}

/// #9346 (same-owner): shadowing is scoped to the owner — a decisive
/// verdict on a different function does not demote this function's
/// production unknown.
#[test]
fn start_here_keeps_production_unknown_when_decisive_is_different_owner() {
    let unknown = finding_for_owner(
        "finding:fn-unknown",
        "src/lib.rs",
        1,
        ExposureClass::StaticUnknown,
        "discount_cents",
    );
    let other = finding_for_owner(
        "finding:other-decisive",
        "src/lib.rs",
        9,
        ExposureClass::Exposed,
        "tax_cents",
    );
    let output = test_output(vec![other, unknown]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:fn-unknown")
    );
    assert_eq!(triage.state, HumanTriageState::StaticLimited);
}

/// #9346 (same-owner): a lone production unknown keeps leading with
/// the limitation state.
#[test]
fn start_here_keeps_static_limited_for_lone_production_unknown() {
    let output = test_output(vec![finding_for_owner(
        "finding:fn-unknown",
        "src/lib.rs",
        1,
        ExposureClass::StaticUnknown,
        "discount_cents",
    )]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:fn-unknown")
    );
    assert_eq!(triage.state, HumanTriageState::StaticLimited);
}

/// #9346 (same-owner): an unknown that names its owner only through
/// the canonical gap is still shadowed by a decisive sibling whose
/// identity comes from `probe.owner`.
#[test]
fn start_here_shadows_unknown_named_only_by_canonical_gap() {
    let mut unknown = finding_for_owner(
        "finding:fn-unknown",
        "src/lib.rs",
        1,
        ExposureClass::StaticUnknown,
        "discount_cents",
    );
    unknown.probe.owner = None;
    unknown.canonical_gap = Some(FindingCanonicalGap {
        id: "gap:rust:src/lib.rs:discount_cents:static_unknown".to_string(),
        language: "rust".to_string(),
        file: "src/lib.rs".to_string(),
        owner: "discount_cents".to_string(),
        behavior_kind: "static_unknown".to_string(),
        probe_kind: "static_unknown".to_string(),
        normalized_discriminator: "pub_fn_discount_cents".to_string(),
    });
    let decisive = finding_for_owner(
        "finding:line-decisive",
        "src/lib.rs",
        2,
        ExposureClass::Exposed,
        "discount_cents",
    );
    let output = test_output(vec![unknown, decisive]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:line-decisive")
    );
    assert_eq!(triage.state, HumanTriageState::NoActionableGap);
}

/// #9346 review (same-behavior): a production finding whose probe
/// carries its changed behavior (family, changed line, and the
/// before/after delta the diff producer recorded), so an independent
/// edit can name its own changed behavior, unlike the whole-function
/// fallback unknown whose delta is absent or behavior-neutral.
fn finding_with_change(
    id: &str,
    line: usize,
    class: ExposureClass,
    family: ProbeFamily,
    before: &str,
    after: &str,
    discriminator: &str,
) -> Finding {
    let mut finding = finding_for_owner(id, "src/lib.rs", line, class, "price");
    finding.probe.family = family;
    finding.probe.expression = after.to_string();
    finding.probe.before = Some(before.to_string());
    finding.probe.after = Some(after.to_string());
    finding.canonical_gap = Some(FindingCanonicalGap {
        id: format!("gap:rust:src/lib.rs:price:{discriminator}"),
        language: "rust".to_string(),
        file: "src/lib.rs".to_string(),
        owner: "price".to_string(),
        behavior_kind: discriminator.to_string(),
        probe_kind: finding.probe.family.as_str().to_string(),
        normalized_discriminator: discriminator.to_string(),
    });
    finding
}

/// #9346 review: two independent edits in one function — a changed
/// signature type bound (its own unknown probe, on the signature
/// line, with a substantive before/after) and an observed predicate
/// change (decisive probe, body line, different discriminator).
/// Owner identity alone must not shadow the bound's unknown: it
/// still leads, with its limitation state, because the decisive
/// verdict never examined the bound change.
#[test]
fn start_here_keeps_unknown_for_independent_edit_in_same_function() {
    let bound_unknown = finding_with_change(
        "finding:bound-unknown",
        1,
        ExposureClass::StaticUnknown,
        ProbeFamily::StaticUnknown,
        "pub fn price<T: Copy>(amount: i32) -> i32 {",
        "pub fn price<T: Clone>(amount: i32) -> i32 {",
        "pub_fn_price<t_clone>amount_i32",
    );
    let decisive = finding_with_change(
        "finding:predicate-decisive",
        2,
        ExposureClass::Exposed,
        ProbeFamily::Predicate,
        "amount >= threshold",
        "amount > threshold",
        "amount==threshold",
    );
    let output = test_output(vec![decisive, bound_unknown]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:bound-unknown")
    );
    assert_eq!(triage.state, HumanTriageState::StaticLimited);
    let mut out = String::new();
    render_human_triage(
        &mut out,
        &triage,
        &output,
        &RiprConfig::default(),
        None,
        CheckDiffProvenance::CommittedHistory,
    );
    assert!(
        out.contains("ripr cannot tell from reading the code whether tests would notice this"),
        "{out}"
    );
}

/// #9346 review: the witnessed whole-function shape with an explicit
/// recorded delta — the signature line is re-added unchanged
/// (before == after), so the unknown names no distinct change and
/// the decisive predicate verdict on the line below still leads.
#[test]
fn start_here_shadows_whole_function_unknown_with_unchanged_signature_delta() {
    let signature = "pub fn price(amount: i32) -> i32 {";
    let whole_fn_unknown = finding_with_change(
        "finding:fn-unknown",
        1,
        ExposureClass::StaticUnknown,
        ProbeFamily::StaticUnknown,
        signature,
        signature,
        "pub_fn_price_amount_i32",
    );
    let decisive = finding_with_change(
        "finding:predicate-decisive",
        2,
        ExposureClass::Exposed,
        ProbeFamily::Predicate,
        "amount >= threshold",
        "amount > threshold",
        "amount==threshold",
    );
    let output = test_output(vec![whole_fn_unknown, decisive]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:predicate-decisive")
    );
    assert_eq!(triage.state, HumanTriageState::NoActionableGap);
}

/// #9346 review: a decisive verdict on the very changed line and
/// behavior subject an unknown probe names shadows that unknown,
/// even though the unknown carries a substantive delta.
#[test]
fn start_here_shadows_unknown_when_decisive_covers_same_changed_line() {
    let unknown = finding_with_change(
        "finding:line-unknown",
        2,
        ExposureClass::InfectionUnknown,
        ProbeFamily::Predicate,
        "amount >= threshold",
        "amount > threshold",
        "amount==threshold",
    );
    let decisive = finding_with_change(
        "finding:line-decisive",
        2,
        ExposureClass::WeaklyExposed,
        ProbeFamily::Predicate,
        "amount >= threshold",
        "amount > threshold",
        "amount==threshold",
    );
    let output = test_output(vec![unknown, decisive]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:line-decisive")
    );
    assert_eq!(triage.state, HumanTriageState::TopGap);
}

/// #9346 review: `[analysis] production_like_targets` opts a file
/// under `tests/` into production-like treatment, so its findings
/// rank as production here exactly as the producer seeded them —
/// a lone opted-in unknown leads, where the same file un-opted
/// would rank as test evidence behind the production verdict.
#[test]
fn start_here_ranks_production_like_opted_in_test_file_as_production() {
    let opted_in_unknown = finding_at(
        "finding:opted-in-unknown",
        "tests/harness.rs",
        ExposureClass::StaticUnknown,
    );
    let production = finding_at("finding:production", "src/lib.rs", ExposureClass::Exposed);
    let output = test_output(vec![production, opted_in_unknown]);

    let mut config = RiprConfig::default();
    config
        .analysis
        .production_like_targets
        .insert(PathBuf::from("tests/harness.rs"));
    let triage = select_human_triage(&output, &config);
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:opted-in-unknown")
    );
    assert_eq!(triage.state, HumanTriageState::StaticLimited);

    // Control: without the opt-in the same pair keeps the existing
    // production-over-test-evidence order.
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:production")
    );
}

/// #9346 review: repository automation (`xtask/src/**`) seeds diff
/// probes as reviewed behavior (`seeds_diff_probes`), so it ranks
/// in its own tier — ahead of test evidence, behind ordinary
/// production — instead of as ordinary test evidence.
#[test]
fn start_here_ranks_repo_automation_between_production_and_test_evidence() {
    let test_decisive = finding_at(
        "finding:test-decisive",
        "tests/pricing.rs",
        ExposureClass::WeaklyExposed,
    );
    let automation_unknown = finding_at(
        "finding:automation-unknown",
        "xtask/src/main.rs",
        ExposureClass::StaticUnknown,
    );
    let output = test_output(vec![test_decisive, automation_unknown]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:automation-unknown")
    );
    assert_eq!(triage.state, HumanTriageState::StaticLimited);

    // The tier is not ordinary production: a production verdict
    // still leads over the automation unknown.
    let production = finding_at("finding:production", "src/lib.rs", ExposureClass::Exposed);
    let automation_unknown = finding_at(
        "finding:automation-unknown",
        "xtask/src/main.rs",
        ExposureClass::StaticUnknown,
    );
    let output = test_output(vec![automation_unknown, production]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:production")
    );
    assert_eq!(triage.state, HumanTriageState::NoActionableGap);
}

#[test]
fn hidden_bullets_stay_unlabeled_when_the_set_is_single_category() {
    // A single-category omitted set keeps the legacy bullet: the count
    // line already names the one category that applies.
    let top = super::super::tests::sample_finding();
    let mut omitted = super::super::tests::sample_finding();
    omitted.id = "finding:omitted".to_string();
    omitted.probe.id = ProbeId("finding:omitted".to_string());
    omitted.probe.location = SourceLocation::new("src/lib.rs", 21, 1);
    let output = super::super::tests::bounded_output_with_findings(vec![top, omitted]);
    let rendered = super::super::render(&output);
    // Exactly one omitted bullet, and no per-bullet currentness label:
    // the count line already named the single category.
    assert_eq!(rendered.matches("\n    - src/").count(), 1, "{rendered}");
    assert!(
        !rendered.contains("(weak, lower-priority candidate)"),
        "{rendered}"
    );
    assert!(!rendered.contains("(weak, base-side)"), "{rendered}");
    assert!(
        !rendered.contains("(weak, unresolved currentness)"),
        "{rendered}"
    );
}

#[test]
fn python_no_card_generic_reason_distinguishes_named_and_empty_missing() {
    let named = vec!["Add an assertion on the changed owner's output.".to_string()];
    assert_eq!(
        python_no_card_generic_reason(&named),
        "static evidence names the missing check but not enough to build a card from it"
    );
    assert_eq!(
        python_no_card_generic_reason(&[]),
        "static evidence names no concrete missing check"
    );
}

#[test]
fn multi_comparison_predicate_names_the_condition_and_boundary_rows() {
    // #13790: the Missing check names a several-comparison predicate.
    let missing = ["A strong Python oracle reaches `discount`, but static evidence does not place a related test input at the changed predicate boundary. The changed predicate `rate < 0 or rate >= 1` holds 2 relational comparisons; static evidence cannot establish which boundary a related test call pins.".to_string()];
    let predicate = multi_comparison_predicate(&missing);
    assert_eq!(
        predicate,
        Some(MultiComparisonPredicate {
            condition: "rate < 0 or rate >= 1".to_string(),
            comparisons: 2,
        })
    );
    let Some(predicate) = predicate else {
        return;
    };
    assert_eq!(
        predicate.manual_test_shape(),
        "add one test row per boundary (`rate == 0`, `rate == 1`)"
    );
    // A chained comparison yields both boundaries, literal on the right.
    let chained = MultiComparisonPredicate {
        condition: "0 <= rate < 1".to_string(),
        comparisons: 2,
    };
    assert_eq!(
        chained.manual_test_shape(),
        "add one test row per boundary (`rate == 0`, `rate == 1`)"
    );
    // An operand that is not a plain name or literal keeps the shape only.
    let computed = MultiComparisonPredicate {
        condition: "len(xs) > 0 and x < limit(y)".to_string(),
        comparisons: 2,
    };
    assert_eq!(
        computed.manual_test_shape(),
        "add one test row per boundary of the predicate"
    );
    // A mixed predicate with an equality term the producer did not
    // count keeps the shape only (no extra `x == 1` row).
    let mixed = MultiComparisonPredicate {
        condition: "x < 0 or x != 1 or x >= 2".to_string(),
        comparisons: 2,
    };
    assert_eq!(
        mixed.manual_test_shape(),
        "add one test row per boundary of the predicate"
    );
    // Rows that disagree with the counted comparisons keep the shape only.
    let miscounted = MultiComparisonPredicate {
        condition: "rate < 0 or rate >= 1".to_string(),
        comparisons: 3,
    };
    assert_eq!(
        miscounted.manual_test_shape(),
        "add one test row per boundary of the predicate"
    );
    // Other Missing checks, a single comparison and a computed operand
    // are not this shape.
    assert_eq!(
        multi_comparison_predicate(&["The changed predicate `x < limit(y)` compares a computed operand; static evidence cannot establish that a related test call pins its boundary".to_string()]),
        None
    );
    assert_eq!(
        multi_comparison_predicate(&[
            "The changed predicate `x < 1` holds 1 relational comparisons".to_string()
        ]),
        None
    );
    assert_eq!(multi_comparison_predicate(&[]), None);
}

#[test]
fn unresolved_boundary_operand_names_the_unbindable_side() {
    // #11103: the boundary decline names the equality in the Missing
    // check but one side reads `values: unresolved`.
    assert_eq!(
        unresolved_boundary_operand(&["A strong Python oracle reaches `discounted_total`, but static evidence does not place a related test input at the changed predicate boundary. No strong related test call places amount equal to DISCOUNT_THRESHOLD; observed amount values: 20000, 5000; observed DISCOUNT_THRESHOLD values: unresolved.".to_string()]),
        Some("DISCOUNT_THRESHOLD".to_string())
    );
    // Other weak shapes keep the generic line.
    assert_eq!(
        unresolved_boundary_operand(&["Only heuristic Python test links were found for `owner`; verify the suggested test location.".to_string()]),
        None
    );
    assert_eq!(unresolved_boundary_operand(&[]), None);
}

#[test]
fn preview_safe_action_names_the_unbindable_boundary_operand() {
    // #11103: fail-closed decline, specific wording.
    let mut finding = test_finding("finding:boundary-decline");
    finding.class = ExposureClass::WeaklyExposed;
    finding.language = Some(LanguageId::Python);
    finding.language_status = Some(LanguageStatus::Preview);
    finding.missing = vec!["A strong Python oracle reaches `discounted_total`, but static evidence does not place a related test input at the changed predicate boundary. No strong related test call places amount equal to DISCOUNT_THRESHOLD; observed amount values: 20000; observed DISCOUNT_THRESHOLD values: unresolved.".to_string()];
    let action = python_preview_safe_action(&finding, false);
    assert!(
        action.contains("static evidence cannot bind `DISCOUNT_THRESHOLD` to a test input, so the boundary equality cannot become a repair target"),
        "{action}"
    );
    assert!(
        !action.contains("names no concrete missing check"),
        "{action}"
    );
    // #10990: the unresolved-call boundary decline gets its own plain
    // wording instead of the generic line.
    let mut unresolved_call = test_finding("finding:unresolved-call-decline");
    unresolved_call.class = ExposureClass::WeaklyExposed;
    unresolved_call.language = Some(LanguageId::Python);
    unresolved_call.language_status = Some(LanguageStatus::Preview);
    unresolved_call.missing = vec!["A strong Python oracle reaches `f`, but static evidence does not place a related test input at the changed predicate boundary. Some strong related calls have unresolved inputs, so static evidence cannot determine whether they reach the changed boundary of `x >= y`".to_string()];
    let unresolved_action = python_preview_safe_action(&unresolved_call, false);
    assert!(
        unresolved_action.contains("static evidence cannot place every strong related test input"),
        "{unresolved_action}"
    );
    assert!(
        !unresolved_action.contains("names no concrete missing check"),
        "{unresolved_action}"
    );
    // A weak finding without the unresolved-operand shape keeps the
    // generic line.
    let mut generic = test_finding("finding:generic-decline");
    generic.class = ExposureClass::WeaklyExposed;
    generic.language = Some(LanguageId::Python);
    generic.language_status = Some(LanguageStatus::Preview);
    let generic_action = python_preview_safe_action(&generic, false);
    assert!(
        generic_action.contains("static evidence names no concrete missing check"),
        "{generic_action}"
    );
}

/// #19532: a finding that prints a Missing check is not told that none is
/// named; the reason says what the check lacks. The decline and its manual
/// step are unchanged. Control: with no Missing check text the old line stays
/// (pinned above and by the helper rows here).
#[test]
fn preview_safe_action_does_not_deny_a_named_missing_check() {
    let mut named = test_finding("finding:named-missing-check");
    named.class = ExposureClass::WeaklyExposed;
    named.language = Some(LanguageId::Python);
    named.language_status = Some(LanguageStatus::Preview);
    named.missing = vec!["No related Python test calls `_normalize_tabular_data` directly; add a direct pytest or unittest call with an exact-value assertion".to_string()];
    let named_action = python_preview_safe_action(&named, false);
    assert!(
        named_action.contains(
            "static evidence names the missing check but not enough to build a card from it"
        ) && !named_action.contains("names no concrete missing check"),
        "{named_action}"
    );
    assert!(
        named_action.contains("No repair is started for this finding (")
            && named_action.contains("add or strengthen a test by hand"),
        "the decline and its manual step are unchanged: {named_action}"
    );
    // Two weakness entries print the label as "Missing check (1 of 2)";
    // that line still names a missing check, so the reason must not deny it.
    let mut windowed = named.clone();
    windowed.missing.push(
        "No related Python test asserts the returned header row; add an exact-value assertion"
            .to_string(),
    );
    let windowed_action = python_preview_safe_action(&windowed, false);
    assert!(
        windowed_action.contains(
            "static evidence names the missing check but not enough to build a card from it"
        ) && !windowed_action.contains("names no concrete missing check"),
        "{windowed_action}"
    );
    // Control: a propagation-unknown finding prints its `missing` text as
    // an analyzer limit, not a Missing check, so it keeps the old line.
    let mut limited = named.clone();
    limited.class = ExposureClass::PropagationUnknown;
    let limited_action = python_preview_safe_action(&limited, false);
    assert!(
        !limited_action.contains("names the missing check")
            && limited_action.contains("names no concrete missing check"),
        "{limited_action}"
    );
    let none: Vec<String> = Vec::new();
    assert_eq!(
        python_no_card_generic_reason(&none),
        "static evidence names no concrete missing check"
    );
    assert_eq!(
        python_no_card_generic_reason(&["  ".to_string(), String::new()]),
        "static evidence names no concrete missing check",
        "blank Missing lines name nothing"
    );
}

#[test]
fn withheld_on_boundary_route_asks_to_run_the_existing_test_first() {
    // #17344: an existing test already calls the owner on the changed
    // boundary, so the producer withholds the card and records the assertion.
    // Start here must not prescribe a new test ahead of running that one.
    let mut finding = test_finding("finding:uncredited-boundary");
    finding.class = ExposureClass::WeaklyExposed;
    finding.language = Some(LanguageId::Python);
    finding.language_status = Some(LanguageStatus::Preview);
    finding.evidence = vec![
        "owner: is_priority".to_string(),
        "uncredited_boundary_assertion: assert is_priority(amount) (test_priority_amount)"
            .to_string(),
    ];
    let action = python_preview_safe_action(&finding, false);
    assert!(
        action.contains(
            "`test_priority_amount` already calls the changed code on the changed boundary"
        ),
        "{action}"
    );
    assert!(
        action.contains("run that test against the change first, and strengthen it by hand only if it still passes"),
        "{action}"
    );
    assert!(
        !action.contains("add or strengthen a test by hand"),
        "{action}"
    );
    assert!(
        !action.contains("names no concrete missing check"),
        "{action}"
    );
    // The parser reads only the producer's line shape.
    assert_eq!(
        uncredited_boundary_test(&[
            "uncredited_boundary_assertion: assert f(a) (test_f)".to_string()
        ]),
        Some("test_f".to_string())
    );
    assert_eq!(
        uncredited_boundary_test(&["test_oracle: smoke_only smoke (test_f)".to_string()]),
        None
    );
    assert_eq!(uncredited_boundary_test(&[]), None);
}

fn unreferenced_owner_finding(id: &str) -> Finding {
    let mut finding = finding_at(id, "src/lib.rs", ExposureClass::NoStaticPath);
    finding.ripr.reach = StageEvidence::new(
        StageState::No,
        Confidence::Medium,
        format!(
            "No related test reaches levy {}",
            crate::domain::UNREFERENCED_IN_WORKSPACE
        ),
    );
    finding
}

/// #14919: an owner nothing in the workspace names is a test gap on the
/// human and JSON surfaces too, so `Start here` and the canonical next
/// action pick it over a genuine static limit, as `--format agent` does.
#[test]
fn unreferenced_owner_is_a_top_gap_not_a_static_limit() {
    let unreferenced = unreferenced_owner_finding("finding:unreferenced");
    assert!(unreferenced.is_unreferenced_no_static_path());
    assert!(!is_static_limited(&unreferenced));
    let limited = finding_at(
        "finding:limited",
        "src/lib.rs",
        ExposureClass::StaticUnknown,
    );
    assert!(is_static_limited(&limited));
    let output = test_output(vec![limited, unreferenced]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(triage.state, HumanTriageState::TopGap);
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:unreferenced")
    );
    assert_eq!(
        check_case_for_triage(&triage, &output),
        NextActionCheckCase::TopGap
    );
}

/// #14919 review: an unreferenced owner prints no repair route, so its
/// advisory next step does not count as one. It still leads a routed gap,
/// because it is an unexplained `no_static_path` line (#21212).
#[test]
fn unreferenced_owner_leads_a_routed_gap_without_a_route() {
    let mut unreferenced = unreferenced_owner_finding("finding:unreferenced");
    unreferenced.recommended_next_step = Some("add a test that calls levy".to_string());
    unreferenced.confidence = 0.9;
    let mut routed = finding_at(
        "finding:routed",
        "src/lib.rs",
        ExposureClass::ReachableUnrevealed,
    );
    routed.recommended_next_step = Some("assert the exact result".to_string());
    routed.confidence = 0.3;
    assert!(!has_ranked_repair_route(&unreferenced));
    assert!(has_ranked_repair_route(&routed));
    let output = test_output(vec![routed, unreferenced]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:unreferenced")
    );
}

/// Fail-closed: without every part of the producer's unreferenced proof
/// a no-static-path finding stays a static limit on the human surface.
#[test]
fn ambiguous_no_static_path_stays_static_limited() {
    let mut no_marker = unreferenced_owner_finding("finding:no-marker");
    no_marker.ripr.reach.summary = "No related test reaches levy".to_string();
    let mut named_limit = unreferenced_owner_finding("finding:named-limit");
    named_limit.static_limit_kind =
        Some(crate::domain::StaticLimitKind::RustAssertionContextUnresolved);
    let mut unknown_reach = unreferenced_owner_finding("finding:unknown-reach");
    unknown_reach.ripr.reach.state = StageState::Unknown;
    let mut base_side = unreferenced_owner_finding("finding:base-side");
    base_side.source_currentness = SourceCurrentness::BaseDeleted;
    for finding in [no_marker, named_limit, unknown_reach, base_side] {
        assert!(!finding.is_unreferenced_no_static_path(), "{}", finding.id);
        assert!(is_static_limited(&finding), "{}", finding.id);
    }
    let mut lone = unreferenced_owner_finding("finding:lone");
    lone.ripr.reach.summary = "No related test reaches levy".to_string();
    let only_limited = test_output(vec![lone]);
    let triage = select_human_triage(&only_limited, &RiprConfig::default());
    assert_eq!(triage.state, HumanTriageState::StaticLimited);
}

/// #17421: a hidden finding on a removed line names its old line, like the
/// `Removed code` rows, and two removed lines sharing one head anchor stay
/// two rows instead of collapsing into `(x2)`.
#[test]
fn hidden_rows_name_the_old_line_of_removed_code() {
    let top = super::super::tests::sample_finding();
    let removed = |id: &str, old: usize| {
        let mut finding = test_finding(id);
        finding.probe.family = ProbeFamily::CallDeletion;
        finding.probe.location = SourceLocation::new("src/lib.rs", 58, 1);
        finding.class = ExposureClass::ReachableUnrevealed;
        finding.missing = vec!["No detected assertion observes the changed value".to_string()];
        finding.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
        finding.base_line = Some(old);
        finding
    };
    let mut unresolved = test_finding("finding:unresolved");
    unresolved.probe.location = SourceLocation::new("src/lib.rs", 42, 1);
    unresolved.source_currentness = SourceCurrentness::UnresolvedSubject;
    let mut output = test_output(vec![
        top,
        removed("finding:old-67", 67),
        removed("finding:old-74", 74),
        unresolved,
    ]);
    output.summary.probes = 4;
    output.summary.findings = 4;
    let rendered = super::super::render(&output);
    let hidden = rendered
        .split_once("Hidden:")
        .map(|(_, block)| block)
        .unwrap_or_default();
    assert!(
        hidden.contains("    - src/lib.rs (old line 67) ("),
        "{rendered}"
    );
    assert!(
        hidden.contains("    - src/lib.rs (old line 74) ("),
        "{rendered}"
    );
    assert!(!hidden.contains("src/lib.rs:58"), "{rendered}");
    assert!(!hidden.contains("(x2)"), "{rendered}");
    // A finding without an old line keeps the `path:line` row.
    assert!(hidden.contains("    - src/lib.rs:42 ("), "{rendered}");
}

fn untied_weak_finding(id: &str, file: &str) -> Finding {
    let mut finding = finding_at(id, file, ExposureClass::WeaklyExposed);
    finding.evidence.push(format!(
        "{}boundary_unwitnessed",
        crate::domain::UNTIED_STRONG_ORACLE_PREFIX
    ));
    finding
}

/// #19531: a strong-but-untied weak finding is listed first (and sorts first
/// by path) yet an unmarked weak gap leads `Start here` over it; it still
/// leads a limited `no_static_path`, a static unknown and `exposed`.
#[test]
fn start_here_ranks_untied_strong_oracle_behind_other_weak_gaps() {
    let selected = |findings: Vec<Finding>| {
        let output = test_output(findings);
        let triage = select_human_triage(&output, &RiprConfig::default());
        (
            triage.selected.map(|finding| finding.id.clone()),
            triage.state,
        )
    };
    let untied = || untied_weak_finding("finding:untied", "src/a.rs");
    assert!(
        crate::domain::is_untied_strong_oracle(&untied()),
        "fixture subject"
    );

    let (id, _) = selected(vec![
        untied(),
        finding_at("finding:weak", "src/b.rs", ExposureClass::WeaklyExposed),
    ]);
    assert_eq!(id.as_deref(), Some("finding:weak"));

    let (id, _) = selected(vec![
        finding_at("finding:unknown", "src/0.rs", ExposureClass::StaticUnknown),
        untied(),
    ]);
    assert_eq!(id.as_deref(), Some("finding:untied"));

    let mut no_path = finding_at("finding:no-path", "src/0.rs", ExposureClass::NoStaticPath);
    no_path.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    let (id, _) = selected(vec![no_path, untied()]);
    assert_eq!(id.as_deref(), Some("finding:untied"));

    let (id, state) = selected(vec![
        finding_at("finding:exposed", "src/0.rs", ExposureClass::Exposed),
        untied(),
    ]);
    assert_eq!(id.as_deref(), Some("finding:untied"));
    assert_eq!(state, HumanTriageState::TopGap);

    // Negative control: without the marker the same pair keeps path order.
    let mut plain = untied();
    plain
        .evidence
        .retain(|line| !line.starts_with(crate::domain::UNTIED_STRONG_ORACLE_PREFIX));
    let (id, _) = selected(vec![
        plain,
        finding_at("finding:weak", "src/b.rs", ExposureClass::WeaklyExposed),
    ]);
    assert_eq!(id.as_deref(), Some("finding:untied"));
}

/// #21814: the row carries the old condition, so it also needs the form that
/// PowerShell reads.
#[cfg(not(windows))]
#[test]
fn a_listed_test_id_spells_its_old_condition_for_both_shells() {
    assert_eq!(test_id_lines("ab12", None), "      Test id: ab12\n");
    let plain = test_id_lines("ab12", Some("n > 9"));
    assert_eq!(plain, "      Test id: ab12 --was 'n > 9'\n");
    let quoted = test_id_lines("ab12", Some("c == 'x'"));
    let powershell = "(PowerShell) Test id: ab12 --was 'c == ''x'''\n";
    assert!(quoted.ends_with(powershell), "{quoted}");
}
