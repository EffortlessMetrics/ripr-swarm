use super::{
    UnseenCondition, call_as_written, condition_agrees_at_every_call, owner_calls,
    sole_changed_condition, with_early_returns_joined,
};
use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};

/// The call at which `new` agrees with `old`, the condition of an owner with
/// `parameters`, over a test with `body`.
fn agreement(
    parameters: &str,
    (new, old): (&str, &str),
    body: &str,
) -> Result<Option<String>, String> {
    let owner = |condition: &str| {
        format!(
            "fn owner({parameters}) -> String {{\n    if {condition} {{\n        side();\n        return \"big\".to_string();\n    }}\n    \"small\".to_string()\n}}"
        )
    };
    let source = format!("{}\n\n#[test]\nfn holds() {{\n    {body}\n}}\n", owner(new));
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), &source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let function = facts
        .functions
        .iter()
        .find(|function| function.name == "owner")
        .ok_or("the owner is indexed")?;
    let tests = facts.tests.iter().collect::<Vec<_>>();
    if tests.len() != 1 {
        return Err(format!("one test: {}", tests.len()));
    }
    Ok(
        condition_agrees_at_every_call(function, &owner(old), &tests, None, &|name| {
            (name == "LIMIT").then(|| "5".to_string())
        })
        .map(|unseen| match unseen {
            UnseenCondition::SameAnswer(call) | UnseenCondition::SameResult(call) => call,
        }),
    )
}

const PAIR: &str = "a: i32, n: i32";
const EDIT: (&str, &str) = ("a > 0 && n > 5", "a > 0 && n >= 5");

#[test]
fn a_condition_that_gives_one_answer_at_every_call_is_read() -> Result<(), String> {
    for (parameters, edit, body, call) in [
        (
            PAIR,
            EDIT,
            "assert_eq!(owner(1, 9), \"big\"); assert_eq!(owner(0, 5).len(), 5);",
            "owner(1, 9)",
        ),
        (
            PAIR,
            EDIT,
            "let n = 5; assert_eq!(owner(0, n), \"small\");",
            "owner(0, n)",
        ),
        (
            PAIR,
            EDIT,
            "for (a, n) in [(0, 5), (1, 9)] { assert!(!owner(a, n).is_empty()); }",
            "owner(a, n)",
        ),
        // The other parameters and their arguments are not looked at.
        (
            "name: &str, n: usize",
            ("n > 5", "n >= 5"),
            "assert_eq!(owner(\"5, 5\", 6), \"big\");",
            "owner(\"5, 5\", 6)",
        ),
        (
            "c: char, n: i32",
            ("c == ',' && n > 5", "c == ',' && n >= 5"),
            "assert_eq!(owner('(', 5), \"small\");",
            "owner('(', 5)",
        ),
        // A constant is read as its value.
        (
            PAIR,
            ("a > 0 && n > LIMIT", "a > 0 && n >= LIMIT"),
            "owner(0, 5); owner(1, 6);",
            "owner(0, 5)",
        ),
        // Arithmetic in one width.
        (
            PAIR,
            ("a + n > 5", "a + n >= 5"),
            "owner(2, 4);",
            "owner(2, 4)",
        ),
        // Two widths, compared but not computed with.
        ("a: u8, n: i64", EDIT, "owner(0, 5);", "owner(0, 5)"),
        // Only `a` is computed with, so its width alone holds the arithmetic.
        (
            "a: i32, n: i64",
            ("a + 1 > 5 && n > 5", "a + 1 > 5 && n >= 5"),
            "owner(0, 5);",
            "owner(0, 5)",
        ),
    ] {
        assert_eq!(
            agreement(parameters, edit, body)?.as_deref(),
            Some(call),
            "{edit:?}: {body}"
        );
    }
    Ok(())
}

#[test]
fn a_call_that_separates_the_versions_or_is_not_read_refuses() -> Result<(), String> {
    for body in [
        "owner(1, 5);",
        "owner(0, 5); owner(1, 5);",
        "for (a, n) in [(0, 5), (1, 5)] { owner(a, n); }",
        // Values that this reading does not know.
        "owner(1, input());",
        "let n = input(); owner(1, n);",
        "owner(0, 5); [5].map(|n| owner(1, n));",
        // The owner is named without a call.
        "owner(0, 5); check(owner);",
        "check();",
    ] {
        assert_eq!(agreement(PAIR, EDIT, body)?, None, "{body}");
    }
    Ok(())
}

