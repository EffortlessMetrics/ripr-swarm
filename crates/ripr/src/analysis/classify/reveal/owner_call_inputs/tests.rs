#![cfg(not(ripr_lib_test_skip = "analysis::classify::reveal"))]

use super::{Callee, may_skip_a_line, names_a_constant, without_owner_call_inputs};

#[test]
fn only_a_straight_line_body_always_runs_its_lines() -> Result<(), String> {
    for (body, expected) in [
        ("fn new(n: u64) -> Self { Num(n % 360) }", false),
        (
            "fn f(n: u64) -> S { assert!(n != 0, \"why? if | else\"); S::new(n) }",
            false,
        ),
        (
            "fn f(n: u64) -> Option<S> { let b = n.checked_add(1)?; Some(S::new(b)) }",
            true,
        ),
        (
            "fn f(n: u64) -> S { if n > 9 { return S::zero(); } S::new(n) }",
            true,
        ),
        (
            "fn f(n: u64) -> S { match n { 0 => S::zero(), n => S::new(n) } }",
            true,
        ),
        (
            "fn f(n: Option<u64>) -> Option<S> { n.map(|n| S::new(n)) }",
            true,
        ),
        ("fn f(n: u64) -> R { ensure!(n < 9); Ok(S::new(n)) }", true),
        ("fn f(a: bool, n: u64) -> bool { a && ok(S::new(n)) }", true),
    ] {
        if may_skip_a_line(body) != expected {
            return Err(format!("{body}: expected {expected}"));
        }
    }
    Ok(())
}

#[test]
fn a_type_in_capitals_is_not_a_constant() -> Result<(), String> {
    for (text, name, expected) in [
        ("subtotal * RATE", "RATE", true),
        ("Some(limits::RATE)", "RATE", true),
        ("Some(URL::new(a))", "URL", false),
        ("Some(URL { a })", "URL", false),
        ("Some(Url::new(a))", "Url", false),
    ] {
        if names_a_constant(text, name) != expected {
            return Err(format!("{text}: {name} expected {expected}"));
        }
    }
    Ok(())
}

#[test]
fn only_the_inputs_of_an_owner_call_are_blanked() -> Result<(), String> {
    let method = Callee {
        name: "next",
        impl_type: Some("V"),
        free: false,
    };
    let free = Callee {
        name: "next",
        impl_type: None,
        free: true,
    };
    for (owner, text, expected) in [
        (method, "V::new(1, m(2)).next(), None", ".next(), None"),
        (
            method,
            "Some(V::new(1)), a::V::new(1).next()",
            "Some(V::new(1)), .next()",
        ),
        (method, "V { a: 1, b: 2 }.next(), None", ".next(), None"),
        (
            method,
            "Vec::<V>::new()[0]\n    .next().a, 3",
            ".next().a, 3",
        ),
        (
            method,
            "vec![V::new(1)].pop()?.next(), None",
            ".next(), None",
        ),
        (
            method,
            "V::next(&V::new(1)), V::new(2)",
            "next( ), V::new(2)",
        ),
        (method, "(a > V::new(1).next())", "(a > .next())"),
        (
            method,
            "w.next_up(V::new(1)), None",
            "w.next_up(V::new(1)), None",
        ),
        (
            method,
            "W::next(V::new(1)), None",
            "W::next(V::new(1)), None",
        ),
        (
            free,
            "next::<u8>(V::new(\"é)\")), None",
            "next::<u8>( ), None",
        ),
        (free, "crate::m::next(V::new(1)), None", "next( ), None"),
        (free, "V::new(1).next(), None", "V::new(1).next(), None"),
    ] {
        let squeeze = |text: &str| text.split_whitespace().collect::<String>();
        let got = without_owner_call_inputs(text, owner);
        if squeeze(&got) != squeeze(expected) || got.len() != text.len() {
            return Err(format!("{text}: expected `{expected}`, got `{got}`"));
        }
    }
    Ok(())
}
