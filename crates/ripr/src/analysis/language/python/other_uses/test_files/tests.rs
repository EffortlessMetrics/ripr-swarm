#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::{LEAD_CHECKS, mark_test_file_reach};
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const LIB: &str = "def price(n):\n    return n + 1\n\n\ndef other(n):\n    return n\n";
const IMPORT: &str = "import unittest\nfrom p.m import other, price\n\n\n";
const CHECK: &str = "def check(n, want):\n    assert price(n) == want\n\n\n";
const TEST: &str = "tests/test_m.py";

/// The file and the name through which a test may run `price`.
fn reach(files: &[(&str, &str)]) -> Result<Option<(String, String)>, String> {
    let mut sources: HashMap<PathBuf, String> = files
        .iter()
        .map(|(file, source)| (PathBuf::from(file), (*source).to_string()))
        .collect();
    let mut owners = extract_owners(Path::new("p/m.py"), LIB);
    let tests: Vec<_> = files
        .iter()
        .flat_map(|(file, source)| extract_tests(Path::new(file), source))
        .collect();
    if tests.is_empty() {
        return Err("the files must hold a test".to_string());
    }
    sources.insert(PathBuf::from("p/m.py"), LIB.to_string());
    let line = ChangedLine {
        line: 2,
        text: "    return n + 1".to_string(),
        new_side_line: 2,
    };
    let changed = ChangedFile {
        path: PathBuf::from("p/m.py"),
        added_lines: vec![line],
        removed_lines: Vec::new(),
    };
    mark_test_file_reach(&mut owners, &[&changed], &sources, &tests);
    let unchanged = owners.iter().find(|owner| owner.name == "other");
    if unchanged.is_some_and(|owner| owner.test_file_reach.is_some()) {
        return Err("only a changed function is asked about".to_string());
    }
    let owner = owners.into_iter().find(|owner| owner.name == "price");
    let owner = owner.ok_or("the owner file must define price")?;
    Ok(owner.test_file_reach.map(|found| {
        let file = found.file.to_string_lossy().replace('\\', "/");
        (file, found.through)
    }))
}

fn through(body: &str) -> Result<Option<String>, String> {
    let found = reach(&[(TEST, &format!("{IMPORT}{body}"))])?;
    Ok(found.map(|(_, through)| through))
}

#[test]
fn direct_callers_do_not_scan_each_other_for_helpers_or_hooks() -> Result<(), String> {
    use std::fmt::Write;

    let count = 128;
    let mut body = String::from("GOT = price(1)\n\n");
    for i in 0..count {
        writeln!(
            body,
            "def test_{i:03}():\n    assert price({i}) == {i} + 1\n"
        )
        .map_err(|err| err.to_string())?;
    }
    // Only the final test reads another definition. It must still be found.
    body.push_str("def test_last():\n    assert GOT == 2\n");
    let tests = extract_tests(Path::new(TEST), &format!("{IMPORT}{body}"));
    assert_eq!(tests.len(), count + 1);
    let before = LEAD_CHECKS.get();
    assert_eq!(through(&body)?.as_deref(), Some("GOT"));
    let checks = LEAD_CHECKS.get() - before;
    println!("{count} direct callers, one indirect caller, {checks} candidate checks");
    assert!(
        (1..=3 * count).contains(&checks),
        "{checks} candidate checks"
    );
    Ok(())
}

#[test]
fn the_first_definition_by_key_wins_before_framework_hooks() -> Result<(), String> {
    let helpers = "def a():\n    return price(1)\n\ndef z():\n    return price(2)\n";
    let hook = "def setup_module():\n    price(3)\n";
    let test = "def test_sum():\n    assert z() + a() == 5\n";
    assert_eq!(
        through(&format!("{helpers}\n{hook}\n{test}"))?.as_deref(),
        Some("a")
    );

    // A direct caller is already in the walk when its other use is found.
    let both = "def test_both():\n    assert price(1) == a()\n";
    assert_eq!(
        through(&format!("{helpers}\n{both}"))?.as_deref(),
        Some("a")
    );

    let entered = "class Box:\n    def __init__(self):\n        self.got = price(1)\n";
    let test = "def test_box():\n    assert Box().got == 2\n";
    assert_eq!(
        through(&format!("{entered}\n{hook}\n{test}"))?.as_deref(),
        Some("__init__")
    );
    Ok(())
}

