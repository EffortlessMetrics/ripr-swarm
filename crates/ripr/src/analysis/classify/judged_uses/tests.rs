use super::*;

/// The reading of a test body in which only `assert_eq!(.., 0)` is refused.
fn every(statements: &str, returns_nothing: bool) -> Option<bool> {
    let body = format!("fn t() {{\n    {statements}\n}}");
    every_use_in(
        &body,
        "scale",
        "assert_eq!(scale(0), 0)",
        returns_nothing,
        &|text| text.starts_with("assert_eq!(") && text.ends_with(", 0)"),
    )
}

#[test]
fn what_the_assertion_compares_with_is_followed_too() {
    let every = |statements: &str, assertion: &str| {
        let body = format!("fn t() {{\n    {statements}\n    {assertion};\n}}");
        every_use_in(&body, "want", assertion, false, &|text| text == assertion)
    };
    let direct = "assert_eq!(over(10), want())";
    assert_eq!(every("", direct), Some(true));
    assert_eq!(every("let kept = over(10);", direct), Some(true));
    assert_eq!(
        every("if over(10) != 90 { panic!(); }", direct),
        Some(false)
    );
    let held = "assert_eq!(got, app::want())";
    assert_eq!(every("let got = over(10);", held), Some(true));
    assert_eq!(
        every("let got = over(10);\n    if got != 90 { panic!(); }", held),
        Some(false)
    );
    // A type's own functions and constructors build values elsewhere too.
    let built = "assert_eq!(want(), Money::new(8))";
    assert_eq!(every("spend(Money::new(3));", built), Some(true));
}

#[test]
fn a_use_inside_a_judged_assertion_is_judged() {
    for statements in [
        "assert_eq!(scale(0), 0);",
        "assert_eq!(app::scale(0), 0); assert_eq!(scale(0), 0);",
        "let got = scale(0);\n    assert_eq!(got, 0);",
        "use app::scale;\n    let got = Some(app::scale(0));\n    let kept = got;\n    assert_eq!(kept, 0);",
        "let got = scale(0).checked_sub(0).unwrap();\n    assert_eq!(got, 0);",
        "let b = Item { n: 0 };\n    let got = b.scale().abs();\n    assert_eq!(got, 0);",
        "// scale(4)\n    let label = \"scale(4) {scale}\";\n    assert_eq!(scale(0), 0);",
        "assert_eq!(other(1), 1);",
    ] {
        assert_eq!(every(statements, false), Some(true), "{statements}");
    }
}

#[test]
fn any_other_use_is_not() {
    for beside in [
        "check(scale(4));",
        "if scale(4) != 12 { panic!(); }",
        "while scale(i) < 12 { i += 1; }",
        "scale(1_000_000_000);",
        "let _ = scale(1_000_000_000);",
        "println!(\"{}\", scale(4));",
        "assert_eq!(scale(4), 12);",
        "let got = scale(4);\n    println!(\"{got}\");",
        "let got = scale(4);\n    if got != 12 { panic!(); }",
        "let got = check(scale(4));",
        "let got = 1 / (scale(4) - 8);",
        "let Some(got) = scale(4) else { return };",
        "let got = scale(4)?;",
        "let run = || scale(4);",
        "log.push(scale(4));",
        "b.scale(4);",
        "let _checked = scale(4).checked_sub(12).unwrap();",
        "let got = scale(4);\n    let _checked = got.checked_sub(12).unwrap();",
        "let _checked = scale(4).checked_sub(12).unwrap();\n    assert_eq!(_checked, 1);",
    ] {
        let statements = format!("{beside}\n    assert_eq!(scale(0), 0);");
        assert_eq!(every(&statements, false), Some(false), "{beside}");
    }
}

#[test]
fn a_function_that_returns_nothing_may_be_called_alone() {
    let called = "b.scale(4);\n    assert_eq!(b.n, 0);";
    assert_eq!(every(called, true), Some(true));
    assert_eq!(every(called, false), Some(false));
    assert_eq!(every("b.scale(4).check();", true), Some(false));
    assert!(returns_nothing("fn scale(&mut self) { self.n = 0; }"));
    assert!(!returns_nothing("fn scale(&self) -> i32 { 0 }"));
}
