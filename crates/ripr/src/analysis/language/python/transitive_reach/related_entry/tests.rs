#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::tests::classify_owner;
use super::classes_with_a_step;
use crate::domain::{ExposureClass, StaticLimitKind};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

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
        (
            "a subclass in the test with its own private method",
            format!(
                "{IMPORTS}def test_a():\n    class Sub(C):\n        def _in(self, n):\n            return 3\n\n    assert Sub(1).go(2) == 3\n"
            ),
        ),
        (
            "a subclass in the fixture",
            format!(
                "{IMPORTS}@pytest.fixture\ndef c():\n    class Sub(C):\n        def _in(self, n):\n            return 3\n\n    return Sub(1)\n\n\ndef test_a(c):\n    assert c.go(2) == 3\n"
            ),
        ),
        (
            "a private method that the test replaces",
            format!(
                "{IMPORTS}{fixture}def test_a(c, monkeypatch):\n    monkeypatch.setattr(C, \"_in\", lambda self, n: 3)\n    assert c.go(2) == 3\n"
            ),
        ),
    ] {
        assert!(!names_the_entry(what, &text)?, "{what}");
    }
    Ok(())
}

#[test]
fn classes_with_their_own_step_and_the_classes_below_them_are_listed() {
    let file = |name: &str, text: &str| (PathBuf::from(name), text.to_string());
    let sources = HashMap::from([
        file("pkg/m.py", SOURCE),
        file(
            "pkg/n.py",
            "class Mid(C):\n    x = 1\n\n    def _in(self, n):\n        return 3\n\n\nclass Same(C):\n    y = 1\n\n\ndef _in(n):\n    return n\n",
        ),
        file(
            "tests/test_m.py",
            "class Sub(Mid):\n    y = 1\n\n\ndef test_a():\n    class Own(C):\n        async def go(self, n):\n            return n\n\n    assert Own(1)\n",
        ),
    ]);
    let found = classes_with_a_step(&sources, &["go", "_in"], (Path::new("pkg/m.py"), "C"));
    assert_eq!(found, BTreeSet::from(["Mid", "Own", "Sub"]));
}