#[test]
fn hooks_keep_file_priority_and_only_apply_down_the_class_hierarchy() -> Result<(), String> {
    let base = "class TestBase(unittest.TestCase):\n    def test_a(self):\n        self.assertEqual(other(1), 1)\n";
    let derived = "class Derived(TestBase):\n    def setUp(self):\n        self.got = price(1)\n";
    assert_eq!(through(&format!("{base}\n{derived}"))?, None);

    let setup =
        "class Base(unittest.TestCase):\n    def setUp(self):\n        self.got = price(1)\n";
    let test =
        "class TestPrice(Base):\n    def test_a(self):\n        self.assertEqual(self.got, 2)\n";
    assert_eq!(
        through(&format!("{setup}\n{test}"))?.as_deref(),
        Some("setUp")
    );
    let file = "def setup_module():\n    price(2)\n";
    assert_eq!(
        through(&format!("{setup}\n{test}\n{file}"))?.as_deref(),
        Some("setup_module")
    );
    Ok(())
}

#[test]
fn a_test_that_runs_the_function_through_its_file_is_found() -> Result<(), String> {
    let case = "class TestPrice(unittest.TestCase):\n";
    let check_test = "def test_a():\n    check(1, 2)\n";
    for (label, body, expected) in [
        (
            "base class",
            "class Base(unittest.TestCase):\n    def check(self, n, want):\n        self.assertEqual(price(n), want)\n\n\nclass TestPrice(Base):\n    def test_a(self):\n        self.check(1, 2)\n"
                .to_string(),
            "check",
        ),
        (
            "set up",
            format!(
                "{case}    def setUp(self):\n        self.got = price(1)\n\n    def test_a(self):\n        self.assertEqual(self.got, 2)\n"
            ),
            "setUp",
        ),
        (
            "loop",
            format!(
                "{CHECK}def test_a():\n    for n in (1, 2):\n        check(n, n + 1)\n"
            ),
            "check",
        ),
        (
            "module value",
            "GOT = price(1)\n\n\ndef test_a():\n    assert GOT == 2\n".to_string(),
            "GOT",
        ),
        (
            "lambda",
            "run = lambda n: price(n)\n\n\ndef test_a():\n    assert run(1) == 2\n".to_string(),
            "run",
        ),
        (
            "two steps",
            format!("def made(n):\n    return [price(n)]\n\n\ndef check(n):\n    assert made(n)\n\n\n{}", check_test.replace("1, 2", "1")),
            "check",
        ),
        (
            "fixture",
            "import pytest\n\n\n@pytest.fixture\ndef got():\n    return price(1)\n\n\ndef test_a(got):\n    assert got == 2\n".to_string(),
            "got",
        ),
        (
            "fixture for all",
            "import pytest\n\nSEEN = []\n\n\n@pytest.fixture(autouse=True)\ndef fill():\n    SEEN.append(price(1))\n\n\ndef test_a():\n    assert SEEN\n".to_string(),
            "fill",
        ),
        (
            "indirect argument",
            "import pytest\n\n\n@pytest.fixture\ndef got(request):\n    return price(request.param)\n\n\n@pytest.mark.parametrize(\"got\", [1], indirect=True)\ndef test_a(got):\n    assert got == 2\n".to_string(),
            "got",
        ),
        (
            "helper object",
            "class Shop:\n    def run(self, n):\n        return price(n)\n\n\ndef test_a():\n    assert Shop().run(1) == 2\n".to_string(),
            "run",
        ),
    ] {
        assert_eq!(through(&body)?.as_deref(), Some(expected), "{label}");
    }
    Ok(())
}

