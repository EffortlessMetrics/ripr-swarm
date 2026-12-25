#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A test whose class replaces the check or run method, or whose module no
//! runner collects (#20122), established end to end through `analyze_diff`.
//! Each row's verdict was measured with `python -m unittest discover` and
//! `python -m pytest` on the edited code: `Exposed` where a runner fails. The
//! one exception is the `tox.ini` row, whose command names the module itself.

use super::reexport_tests::analyze_one_line;
use super::*;

const SIZES_PY: &str =
    "def size(value):\n    if value == 1:\n        return \"1 Byte\"\n    return f\"{value}B\"\n";
const CASE: &str = "import unittest\n\nfrom pkg.sizes import size\n\n\nclass SizeTest(unittest.TestCase):\n    def test_one(self):\n        self.assertEqual(size(1), \"1 Byte\")\n";
const FUNCTION: &str =
    "from pkg.sizes import size\n\n\ndef test_one():\n    assert size(1) == \"1 Byte\"\n";
const PLAIN_CLASS: &str = "from pkg.sizes import size\n\n\nclass TestSize:\n    def test_one(self):\n        assert size(1) == \"1 Byte\"\n";
const NO_OP: &str = "    def assertEqual(self, first, second, msg=None):\n        pass\n";

/// Fails when the finding's class does not match `noticed`; the relation
/// itself must stay either way.
fn check_reading(label: &str, files: &[(&str, &str)], noticed: bool) -> Result<(), String> {
    let mut all = vec![("pkg/__init__.py", ""), ("pkg/sizes.py", SIZES_PY)];
    if !files.iter().any(|(path, _)| *path == "tests/__init__.py") {
        all.push(("tests/__init__.py", ""));
    }
    all.extend_from_slice(files);
    let finding = analyze_one_line(
        &format!("replaced-{}", label.replace(' ', "-")),
        &all,
        "pkg/sizes.py",
        3,
    )?;
    let expected = if noticed {
        ExposureClass::Exposed
    } else {
        ExposureClass::StaticUnknown
    };
    if finding.class != expected || finding.related_tests.is_empty() {
        return Err(format!(
            "{label}: expected {expected:?} with the test related, got {:?} with {} related: {:?}",
            finding.class,
            finding.related_tests.len(),
            finding.evidence
        ));
    }
    Ok(())
}

#[test]
fn a_test_in_a_module_no_runner_selects_earns_no_credit() -> Result<(), String> {
    let main_guard = format!("{CASE}\n\nif __name__ == \"__main__\":\n    unittest.main()\n");
    for (label, files) in [
        ("case", vec![("tests/size_cases.py", CASE)]),
        ("function", vec![("tests/size_cases.py", FUNCTION)]),
        ("plain class", vec![("tests/size_cases.py", PLAIN_CLASS)]),
        // unittest reads these modules, but this class is no `TestCase`.
        (
            "plain class in tests",
            vec![("tests/tests.py", PLAIN_CLASS)],
        ),
        (
            "plain class in init",
            vec![("tests/__init__.py", PLAIN_CLASS)],
        ),
        (
            "plain class in testsizes",
            vec![("tests/testsizes.py", PLAIN_CLASS)],
        ),
        // A star import of another module does not load this one.
        (
            "unrelated star import",
            vec![
                ("tests/size_cases.py", CASE),
                (
                    "tests/test_all.py",
                    "import tests.size_cases\nfrom os.path import *\n",
                ),
            ],
        ),
        // A script run is not a test run the project's runners make.
        (
            "main guard",
            vec![("tests/size_cases.py", main_guard.as_str())],
        ),
        // unittest reads these modules, but collects classes only.
        ("function in init", vec![("tests/__init__.py", FUNCTION)]),
        ("function in tests", vec![("tests/tests.py", FUNCTION)]),
        (
            "config without python_files",
            vec![
                ("tests/size_cases.py", CASE),
                ("pytest.ini", "[pytest]\naddopts = -q\n"),
            ],
        ),
        (
            "named in a comment",
            vec![
                ("tests/size_cases.py", CASE),
                ("tests/test_all.py", "# SizeTest is in size_cases\nX = 1\n"),
            ],
        ),
        (
            "imported for another name",
            vec![
                ("tests/size_cases.py", CASE),
                ("tests/test_all.py", "from .size_cases import size\n"),
            ],
        ),
    ] {
        check_reading(label, &files, false)?;
    }
    Ok(())
}

