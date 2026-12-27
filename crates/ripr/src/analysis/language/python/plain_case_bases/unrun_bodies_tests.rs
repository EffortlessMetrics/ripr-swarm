#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Coroutine and generator tests a plain `TestCase` never runs (#21844),
//! read end to end through `analyze_diff`.

use super::super::super::reexport_tests::analyze_one_line;
use crate::domain::{ExposureClass, Finding};

const FETCH: &str = "async def fetch(n):\n    if n > 5:\n        return 5\n    return n\n";
/// Line 3 of [`FETCH`], the changed `return 5`.
const CHANGED_LINE: usize = 3;

/// A test file with one async test in a class that derives from `base`.
fn case(import: &str, base: &str, rest: &str) -> String {
    format!(
        "import asyncio\n{import}\nfrom pkg.fetching import fetch\n\n\nclass FetchTest({base}):\n    async def test_fetch(self):\n        self.assertEqual(5, await fetch(6))\n{rest}"
    )
}

fn analyze(label: &str, owner: &str, test: &str) -> Result<Finding, String> {
    analyze_one_line(
        label,
        &[
            ("pkg/__init__.py", ""),
            ("pkg/fetching.py", owner),
            ("tests/test_fetching.py", test),
        ],
        "pkg/fetching.py",
        CHANGED_LINE,
    )
}

fn never_runs(finding: &Finding) -> bool {
    finding
        .evidence
        .iter()
        .any(|line| line.starts_with("related_test_never_runs: "))
}

#[test]
fn an_async_test_in_a_plain_test_case_gives_no_credit() -> Result<(), String> {
    for (label, import, base) in [
        ("unrun-dotted", "import unittest", "unittest.TestCase"),
        ("unrun-from", "from unittest import TestCase", "TestCase"),
        ("unrun-alias", "import unittest as ut", "ut.TestCase"),
    ] {
        let finding = analyze(label, FETCH, &case(import, base, ""))?;
        if finding.class != ExposureClass::WeaklyExposed || !never_runs(&finding) {
            return Err(format!(
                "{label}: expected a test that never runs, got {:?}: {:?}",
                finding.class, finding.evidence
            ));
        }
        if !finding
            .missing
            .iter()
            .any(|line| line.contains("unittest.IsolatedAsyncioTestCase"))
        {
            return Err(format!("{label}: no way out named: {:?}", finding.missing));
        }
    }
    Ok(())
}

#[test]
fn a_test_method_that_yields_gives_no_credit() -> Result<(), String> {
    let owner = FETCH.replace("async def", "def");
    let test = "import unittest\nfrom pkg.fetching import fetch\n\n\nclass FetchTest(unittest.TestCase):\n    def test_fetch(self):\n        yield\n        self.assertEqual(5, fetch(6))\n";
    let finding = analyze("unrun-yield", &owner, test)?;
    if finding.class != ExposureClass::WeaklyExposed || !never_runs(&finding) {
        return Err(format!("got {:?}: {:?}", finding.class, finding.evidence));
    }
    // A generator nested in the test does not make the test one.
    let nested = test.replace(
        "        yield\n",
        "        def rows():\n            yield 1\n",
    );
    let finding = analyze("unrun-nested-yield", &owner, &nested)?;
    if finding.class != ExposureClass::Exposed || never_runs(&finding) {
        return Err(format!("got {:?}: {:?}", finding.class, finding.evidence));
    }
    Ok(())
}

#[test]
fn an_async_test_that_yields_needs_both_changes() -> Result<(), String> {
    let test = case("import unittest", "unittest.TestCase", "        yield\n");
    let finding = analyze("unrun-async-yield", FETCH, &test)?;
    let advice = "remove the `yield` and derive the class from `unittest.IsolatedAsyncioTestCase`";
    if finding.class != ExposureClass::WeaklyExposed
        || !never_runs(&finding)
        || !finding.missing.iter().any(|line| line.contains(advice))
    {
        return Err(format!("got {:?}: {:?}", finding.class, finding.missing));
    }
    Ok(())
}

/// The body may run through a route that writes no `.test_fetch` (#21844).
#[test]
fn an_async_test_with_an_indirect_runner_keeps_its_credit() -> Result<(), String> {
    let rebound = "from unittest import TestCase\nif asyncio:\n    from unittest import IsolatedAsyncioTestCase as TestCase";
    let tried = "from unittest import TestCase\ntry:\n    from unittest import IsolatedAsyncioTestCase as TestCase\nexcept ImportError:\n    pass";
    let plain = ("import unittest", "unittest.TestCase");
    for (label, (import, base), rest) in [
        ("indirect-if", (rebound, "TestCase"), ""),
        ("indirect-try", (tried, "TestCase"), ""),
        ("indirect-member", plain, "\n    CASES = (test_fetch,)\n"),
        (
            "indirect-built-name",
            plain,
            "\n    def test_live(self):\n        for name in [\"fetch\"]:\n            asyncio.run(getattr(self, \"test_\" + name)())\n",
        ),
        (
            "indirect-own-name",
            plain,
            "\n    def setUp(self):\n        asyncio.run(getattr(self, self._testMethodName)())\n",
        ),
        (
            "indirect-handed-on",
            plain,
            "\n    def setUp(self):\n        run_tests_of(self)\n",
        ),
        (
            "indirect-nested-run",
            plain,
            "\n    if asyncio:\n\n        def run(self, result=None):\n            pass\n",
        ),
        (
            "indirect-replaced-run",
            plain,
            "\n\nunittest.TestCase.run = print\n",
        ),
    ] {
        let finding = analyze(label, FETCH, &case(import, base, rest))?;
        // Main reads the replaced `run` as a patched module already.
        if finding.class == ExposureClass::WeaklyExposed || never_runs(&finding) {
            return Err(format!(
                "{label}: the body may run, got {:?}: {:?}",
                finding.class, finding.evidence
            ));
        }
    }
    // A method that hands `self` to nobody else leaves the reading alone.
    let kept = "\n    def setUp(self):\n        unittest.TestCase.setUp(self)\n";
    let finding = analyze("indirect-none", FETCH, &case(plain.0, plain.1, kept))?;
    if never_runs(&finding) {
        Ok(())
    } else {
        Err(format!("got {:?}: {:?}", finding.class, finding.evidence))
    }
}

#[test]
fn an_async_test_something_awaits_keeps_its_credit() -> Result<(), String> {
    let caller = "\n    def test_live(self):\n        asyncio.run(self.test_fetch())\n";
    let subclass = "\n\nclass Live(FetchTest, unittest.IsolatedAsyncioTestCase):\n    pass\n";
    for (label, import, base, rest) in [
        (
            "awaited-isolated",
            "import unittest",
            "unittest.IsolatedAsyncioTestCase",
            "",
        ),
        (
            "awaited-alias",
            "from unittest import IsolatedAsyncioTestCase as TestCase",
            "TestCase",
            "",
        ),
        (
            "awaited-call",
            "import unittest",
            "unittest.TestCase",
            caller,
        ),
        (
            "awaited-subclass",
            "import unittest",
            "unittest.TestCase",
            subclass,
        ),
    ] {
        let finding = analyze(label, FETCH, &case(import, base, rest))?;
        if finding.class != ExposureClass::Exposed || never_runs(&finding) {
            return Err(format!(
                "{label}: the body runs, got {:?}: {:?}",
                finding.class, finding.evidence
            ));
        }
    }
    Ok(())
}
