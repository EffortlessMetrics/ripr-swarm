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

/// Everyday edits the tested input does not show (#23379). The second call of
/// each row does.
#[test]
fn a_form_the_run_did_not_read_before_earns_no_credit() -> Result<(), String> {
    let plain = "def f(a):\n    return EDIT\n";
    let two = "def f(a, b):\n    return EDIT\n";
    for (source, old, new, blind, telling) in [
        (
            plain,
            "a[::1]",
            "a[::2]",
            "f([5]) == [5]",
            "f([5, 6]) == [5, 6]",
        ),
        (
            plain,
            "a[1::1]",
            "a[1::3]",
            "f('ab') == 'b'",
            "f('abc') == 'bc'",
        ),
        (
            plain,
            "a.split('\\n')",
            "a.splitlines()",
            "f('a\\nb') == ['a', 'b']",
            "f('a\\n') == ['a', '']",
        ),
        (plain, "a['k']", "a.get('k')", "f({'k': 1}) == 1", ""),
        (
            plain,
            "int(a, 10)",
            "int(a, 16)",
            "f('7') == 7",
            "f('10') == 10",
        ),
        (
            plain,
            "int(a, 8)",
            "int(a, 10)",
            "f('7') == 7",
            "f('10') == 8",
        ),
        (
            two,
            "list(zip(a, b))",
            "list(zip(a, b[:2]))",
            "f([1], [2]) == [(1, 2)]",
            "f([1, 1, 1], [2, 2, 2]) == [(1, 2), (1, 2), (1, 2)]",
        ),
        (
            plain,
            "f'{a:>3}'",
            "f'{a:<3}'",
            "f('abc') == 'abc'",
            "f('a') == '  a'",
        ),
        (
            plain,
            "f'{a:>3}'",
            "f'{a:>4}'",
            "f('abcd') == 'abcd'",
            "f('a') == '  a'",
        ),
        (
            plain,
            "f'{a:3}'",
            "f'{a:^3}'",
            "f('abc') == 'abc'",
            "f('a') == 'a  '",
        ),
        (
            plain,
            "f'{a:*<4}'",
            "f'{a:*^4}'",
            "f(1234) == '1234'",
            "f(12) == '12**'",
        ),
        (
            plain,
            "f'{a:>3d}'",
            "f'{a:<3d}'",
            "f(123) == '123'",
            "f(1) == '  1'",
        ),
    ] {
        let tests = |check: &str| {
            format!("import pytest\nfrom m import f\n\n\ndef test_f():\n    assert {check}\n")
        };
        let class = finding(source, old, new, &tests(blind))?.class;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{new}: {blind}");
        if !telling.is_empty() {
            let class = finding(source, old, new, &tests(telling))?.class;
            assert_eq!(class, ExposureClass::Exposed, "{new}: {telling}");
        }
    }
    Ok(())
}

/// No input tells these apart, or it is one this reader does not follow.
#[test]
fn an_unread_form_keeps_the_credit() -> Result<(), String> {
    for (old, new, check) in [
        ("f'{a:<3}'", "f'{a:3}'", "f('ab') == 'ab '"),
        ("f'{a:>3d}'", "f'{a:3d}'", "f(1) == '  1'"),
        ("f'{a:.2}'", "f'{a:.3}'", "f('ab') == 'ab'"),
        ("f'{a:=3}'", "f'{a:=4}'", "f(1234) == '1234'"),
        ("a[::1]", "a[:]", "f([1, 2]) == [1, 2]"),
        ("a[::-1]", "a[::-2]", "f([1]) == [1]"),
        ("int(a, 10)", "int(a, 0)", "f('7') == 7"),
    ] {
        let tests =
            format!("import pytest\nfrom m import f\n\n\ndef test_f():\n    assert {check}\n");
        let class = finding("def f(a):\n    return EDIT\n", old, new, &tests)?.class;
        assert_eq!(class, ExposureClass::Exposed, "{old} -> {new}");
    }
    Ok(())
}
