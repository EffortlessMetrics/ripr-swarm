#![cfg(not(ripr_lib_test_skip = "analysis::classify::literal_assertion"))]
use super::*;
use crate::domain::{OracleKind, OracleStrength};

fn fact(text: &str) -> OracleFact {
    OracleFact {
        line: 1,
        text: text.to_string(),
        kind: OracleKind::Unknown,
        strength: OracleStrength::None,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    }
}

fn summary(body: &str) -> TestSummary {
    TestSummary {
        name: "t".to_string(),
        body: body.to_string().into(),
        assertions: Vec::new(),
        file: "src/lib.rs".into(),
        start_line: 1,
        end_line: 1 + body.matches('\n').count(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

/// #15476: an unconditional assertion over calls the callee predicate
/// vouches for, on literal arguments, is a constant; anything that may
/// read a runtime value, or sits on a path a read selects, is not.
#[test]
fn closed_call_assertions_are_constants_only_on_literal_arguments() {
    let closed = |path: &str| path.rsplit("::").next() == Some("label");
    let constant = |assertion: &str| {
        let body = format!("fn t() {{\n    let _ = discount(50);\n    {assertion}\n}}");
        let mut fact = fact(assertion);
        fact.line = 3;
        is_unconditional_closed_call_assertion(&summary(&body), &fact, &closed)
    };
    for assertion in [
        "assert_eq!(label(0), \"zero\");",
        "assert_eq!(crate::label(0), \"zero\");",
        "assert_eq!(demo::label(0), \"zero\");",
        "assert_ne!(label(1 + 2), \"zero\");",
        "assert!(label(0) == \"zero\");",
        "assert!(!(label(0) == \"many\"));",
        "assert_eq!(label(-1), \"zero\", \"{:?}\", discount(50));",
    ] {
        assert!(constant(assertion), "{assertion}");
    }
    for assertion in [
        // The owner, or any function the predicate does not vouch for.
        "assert_eq!(discount(50), 50);",
        "assert_eq!(label(discount(50)), \"zero\");",
        // A binding, field, method call or reference may carry state.
        "assert_eq!(label(n), \"zero\");",
        "assert_eq!(label(cart.n), \"zero\");",
        "assert_eq!(cart.label(0), \"zero\");",
        "assert_eq!(label(0).len(), 4);",
        "assert_eq!(label(*n), \"zero\");",
        // Type-qualified, generic or raw paths may name another function.
        "assert_eq!(Demo::label(0), \"zero\");",
        "assert_eq!(label::<u8>(0), \"zero\");",
        "assert_eq!(r#label(0), \"zero\");",
        // Nested macros, literal-only assertions and other macros.
        "assert_eq!(label(0), format!(\"zero\"));",
        "assert_eq!(1, 1);",
        "assert!(matches!(label(0), \"zero\"));",
        "check_eq!(label(0), \"zero\");",
    ] {
        assert!(!constant(assertion), "{assertion}");
    }
    // The same constant on a path the owner's value selects is not
    // dropped: there it runs only when that read allows.
    let guarded =
        "fn t() {\n    if discount(50) > 1 {\n        assert_eq!(label(0), \"many\");\n    }\n}";
    let mut fact = fact("assert_eq!(label(0), \"many\");");
    fact.line = 3;
    assert!(!is_unconditional_closed_call_assertion(
        &summary(guarded),
        &fact,
        &closed
    ));
}

#[test]
fn owner_result_readers_call_the_owner_or_read_its_binding() {
    let unbound = "fn t() {}";
    for text in [
        "g(2).unwrap_err()",
        "g(3).unwrap()",
        "let _e = g (2).expect_err(\"x\");",
        "assert!(g(2).is_err())",
        "g(2).expect_err(&format!(\"x\"))",
    ] {
        assert!(
            reads_owner_result(unbound, &fact(text), Some("g"), false),
            "{text}"
        );
    }
    let bound = "fn t() { let r = g(2); assert!(true); assert!(r.is_err()); }";
    assert!(reads_owner_result(
        bound,
        &fact("assert!(r.is_err())"),
        Some("g"),
        false
    ));
    for (text, owner) in [
        ("other().unwrap()", Some("g")),
        ("gg(2).unwrap()", Some("g")),
        ("assert_eq!(other(), 4);", Some("g")),
        ("g.unwrap()", Some("g")),
        ("g(2).unwrap()", None),
        ("\"g(2)\".len()", Some("g")),
        ("assert!(!o.is_empty())", Some("add")),
        ("assert_eq!(other(), 4, \"{:?}\", g(9))", Some("g")),
        ("assert!(o.is_empty(), \"{}\", g(9).is_ok())", Some("g")),
    ] {
        assert!(
            !reads_owner_result(unbound, &fact(text), owner, false),
            "{text}"
        );
    }
    let unrelated = "fn t() { let _ = g(2); let o = other(); let s = \"let q = g(2);\"; }";
    for text in [
        "assert_eq!(other(), 4);",
        "assert!(o > 0)",
        "assert!(q.is_err())",
    ] {
        assert!(
            !reads_owner_result(unrelated, &fact(text), Some("g"), false),
            "{text}"
        );
    }
}

#[test]
fn an_owner_call_in_a_passed_body_is_not_the_asserted_result() {
    for (text, nested) in [
        ("assert!(g(2).is_err())", false),
        ("assert!(matches!(g(P { a: 2 }), Err(_)))", false),
        ("assert!(on || g(2).is_err())", false),
        ("assert!(other(\"{\").is_ok() && g(2).is_err())", false),
        ("assert!(other().is_ok())", false),
        ("spawn(async { g(2).await; }).await.unwrap()", true),
        ("assert!(catch_unwind(|| g(2)).is_ok())", true),
        ("run(1, move |n| g(n)).unwrap()", true),
    ] {
        assert_eq!(
            calls_owner_in_a_nested_body(&fact(text), Some("g")),
            nested,
            "{text}"
        );
    }
    assert!(!calls_owner_in_a_nested_body(&fact("run(|| g(2))"), None));
}
