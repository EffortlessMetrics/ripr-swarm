fn classification_hint(class: &ExposureClass, ripr: &RiprEvidence) -> Option<String> {
    super::classification_hint(class, ripr, None)
}
use crate::domain::{
    ASSERTION_CONTEXT_UNESTABLISHED, CALLEE_ONLY_REACH_PREFIX, Confidence, ExposureClass,
    RevealEvidence, RiprEvidence, StageEvidence, StageState,
};

fn ripr(reach: StageState, observe: StageState) -> RiprEvidence {
    let stage = |state: StageState| StageEvidence::new(state, Confidence::Low, "fixture");
    RiprEvidence {
        reach: stage(reach),
        infect: stage(StageState::Yes),
        propagate: stage(StageState::Yes),
        reveal: RevealEvidence {
            observe: stage(observe),
            discriminate: stage(StageState::No),
        },
    }
}

fn callee_only_reach() -> StageEvidence {
    StageEvidence::new(
        StageState::Weak,
        Confidence::Low,
        format!("{CALLEE_ONLY_REACH_PREFIX}: observes_callee_outcome"),
    )
}

#[test]
fn no_static_path_hint_names_the_missing_reach_not_an_output_trace() {
    let hint = classification_hint(
        &ExposureClass::NoStaticPath,
        &ripr(StageState::No, StageState::No),
    );
    assert_eq!(
        hint.as_deref(),
        Some("no related test was found that reaches this change")
    );
}

#[test]
fn no_static_path_hint_without_missing_reach_does_not_claim_no_test() {
    let hint = classification_hint(
        &ExposureClass::NoStaticPath,
        &ripr(StageState::Weak, StageState::No),
    );
    assert_eq!(
        hint.as_deref(),
        Some("no static path from a related test to this change was found")
    );
}

#[test]
fn reachable_unrevealed_hint_agrees_with_a_reaching_test() {
    let hint = classification_hint(
        &ExposureClass::ReachableUnrevealed,
        &ripr(StageState::Yes, StageState::No),
    );
    assert_eq!(
        hint.as_deref(),
        Some("a related test reaches this change, but no assertion observes the changed behavior")
    );
    let partial = classification_hint(
        &ExposureClass::ReachableUnrevealed,
        &ripr(StageState::Yes, StageState::Weak),
    );
    assert!(
        partial
            .as_deref()
            .is_some_and(|hint| !hint.contains("no related test")),
        "a reaching test must never be described as absent: {partial:?}"
    );
}

#[test]
fn infection_unknown_hint_claims_a_sink_only_when_propagation_is_yes() {
    let mut evidence = ripr(StageState::Yes, StageState::Yes);
    evidence.propagate = StageEvidence::new(StageState::Yes, Confidence::Medium, "x");
    let reached = classification_hint(&ExposureClass::InfectionUnknown, &evidence);
    assert_eq!(
        reached.as_deref(),
        Some(
            "the change reaches something a test can check, but ripr could not tell which inputs would trigger it"
        )
    );
    for state in [StageState::Unknown, StageState::Weak, StageState::No] {
        evidence.propagate = StageEvidence::new(state.clone(), Confidence::Low, "x");
        let hint = classification_hint(&ExposureClass::InfectionUnknown, &evidence);
        assert!(
            hint.as_deref()
                .is_some_and(|hint| !hint.contains("reaches a sink")),
            "{state:?}: {hint:?}"
        );
    }
}

#[test]
fn weakly_exposed_hint_names_the_incomplete_stage() {
    // Rewalk W4: the boundary gap (infection weak, exact oracle present)
    // used to read "partially complete — see full form for details".
    let mut evidence = ripr(StageState::Yes, StageState::Yes);
    evidence.reveal.discriminate = StageEvidence::new(StageState::Yes, Confidence::High, "x");
    evidence.infect = StageEvidence::new(StageState::Weak, Confidence::Medium, "x");
    let hint = classification_hint(&ExposureClass::WeaklyExposed, &evidence);
    assert_eq!(
        hint.as_deref(),
        Some(
            // Assertion-level: the admitted relational case (#10916) has
            // asserted inputs that evaluate differently, so an
            // input-level claim would misstate the gap.
            "a related test reaches this change, but no assertion tells the old and new behavior apart"
        )
    );

    evidence.infect = StageEvidence::new(StageState::Yes, Confidence::High, "x");
    evidence.reveal.observe = StageEvidence::new(StageState::Weak, Confidence::Low, "x");
    let hint = classification_hint(&ExposureClass::WeaklyExposed, &evidence);
    assert_eq!(
        hint.as_deref(),
        Some(
            "a related test reaches this change, but its assertions observe the result only loosely"
        )
    );

    // Unknown is not established evidence, so the hint must not state
    // the gap as fact.
    evidence.reveal.observe = StageEvidence::new(StageState::Unknown, Confidence::Low, "x");
    let hint = classification_hint(&ExposureClass::WeaklyExposed, &evidence);
    assert_eq!(
        hint.as_deref(),
        Some(
            "a related test reaches this change, but whether its assertions observe the result is not established"
        )
    );
    evidence.reveal.observe = StageEvidence::new(StageState::Yes, Confidence::High, "x");
    evidence.infect = StageEvidence::new(StageState::Unknown, Confidence::Low, "x");
    let hint = classification_hint(&ExposureClass::WeaklyExposed, &evidence);
    assert_eq!(
        hint.as_deref(),
        Some(
            "a related test reaches this change, but static evidence cannot tell whether any test input tells the old and new behavior apart"
        )
    );
}

