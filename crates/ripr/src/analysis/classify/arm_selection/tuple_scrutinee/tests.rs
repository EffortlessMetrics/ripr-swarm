use super::super::{ArmSelection, pattern_head};
use super::*;

fn names(scrutinee: &str) -> Option<Vec<(&str, Option<usize>)>> {
    scrutinee_parameters(scrutinee).map(|components| {
        components
            .iter()
            .map(|component| (component.name, component.projection))
            .collect()
    })
}

fn judge(pattern: &str, input: &str) -> ArmSelection {
    judge_alternative(&pattern_head(pattern), &tuple_input(input))
}

#[test]
fn a_tuple_scrutinee_names_only_distinct_plain_parameters() {
    assert_eq!(names("(a, b)"), Some(vec![("a", None), ("b", None)]));
    assert_eq!(
        names("(a,b,c)"),
        Some(vec![("a", None), ("b", None), ("c", None)])
    );
    assert_eq!(names("(a)"), None);
    assert_eq!(names("(a,)"), None);
    assert_eq!(names("(a, a)"), None);
    assert_eq!(names("(self, b)"), None);
    assert_eq!(names("(a, f(b))"), None);
    assert_eq!(names("a"), None);
}

#[test]
fn a_tuple_scrutinee_may_deref_or_borrow_one_component() {
    let forms = |scrutinee: &str| {
        scrutinee_parameters(scrutinee).map(|components| {
            components
                .iter()
                .map(|component| (component.name.to_string(), component.reference))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        forms("(*k, n)"),
        Some(vec![
            ("k".to_string(), Some(ReferenceForm::Deref)),
            ("n".to_string(), None),
        ])
    );
    assert_eq!(
        forms("(n, &k)"),
        Some(vec![
            ("n".to_string(), None),
            ("k".to_string(), Some(ReferenceForm::Borrow)),
        ])
    );
    // A second reference component, a projection behind a reference, a
    // doubled operator, `mut`, `self` and a reused name are not read.
    assert_eq!(forms("(*k, *m)"), None);
    assert_eq!(forms("(&k, *m)"), None);
    assert_eq!(forms("(*k.1, n)"), None);
    assert_eq!(forms("(**k, n)"), None);
    assert_eq!(forms("(&&k, n)"), None);
    assert_eq!(forms("(&mut k, n)"), None);
    assert_eq!(forms("(*self, n)"), None);
    assert_eq!(forms("(*k, k)"), None);
    // A deref component reads only an argument that is exactly `&<expr>`.
    assert_eq!(
        call_tuple_input(
            &["&Beta", "0"],
            &[(0, None, Some(ReferenceForm::Deref)), (1, None, None)],
        ),
        Some("(Beta, 0)".to_string())
    );
    assert_eq!(
        call_tuple_input(
            &["Beta", "0"],
            &[(0, None, Some(ReferenceForm::Deref)), (1, None, None)],
        ),
        None
    );
}

#[test]
fn a_tuple_scrutinee_may_project_positional_fields() {
    assert_eq!(
        names("(a.1, b.1)"),
        Some(vec![("a", Some(1)), ("b", Some(1))])
    );
    assert_eq!(
        names("(a.0, a.1)"),
        Some(vec![("a", Some(0)), ("a", Some(1))])
    );
    assert_eq!(names("(a.1, a.1)"), None);
    assert_eq!(names("(a.x, b)"), None);
    assert_eq!(names("(a.1.0, b)"), None);
    assert_eq!(names("(a., b)"), None);
    assert!(parameter_is_tuple(
        "pub fn mul(a: (usize, Option<usize>), b: u8) -> u8 {",
        "a"
    ));
    assert!(parameter_is_tuple("fn f(a: &(u8, u8)) {", "a"));
    assert!(!parameter_is_tuple("fn f(a: &mut (u8, u8)) {", "a"));
    assert!(!parameter_is_tuple("fn f(a: Pair) {", "a"));
    assert!(!parameter_is_tuple("fn f(a: (u8, u8)) {", "b"));
}

#[test]
fn a_projected_component_reads_the_tuple_literal_entry() {
    assert_eq!(
        call_tuple_input(
            &["(3, None)", "(0, Some(0))"],
            &[(0, Some(1), None), (1, Some(1), None)]
        ),
        Some("(None, Some(0))".to_string())
    );
    // A non-literal argument keeps its projection, which reads as unreadable.
    assert_eq!(
        call_tuple_input(
            &["a", "(0, Some(0))"],
            &[(0, Some(1), None), (1, Some(1), None)]
        ),
        Some("(a.1, Some(0))".to_string())
    );
    assert_eq!(
        call_tuple_input(&["(3, None)"], &[(0, Some(5), None), (0, None, None)]),
        Some("((3, None).5, (3, None))".to_string())
    );
    assert_eq!(
        call_tuple_input(&["x"], &[(1, None, None), (0, None, None)]),
        None
    );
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
