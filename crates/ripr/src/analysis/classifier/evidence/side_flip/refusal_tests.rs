#![cfg(not(ripr_lib_test_skip = "analysis::classifier"))]
//! Each condition that rule 3b reads, alone: one accepted test, and the same
//! test with one edit that must take the credit away or must leave it.
use super::*;

fn observes(source: &str) -> bool {
    parsed(source).is_some_and(|root| {
        unique_function(root.syntax(), "t").is_some_and(|test| asserts_owner_err(&test, "port"))
    })
}

/// `base` with each edit applied alone, against what must be read of it.
fn assert_each_edit(base: &str, observed: bool, edits: &[(&str, &str)]) {
    assert!(observes(base), "premise: {base}");
    for (from, to) in edits {
        let edited = base.replacen(from, to, 1);
        assert_ne!(edited, base, "premise: the edit applies: {from}");
        assert!(parsed(&edited).is_some(), "premise: it parses: {edited}");
        assert_eq!(observes(&edited), observed, "{edited}");
    }
}

const HELPER: &str = r#"fn check(text: &str, want: Option<u16>) {
    assert_eq!(port(text).ok(), want);
}
#[test]
fn t() {
    check("http", None);
}
"#;

#[test]
fn a_check_helper_that_may_skip_or_change_the_comparison_is_refused() {
    assert_each_edit(
        HELPER,
        false,
        &[
            // The value compared with.
            (", None)", ", Some(80))"),
            ("text: &str, want", "want: Option<u16>, text"),
            // An argument that runs code before the helper does.
            ("\"http\",", "matches!(1, 1),"),
            ("\"http\",", "{ \"http\" },"),
            ("\"http\",", "name(\"http\"),"),
            ("\"http\",", "\"http\".trim(),"),
            // A helper that is not a plain function beside the test.
            ("fn check", "#[ignore]\nfn check"),
            ("fn check", "async fn check"),
            ("fn check(", "fn check<T>("),
            // Parameters that do not hold the arguments one to one.
            ("want: Option", "mut want: Option"),
            ("want: Option", "ref want: Option"),
            ("check(text", "check(&self, text"),
            ("None)", "None, 1)"),
            // A body that may not reach the comparison, or compares another
            // value.
            ("    assert_eq!", "    return;\n    assert_eq!"),
            ("    assert_eq!", "    loop { break; }\n    assert_eq!"),
            ("    assert_eq!", "    loop { continue; }\n    assert_eq!"),
            ("    assert_eq!", "    text.parse::<u8>()?;\n    assert_eq!"),
            ("    assert_eq!", "    let f = |x: u8| x;\n    assert_eq!"),
            ("    assert_eq!", "    const A: u8 = 1;\n    assert_eq!"),
            ("    assert_eq!", "    #[cfg(any())]\n    assert_eq!"),
            (
                "    assert_eq!",
                "    println!(\"{text}\");\n    assert_eq!",
            ),
            (
                "    assert_eq!",
                "    assert!(true, \"{}\", { return });\n    assert_eq!",
            ),
            ("    assert_eq!", "    let want = Some(1);\n    assert_eq!"),
            ("    assert_eq!", "    let port = other;\n    assert_eq!"),
            // The name may stand for something else.
            ("#[test]", "use other::check;\n#[test]"),
        ],
    );
}

#[test]
fn a_check_helper_refuses_loop_jumps_in_assertion_arguments() {
    // The jumps here are macro tokens. The loop itself has no jump
    // expression for the helper's ordinary syntax scan to find.
    let helper = HELPER.replace(
        "    assert_eq!",
        r#"    for c in text.chars() {
        assert!(match c { 'h' => true, other => other.is_ascii_lowercase() });
    }
    assert_eq!"#,
    );
    assert_each_edit(
        &helper,
        false,
        &[
            ("'h' => true", "'h' => break"),
            ("'h' => true", "'h' => continue"),
        ],
    );
}

#[test]
fn a_check_helper_keeps_its_credit_beside_unrelated_code() {
    assert_each_edit(
        HELPER,
        true,
        &[
            ("    assert_eq!", "    let seen = 1;\n    assert_eq!"),
            (
                "    assert_eq!",
                "    assert!(!text.is_empty());\n    assert_eq!",
            ),
            ("#[test]", "use other::check as verify;\n#[test]"),
            ("#[test]", "fn other(port: u8) {}\n#[test]"),
            (
                "text: &str, want: Option<u16>",
                "text: &str, want: Option<u16>,",
            ),
        ],
    );
}