#[test]
fn a_condition_that_reads_more_than_unchanged_parameters_refuses() -> Result<(), String> {
    // Every one of these agrees at the call, as far as the parameters go.
    for (parameters, edit) in [
        // A constant with no known value, and a parameter with the name of one.
        (PAIR, ("a > 0 && n > OTHER", "a > 0 && n >= OTHER")),
        ("LIMIT: i32, n: i32", ("n > LIMIT + 3", "n >= LIMIT + 3")),
        (PAIR, ("a > 0 && n > limit()", "a > 0 && n >= limit()")),
        ("a: i32, mut n: i32", EDIT),
        ("a: i32, n: Money", EDIT),
        // `a + 1` of an `i32` and `n + 1` of an `i64`: no one width holds both.
        (
            "a: i32, n: i64",
            ("a + 1 > 5 && n + 1 > 5", "a + 1 > 5 && n + 1 >= 5"),
        ),
        // No input tells these apart.
        (PAIR, ("a > 0 && n > 5", "n > 5 && a > 0")),
        (PAIR, ("a > 0 && n > 5", "a > 0 && n >= 6")),
    ] {
        assert_eq!(
            agreement(parameters, edit, "owner(0, 5);")?,
            None,
            "{parameters}: {edit:?}"
        );
    }
    Ok(())
}

#[test]
fn a_condition_read_at_another_value_than_the_argument_refuses() -> Result<(), String> {
    for (body, read) in [
        ("if n > 5 { 1 } else { 2 }", true),
        // The name is bound again.
        ("let n = n * 2;\n    if n > 5 { 1 } else { 2 }", false),
        // The owner calls itself with an argument of its own.
        ("if n > 5 { 1 } else { owner(n + 1) }", false),
    ] {
        assert_eq!(reads_the_call_with(body)?, read, "{body}");
    }
    Ok(())
}

/// Whether the agreement of `n > 5` and `n >= 5` at `owner(4)` is read.
fn reads_the_call_with(body: &str) -> Result<bool, String> {
    let current = format!("fn owner(n: i32) -> i32 {{\n    {body}\n}}");
    let source = format!("{current}\n\n#[test]\nfn holds() {{\n    owner(4);\n}}\n");
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), &source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let function = facts
        .functions
        .iter()
        .find(|function| function.name == "owner")
        .ok_or("the owner is indexed")?;
    let tests = facts.tests.iter().collect::<Vec<_>>();
    let baseline = current.replace("n > 5", "n >= 5");
    Ok(condition_agrees_at_every_call(function, &baseline, &tests, None, &|_| None).is_some())
}

#[test]
fn only_one_changed_condition_and_nothing_else_is_compared() {
    let of = |first: &str, second: &str, tail: &str| {
        format!("fn f(n: i32) -> i32 {{ if {first} {{ return 1; }} while {second} {{}} {tail} }}")
    };
    let current = of("n > 1", "n > 2", "3");
    assert_eq!(
        sole_changed_condition(&current, &of("n >= 1", "n > 2", "3")),
        Some(("n > 1", "n >= 1"))
    );
    assert_eq!(
        sole_changed_condition(&current, &of("n > 1", "n != 2", "3")),
        Some(("n > 2", "n != 2"))
    );
    for other in [
        of("n >= 1", "n >= 2", "3"),
        of("n >= 1", "n > 2", "4"),
        of("n > 1", "n > 2", "4"),
        current.clone(),
    ] {
        assert_eq!(sole_changed_condition(&current, &other), None, "{other}");
    }
    let guard = |condition: &str| {
        format!("fn f(n: i32) -> i32 {{ match n {{ 0 => 1, _ if {condition} => 2, _ => 3 }} }}")
    };
    assert_eq!(
        sole_changed_condition(&guard("n > 5"), &guard("n >= 5")),
        Some(("n > 5", "n >= 5"))
    );
    // What a function returns is a condition only when it is a `bool`.
    let returned = |ty: &str, tail: &str| format!("fn f(v: &[i32]) -> {ty} {{ {tail} }}");
    assert_eq!(
        sole_changed_condition(
            &returned("bool", "v.len() > 3"),
            &returned("bool", "v.len() >= 3")
        ),
        Some(("v.len() > 3", "v.len() >= 3"))
    );
    assert_eq!(
        sole_changed_condition(
            &returned("usize", "v.len() + 3"),
            &returned("usize", "v.len() + 4")
        ),
        None
    );
}

