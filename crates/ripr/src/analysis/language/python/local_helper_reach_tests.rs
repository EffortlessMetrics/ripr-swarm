#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #19567: the helper half of `implicit_reach` (a function with an
//! assertion-like name, an ordinary test-class method) reaches only a test
//! that can name something its file defines.

use super::owners_tests::extract_tests;
use std::path::Path;

/// `implicit_reach` of every test in `source`, by test name.
fn reach(source: &str) -> Vec<(String, bool)> {
    extract_tests(Path::new("tests/test_shop.py"), source)
        .into_iter()
        .map(|test| (test.name, test.constant_rebinding.implicit_reach))
        .collect()
}

fn reach_of(source: &str, name: &str) -> Result<bool, String> {
    reach(source)
        .into_iter()
        .find(|(test, _)| test == name)
        .map(|(_, reach)| reach)
        .ok_or_else(|| format!("fixture must parse `{name}`:\n{source}"))
}

const IMPORT: &str = "from src.shop import total\n\n\n";
const CHECK: &str = "def check_total(value):\n    assert total(value) == value\n\n\n";
const PLAIN: &str = "def test_plain():\n    assert total(2) == 2\n";

#[test]
fn a_helper_reaches_only_the_tests_that_can_name_it() -> Result<(), String> {
    // No helper at all: the baseline.
    assert!(!reach_of(&format!("{IMPORT}{PLAIN}"), "test_plain")?);
    // A helper no test names.
    assert!(!reach_of(&format!("{IMPORT}{CHECK}{PLAIN}"), "test_plain")?);
    // One test calls it; the other still does not.
    let mixed = format!("{IMPORT}{CHECK}{PLAIN}\n\ndef test_uses():\n    check_total(3)\n");
    assert!(reach_of(&mixed, "test_uses")?);
    assert!(!reach_of(&mixed, "test_plain")?);
    // The same for a method of the test class.
    let class = "class TestShop:\n    def build(self):\n        return total(4)\n\n    def test_plain(self):\n        assert total(2) == 2\n\n    def test_uses(self):\n        assert self.build() == 4\n";
    let class = format!("{IMPORT}{class}");
    assert!(reach_of(&class, "test_uses")?);
    assert!(!reach_of(&class, "test_plain")?);
    Ok(())
}

#[test]
fn any_route_to_a_local_definition_keeps_the_helper_reach() -> Result<(), String> {
    for (label, rest) in [
        (
            "alias of the helper",
            "run = check_total\n\n\ndef test_a():\n    run(3)\n",
        ),
        (
            "another local function that calls it",
            "def drive():\n    check_total(3)\n\n\ndef test_a():\n    drive()\n",
        ),
        (
            "another test that calls it",
            "def test_b():\n    check_total(3)\n\n\ndef test_a():\n    test_b()\n",
        ),
        (
            "a table that holds it",
            "TABLE = {\"t\": check_total}\n\n\ndef test_a():\n    TABLE[\"t\"](3)\n",
        ),
        (
            "its name in a string",
            "def test_a():\n    globals()[\"check_total\"](3)\n",
        ),
        (
            "a dynamic lookup with a built name",
            "def test_a():\n    getattr(shop, \"check_\" + \"total\")(3)\n",
        ),
        (
            "a module namespace read",
            "def test_a():\n    vars()[\"check_\" + \"total\"](3)\n",
        ),
        (
            "an attribute getter",
            "import operator\n\n\ndef test_a():\n    operator.attrgetter(\"check_\" + \"total\")(shop)(3)\n",
        ),
        (
            "a member listing",
            "def test_a():\n    [fn(3) for name, fn in inspect.getmembers(shop) if name[0] == \"c\"]\n",
        ),
        (
            "an identifier Python folds to the helper's name",
            "def test_a():\n    \u{ff43}heck_total(3)\n",
        ),
        (
            "a requested fixture",
            "def test_a(tmp_path):\n    assert total(2) == 2\n",
        ),
        (
            "a parametrized row value",
            "import pytest\n\n\n@pytest.mark.parametrize(\"fn\", [check_total])\ndef test_a(fn):\n    fn(3)\n",
        ),
        (
            "a decorator",
            "def twice(fn):\n    return fn\n\n\n@twice\ndef test_a():\n    assert total(2) == 2\n",
        ),
        (
            "a default argument",
            "def test_a(fn=check_total):\n    fn(3)\n",
        ),
        (
            "a module match statement",
            "match 1:\n    case probe:\n        pass\n\n\ndef test_a():\n    probe\n",
        ),
        (
            "a loop target bound to it",
            "for chosen in [check_total]:\n    pass\n\n\ndef test_a():\n    chosen(3)\n",
        ),
    ] {
        let source = format!("{IMPORT}{CHECK}{rest}");
        assert!(reach_of(&source, "test_a")?, "{label}");
    }
    // A method reached through the class or an inherited spelling.
    for (label, body) in [
        ("through self", "        self.build()\n"),
        ("through the class", "        TestShop.build(self)\n"),
        ("through type(self)", "        type(self).build(self)\n"),
        ("by string", "        getattr(self, \"bu\" + \"ild\")()\n"),
        ("as a bare attribute read", "        probe = self.build\n"),
    ] {
        let source = format!(
            "{IMPORT}class TestShop:\n    def build(self):\n        return total(4)\n\n    def test_a(self):\n{body}"
        );
        assert!(reach_of(&source, "test_a")?, "{label}");
    }
    // A class-private property read by the spelling Python mangles it to
    // runs its getter with no call in the test.
    let private = "class TestShop:\n    @property\n    def __probe(self):\n        return total(4)\n\n    def test_a(self):\n        self._TestShop__probe\n\n    def test_b(self):\n        self._TestShop__other\n";
    let private = format!("{IMPORT}{private}");
    assert!(reach_of(&private, "test_a")?);
    assert!(!reach_of(&private, "test_b")?);
    // The class name may end in an underscore, so the private name starts
    // inside a longer run of underscores.
    let private = private.replace("TestShop", "TestShop_");
    assert!(reach_of(&private, "test_a")?);
    assert!(!reach_of(&private, "test_b")?);
    Ok(())
}