#[test]
fn a_check_helper_declared_elsewhere_is_refused() {
    let (helper, test) = HELPER.split_at(HELPER.find("#[test]").unwrap_or_default());
    assert!(!test.is_empty(), "premise: the helper and the test");
    assert!(observes(&format!("mod tests {{\n{helper}{test}}}\n")));
    assert!(!observes(&format!("mod checks {{\n{helper}}}\n{test}")));
    // Beside the test, but reached only through the enclosing item.
    for item in ["fn outer()", "impl Checks", "trait Checks"] {
        let nested = format!("{item} {{\n{helper}{test}}}\n");
        assert!(parsed(&nested).is_some(), "premise: it parses: {nested}");
        assert!(!observes(&nested), "{nested}");
    }
    // The helper has the owner's name, so the call may be the owner's own.
    let named_as_owner = HELPER.replace("check(", "port(");
    assert!(!observes(&named_as_owner));
    // A parameter hides the owner inside the helper.
    let hidden = HELPER
        .replace("want: Option<u16>)", "want: Option<u16>, port: u8)")
        .replace("None)", "None, 1)");
    assert!(!observes(&hidden));
    let extra = HELPER
        .replace("want: Option<u16>)", "want: Option<u16>, line: u8)")
        .replace("None)", "None, 1)");
    assert!(observes(&extra));
}

#[test]
fn a_table_loop_that_may_skip_its_row_is_refused() {
    let table = r#"#[test]
fn t() {
    for (text, want) in [("80", Some(80)), ("http", None)] {
        assert_eq!(port(text).ok(), want);
    }
}
"#;
    assert_each_edit(
        table,
        false,
        &[
            ("for (", "'rows: for ("),
            (
                "        assert_eq!",
                "        if text.is_empty() { break; }\n        assert_eq!",
            ),
            (
                "        assert_eq!",
                "        if text.is_empty() { continue; }\n        assert_eq!",
            ),
            (
                "        assert_eq!",
                "        use consts::want;\n        assert_eq!",
            ),
            ("(text, want)", "(text, wanted)"),
        ],
    );
    assert_each_edit(
        table,
        true,
        &[(
            "        assert_eq!",
            "        assert!(!text.is_empty());\n        assert_eq!",
        )],
    );
}

#[test]
fn only_a_plain_test_that_runs_the_assertion_counts() {
    let direct = "#[test]\nfn t() {\n    assert_eq!(port(\"http\").ok(), None);\n}\n";
    assert_each_edit(
        direct,
        false,
        &[
            ("#[test]", "#[tokio::test]"),
            ("fn t()", "async fn t()"),
            ("fn t()", "fn t(case: u8)"),
            ("    assert_eq!", "    let f = |x: u8| x;\n    assert_eq!"),
            // `.err()` compared with `None` shows the other side.
            (".ok()", ".err()"),
            (".ok()", ".ok(1)"),
            ("port(\"http\").ok()", "other(\"http\").ok()"),
            ("port(\"http\").ok(), None", "None, port(\"80\").err()"),
            // An argument that does not only pass a value.
            ("\"http\"", "name!()"),
            ("\"http\"", "port(\"80\")"),
        ],
    );
    assert_each_edit(
        direct,
        true,
        &[
            // The owner is declared in the same file.
            (
                "#[test]",
                "fn port(text: &str) -> Result<u16, E> {\n    Ok(text.parse()?)\n}\n#[test]",
            ),
            ("    assert_eq!", "    assert!{true}\n    assert_eq!"),
            // Commas, brackets and quotes inside a string split nothing.
            ("\"http\"", "\"a, b\""),
            ("\"http\"", "\"a) == (b\""),
            ("\"http\"", "\"a\\\", b\""),
            (
                "assert_eq!(port(\"http\").ok(), None)",
                "assert!(matches!(port(\"http\"), Err(_),))",
            ),
        ],
    );
}

