//! #9230. Direct calls and the same-module helper edge share the bare-call reader.
use super::super::module_callees::bare_callees;
use super::contains_call_name;

fn check_calls(body: &str, expected: bool) {
    assert_eq!(contains_call_name(body, "helper"), expected, "{body:?}");
    let callees = bare_callees(body, &[]);
    assert_eq!(
        callees.iter().any(|name| name == "helper"),
        expected,
        "{body:?}"
    );
}

#[test]
fn opening_line_fields_and_format_widths_are_calls() {
    for body in [
        r#"assert f"{helper(1)}" == "2""#,
        r#"return f"""{helper(1)}""""#,
        r#"return rF'{{prefix}} {helper(1)!r:>10}'"#,
        r#"return f"{data[1:helper(1)]}""#,
        r#"return f"{x:'>{helper(1)}}""#,
        r#"return f"""{x:'>10} {helper(1)}""""#,
        r#"return f"""{x:'>10}""" + str(helper(1))"#,
        r#"return f"""{f'{helper(1)}'}""""#,
        "return f'prefix\\\r\n{helper(1)}'",
    ] {
        check_calls(body, true);
    }
}

#[test]
fn single_line_literal_and_format_text_are_not_calls() {
    let spec = r#"return f"{x:helper(1)}""#;
    assert!(super::python_text_hides_code(spec, "return f\"{x:".len()));
    for body in [
        r#"return f"{{helper(1)}}""#,
        r#"return f"{'helper(1)'}""#,
        spec,
        r#"return f"{x:{w} helper(1)}""#,
        r#"return f"{x:'>10} helper(1)""#,
        r#"return f"""{x:'>10} helper(1)""""#,
        r#"return f"""{f'helper(1)'}""""#,
        // A quoted brace can fool a depth-only reader into closing the
        // field before the 3.12 same-quote nested literal (#11327).
        r#"return f"{ '}' + "helper(1)" }""#,
    ] {
        check_calls(body, false);
    }
}

#[test]
fn field_comments_and_nested_triples_hide_only_their_own_text() {
    for body in [
        r#"return f"""{ "a" + """b""" + str(helper(1)) }""""#,
        r#"return f"""{ f"""nested {helper(1)}""" }""""#,
        "return f\"\"\"{ x  # } ' \r\n + helper(1) }\"\"\"",
        "return f'{x # }\n + helper(1)}'",
    ] {
        check_calls(body, true);
    }
    for body in [
        r#"return f"""{ "a" + """helper(1)""" }""""#,
        r#"return f"""{ f"""nested helper(1)""" }""""#,
        "return f\"\"\"{ x # } helper(1)\r\n }\"\"\"",
        "return f'{x # }\n} helper(1)'",
        "return f'{x # helper(1)\n}'",
        "return f'{x # }\n helper(1)",
        "return f\"\"\"{ 'unfinished\n + helper(1) }\"\"\"",
    ] {
        check_calls(body, false);
    }
}

/// Classifier checks use parser-admitted syntax. PEP 701 forms above are
/// lexer controls because the current parser rejects some of them.
#[test]
fn only_a_field_expression_relates_the_changed_helper() -> Result<(), String> {
    use super::super::owners_tests::{extract_owners, extract_tests};
    use super::super::{ExposureClass, classify_change};
    use std::path::Path;

    let file = Path::new("src/version.py");
    let owners = extract_owners(file, "def helper(x):\n    return x + 1\n");
    for (expr, value, expected) in [
        (r#"f"{helper(1)}""#, "2", true),
        (r#"f"""{helper(1)}""""#, "2", true),
        (r#"f"{4:{helper(1)}}""#, " 4", true),
        (r#"f"{{helper(1)}}""#, "{helper(1)}", false),
        (r#"f"{'helper(1)'}""#, "helper(1)", false),
        (r#"f"{Format():helper(1)}""#, "helper(1)", false),
    ] {
        let source = format!(
            "from src.version import helper\n\nclass Format:\n    def __format__(self, spec):\n        return spec\n\ndef test_value():\n    assert {expr} == '{value}'\n"
        );
        let tests = extract_tests(Path::new("tests/test_api.py"), &source);
        assert_eq!(tests.len(), 1, "{expr}");
        let finding = classify_change(file, 2, "    return x + 1", &owners, &tests)
            .ok_or_else(|| format!("missing helper finding for {expr}"))?;
        assert_eq!(
            !finding.related_tests.is_empty(),
            expected,
            "{expr}: {finding:?}"
        );
        if !expected {
            assert_eq!(finding.class, ExposureClass::NoStaticPath, "{expr}");
        }
    }
    Ok(())
}
