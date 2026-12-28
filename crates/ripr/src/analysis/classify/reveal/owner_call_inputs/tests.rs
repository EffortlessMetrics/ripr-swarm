#![cfg(not(ripr_lib_test_skip = "analysis::classify::reveal"))]

use super::{
    Callee, LineReach, line_reach, names_a_constant, shows_a_filled_result,
    without_owner_call_inputs,
};

#[test]
fn a_line_is_reached_unless_the_owner_can_leave_without_it() -> Result<(), String> {
    use LineReach::{Always, Unknown, UnlessEmpty};
    // The changed line is the one that holds `S::new`.
    for (body, expected) in [
        ("fn new(n: u64) -> S { S::new(n % 360) }", Always),
        (
            "fn f(n: u64) -> S {\n    assert!(n != 0, \"why? if | else\");\n    S::new(n)\n}",
            Always,
        ),
        (
            "fn f<T: ?Sized>(n: &T) -> S {\n    return S::new(n);\n}",
            Always,
        ),
        (
            "fn f(n: u64) -> S {\n    let m = if n > 9 { 9 } else { n };\n    S::new(m)\n}",
            Always,
        ),
        (
            "fn f(l: &[u64]) -> u64 {\n    l.iter().map(|n| S::new(n).0).sum()\n}",
            Always,
        ),
        (
            "fn f(n: u64) -> Option<S> {\n    let b = n.checked_add(1)?;\n    Some(S::new(b))\n}",
            UnlessEmpty,
        ),
        (
            "fn f(n: u64) -> Option<S> {\n    if n > 9 {\n        return None;\n    }\n    Some(S::new(n))\n}",
            UnlessEmpty,
        ),
        (
            "fn f(n: u64) -> Result<S, E> {\n    if n > 9 {\n        return Err(E::Big);\n    }\n    Ok(S::new(n))\n}",
            UnlessEmpty,
        ),
        (
            "fn f(n: u64) -> Option<S> {\n    let s = S::new(n);\n    s.check()?;\n    Some(s)\n}",
            UnlessEmpty,
        ),
        (
            "fn f(n: Option<u64>) -> Option<S> { n.map(|n| S::new(n)) }",
            UnlessEmpty,
        ),
        (
            "fn f(n: Option<u64>) -> Option<S> {\n    n.map(|n| {\n        S::new(n)\n    })\n}",
            UnlessEmpty,
        ),
        (
            "fn f(n: u64) -> S {\n    if n > 9 {\n        return S::zero();\n    }\n    S::new(n)\n}",
            Unknown,
        ),
        (
            "fn f(n: u64) -> Option<S> {\n    if n > 9 {\n        return Some(S::zero());\n    }\n    Some(S::new(n))\n}",
            Unknown,
        ),
        (
            "fn f(n: u64) -> Option<S> {\n    if n > 9 {\n        return Some(S::new(n));\n    }\n    None\n}",
            Unknown,
        ),
        (
            "fn f(n: u64) -> S {\n    match n {\n        0 => S::zero(),\n        n => S::new(n),\n    }\n}",
            Unknown,
        ),
        (
            "fn f(n: u64) -> S {\n    let s = S::new(n);\n    if n > 9 { S::zero() } else { s }\n}",
            Unknown,
        ),
        (
            "fn f(n: u64) -> S { if n > 9 { S::zero() } else { S::new(n) } }",
            Unknown,
        ),
        (
            "fn f(n: u64) -> R {\n    ensure!(n < 9);\n    Ok(S::new(n))\n}",
            Unknown,
        ),
        (
            "fn f(a: bool, n: u64) -> bool {\n    a && ok(S::new(n))\n}",
            Unknown,
        ),
    ] {
        let line = body
            .lines()
            .position(|line| line.contains("S::new"))
            .ok_or("premise: a changed line")?;
        let got = line_reach(body, line);
        if got != expected {
            return Err(format!("{body}: expected {expected:?}, got {got:?}"));
        }
    }
    Ok(())
}

#[test]
fn only_an_unwrap_or_an_expected_some_shows_a_filled_result() -> Result<(), String> {
    let owner = Callee {
        name: "next",
        impl_type: Some("V"),
        free: false,
    };
    for (text, expected) in [
        ("assert_eq!(V::new(1, 2).next().unwrap().b, 3)", true),
        (
            "assert_eq!(u64::from(V::new(1, 2).next().expect(\"x\")), 3)",
            true,
        ),
        (
            "assert_eq!(V::new(1, 2).next().map(|v| v.b), Some(3))",
            true,
        ),
        ("assert_eq!(Ok::<_, E>(3), V::next(&V::new(1, 2)))", true),
        ("assert!(V::new(1, 2).next() == Some(v))", true),
        ("assert!(matches!(V::new(1, 2).next(), Some(_)))", true),
        (
            "assert_eq!([V::new(1, 2).next(), V::new(1, 9).next()], [Some(v), None])",
            true,
        ),
        (
            "assert_eq!([V::new(1, 2).next(), w], [None, Some(v)])",
            false,
        ),
        ("assert_eq!(V::new(1, 9).next(), None)", false),
        ("assert_ne!(V::new(1, 9).next(), Some(v))", false),
        ("assert!(!matches!(V::new(1, 9).next(), Some(_)))", false),
        (
            "assert!(matches!(V::new(1, 9).next(), Some(_) | None))",
            false,
        ),
        (
            "assert_eq!(V::new(1, 9).next().or(Some(v)), Some(v))",
            false,
        ),
        (
            "assert_eq!(V::new(1, 9).next().map_or(Some(3), f), Some(3))",
            false,
        ),
        ("assert_eq!(V::new(1, 9).next().unwrap_or(v), v)", false),
        (
            "assert_eq!(V::new(1, 9).next().is_none(), true, \"next().unwrap()\")",
            false,
        ),
        ("assert_eq!(V::next(&w.last().unwrap()), None)", false),
    ] {
        let got = shows_a_filled_result(text, super::super::compared_operands(text), owner);
        if got != expected {
            return Err(format!("{text}: expected {expected}"));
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
    let step = Callee {
        name: "step",
        impl_type: Some("V"),
        free: false,
    };
    let step_free = Callee {
        name: "step",
        impl_type: None,
        free: true,
    };
    for (owner, text, expected) in [
        (
            step,
            "assert_eq!(V::new(1, u64::MAX).step(), None)",
            "assert_eq!(                   .step(), None)",
        ),
        (
            step_free,
            "assert_eq!(step(&Version::new(1, u64::MAX)), None)",
            "assert_eq!(step(                              ), None)",
        ),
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