#[test]
fn a_module_a_runner_selects_or_another_file_loads_keeps_its_credit() -> Result<(), String> {
    for (label, files) in [
        ("case in init", vec![("tests/__init__.py", CASE)]),
        ("case in tests", vec![("tests/tests.py", CASE)]),
        ("suffix", vec![("tests/size_test.py", CASE)]),
        (
            "base in a parent directory",
            vec![
                ("tests/base.py", CASE),
                ("tests/unit/__init__.py", ""),
                (
                    "tests/unit/test_sizes.py",
                    "from tests.base import SizeTest\n\n\nclass UnitTest(SizeTest):\n    pass\n",
                ),
            ],
        ),
        (
            "import from a parent directory",
            vec![
                ("tests/cases/__init__.py", ""),
                ("tests/cases/size_cases.py", CASE),
                (
                    "tests/test_all.py",
                    "from tests.cases.size_cases import SizeTest\n",
                ),
            ],
        ),
        (
            "plain class a case inherits",
            vec![(
                "tests/tests.py",
                "import unittest\n\nfrom pkg.sizes import size\n\n\nclass TestSize:\n    def test_one(self):\n        assert size(1) == \"1 Byte\"\n\n\nclass SizeTest(TestSize, unittest.TestCase):\n    pass\n",
            )],
        ),
        (
            "case base from another module",
            vec![
                (
                    "tests/support.py",
                    "import unittest\n\n\nclass Case(unittest.TestCase):\n    pass\n",
                ),
                (
                    "tests/tests.py",
                    "from tests.support import Case\n\nfrom pkg.sizes import size\n\n\nclass TestSize(Case):\n    def test_one(self):\n        assert size(1) == \"1 Byte\"\n",
                ),
            ],
        ),
        (
            "star import",
            vec![
                ("tests/size_cases.py", CASE),
                ("tests/test_all.py", "from .size_cases import *\n"),
            ],
        ),
        (
            "named class import",
            vec![
                ("tests/size_cases.py", CASE),
                (
                    "tests/test_all.py",
                    "from tests.size_cases import SizeTest\n",
                ),
            ],
        ),
        (
            "named function import",
            vec![
                ("tests/size_cases.py", FUNCTION),
                (
                    "tests/test_all.py",
                    "from tests.size_cases import test_one\n",
                ),
            ],
        ),
        (
            "loader call",
            vec![
                ("tests/size_cases.py", CASE),
                (
                    "tests/test_all.py",
                    "def load_tests(loader, tests, pattern):\n    return loader.loadTestsFromName(\"tests.size_cases\")\n",
                ),
            ],
        ),
        (
            "python_files",
            vec![
                ("tests/size_cases.py", CASE),
                ("pytest.ini", "[pytest]\npython_files = *_cases.py\n"),
            ],
        ),
        (
            "tox command",
            vec![
                ("tests/size_cases.py", CASE),
                (
                    "tox.ini",
                    "[testenv]\ncommands = python -m unittest tests.size_cases\n",
                ),
            ],
        ),
    ] {
        check_reading(label, &files, true)?;
    }
    Ok(())
}

