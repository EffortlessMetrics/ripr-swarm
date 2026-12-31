#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::tests::classify_owner;
use crate::domain::{ExposureClass, StaticLimitKind};

const SOURCE: &str = "class C:\n    def __init__(self, g):\n        self.g = g\n\n    def go(self, n):\n        return self._in(n)\n\n    def other(self, n):\n        return n\n\n    def _in(self, n):\n        return self.g + n  # changed\n";
const IMPORTS: &str = "import pytest\nfrom pkg.m import C\n\n\n";

/// Whether the change in `_in` names the test file and the method it uses.
fn names_the_entry(what: &str, tests: &str) -> Result<bool, String> {
    let finding = classify_owner(
        SOURCE,
        tests,
        "pkg/m.py",
        "tests/test_m.py",
        "        return self.g + n  # changed",
    )?;
    assert!(finding.related_tests.is_empty(), "{what}");
    let named = finding
        .missing
        .iter()
        .any(|line| line.contains("`tests/test_m.py` uses `C.go`, whose code leads to it"));
    let class = if named {
        ExposureClass::StaticUnknown
    } else {
        ExposureClass::NoStaticPath
    };
    assert_eq!(finding.class, class, "{what}");
    assert_eq!(
        finding.static_limit_kind == Some(StaticLimitKind::PythonTransitiveReachUnresolved),
        named,
        "{what}: {:?}",
        finding.evidence
    );
    assert_eq!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("found no Python test that references")),
        !named,
        "{what}: {:?}",
        finding.missing
    );
    Ok(named)
}

#[test]
fn a_test_of_the_public_method_names_the_private_one_behind_it() -> Result<(), String> {
    for (what, body) in [
        (
            "fixture of the test class",
            "class TestC:\n    @pytest.fixture\n    def c(self):\n        return C(1)\n\n    def test_a(self, c):\n        assert c.go(2) == 3\n",
        ),
        (
            "fixture beside the test",
            "@pytest.fixture\ndef c():\n    return C(1)\n\n\ndef test_a(c):\n    assert c.go(2) == 3\n",
        ),
        (
            "helper method",
            "class TestC:\n    def make(self):\n        return C(1)\n\n    def test_a(self):\n        assert self.make().go(2) == 3\n",
        ),
        (
            "class attribute",
            "class TestC:\n    c = C(1)\n\n    def test_a(self):\n        assert self.c.go(2) == 3\n",
        ),
    ] {
        assert!(
            names_the_entry(what, &format!("{IMPORTS}{body}"))?,
            "{what}"
        );
    }
    Ok(())
}

#[test]
fn a_test_that_does_not_run_such_a_method_changes_nothing() -> Result<(), String> {
    let fixture = "@pytest.fixture\ndef c():\n    return C(1)\n\n\n";
    for (what, text) in [
        (
            "another method",
            format!("{IMPORTS}{fixture}def test_a(c):\n    assert c.other(2) == 2\n"),
        ),
        (
            "a class of that name from elsewhere",
            format!("{IMPORTS}{fixture}def test_a(c):\n    assert c.go(2) == 3\n")
                .replace("pkg.m", "pkg.other"),
        ),
        (
            "a skipped test",
            format!(
                "{IMPORTS}{fixture}@pytest.mark.skip\ndef test_a(c):\n    assert c.go(2) == 3\n"
            ),
        ),
    ] {
        assert!(!names_the_entry(what, &text)?, "{what}");
    }
    Ok(())
}