#[test]
fn a_helper_of_another_test_module_is_followed() -> Result<(), String> {
    let helpers = format!("from p.m import price\n\n\n{CHECK}");
    for (label, import, call) in [
        ("name", "from tests.helpers import check", "check(1, 2)"),
        ("relative", "from .helpers import check", "check(1, 2)"),
        (
            "renamed",
            "from tests.helpers import check as same",
            "same(1, 2)",
        ),
        ("module", "from tests import helpers", "helpers.check(1, 2)"),
    ] {
        let test = format!("{import}\n\n\ndef test_a():\n    {call}\n");
        let found = reach(&[("tests/helpers.py", &helpers), (TEST, &test)])?;
        assert_eq!(
            found.map(|(file, _)| file).as_deref(),
            Some(TEST),
            "{label}"
        );
    }
    let unused = "from tests.helpers import check\n\n\ndef test_a():\n    assert 1 == 1\n";
    assert_eq!(
        reach(&[("tests/helpers.py", &helpers), (TEST, unused)])?,
        None
    );
    // The helper runs the function, but nothing on the way asserts.
    let quiet = "from p.m import price\n\n\ndef run(n):\n    return price(n)\n";
    let test = "from tests.helpers import run\n\n\ndef test_a():\n    run(1)\n";
    assert_eq!(reach(&[("tests/helpers.py", quiet), (TEST, test)])?, None);
    let test = "from tests.helpers import run\n\n\ndef test_a():\n    assert run(1) == 2\n";
    assert_eq!(
        reach(&[("tests/helpers.py", quiet), (TEST, test)])?.map(|(_, through)| through),
        Some("run".to_string())
    );
    let elsewhere = "from vendor.helpers import check\n\n\ndef test_a():\n    check(1, 2)\n";
    assert_eq!(
        reach(&[("tests/helpers.py", &helpers), (TEST, elsewhere)])?,
        None
    );
    Ok(())
}

#[test]
fn a_test_that_cannot_run_the_function_this_way_is_not_named() -> Result<(), String> {
    for (label, body) in [
        (
            "helper no test uses",
            format!("{CHECK}def test_a():\n    assert other(1) == 1\n"),
        ),
        (
            "nothing asserts",
            "def run(n):\n    price(n)\n\n\ndef test_a():\n    run(1)\n".to_string(),
        ),
        (
            "test never runs",
            format!(
                "import pytest\n\n\n{CHECK}@pytest.mark.skip\ndef test_a():\n    check(1, 2)\n"
            ),
        ),
        (
            "function is patched",
            format!(
                "from unittest.mock import patch\n\n\n{CHECK}@patch(\"p.m.price\")\ndef test_a(fake):\n    check(1, 2)\n"
            ),
        ),
        (
            "parameter of the same name",
            "def check(price, want):\n    assert price(1) == want\n\n\ndef test_a():\n    check(other, 1)\n"
                .to_string(),
        ),
        (
            "fixture that is not automatic",
            "import pytest\n\n\n@pytest.fixture(autouse=False)\ndef got():\n    return price(1)\n\n\ndef test_a():\n    assert other(1) == 1\n"
                .to_string(),
        ),
        (
            "argument of the test's own table",
            "import pytest\n\n\n@pytest.fixture\ndef got():\n    return price(1)\n\n\n@pytest.mark.parametrize(\"got, want\", [(1, 1)])\ndef test_a(got, want):\n    assert got == want\n"
                .to_string(),
        ),
        (
            "argument of the class's table",
            "import pytest\n\n\ndef got():\n    return price(1)\n\n\n@pytest.mark.parametrize([\"got\"], [(1,)])\nclass TestA:\n    def test_a(self, got):\n        assert got == 1\n"
                .to_string(),
        ),
        (
            "set up of another class",
            "class TestA(unittest.TestCase):\n    def setUp(self):\n        self.got = price(1)\n\n\nclass TestB(unittest.TestCase):\n    def test_b(self):\n        self.assertEqual(other(1), 1)\n"
                .to_string(),
        ),
    ] {
        assert_eq!(through(&body)?, None, "{label}");
    }
    // A function of that name from another module.
    let test = "from shop.core import price\n\n\ndef check(n):\n    assert price(n)\n\n\ndef test_a():\n    check(1)\n";
    let shop = ("shop/core.py", "def price(n):\n    return n\n");
    assert_eq!(reach(&[shop, (TEST, test)])?, None);
    Ok(())
}