#[test]
fn a_replaced_check_or_run_method_earns_no_credit() -> Result<(), String> {
    for (label, member) in [
        ("no-op", NO_OP),
        ("lambda", "    assertEqual = lambda self, *args: None\n"),
        (
            "types",
            "    def assertEqual(self, first, second):\n        super().assertEqual(type(first), type(second))\n",
        ),
        (
            "swallowed",
            "    def assertEqual(self, first, second):\n        try:\n            super().assertEqual(first, second)\n        except AssertionError:\n            pass\n",
        ),
        (
            "rebound argument",
            "    def assertEqual(self, first, second):\n        first = second\n        super().assertEqual(first, second)\n",
        ),
        (
            "early return",
            "    def assertEqual(self, first, second):\n        if first:\n            return\n        super().assertEqual(first, second)\n",
        ),
        (
            "one argument twice",
            "    def assertEqual(self, first, second):\n        super().assertEqual(first, first)\n",
        ),
        (
            "walrus",
            "    def assertEqual(self, first, second):\n        print(first := second)\n        super().assertEqual(first, second)\n",
        ),
        (
            "generator",
            "    def assertEqual(self, first, second):\n        super().assertEqual(first, second)\n        yield\n",
        ),
        (
            "returns when unequal",
            "    def assertEqual(self, first, second):\n        if first != second:\n            return\n        super().assertEqual(first, second)\n",
        ),
        (
            "multi line",
            "    def assertMultiLineEqual(self, first, second, msg=None):\n        pass\n",
        ),
        ("fail", "    def fail(self, msg=None):\n        pass\n"),
        (
            "run",
            "    def run(self, result=None):\n        return result\n",
        ),
        (
            "fresh result",
            "    def run(self, result=None):\n        super().run(unittest.TestResult())\n",
        ),
        (
            "conditional run",
            "    def run(self, result=None):\n        if self.id():\n            return\n        super().run(result)\n",
        ),
        (
            "call",
            "    def __call__(self, *args, **kwargs):\n        return None\n",
        ),
        (
            "call test method",
            "    def _callTestMethod(self, method):\n        pass\n",
        ),
    ] {
        check_reading(
            label,
            &[("tests/test_sizes.py", &format!("{CASE}\n{member}"))],
            false,
        )?;
    }
    let inherits = |base: &str, bases: &str| {
        CASE.replace(
            "class SizeTest(unittest.TestCase)",
            &format!("class {base}:\n{NO_OP}\n\nclass SizeTest({bases})"),
        )
    };
    for (label, test) in [
        (
            "base before the case",
            inherits("Quiet", "Quiet, unittest.TestCase"),
        ),
        ("case base", inherits("Quiet(unittest.TestCase)", "Quiet")),
        (
            "assigned after the class",
            format!("{CASE}\n\nSizeTest.assertEqual = lambda *args: None\n"),
        ),
        (
            "plain class",
            format!(
                "{}\n{NO_OP}",
                PLAIN_CLASS.replace(
                    "assert size(1) == \"1 Byte\"",
                    "self.assertEqual(size(1), \"1 Byte\")"
                )
            ),
        ),
    ] {
        check_reading(label, &[("tests/test_sizes.py", &test)], false)?;
    }
    Ok(())
}

#[test]
fn a_replacement_that_hands_the_values_on_keeps_the_credit() -> Result<(), String> {
    for (label, member) in [
        (
            "super",
            "    def assertEqual(self, first, second, msg=None):\n        print(first)\n        super().assertEqual(first, second, msg or \"sizes\")\n",
        ),
        (
            "super star",
            "    def assertEqual(self, *args, **kwargs):\n        return super().assertEqual(*args, **kwargs)\n",
        ),
        (
            "named case",
            "    def assertEqual(self, first, second):\n        unittest.TestCase.assertEqual(self, first, second)\n",
        ),
        (
            "own assert",
            "    def assertEqual(self, first, second):\n        assert first == second\n",
        ),
        (
            "rebound message",
            "    def assertEqual(self, first, second, msg=None):\n        msg = msg or \"x\"\n        super().assertEqual(first, second, msg)\n",
        ),
        (
            "raises when unequal",
            "    def assertEqual(self, first, second, msg=None):\n        if first != second:\n            raise AssertionError(msg)\n",
        ),
        (
            "raises when not equal",
            "    def assertEqual(self, first, second, msg=None):\n        if not first == second:\n            raise AssertionError(msg)\n",
        ),
        (
            "fail that raises",
            "    def fail(self, msg=None):\n        raise self.failureException(msg)\n",
        ),
        (
            "unused member",
            "    def assertTrue(self, value):\n        pass\n",
        ),
        (
            "run super",
            "    def run(self, result=None):\n        print(\"x\")\n        return super().run(result)\n",
        ),
        (
            "run default result",
            "    def run(self, result=None):\n        if result is None:\n            result = self.defaultTestResult()\n        super().run(result)\n",
        ),
        (
            "run in with",
            "    def run(self, result=None):\n        with open(\"/dev/null\"):\n            super().run(result)\n",
        ),
        (
            "call test method super",
            "    def _callTestMethod(self, method):\n        super()._callTestMethod(method)\n",
        ),
    ] {
        check_reading(
            label,
            &[("tests/test_sizes.py", &format!("{CASE}\n{member}"))],
            true,
        )?;
    }
    // `TestCase` comes first, so the later base's `assertEqual` never runs.
    let after = CASE.replace(
        "class SizeTest(unittest.TestCase)",
        &format!("class Quiet:\n{NO_OP}\n\nclass SizeTest(unittest.TestCase, Quiet)"),
    );
    check_reading(
        "base after the case",
        &[("tests/test_sizes.py", &after)],
        true,
    )
}
