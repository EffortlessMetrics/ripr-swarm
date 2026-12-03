use super::*;
use crate::domain::{OracleKind, OracleStrength, RelatedTestRole};

fn sample_test(name: &str, reason: RelationReason) -> RelatedTest {
    RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("tests/sample.rs"),
        line: 10,
        oracle: None,
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: Some(reason),
        relation_confidence: Some(reason.confidence()),
        miss: None,
        role: RelatedTestRole::Contributing,
        miss_support: None,
    }
}

#[test]
fn producer_backed_candidates_are_selected_and_ordered_before_context() {
    let set = TestCandidateSet::from_related_tests(&[
        sample_test("weak_name_match", RelationReason::OwnerNamedTest),
        sample_test("direct", RelationReason::DirectOwnerCall),
        sample_test("helper", RelationReason::HelperOwnerCall),
    ]);

    assert_eq!(set.total_discovered, 3);
    assert_eq!(set.selected.len(), 2);
    assert_eq!(set.context_only.len(), 1);
    assert_eq!(set.next_route, TestCandidateNextRoute::RunTargetedPreflight);
    assert_eq!(
        set.selected[0].candidate_relation,
        CandidateRelation::DirectOwnerCall
    );
    assert_eq!(
        set.selected[1].candidate_relation,
        CandidateRelation::EstablishedOneHopHelperChain
    );
    assert_eq!(
        set.context_only[0].candidate_relation,
        CandidateRelation::TokenCoincidenceOnly
    );
    assert!(!set.context_only[0].eligible);
}

#[test]
fn proximity_only_set_routes_to_inspect_weak_candidates() {
    let set = TestCandidateSet::from_related_tests(&[sample_test(
        "same_file",
        RelationReason::SameTestFile,
    )]);

    assert!(set.selected.is_empty());
    assert_eq!(set.context_only.len(), 1);
    assert_eq!(
        set.next_route,
        TestCandidateNextRoute::InspectWeakCandidates
    );
}

#[test]
fn empty_related_tests_route_to_add_new_focused_test() {
    let set = TestCandidateSet::from_related_tests(&[]);
    assert_eq!(set.total_discovered, 0);
    assert_eq!(set.matched_total, 0);
    assert!(set.complete);
    assert_eq!(set.next_route, TestCandidateNextRoute::AddNewFocusedTest);
}

#[test]
fn fixture_owner_affinity_stays_context_only() {
    let set = TestCandidateSet::from_related_tests(&[sample_test(
        "fixture_helper",
        RelationReason::FixtureOwnerAffinity,
    )]);
    assert!(set.selected.is_empty());
    assert_eq!(set.context_only.len(), 1);
    assert_eq!(
        set.next_route,
        TestCandidateNextRoute::InspectWeakCandidates
    );
}

#[test]
fn truncated_window_never_routes_to_add_new_focused_test_when_matches_exist() {
    let window: Vec<_> = (0..8)
        .map(|idx| sample_test(&format!("ctx_{idx}"), RelationReason::SameTestFile))
        .collect();
    let set = TestCandidateSet::from_bounded_related_tests(&window, 9, false);
    assert_eq!(set.total_discovered, 8);
    assert_eq!(set.matched_total, 9);
    assert!(!set.complete);
    assert_eq!(
        set.next_route,
        TestCandidateNextRoute::InspectWeakCandidates
    );
}

#[test]
fn an_empty_window_adds_a_new_test_only_when_discovery_was_complete() {
    let route = |matched_total: usize, complete: bool| {
        TestCandidateSet::from_bounded_related_tests(&[], matched_total, complete).next_route
    };
    assert_eq!(route(0, true), TestCandidateNextRoute::AddNewFocusedTest);
    assert_eq!(
        route(0, false),
        TestCandidateNextRoute::InspectWeakCandidates
    );
    assert_eq!(
        route(3, true),
        TestCandidateNextRoute::InspectWeakCandidates
    );
}

#[test]
fn next_routes_use_their_wire_tokens() {
    let cases = [
        (
            TestCandidateNextRoute::RunTargetedPreflight,
            "run_targeted_preflight",
        ),
        (
            TestCandidateNextRoute::InspectWeakCandidates,
            "inspect_weak_candidates",
        ),
        (
            TestCandidateNextRoute::AddNewFocusedTest,
            "add_new_focused_test",
        ),
        (
            TestCandidateNextRoute::ResolveSeamOrOwner,
            "resolve_seam_or_owner",
        ),
        (
            TestCandidateNextRoute::RefreshStaleAnalysis,
            "refresh_stale_analysis",
        ),
        (
            TestCandidateNextRoute::ManualOrUnsupported,
            "manual_or_unsupported",
        ),
    ];
    for (route, token) in cases {
        assert_eq!(route.as_str(), token);
    }
}