#[test]
fn quoted_delimiters_stay_inside_the_owner_argument() {
    let direct = r#"#[test] fn t() { assert_eq!(port("http").ok(), None); }"#;
    // Counting the literal parentheses would hide the real argument
    // separator or turn the comma in the string into a separator.
    assert_each_edit(
        direct,
        true,
        &[
            ("http", "("),
            ("http", "),"),
            ("http", r#"\"),"#),
            ("http", r#"\\"#),
        ],
    );
}

#[test]
fn a_direct_owner_call_passes_only_values() {
    let direct =
        |text: &str| parse_expression(text).is_some_and(|call| is_direct_owner_call(&call, "port"));
    for text in ["port()", "port(\"80\", other)", "port(&name(1), x + 1)"] {
        assert!(direct(text), "{text}");
    }
    for text in [
        "port",
        "ports(1)",
        "net::port(1)",
        "port(name!())",
        "port(return)",
        "port(|| 1)",
        "port({ 1 })",
        "port(port(1))",
        "port(1); port(2)",
    ] {
        assert!(!direct(text), "{text}");
    }
}

#[test]
fn a_condition_names_a_side_only_in_its_plain_forms() {
    let side = |text: &str| {
        let condition = parse_expression(text)?;
        condition_side(&condition, "port").map(|(_, side)| side == Side::Err)
    };
    for (text, err) in [
        ("port(1).is_err()", Some(true)),
        ("port(1).is_ok()", Some(false)),
        ("!port(1).is_ok()", Some(true)),
        ("!port(1).is_err()", Some(false)),
        ("-port(1).is_ok()", None),
        ("port(1).is_err(2)", None),
        ("port(1).is_err_and(|_| true)", None),
        ("matches!(port(1), Ok(_))", Some(false)),
        ("matches!(port(1), Err(3))", None),
    ] {
        assert_eq!(side(text), err, "{text}");
    }
}

#[test]
fn a_name_and_a_test_gate_are_read_whole() {
    for name in ["a", "_", "_a", "a1", "a_b"] {
        assert!(is_plain_identifier(name), "{name}");
    }
    for name in ["", "1a", "a-b", "a::b", "a b", "a."] {
        assert!(!is_plain_identifier(name), "{name}");
    }
    assert!(is_test_build_gate("#[cfg(test)]"));
    for gate in [
        "#[cfg(not(test))]",
        "#[cfg(unix)]",
        "#[cfg(all(test, feature = \"slow\"))]",
        "#[cfg(any(test, unix))]",
        "#[inline]",
    ] {
        assert!(!is_test_build_gate(gate), "{gate}");
    }
}

#[test]
fn an_owner_with_a_second_reading_is_refused() {
    let owner =
        "fn port(text: &str) -> Result<u16, E> {\n    let n = digits(text)?;\n    Ok(n)\n}\n";
    let line = |source: &str| {
        let root = parsed(source)?;
        let function = unique_free_function(root.syntax(), "port")?;
        sole_error_source_line(source, &function)
    };
    assert_eq!(line(owner), Some(2));
    for (from, to) in [
        ("fn port", "#[cached]\nfn port"),
        ("fn port", "async fn port"),
        ("fn port", "const fn port"),
        ("Result<u16, E>", "Option<u16>"),
        ("    let n", "    const LIMIT: u16 = 1;\n    let n"),
        ("    let n", "    trace!(\"{text}\");\n    let n"),
        ("    Ok(n)", "    Ok(digits(\"1\")? + n)"),
    ] {
        let edited = owner.replacen(from, to, 1);
        assert!(parsed(&edited).is_some(), "premise: it parses: {edited}");
        assert_eq!(line(&edited), None, "{edited}");
    }
}

#[test]
fn moving_the_parse_type_preserves_generic_arguments_on_the_receiver() -> Result<(), String> {
    let canonical = |line: &str| {
        canonical_try_statement(line).ok_or_else(|| format!("missing try statement for {line}"))
    };
    let call = canonical("let n = prefix::<2>(s).parse::<u16>()?;")?;
    assert_eq!(call, canonical("let n: u16 = prefix::<2>(s).parse()?;")?);
    assert_ne!(call, canonical("let n: u16 = prefix::<1>(s).parse()?;")?);
    Ok(())
}

#[test]
fn only_a_respelling_of_the_same_try_statement_compares_equal() {
    let same = |left: &str, right: &str| {
        let left = canonical_try_statement(left);
        left.is_some() && left == canonical_try_statement(right)
    };
    for (left, right) in [
        ("digit(c)?;", "digit( c )?;"),
        ("digit(c)?;", "digit(/* the first */ c)?;"),
        ("digit(c)?;", "((digit(c)))?;"),
        ("let p = s.parse::<u16>()?;", "let p: u16 = s.parse()?;"),
    ] {
        assert!(same(left, right), "{left} / {right}");
    }
    for (left, right) in [
        ("let mut d = f()?;", "let mutd = f()?;"),
        ("let mut _d = f()?;", "let mut_d = f()?;"),
        // The moved type belongs to `p` only when the call is the whole value.
        (
            "let p = g(s.parse::<u16>()?);",
            "let p: u16 = g(s.parse()?);",
        ),
    ] {
        assert!(same(left, left), "premise: {left}");
        assert!(!same(left, right), "{left} / {right}");
    }
    for refused in [
        "let Some(p) = f()? else { panic() };",
        "f()? + g()?;",
        "f()?; g();",
        "#[cfg(unix)] let p = f()?;",
    ] {
        assert_eq!(canonical_try_statement(refused), None, "{refused}");
    }
}

#[test]
fn a_renamed_import_does_not_stand_for_an_assertion_macro() {
    let plain = |source: &str| {
        parsed(source).is_some_and(|root| test_file_macros_and_inner_cfg_are_plain(root.syntax()))
    };
    for source in ["use a::b as c;", "use a::{b, c as d};", "use super::*;"] {
        assert!(plain(source), "{source}");
    }
    for source in ["use a::b as assert;", "use a::assert_eq;", "use a::*;"] {
        assert!(!plain(source), "{source}");
    }
}