#[test]
fn a_helper_the_file_wires_up_reaches_a_test_that_names_nothing_local() -> Result<(), String> {
    // The test spells no local name; only the module-level mention of the
    // helper keeps the reach.
    let wired = format!("{IMPORT}{CHECK}REGISTRY = [check_total]\n\n\n{PLAIN}");
    assert!(reach_of(&wired, "test_plain")?);
    let unwired = format!("{IMPORT}{CHECK}REGISTRY = [total]\n\n\n{PLAIN}");
    assert!(!reach_of(&unwired, "test_plain")?);
    Ok(())
}

#[test]
fn same_named_tests_are_judged_one_by_one() {
    let source = format!(
        "{IMPORT}{CHECK}class TestA:\n    def test_same(self):\n        check_total(3)\n\n\nclass TestB:\n    def test_same(self):\n        assert total(2) == 2\n"
    );
    let same: Vec<bool> = reach(&source)
        .into_iter()
        .filter(|(name, _)| name == "test_same")
        .map(|(_, reach)| reach)
        .collect();
    assert_eq!(same, [true, false], "{source}");
}

#[test]
fn every_dynamic_lookup_word_keeps_the_helper_reach() -> Result<(), String> {
    for word in super::admission::DYNAMIC_LOOKUPS {
        let source = format!("{IMPORT}{CHECK}def test_a():\n    probe = shop.{word}\n");
        assert!(reach_of(&source, "test_a")?, "{word}");
    }
    // A longer word that only contains one is not a lookup.
    let source = format!("{IMPORT}{CHECK}def test_a():\n    probe = shop.directory\n");
    assert!(!reach_of(&source, "test_a")?);
    Ok(())
}

#[test]
fn setup_the_runner_calls_reaches_every_test() -> Result<(), String> {
    // Setup is not gated on what the test names.
    for (label, rest) in [
        ("setup hook", "def setup_function():\n    total(9)\n\n\n"),
        (
            "autouse fixture",
            "import pytest\n\n\n@pytest.fixture(autouse=True)\ndef check_boot():\n    total(9)\n\n\n",
        ),
        ("module-level call", "check_total(9)\n\n\n"),
        (
            "pytest hook",
            "def pytest_runtest_setup(item):\n    check_total(9)\n\n\n",
        ),
    ] {
        let source = format!("{IMPORT}{CHECK}{rest}{PLAIN}");
        assert!(reach_of(&source, "test_plain")?, "{label}");
    }
    Ok(())
}