// #7003: a callee-only finding has no test seen calling the owner, so
// no hint may claim "reaches this change" for it — not the
// missing-discriminator sentence, not the partial-path hint, not the
// unrevealed hint.
#[test]
fn callee_only_hint_never_claims_a_reaching_test() {
    let mut evidence = ripr(StageState::Weak, StageState::Yes);
    evidence.reach = callee_only_reach();
    evidence.reveal.discriminate = StageEvidence::new(StageState::Weak, Confidence::Low, "x");
    let hint = classification_hint(&ExposureClass::WeaklyExposed, &evidence);
    assert_eq!(hint.as_deref(), Some("no test is seen calling this change"));

    evidence.reveal.discriminate = StageEvidence::new(StageState::Yes, Confidence::High, "x");
    evidence.infect = StageEvidence::new(StageState::Weak, Confidence::Medium, "x");
    let hint = classification_hint(&ExposureClass::WeaklyExposed, &evidence);
    assert_eq!(hint.as_deref(), Some("no test is seen calling this change"));

    let mut unrevealed = ripr(StageState::Weak, StageState::No);
    unrevealed.reach = callee_only_reach();
    let hint = classification_hint(&ExposureClass::ReachableUnrevealed, &unrevealed);
    assert_eq!(hint.as_deref(), Some("no test is seen calling this change"));

    unrevealed.reveal.observe = StageEvidence::new(StageState::Weak, Confidence::Low, "x");
    let hint = classification_hint(&ExposureClass::ReachableUnrevealed, &unrevealed);
    assert_eq!(hint.as_deref(), Some("no test is seen calling this change"));
}

// #7055 A2: the unestablished-assertion arm is a reach claim ("a related
// test asserts here") and must fall back for callee-only evidence the
// same way the sibling `observe == No` arm does.
#[test]
fn callee_only_unestablished_assertion_falls_back_to_no_calling_test_hint() {
    let mut unrevealed = ripr(StageState::Weak, StageState::No);
    unrevealed.reach = callee_only_reach();
    unrevealed.reveal.observe = StageEvidence::new(
        StageState::No,
        Confidence::Low,
        ASSERTION_CONTEXT_UNESTABLISHED,
    );
    let hint = classification_hint(&ExposureClass::ReachableUnrevealed, &unrevealed);
    assert_eq!(hint.as_deref(), Some("no test is seen calling this change"));
    assert!(
        hint.as_deref()
            .is_some_and(|hint| !hint.contains("a related test asserts here")),
        "callee-only must not imply a reaching test: {hint:?}"
    );

    // Negative: owner-reaching unestablished assertion keeps the
    // assertion guidance without inventing a macro identity.
    let mut reaching = ripr(StageState::Yes, StageState::No);
    reaching.reveal.observe = StageEvidence::new(
        StageState::No,
        Confidence::Low,
        ASSERTION_CONTEXT_UNESTABLISHED,
    );
    let hint = classification_hint(&ExposureClass::ReachableUnrevealed, &reaching);
    assert_eq!(
        hint.as_deref(),
        Some(
            "a related test asserts here, but ripr could not establish that the assertion runs and is the intended standard assertion macro"
        )
    );
}

// #8927: a refused `assert!` on an effect probe must not be described as
// the standard `assert_eq!`; the hint names the macro the refusal names.
#[test]
fn unestablished_assertion_hint_names_the_refused_macro() {
    let mut reaching = ripr(StageState::Yes, StageState::No);
    reaching.reveal.observe = StageEvidence::new(
        StageState::No,
        Confidence::Low,
        ASSERTION_CONTEXT_UNESTABLISHED,
    );
    let hint = super::classification_hint(
        &ExposureClass::ReachableUnrevealed,
        &reaching,
        Some("assert"),
    );
    assert_eq!(
        hint.as_deref(),
        Some(
            "a related test asserts here, but ripr could not establish that the assertion runs and is the standard `assert!`"
        )
    );
    let hint = super::classification_hint(
        &ExposureClass::ReachableUnrevealed,
        &reaching,
        Some("assert_eq"),
    );
    assert!(hint.is_some_and(|hint| hint.ends_with("the standard `assert_eq!`")));
}

