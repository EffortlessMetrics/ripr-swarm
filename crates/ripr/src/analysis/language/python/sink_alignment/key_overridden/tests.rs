use super::changed_key_overridden;
use crate::analysis::language::python::owners_tests::extract_tests;
use std::path::Path;

const OLD: &str = "    return {\"id\": n, \"size\": n * 2}";
const NEW: &str = "    return {\"id\": n, \"size\": n * 3}";

fn keys() -> (Option<&'static str>, &'static str) {
    (Some(OLD), NEW)
}

/// Whether the assertion on the last line of a test with `body` hides the
/// changed `"size"`.
fn hidden(body: &str) -> Result<bool, String> {
    let source = format!("from m import info\n\n\ndef test_info():\n    {body}\n");
    let tests = extract_tests(Path::new("test_m.py"), &source);
    let test = tests.first().ok_or("the test is read")?;
    let line = source.lines().count();
    let assertion = source.lines().last().ok_or("a last line")?.trim();
    Ok(changed_key_overridden(
        assertion,
        Some(line),
        Some(test),
        keys(),
        "info",
    ))
}

#[test]
fn a_test_that_writes_or_drops_the_changed_key_hides_it() -> Result<(), String> {
    for body in [
        "r = info(2)\n    r[\"size\"] = 6\n    assert r == {\"id\": 2, \"size\": 6}",
        "r = info(2)\n    r.update(size=6)\n    assert r == {\"id\": 2, \"size\": 6}",
        "r = info(2)\n    r.update({\"size\": 6})\n    assert r == {\"id\": 2, \"size\": 6}",
        "r = info(2)\n    r.pop(\"size\")\n    assert r == {\"id\": 2}",
        "r = info(2)\n    del r[\"size\"]\n    assert r == {\"id\": 2}",
        "assert {**info(2), \"size\": 6} == {\"id\": 2, \"size\": 6}",
        "assert (info(2) | {\"size\": 6}) == {\"id\": 2, \"size\": 6}",
        "assert dict(info(2), size=6) == {\"id\": 2, \"size\": 6}",
        "assert {k: v for k, v in info(2).items() if k != \"size\"} == {\"id\": 2}",
        "assert {k: v for k, v in info(2).items() if k not in (\"size\",)} == {\"id\": 2}",
        // Only the keys (#21906).
        "assert list(info(2)) == [\"id\", \"size\"]",
        "assert set(info(2)) == {\"id\", \"size\"}",
        "assert sorted(info(2).keys()) == [\"id\", \"size\"]",
        "assert info(2).keys() == {\"id\", \"size\"}",
        "r = info(2)\n    assert sorted(r) == [\"id\", \"size\"]",
    ] {
        assert!(hidden(body)?, "{body}");
    }
    Ok(())
}

#[test]
fn a_comparison_that_still_holds_the_owners_value_is_not_hidden() -> Result<(), String> {
    for body in [
        "r = info(2)\n    assert r == {\"id\": 2, \"size\": 6}",
        // Another key.
        "r = info(2)\n    r[\"id\"] = 9\n    assert r == {\"id\": 9, \"size\": 6}",
        "assert {**info(2), \"id\": 9} == {\"id\": 9, \"size\": 6}",
        // An augmented write still reads the owner's value.
        "r = info(2)\n    r[\"size\"] += 1\n    assert r == {\"id\": 2, \"size\": 7}",
        // The write comes after the comparison.
        "r = info(2)\n    assert r == {\"id\": 2, \"size\": 6}\n    r[\"size\"] = 6\n    assert r",
        // Values, or a local that is not the owner's whole result.
        "assert list(info(2).values()) == [2, 6]",
        "r = info(2)[\"size\"]\n    assert sorted(r) == [6]",
        "r = info(2)\n    r = other()\n    assert sorted(r) == [\"id\", \"size\"]",
        // The expected side builds its own dict.
        "assert info(2) == {**BASE, \"size\": 6}",
        "r = info(2)\n    assert r == {**BASE, \"size\": 6}",
        "assert info(2) == dict(BASE, size=6)",
        // The new value reads the old one.
        "r = info(2)\n    r[\"size\"] = r[\"size\"] + 1\n    assert r == {\"id\": 2, \"size\": 7}",
        "r = info(2)\n    r.update(size=r[\"size\"] + 1)\n    assert r == {\"id\": 2, \"size\": 7}",
        // The key goes before the unpacking, which wins.
        "assert {\"size\": 6, **info(2)} == {\"id\": 2, \"size\": 6}",
    ] {
        let source = format!("from m import info\n\n\ndef test_info():\n    {body}\n");
        let tests = extract_tests(Path::new("test_m.py"), &source);
        let test = tests.first().ok_or("the test is read")?;
        // The first assertion in the body.
        let (index, line) = source
            .lines()
            .enumerate()
            .find(|(_, line)| line.trim_start().starts_with("assert"))
            .ok_or("an assertion")?;
        assert!(
            !changed_key_overridden(line.trim(), Some(index + 1), Some(test), keys(), "info"),
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn an_assertion_text_alone_is_read_for_inline_forms() {
    assert!(changed_key_overridden(
        "assert dict(info(2), size=6) == {\"id\": 2, \"size\": 6}",
        None,
        None,
        keys(),
        "info"
    ));
    assert!(!changed_key_overridden(
        "assert info(2) == {\"id\": 2, \"size\": 6}",
        None,
        None,
        keys(),
        "info"
    ));
}

#[test]
fn a_renamed_or_added_key_is_what_changed() -> Result<(), String> {
    let source = "from m import info\n\n\ndef test_info():\n    assert list(info(2)) == [\"id\", \"size\"]\n";
    let tests = extract_tests(Path::new("test_m.py"), source);
    let test = tests.first().ok_or("the test is read")?;
    for new in [
        "    return {\"id\": n, \"sizes\": n * 2}",
        "    return {\"id\": n, \"size\": n * 2, \"kind\": 1}",
    ] {
        assert!(
            !changed_key_overridden(
                "assert list(info(2)) == [\"id\", \"size\"]",
                Some(5),
                Some(test),
                (Some(OLD), new),
                "info"
            ),
            "{new}"
        );
    }
    Ok(())
}
