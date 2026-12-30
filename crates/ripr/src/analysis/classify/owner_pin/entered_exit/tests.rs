use super::*;

/// What the owner returns for `call`, when the reader runs it.
fn returned(definition: &str, call: &str) -> Option<Value> {
    let mut body = Body::read(definition)?;
    body.standard_conversions = true;
    body.run(&literal_arguments(call, "own")?)
}

fn text(value: &str) -> Option<Value> {
    Some(Value::Text(value.to_string()))
}

#[test]
fn a_body_of_guards_and_a_tail_runs_on_literal_arguments() {
    let own = "fn own(x: i32, s: &str, on: bool) -> String {
        if !(x > 1) && on { return format!(\"{{{0}}}{s}{}\", x - 1); }
        if s == \"a\" { s.to_owned() } else if x <= 2 { on.to_string() } else { String::from(\"z\") }
    }";
    assert_eq!(returned(own, "own(-4, \"b\", true)"), text("{-5}b-5"));
    assert_eq!(returned(own, "own(-4, \"a\", false)"), text("a"));
    assert_eq!(returned(own, "own(2, \"b\", true)"), text("true"));
    assert_eq!(returned(own, "own(3, \"b\", true)"), text("z"));
}

/// Where a trait from elsewhere may answer `to_string()` first, only a `&str`
/// parameter and a string literal are converted.
#[test]
fn an_unproven_conversion_is_run_on_a_str_alone() -> Result<(), String> {
    for (exit, answer) in [
        ("s.to_string()", text("b")),
        ("\"z\".to_owned()", text("z")),
        ("format!(\"{x}\")", text("3")),
        ("x.to_string()", None),
        ("true.to_string()", None),
        ("String::from(\"z\").to_string()", None),
    ] {
        let own = format!("fn own(x: i32, s: &str) -> String {{ {exit} }}");
        let body = Body::read(&own).ok_or("unread")?;
        let arguments = literal_arguments("own(3, \"b\")", "own").ok_or("arguments")?;
        assert_eq!(body.run(&arguments), answer, "{exit}");
    }
    Ok(())
}

#[test]
fn what_the_reader_cannot_run_has_no_answer() {
    for (body, why) in [
        ("{ x + 100 }", "overflow of the parameter's type"),
        ("{ x / 0 }", "division by zero"),
        ("{ (x - 114 - 114) % -1 }", "the least value modulo -1"),
        ("{ let x = 1; x }", "a local"),
        ("{ if x > 100 { return 2; } }", "no tail"),
        ("{ other(x) }", "a call"),
        ("{ LIMIT }", "a name that is no parameter"),
        ("{ if x > 1 { 2 } x }", "a branch that is no exit"),
        ("{ #[cfg(test)] return 1; x }", "an attribute"),
        ("{ 1u8 }", "a suffixed literal"),
        ("{ (x == 100) as i8 }", "a cast"),
    ] {
        let own = format!("fn own(x: i8) -> i8 {body}");
        assert_eq!(returned(&own, "own(100)"), None, "{why}");
    }
    assert_eq!(
        returned("fn own(x: i8) -> i8 { (x - 114 - 113) % -1 }", "own(100)"),
        Some(Value::Int(0)),
        "one above the least value"
    );
    assert_eq!(
        returned("fn own(x: i8) -> i8 { x }", "own(200)"),
        None,
        "an argument the type does not hold"
    );
    for signature in [
        "fn own<T>(x: i8) -> i8",
        "async fn own(x: i8) -> i8",
        "fn own(mut x: i8) -> i8",
        "fn own(x: &i8) -> i8",
        "fn own(x: i8, y: i16) -> i8",
        "fn own(x: i8) -> Result<i8, ()>",
    ] {
        assert!(
            Body::read(&format!("{signature} {{ x }}")).is_none(),
            "{signature}"
        );
    }
}

#[test]
fn format_reads_plain_placeholders_only() {
    let own = |template: &str| {
        returned(
            &format!("fn own(s: &str) -> String {{ format!({template}) }}"),
            "own(\"q\")",
        )
    };
    assert_eq!(own("\"{s}-{}-{0}\", s"), text("q-q-q"));
    assert_eq!(own("\"{{}}\""), text("{}"));
    assert_eq!(own("\"{s:>4}\""), None);
    assert_eq!(own("\"{s:?}\""), None);
    assert_eq!(own("\"{t}\""), None);
    assert_eq!(own("\"{}\""), None);
    assert_eq!(own("\"{name}\", name = s"), None);
}

#[test]
fn a_pin_must_separate_the_two_versions() -> Result<(), String> {
    let own = "fn own(x: i64, s: &str) -> String {
    if x > 100 {
        return format!(\"{s}_{x}\");
    }
    s.to_string()
}";
    let change = EnteredExit::read(own, 2, "        return format!(\"{s}-{x}\");")
        .ok_or("the owner is not read")?;
    let pins = |call: &str, expected: &str| change.pin_discriminates("own", call, expected);
    assert!(pins("own(101, \"ab\")", "\"ab-101\""));
    assert!(pins("own(101, \"ab\")", "\"ab_101\".to_string()"));
    assert!(!pins("own(101, \"ab\")", "\"ab+101\""));
    assert!(!pins("own(100, \"ab\")", "\"ab\""));
    assert!(!pins("own(n, \"ab\")", "\"ab-101\""));
    assert!(!pins("other(101, \"ab\")", "\"ab-101\""));
    assert!(change.after.leaves_on("return format!(\"{s}_{x}\")"));
    assert!(!change.after.leaves_on("s"));
    assert!(change.is_the_sole_change(Some("return format!(\"{s}-{x}\");")));
    assert!(!change.is_the_sole_change(Some("return format!(\"{s}+{x}\");")));
    assert!(!change.is_the_sole_change(None));
    Ok(())
}