// #15336: only a proximity-only weak reach names the shared file/name
// link; another weak reach summary keeps the bare "not established" hint.
#[test]
fn unrevealed_weak_reach_names_the_link_only_for_proximity_summaries() {
    let mut evidence = ripr(StageState::Weak, StageState::No);
    evidence.reach = StageEvidence::new(
        StageState::Weak,
        Confidence::Low,
        "A test may reach this change through a helper ripr cannot trace",
    );
    assert_eq!(
        classification_hint(&ExposureClass::ReachableUnrevealed, &evidence).as_deref(),
        Some(super::UNESTABLISHED_REACH_HINT)
    );
    evidence.reach.summary =
        "No test is seen calling render; tests share only a name token".to_string();
    assert_eq!(
        classification_hint(&ExposureClass::ReachableUnrevealed, &evidence).as_deref(),
        Some(super::UNREVEALED_WEAK_REACH_HINT)
    );
    assert_eq!(
        classification_hint(&ExposureClass::WeaklyExposed, &evidence).as_deref(),
        Some(super::UNESTABLISHED_REACH_HINT)
    );
    // The marker alone is not enough: a ruled-out (`No`) reach keeps the
    // bare hint, and callee-only reach keeps its own.
    evidence.reach.state = StageState::No;
    assert_eq!(
        classification_hint(&ExposureClass::ReachableUnrevealed, &evidence).as_deref(),
        Some(super::UNESTABLISHED_REACH_HINT)
    );
    evidence.reach = callee_only_reach();
    assert_eq!(
        classification_hint(&ExposureClass::ReachableUnrevealed, &evidence).as_deref(),
        Some(super::NO_CALLING_TEST_HINT)
    );
}

// #7330: generic weak reach must not produce a "reaches this change" hint
// through partial_path_hint (trait-shadow and similar weak_token_substring
// witnesses).
#[test]
fn generic_weak_reach_never_claims_reaching_test_in_partial_path_hint() {
    let mut evidence = ripr(StageState::Weak, StageState::No);
    evidence.reach = StageEvidence::new(
        StageState::Weak,
        Confidence::Low,
        "No test is seen calling render; tests share only its file or a name token: render_is_empty",
    );
    for class in [
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
    ] {
        let hint = classification_hint(&class, &evidence);
        let expected = if class == ExposureClass::ReachableUnrevealed {
            super::UNREVEALED_WEAK_REACH_HINT
        } else {
            "test reach to this change is not established"
        };
        assert_eq!(hint.as_deref(), Some(expected), "{class:?}");
        assert!(
            hint.as_deref()
                .is_none_or(|hint| !hint.contains("reaches this change")),
            "{class:?}: {hint:?}"
        );
    }
}

// #7330: weak discriminator evidence must not bypass weak reach.
#[test]
fn non_callee_weak_reach_with_weak_discriminator_does_not_claim_reach() {
    let mut evidence = ripr(StageState::Weak, StageState::Yes);
    evidence.reach = StageEvidence::new(
        StageState::Weak,
        Confidence::Low,
        "No test is seen calling discounted_total; tests share only its file or a name token: neighbour",
    );
    evidence.reveal.discriminate = StageEvidence::new(StageState::Weak, Confidence::Low, "x");
    let hint = classification_hint(&ExposureClass::WeaklyExposed, &evidence);
    assert_eq!(
        hint.as_deref(),
        Some("test reach to this change is not established")
    );
}

fn no_path_finding_with_edge(edge: Option<&str>) -> crate::domain::Finding {
    let mut finding = super::super::tests::sample_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.ripr.reach.state = StageState::No;
    finding.related_tests.clear();
    finding.evidence.retain(|line| {
        !line
            .trim()
            .starts_with(crate::domain::LIMITATION_LAST_ESTABLISHED_EDGE_PREFIX)
    });
    if let Some(edge) = edge {
        finding.evidence.push(format!(
            "{}{edge}",
            crate::domain::LIMITATION_LAST_ESTABLISHED_EDGE_PREFIX
        ));
    }
    finding
}

#[test]
fn no_static_path_with_a_traced_test_edge_names_it_instead_of_no_test() {
    let finding = no_path_finding_with_edge(Some(
        "test `test_basic` (tests/test_version_req.rs:38) -> entry `assert_match_all`",
    ));
    assert_eq!(
        super::why_class_line(&finding).as_deref(),
        Some(
            "Why no path: no test path traced past test `test_basic` (tests/test_version_req.rs:38) -> entry `assert_match_all`, which may lead here"
        )
    );
}

#[test]
fn no_static_path_edge_that_names_no_test_keeps_the_no_test_hint() {
    // The proc-macro and changed-probe limitations record an edge that is
    // not a test; they must not be read as a traced test.
    for edge in [
        None,
        Some("the changed probe"),
        Some("changed proc-macro code"),
    ] {
        let finding = no_path_finding_with_edge(edge);
        assert_eq!(
            super::why_class_line(&finding).as_deref(),
            Some("Why no path: no related test was found that reaches this change"),
            "edge {edge:?}"
        );
    }
}

#[test]
fn traced_test_edge_is_ignored_outside_no_static_path() {
    let mut finding = no_path_finding_with_edge(Some("test `t` (tests/a.rs:1) -> entry `e`"));
    finding.class = ExposureClass::StaticUnknown;
    assert!(super::untraced_test_edge(&finding).is_none());
}
