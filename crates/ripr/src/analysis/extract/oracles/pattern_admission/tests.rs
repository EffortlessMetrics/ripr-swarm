#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::pattern_assertion_classification;
use crate::domain::{OracleKind, OracleStrength};

#[test]
fn spec_0231_rules_2_and_3_read_the_pattern() -> Result<(), String> {
    use OracleKind::{BroadError, RelationalCheck, SmokeOnly};
    use OracleStrength::{Smoke, Weak};
    let weakened = [
        // Acceptance examples 3, 4, 7, 17, 18, 21, 23, 24, 25 and 26.
        (
            "assert!(matches!(check(20), Err(e) if !e.is_empty()))",
            BroadError,
            Weak,
        ),
        ("assert!(matches!(check(20), Err(_)))", BroadError, Weak),
        ("assert!(matches!(check(5), Ok(_)))", SmokeOnly, Smoke),
        ("assert!(matches!(check(20), Err(_e)))", BroadError, Weak),
        ("ensure!(matches!(check(5), Ok(_)))", SmokeOnly, Smoke),
        (
            "assert!(matches!(check(20), Err(ref e) if e.len() > 1))",
            BroadError,
            Weak,
        ),
        ("assert!(matches!(check(20), Err(mut e)))", BroadError, Weak),
        ("assert!(matches!(check(20), Err(e @ _)))", BroadError, Weak),
        (
            "assert!(matches!(lookup(1), Some(ref x)))",
            SmokeOnly,
            Smoke,
        ),
        ("assert!(matches!(check(5), Ok(x @ _)))", SmokeOnly, Smoke),
        (
            "assert!(matches!(lookup(1), Some(_) | None))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(check(5), Ok(_) | Err(_)))",
            RelationalCheck,
            Weak,
        ),
        ("assert!(matches!(pair(), (_, _)))", RelationalCheck, Weak),
        (
            "assert!(matches!(lookup(1), Some(1..=5)))",
            RelationalCheck,
            Weak,
        ),
        ("assert!(matches!(parse(), Some(Ok(_))))", SmokeOnly, Smoke),
        ("assert!(matches!(lookup(1), &Some(_)))", SmokeOnly, Smoke),
        ("assert!(matches!(items(), [_, ..]))", RelationalCheck, Weak),
        (
            "assert!(matches!(check(20), Ok(_) | Err(E::Bad)))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(lookup(1), Some(3) | Some(_)))",
            SmokeOnly,
            Smoke,
        ),
        ("assert!(matches!(items(), [..]))", RelationalCheck, Weak),
        (
            "assert!(matches!(items(), [rest @ ..]))",
            RelationalCheck,
            Weak,
        ),
        // Nested or-patterns, `(..)`, comments and qualified sides.
        (
            "assert!(matches!(lookup(1), Some(Ok(_) | Err(_))))",
            SmokeOnly,
            Smoke,
        ),
        (
            "assert!(matches!(lookup(1), Some(None | Some(_))))",
            SmokeOnly,
            Smoke,
        ),
        (
            "assert!(matches!(lookup(1), Some(_ | _)))",
            SmokeOnly,
            Smoke,
        ),
        // A nested disjunction reads as its weakest alternative, and
        // alternatives on both sides observe only a relation.
        (
            "assert!(matches!(lookup(1), Some(3 | 4..=9)))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(lookup(1), Some(Ok(_) | Err(E::X))))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(lookup(1), Some(Some(3) | Some(_))))",
            SmokeOnly,
            Smoke,
        ),
        ("assert!(matches!(pair(), (..)))", RelationalCheck, Weak),
        (
            "assert!(matches!(lookup(1), Some(x /* any */)))",
            SmokeOnly,
            Smoke,
        ),
        (
            "assert!(matches!(lookup(1), std::option::Option::Some(_)))",
            SmokeOnly,
            Smoke,
        ),
        (
            "assert!(matches!(check(5), Result::Ok(_)))",
            SmokeOnly,
            Smoke,
        ),
        (
            "assert!(matches!(lookup(1), Some(x) if !(x == 3)))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(lookup(1), Some(x) if x > 1 || x == 0))",
            RelationalCheck,
            Weak,
        ),
        // Other forms the rules name. A guard `==` that does not equate
        // the scrutinee, a binding, or a field/deref/tuple projection
        // of either pins no value (decision 7, #7726).
        (
            "assert!(matches!(check(20), Err(e) if e.len() == 3))",
            BroadError,
            Weak,
        ),
        (
            "assert!(matches!(check(5), Ok(_) if flag == true))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(check(20), Err(e) if e == e))",
            BroadError,
            Weak,
        ),
        (
            "assert!(matches!(value, _ if value == value))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(pair(), (a, b) if a == b))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(lookup(1), Some(v) if v.id == v.id))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(lookup(1), Some(v) if v.a == v.b))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(lookup(1), Some(v) if other.id == 3))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(lookup(1), Some(v) if v.len() == 3))",
            RelationalCheck,
            Weak,
        ),
        ("assert!(matches!(check(20), Err(1..=5)))", BroadError, Weak),
        (
            "assert!(matches!(lookup(1), Some(x) if x > 3))",
            RelationalCheck,
            Weak,
        ),
        ("assert_matches!(check(5), Ok(_))", SmokeOnly, Smoke),
        ("debug_assert_matches!(lookup(1), None)", SmokeOnly, Smoke),
        ("assert_matches!(check(20), Err(_e))", BroadError, Weak),
        ("assert!((matches!(check(5), Ok(_))))", SmokeOnly, Smoke),
        ("assert!(matches!(check(5), Ok(..)))", SmokeOnly, Smoke),
        (
            "assert!(matches!(pair(), (Some(_), _)))",
            RelationalCheck,
            Weak,
        ),
        // #16286: an or-pattern whose alternatives all pin accepts each
        // of them, a disjunction no alternative lends an exact kind.
        ("assert!(matches!(score(2), 4 | 5))", RelationalCheck, Weak),
        (
            "assert!(matches!(mode(), Mode::A | Mode::B))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(lookup(1), Some(3 | 4)))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(lookup(1), Some(Foo::A | Foo::None)))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(lookup(1), Some(3) | Some(4)))",
            RelationalCheck,
            Weak,
        ),
        ("assert_matches!(score(2), 4 | 5)", RelationalCheck, Weak),
        (
            "assert!(matches!(score(2), x @ (4 | 5)))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(score(2), 4 | 5 if ready))",
            RelationalCheck,
            Weak,
        ),
        // All-`Err` alternatives name several errors: a broad error.
        (
            "assert!(matches!(check(20), Err(E::A) | Err(E::B)))",
            BroadError,
            Weak,
        ),
        (
            "assert!(matches!(check(20), Err(E::A | E::B)))",
            BroadError,
            Weak,
        ),
        // A grouped or-pattern keeps its error side through a binding;
        // an enclosing `Ok` decides its own side.
        (
            "assert!(matches!(check(20), e @ (Err(1) | Err(2)) if ready))",
            BroadError,
            Weak,
        ),
        (
            "assert!(matches!(check(20), r @ (Ok(1) | Err(2)) if ready))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(nested(), Ok(Err(1) | Err(2))))",
            RelationalCheck,
            Weak,
        ),
        // #16290: an equality macro that compares a whole `matches!` with
        // a boolean literal at positive polarity asserts the pattern, in
        // either operand order and through parentheses.
        (
            "assert_eq!(matches!(check(5), Ok(_)), true)",
            SmokeOnly,
            Smoke,
        ),
        (
            "assert_eq!(true, matches!(score(2), 4 | 5))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert_eq!((matches!(value, _)), (true))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert_ne!(matches!(value, _), false)",
            RelationalCheck,
            Weak,
        ),
        (
            "debug_assert_eq!(matches!(check(20), Err(_)), true)",
            BroadError,
            Weak,
        ),
        // Comments, groups and a block holding only the operand are
        // transparent to the compared pattern.
        (
            "assert_eq!((matches!(score(2), 4 | 5)) /* either */, true)",
            RelationalCheck,
            Weak,
        ),
        (
            "assert_eq!({ matches!(score(2), 4 | 5) }, true)",
            RelationalCheck,
            Weak,
        ),
        (
            "assert_eq!(true, /* note */ { (matches!(value, _)) })",
            RelationalCheck,
            Weak,
        ),
    ];
    for (text, kind, strength) in weakened {
        let actual = pattern_assertion_classification(text);
        if actual.as_ref().map(|c| (&c.kind, &c.strength)) != Some((&kind, &strength)) {
            return Err(format!(
                "{text}: expected {kind:?}/{strength:?}, got {actual:?}"
            ));
        }
    }
    // Patterns that pin a value keep the ordinary chain's reading, and
    // compound conditions are not pattern assertions. `Only::Value` and
    // `Cfg { .. }` pin nothing per examples 24 and 25, but a line with
    // no local declarations cannot show them, so they keep today's
    // exact reading until [`LocalDecls`] names the type (#6737).
    for text in [
        "assert!(matches!(check(5), Ok(5)))",
        "assert!(matches!(check(20), Err(E::Bad)))",
        "assert!(matches!(check(20), Err(e @ E::Bad)))",
        "assert!(matches!(check(20), Err(E::Bad(..))))",
        "assert!(matches!(check(20), Err(E::Bad { .. })))",
        "assert!(matches!(lookup(1), Some(x @ 3)))",
        "assert!(matches!(items(), [1, ..]))",
        "assert!(matches!(lookup(1), Some(\"a\")))",
        "assert!(matches!(make(), Only::Value))",
        "assert!(matches!(cfg(), Cfg { .. }))",
        "assert!(matches!(check(5), Ok(_)) && score(2) == 4)",
        "assert_eq!(check(20), Err(e))",
        // A guard equating the scrutinee, a binding, or a field /
        // deref / tuple projection of either pins a value
        // (decision 7, #7726).
        "assert!(matches!(value, _ if value == 2))",
        "assert_matches!(value, _ if value == 2)",
        "assert!(matches!(lookup(1), Some(x) if x == 3))",
        "assert!(matches!(lookup(1), Some(x) if ready && *x == 3))",
        "assert!(matches!(check(20), Err(e) if e == E::Bad))",
        "assert!(matches!(check(20), Err(e) if E::Bad == e))",
        "assert!(matches!(lookup(1), Some(v) if v.id == 3))",
        "assert!(matches!(lookup(1), Some(v) if 3 == v.id))",
        "assert!(matches!(lookup(1), Some(v) if (*v).id == 3))",
        "assert!(matches!(lookup(1), Some(v) if v.0 == 3))",
        "assert!(matches!(value, _ if value.id == 3))",
        // A user enum's `None`, `Ok` or `Err` variant is a variant pin.
        "assert!(matches!(mode(), Mode::None))",
        "assert!(matches!(reply(), Reply::Ok(_)))",
        "assert!(matches!(reply(), Reply::Err(_)))",
        "assert!(matches!(lookup(1), Some(3 /* three */)))",
        // A pinned element beside an or-pattern still pins (#16286), and
        // a guard that pins a value decides as before (decision 7).
        "assert!(matches!(pair(), (3, 4 | 5)))",
        "assert!(matches!(value, 4 | 5 if value == 4))",
        // A pinned compared pattern keeps the chain's reading, and a
        // comparison that is not positive is rule 1's, not this one's.
        "assert_eq!(matches!(check(5), Ok(5)), true)",
        "assert_eq!(matches!(check(5), Ok(_)), false)",
        "assert_ne!(matches!(check(5), Ok(_)), true)",
        "assert_eq!(matches!(check(5), Ok(_)), flag)",
        "assert_eq!({ matches!(check(5), Ok(_)) } /* no */, false)",
        // A block with a statement before its tail is not transparent.
        "assert_eq!({ let _ = 1; matches!(value, _) }, true)",
    ] {
        let actual = pattern_assertion_classification(text);
        if actual.is_some() {
            return Err(format!(
                "{text}: expected no pattern reading, got {actual:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn spec_0231_local_struct_and_single_variant_enum_are_weak() -> Result<(), String> {
    use super::super::classify::classify_assertion_in;
    use super::{LocalDecls, pattern_assertion_classification_in};
    use OracleKind::{ExactValue, RelationalCheck};
    use OracleStrength::{Strong, Weak};

    let source = r#"
pub struct Cfg { pub retries: u32 }
pub fn cfg() -> Cfg { Cfg { retries: 2 } }
enum Only { Value }
fn make() -> Only { Only::Value }
enum Wrap { Value(u32) }
fn wrap() -> Wrap { Wrap::Value(1) }
enum Two { A, B }
"#;
    let decls = LocalDecls::from_source(source);
    let weakened = [
        "assert!(matches!(cfg(), Cfg { .. }))",
        "assert!(matches!(cfg(), Cfg { retries: _ }))",
        "assert!(matches!(make(), Only::Value))",
        "assert!(matches!(wrap(), Wrap::Value(_)))",
        "assert_matches!(cfg(), Cfg { .. })",
    ];
    for text in weakened {
        let actual = pattern_assertion_classification_in(text, &decls);
        if actual.as_ref().map(|c| (&c.kind, &c.strength)) != Some((&RelationalCheck, &Weak)) {
            return Err(format!(
                "{text}: expected RelationalCheck/Weak from local decls, got {actual:?}"
            ));
        }
        let classified = classify_assertion_in(text, source);
        if classified.kind != RelationalCheck || classified.strength != Weak {
            return Err(format!(
                "{text}: expected RelationalCheck/Weak through classify_assertion_in, got {:?}/{:?}",
                classified.kind, classified.strength
            ));
        }
    }

    let still_pin = [
        "assert!(matches!(cfg(), Cfg { retries: 2 }))",
        "assert!(matches!(make(), Two::A))",
        "assert!(matches!(make(), crate::Only::Value))",
        "assert!(matches!(cfg(), other::Cfg { .. }))",
    ];
    for text in still_pin {
        if pattern_assertion_classification_in(text, &decls).is_some() {
            return Err(format!(
                "{text}: expected no pattern ceiling with local decls"
            ));
        }
        let classified = classify_assertion_in(text, source);
        if classified.kind != ExactValue || classified.strength != Strong {
            return Err(format!(
                "{text}: expected ExactValue/Strong when the path is not shown, got {:?}/{:?}",
                classified.kind, classified.strength
            ));
        }
    }

    let empty = LocalDecls::from_source("");
    for text in [
        "assert!(matches!(cfg(), Cfg { .. }))",
        "assert!(matches!(make(), Only::Value))",
    ] {
        if pattern_assertion_classification_in(text, &empty).is_some() {
            return Err(format!(
                "{text}: empty decls must keep today's exact reading"
            ));
        }
    }
    Ok(())
}

#[test]
fn guard_projection_of_a_pattern_binding_pins_a_value() -> Result<(), String> {
    use crate::analysis::extract::oracles::classify_assertion;
    use OracleKind::{BroadError, ExactValue, RelationalCheck};
    use OracleStrength::{Strong, Weak};

    let whole_pattern_pins = [
        "assert!(matches!(x, Some(v) if v.id == 3))",
        "assert!(matches!(x, Some(v) if 3 == v.id))",
        "assert!(matches!(x, Some(v) if (*v).id == 3))",
        "assert!(matches!(x, Some(v) if ready && v.id == 3))",
        "assert!(matches!(x, Some(v) if v.inner.id == 3))",
        "assert!(matches!(x, Some(v) if v.0 == 3))",
        "assert!(matches!(value, _ if value.id == 3))",
    ];
    for text in whole_pattern_pins {
        if let Some(ceiling) = pattern_assertion_classification(text) {
            return Err(format!(
                "{text}: expected a pinning guard (no pattern ceiling), got {ceiling:?}"
            ));
        }
        let actual = classify_assertion(text);
        if actual.kind != ExactValue || actual.strength != Strong {
            return Err(format!(
                "{text}: expected ExactValue/Strong through classify_assertion, got {:?}/{:?}",
                actual.kind, actual.strength
            ));
        }
    }
    // Nested `matches!` is not a whole-pattern assertion; the same
    // guard reader still lets `some_matches_pins_a_value` keep exact
    // credit. The closure-body `*r == Ok(3)` form is out of this claim.
    let nested = "assert!(xs.iter().any(|x| matches!(x, Some(v) if v.id == 3)))";
    if pattern_assertion_classification(nested).is_some() {
        return Err(format!(
            "{nested}: nested matches! is not a whole-pattern assertion, got {:?}",
            pattern_assertion_classification(nested)
        ));
    }
    let nested_actual = classify_assertion(nested);
    if nested_actual.kind != ExactValue || nested_actual.strength != Strong {
        return Err(format!(
            "{nested}: expected ExactValue/Strong through classify_assertion, got {:?}/{:?}",
            nested_actual.kind, nested_actual.strength
        ));
    }

    let still_weak = [
        (
            "assert!(matches!(x, Some(v) if v.id == v.id))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(x, Some(v) if v.a == v.b))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(x, Some(v) if v.id == 3 || v.id == 4))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(x, Some(v) if other.id == 3))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(x, Some(w) if v.id == 3))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(x, Some(v) if v.len() == 3))",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(check(20), Err(e) if e.len() == 3))",
            BroadError,
            Weak,
        ),
    ];
    for (text, kind, strength) in still_weak {
        let ceiling = pattern_assertion_classification(text);
        if ceiling.as_ref().map(|c| (&c.kind, &c.strength)) != Some((&kind, &strength)) {
            return Err(format!(
                "{text}: expected pattern ceiling {kind:?}/{strength:?}, got {ceiling:?}"
            ));
        }
        let actual = classify_assertion(text);
        if actual.kind != kind || actual.strength != strength {
            return Err(format!(
                "{text}: expected {kind:?}/{strength:?} through classify_assertion, got {:?}/{:?}",
                actual.kind, actual.strength
            ));
        }
    }
    Ok(())
}
