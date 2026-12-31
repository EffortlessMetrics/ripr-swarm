#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Inputs put together from the literals of a function and its helpers
//! (#23330).

use super::super::equal_answers::tests::finding;
use crate::domain::ExposureClass;

const HOST: &str = "def is_ip(s):\n    return s.count(\":\") > 1\n\n\ndef find(names, host):\n    if host not in names:\n        raise LookupError(f\"{host!r} not found in {names}\")\n\n\ndef f(names, host):\n    plain = host.EDIT\n    if is_ip(plain):\n        host = plain\n    find(names, host)\n";

fn class_of(source: &str, new: &str, body: &str) -> Result<ExposureClass, String> {
    let tests = format!("import pytest\nfrom m import f\n\n\ndef test_f():\n    {body}\n");
    Ok(finding(source, "strip(\"[]\")", new, &tests)?.class)
}

#[test]
fn a_raised_error_both_versions_share_earns_no_credit() -> Result<(), String> {
    let error = |check: &str, host: &str| {
        format!("with pytest.raises(LookupError{check}):\n        f([\"foo\"], \"{host}\")")
    };
    for (new, body, class) in [
        (
            "strip(\"[]x\")",
            error(", match=\"not found in\"", "bar"),
            ExposureClass::WeaklyExposed,
        ),
        (
            "strip(\"[]x\")",
            error(", match=\"'1:2:A'\"", "[1:2:A]"),
            ExposureClass::WeaklyExposed,
        ),
        (
            "strip(\"[]\").lower()",
            error(", match=\"not found in\"", "bar"),
            ExposureClass::WeaklyExposed,
        ),
        // The old line leaves the `x`, or the capital.
        (
            "strip(\"[]x\")",
            error(", match=\"'1:2:x'\"", "[1:2:x]"),
            ExposureClass::Exposed,
        ),
        (
            "strip(\"[]\").lower()",
            error(", match=\"'1:2:a'\"", "[1:2:A]"),
            ExposureClass::Exposed,
        ),
        // The same set of characters: no host tells the two apart.
        (
            "strip(\"][\")",
            error(", match=\"not found in\"", "bar"),
            ExposureClass::Exposed,
        ),
    ] {
        assert_eq!(class_of(HOST, new, &body)?, class, "{new}\n{body}");
    }
    Ok(())
}

#[test]
fn a_mark_the_function_itself_looks_for_is_tried() -> Result<(), String> {
    let source = "def f(host):\n    plain = host.EDIT\n    if plain.count(\":\") == 1:\n        return plain\n    return \"none\"\n";
    let class = class_of(source, "strip(\"[]x\")", "assert f(\"bar\") == \"none\"")?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    let class = class_of(source, "strip(\"[]x\")", "assert f(\"ab:x\") == \"ab:\"")?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

/// Only a list that holds the stripped host shows this edit.
#[test]
fn another_argument_may_hold_what_the_text_becomes() -> Result<(), String> {
    let source = "def f(names, host):\n    plain = host.EDIT\n    if plain.count(\":\") > 1:\n        host = plain\n    if host not in names:\n        raise LookupError(\"not found\")\n";
    let body =
        "with pytest.raises(LookupError, match=\"not found\"):\n        f([\"foo\"], \"bar\")";
    for new in ["strip(\"[]x\")", "strip(\"[]\").lower()"] {
        let class = class_of(source, new, body)?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{new}");
    }
    Ok(())
}

/// A helper called for the error it may raise.
#[test]
fn a_call_as_a_statement_runs_the_helper() -> Result<(), String> {
    let source = "def check(host):\n    if \":\" in host:\n        raise ValueError(\"no port\")\n\n\ndef f(host):\n    plain = host.EDIT\n    check(plain)\n    return len(plain)\n";
    let class = class_of(source, "strip(\"[]x\")", "assert f(\"bar\") == 3")?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    let limit = "def check(n):\n    if n > 100:\n        raise ValueError(\"big\")\n\n\ndef f(host):\n    m = host * EDIT\n    check(m)\n    return host\n";
    let tests = "from m import f\n\n\ndef test_f():\n    assert f(1) == 1\n";
    let class = finding(limit, "2", "3", tests)?.class;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    let class = class_of(source, "strip(\"[]x\")", "assert f(\"box\") == 3")?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}