#[test]
fn calls_are_whole_names_in_code() {
    let calls = owner_calls(
        "// f(1)\nf(2); xf(3); f_x(4); \"f(5)\"; m::f(6, ','); x.f(7);",
        "f",
    );
    let texts = calls
        .into_iter()
        .flatten()
        .map(|call| {
            (
                call.text,
                call.arguments.len(),
                call.path,
                call.on_a_receiver,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        texts,
        [
            ("f(2)".to_string(), 1, vec![], false),
            ("f(6, ',')".to_string(), 2, vec!["m".to_string()], false),
            ("f(7)".to_string(), 1, vec![], true),
        ]
    );
    assert!(owner_calls("f(1); let g = f;", "f").is_none());
    assert!(owner_calls("g(1);", "f").is_none());
}

#[test]
fn a_call_is_named_as_the_test_spells_it() -> Result<(), String> {
    let source = "#[test]\nfn holds() {\n    assert!(!demo::owner('.', 2));\n    assert!(demo::owner(',', 2));\n    assert!(demo::owner('\\'', n));\n}\n";
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let tests = facts.tests.iter().collect::<Vec<_>>();
    for (read, written) in [
        ("owner(44u32, 2)", Some("owner(',', 2)")),
        ("demo::owner(46u32, 2)", Some("demo::owner('.', 2)")),
        ("owner(39u32, n)", Some("owner('\\'', n)")),
        // No test makes these calls.
        ("owner(45u32, 2)", None),
        ("other(44u32, 2)", None),
    ] {
        assert_eq!(
            call_as_written(read, "owner", &tests).as_deref(),
            written,
            "{read}"
        );
    }
    Ok(())
}

#[test]
fn leading_early_returns_become_one_expression() {
    for (written, joined) in [
        (
            "fn f(a: i32) -> i32 { if a > 5 { return 0; } if a < 2 { return 1 } a * 2 }",
            "fn f(a: i32) -> i32 {if a > 5 { 0 } else { if a < 2 { 1 } else {  a * 2  } }}",
        ),
        // Another statement, or an `else`, ends the run of early returns.
        (
            "fn f(a: i32) -> i32 { log(); if a > 5 { return 0; } a }",
            "fn f(a: i32) -> i32 { log(); if a > 5 { return 0; } a }",
        ),
        (
            "fn f(a: i32) -> i32 { if a > 5 { log(); return 0; } a }",
            "fn f(a: i32) -> i32 { if a > 5 { log(); return 0; } a }",
        ),
    ] {
        assert_eq!(with_early_returns_joined(written).as_deref(), Some(joined));
    }
}

#[test]
fn two_values_are_apart_only_when_both_are_known() {
    use super::expected_value::other_value;
    for (left, right) in [
        ("1", "2"),
        ("0x10", "17"),
        ("\"a\"", "\"b\""),
        ("true", "false"),
        ("Ok(3)", "Err(\"no\")"),
        ("None", "Some(4)"),
        ("Some(4)", "Some(5)"),
        ("Kind::Small", "Kind::Large"),
        ("Err(Kind::Small)", "Err(Kind::Large)"),
    ] {
        assert!(other_value(left, right), "{left} {right}");
        assert!(other_value(right, left), "{right} {left}");
    }
    for (left, right) in [
        ("16", "0x10"),
        ("\"a\"", "\"\\x61\""),
        // Another kind, a call or a name may hold the same value.
        ("1", "1.0"),
        ("1", "LIMIT"),
        ("1", "one()"),
        ("Some(4)", "Some(n)"),
        ("Some(4)", "wrap(4)"),
        // One variant, by its path and by an import.
        ("Kind::Small", "Small"),
        ("Kind::Small", "demo::Kind::Small"),
        ("Pair(1, 2)", "Pair(1, 3)"),
    ] {
        assert!(!other_value(left, right), "{left} {right}");
        assert!(!other_value(right, left), "{right} {left}");
    }
}
