use super::super::{ArmSelection, pattern_head};
use super::*;

fn judge(pattern: &str, input: &str) -> ArmSelection {
    judge_alternative(&pattern_head(pattern), &tuple_input(input))
}

#[test]
fn a_tuple_scrutinee_names_only_distinct_plain_parameters() {
    assert_eq!(scrutinee_parameters("(a, b)"), Some(vec!["a", "b"]));
    assert_eq!(scrutinee_parameters("(a,b,c)"), Some(vec!["a", "b", "c"]));
    assert_eq!(scrutinee_parameters("(a)"), None);
    assert_eq!(scrutinee_parameters("(a,)"), None);
    assert_eq!(scrutinee_parameters("(a, a)"), None);
    assert_eq!(scrutinee_parameters("(self, b)"), None);
    assert_eq!(scrutinee_parameters("(a.1, b.1)"), None);
    assert_eq!(scrutinee_parameters("(a, f(b))"), None);
    assert_eq!(scrutinee_parameters("a"), None);
}

#[test]
fn a_tuple_alternative_selects_only_when_every_component_does() {
    assert_eq!(
        judge("(None, Some(0))", "(None, Some(0))"),
        ArmSelection::Selects
    );
    assert_eq!(
        judge("(_, Some(0))", "(Some(4), Some(0))"),
        ArmSelection::Selects
    );
    assert_eq!(
        judge("(Some(x), Some(y))", "(Some(2), Some(3))"),
        ArmSelection::Selects
    );
    // One component that cannot match rules the whole alternative out,
    // even beside an unreadable component.
    assert_eq!(
        judge("(Some(0), None)", "(None, Some(0))"),
        ArmSelection::SelectsOther
    );
    assert_eq!(
        judge("(Some(x), Some(y))", "(None, n)"),
        ArmSelection::SelectsOther
    );
    assert_eq!(
        judge("(None, Some(0))", "(None, Some(1))"),
        ArmSelection::SelectsOther
    );
    assert_eq!(judge("_", "(None, Some(0))"), ArmSelection::Selects);
}

#[test]
fn an_unreadable_tuple_component_stays_unknown() {
    assert_eq!(judge("(None, Some(0))", "(None, n)"), ArmSelection::Unknown);
    assert_eq!(
        judge("(None, Some(0))", "(None, other::Some(0))"),
        ArmSelection::Unknown
    );
    assert_eq!(
        judge("(None, Some(0))", "(None, Kind::A)"),
        ArmSelection::Unknown
    );
    assert_eq!(
        judge("(None, Some(0), _)", "(None, Some(0))"),
        ArmSelection::Unknown
    );
    assert_eq!(
        judge("(None, ..)", "(None, Some(0))"),
        ArmSelection::Unknown
    );
    assert_eq!(judge("(x)", "(None, Some(0))"), ArmSelection::Unknown);
}

/// #18789 review: a bare name other than a prelude variant may be a
/// test-side constant (`const Zero: Option<u32> = Some(0);`) or function, so
/// it rules no alternative out and selects none; the prelude spelling still
/// does both.
#[test]
fn a_bare_non_prelude_input_name_is_unreadable() {
    assert_eq!(
        judge("(Some(_), true)", "(Zero, true)"),
        ArmSelection::Unknown
    );
    assert_eq!(
        judge("(Some(_), true)", "(None, true)"),
        ArmSelection::SelectsOther
    );
    assert_eq!(judge("(Zero, true)", "(Zero, true)"), ArmSelection::Unknown);
    assert_eq!(
        judge("(Some(_), true)", "(Make(1), true)"),
        ArmSelection::Unknown
    );
    assert_eq!(
        judge("(Some(_), true)", "(Some(1), true)"),
        ArmSelection::Selects
    );
    assert_eq!(
        judge("(Err(_), _)", "(Ok(1), 2)"),
        ArmSelection::SelectsOther
    );
}

#[test]
fn the_scrutinee_itself_is_not_a_rebinding() {
    let body = "    match (a, b) {\n        (Some(0), None) => 1,\n        _ => 0,\n    }\n}";
    assert!(!parameters_may_change(
        body,
        "(a, b)",
        &[("a", false), ("b", false)]
    ));
    let rebound = "    let a = a.or(b);\n    match (a, b) {\n        _ => 0,\n    }\n}";
    assert!(parameters_may_change(
        rebound,
        "(a, b)",
        &[("a", false), ("b", false)]
    ));
    // A `mut` parameter read only as the scrutinee cannot change before
    // the match, as with a single-parameter scrutinee.
    assert!(!parameters_may_change(
        body,
        "(a, b)",
        &[("a", true), ("b", false)]
    ));
    // Any other use of a `mut` parameter refuses; the same use of an
    // immutable one does not.
    let read = "    let c = a;\n    match (a, b) {\n        _ => c,\n    }\n}";
    assert!(parameters_may_change(
        read,
        "(a, b)",
        &[("a", true), ("b", false)]
    ));
    assert!(!parameters_may_change(
        read,
        "(a, b)",
        &[("a", false), ("b", false)]
    ));
}
