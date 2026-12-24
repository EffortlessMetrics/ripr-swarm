#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for the unreached `match` arm and `.get` default rules (#9429).
//!
//! Each rule has a test that must stop crediting `exposed` and a control that
//! must keep crediting the same shape when an observed input reaches the edit.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_FILE: &str = "src/shop.py";
const TEST_FILE: &str = "tests/test_shop.py";

/// Classify line `line` of `owner` against `test_body`, with the owner's
/// new-side source threaded in as the production diff path does.
fn classify_at(
    owner: &str,
    line: usize,
    old_line: &str,
    imports: &str,
    test_body: &str,
) -> Result<ExposureClass, String> {
    let new_line = owner
        .lines()
        .nth(line - 1)
        .ok_or_else(|| format!("owner has no line {line}"))?;
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let tests = extract_tests(Path::new(TEST_FILE), &format!("{imports}\n\n\n{test_body}"));
    classify_change_with_context(
        Path::new(OWNER_FILE),
        line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

/// Classify the last line of `owner`.
fn classify(
    owner: &str,
    old_line: &str,
    imports: &str,
    test_body: &str,
) -> Result<ExposureClass, String> {
    classify_at(owner, owner.lines().count(), old_line, imports, test_body)
}

const KIND_IMPORT: &str = "from src.shop import kind";
const KIND_OLD: &str = "            return \"other\"";
const KIND: &str = "def kind(value):\n    match value:\n        case 0:\n            return \"zero\"\n        case int():\n            return \"int\"\n        case _:\n            return \"misc\"\n";

#[test]
fn a_wildcard_arm_no_observed_input_reaches_does_not_credit() -> Result<(), String> {
    // `kind(0)` takes the literal arm and `kind(5)` the `int()` arm.
    let unreached =
        "def test_kind():\n    assert kind(0) == \"zero\"\n    assert kind(5) == \"int\"\n";
    assert_eq!(
        classify(KIND, KIND_OLD, KIND_IMPORT, unreached)?,
        ExposureClass::WeaklyExposed
    );
    // A string input falls through to the wildcard, so the arm is observed.
    let reached =
        "def test_kind():\n    assert kind(0) == \"zero\"\n    assert kind(\"x\") == \"misc\"\n";
    assert_eq!(
        classify(KIND, KIND_OLD, KIND_IMPORT, reached)?,
        ExposureClass::Exposed
    );
    // One reaching input among unreaching ones keeps the credit.
    let mixed =
        "def test_kind():\n    assert kind(5) == \"int\"\n    assert kind(\"x\") == \"misc\"\n";
    assert_eq!(
        classify(KIND, KIND_OLD, KIND_IMPORT, mixed)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_literal_arm_is_unreached_by_a_different_literal_only() -> Result<(), String> {
    let old = "            return \"nil\"";
    let source = "def kind(value):\n    match value:\n        case 0:\n            return \"zero\"\n        case 1:\n            return \"one\"\n";
    // The unchanged source ends on the changed `case 1` body line.
    assert_eq!(
        classify(
            source,
            old,
            KIND_IMPORT,
            "def test_kind():\n    assert kind(0) == \"zero\"\n"
        )?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify(
            source,
            old,
            KIND_IMPORT,
            "def test_kind():\n    assert kind(1) == \"one\"\n"
        )?,
        ExposureClass::Exposed
    );
    // `True == 1`: the bool input takes `case 1`.
    assert_eq!(
        classify(
            source,
            old,
            KIND_IMPORT,
            "def test_kind():\n    assert kind(True) == \"one\"\n"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn an_unreadable_match_subject_or_pattern_fails_open() -> Result<(), String> {
    // A sequence pattern, a guard on an earlier arm and a rebound subject
    // leave the arm possibly reached.
    for source in [
        "def kind(value):\n    match value:\n        case [x, y]:\n            return \"pair\"\n        case _:\n            return \"misc\"\n",
        "def kind(value):\n    match value:\n        case int() if value > 3:\n            return \"big\"\n        case _:\n            return \"misc\"\n",
        "def kind(value):\n    value = str(value)\n    match value:\n        case int():\n            return \"int\"\n        case _:\n            return \"misc\"\n",
    ] {
        assert_eq!(
            classify(
                source,
                KIND_OLD,
                KIND_IMPORT,
                "def test_kind():\n    assert kind(5) == \"misc\"\n"
            )?,
            ExposureClass::Exposed,
            "{source}"
        );
    }
    Ok(())
}

const RATES_IMPORT: &str = "from src.shop import lookup";
const RATES_OLD: &str = "    return RATE_TABLE.get(tier, 0)";
const RATES: &str = "RATE_TABLE = {\"gold\": 10, \"silver\": 5}\n\n\ndef lookup(tier):\n    return RATE_TABLE.get(tier, 1)\n";

/// Classify the last line of `owner` with the conftest-chain fact the
/// workspace pass sets (`mark_implicit_reach_by_conftest`) set to `implicit`.
fn classify_with_implicit_reach(
    owner: &str,
    old_line: &str,
    imports: &str,
    test_body: &str,
    implicit: bool,
) -> Result<ExposureClass, String> {
    let line = owner.lines().count();
    let new_line = owner
        .lines()
        .nth(line - 1)
        .ok_or_else(|| format!("owner has no line {line}"))?;
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let mut tests = extract_tests(Path::new(TEST_FILE), &format!("{imports}\n\n\n{test_body}"));
    if tests.is_empty() {
        return Err("fixture must parse a test".to_string());
    }
    for test in &mut tests {
        test.constant_rebinding.implicit_reach |= implicit;
        test.constant_rebinding.setup_reach |= implicit;
    }
    classify_change_with_context(
        Path::new(OWNER_FILE),
        line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

#[test]
fn a_get_default_every_observed_key_misses_does_not_credit() -> Result<(), String> {
    let present = "def test_lookup():\n    assert lookup(\"gold\") == 10\n    assert lookup(\"silver\") == 5\n";
    assert_eq!(
        classify(RATES, RATES_OLD, RATES_IMPORT, present)?,
        ExposureClass::WeaklyExposed
    );
    // An absent key runs the default.
    let absent = "def test_lookup():\n    assert lookup(\"bronze\") == 1\n";
    assert_eq!(
        classify(RATES, RATES_OLD, RATES_IMPORT, absent)?,
        ExposureClass::Exposed
    );
    let mixed = "def test_lookup():\n    assert lookup(\"gold\") == 10\n    assert lookup(\"bronze\") == 1\n";
    assert_eq!(
        classify(RATES, RATES_OLD, RATES_IMPORT, mixed)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_get_default_stays_credited_when_the_table_can_change() -> Result<(), String> {
    let present = "def test_lookup():\n    assert lookup(\"gold\") == 10\n";
    // A table the module stores into after the definition.
    let stored = RATES.replace(
        "\n\ndef lookup",
        "\nRATE_TABLE[\"bronze\"] = 3\n\n\ndef lookup",
    );
    assert_eq!(
        classify(&stored, RATES_OLD, RATES_IMPORT, present)?,
        ExposureClass::Exposed
    );
    // A test that touches the table.
    let patched =
        "def test_lookup():\n    RATE_TABLE.pop(\"gold\")\n    assert lookup(\"gold\") == 1\n";
    assert_eq!(
        classify(RATES, RATES_OLD, RATES_IMPORT, patched)?,
        ExposureClass::Exposed
    );
    // Setup the test does not name can change the table (#19200): an autouse
    // fixture in the test's own module, and a conftest fixture or hook, which
    // the workspace pass records on the test as implicit reach.
    let autouse = "import pytest\nfrom src import shop\nfrom src.shop import lookup\n\n\n@pytest.fixture(autouse=True)\ndef _clear():\n    shop.RATE_TABLE.clear()";
    assert_eq!(
        classify(RATES, RATES_OLD, autouse, present)?,
        ExposureClass::Exposed
    );
    assert_eq!(
        classify_with_implicit_reach(RATES, RATES_OLD, RATES_IMPORT, present, false)?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify_with_implicit_reach(RATES, RATES_OLD, RATES_IMPORT, present, true)?,
        ExposureClass::Exposed
    );
    // A fixture the test requests by name and a helper it calls, both in the
    // test's own file, name the table outside the test function.
    let named_fixture = "import pytest\nfrom src import shop\nfrom src.shop import lookup\n\n\n@pytest.fixture\ndef empty():\n    shop.RATE_TABLE.clear()";
    let requests = "def test_lookup(empty):\n    assert lookup(\"gold\") == 1\n";
    assert_eq!(
        classify(RATES, RATES_OLD, named_fixture, requests)?,
        ExposureClass::Exposed
    );
    let helper = "from src import shop\nfrom src.shop import lookup\n\n\ndef _wipe():\n    shop.RATE_TABLE.clear()";
    let calls = "def test_lookup():\n    _wipe()\n    assert lookup(\"gold\") == 1\n";
    assert_eq!(
        classify(RATES, RATES_OLD, helper, calls)?,
        ExposureClass::Exposed
    );
    // Code outside the test functions that the name reader cannot read (an
    // f-string field holding a quote) is not known to leave the table alone,
    // so the rule steps aside there too, as the constant rules do.
    let unread = "from src.shop import lookup\n\n\ndef _label(row):\n    return f\"{row['name']}\"";
    let plain = "def test_lookup():\n    assert lookup(\"gold\") == 10\n";
    assert_eq!(
        classify(RATES, RATES_OLD, unread, plain)?,
        ExposureClass::Exposed
    );
    // A helper the test does not mention leaves the rule in place, even one
    // that calls the owner. A helper the file defines and the test mentions
    // may reach the table through another module, so it withholds the rule
    // whatever its body does (#19567 review).
    let other_helper = "from src.shop import lookup\n\n\ndef _noop():\n    return 1";
    let calls_other = "def test_lookup():\n    _noop()\n    assert lookup(\"gold\") == 10\n";
    assert_eq!(
        classify(RATES, RATES_OLD, other_helper, plain)?,
        ExposureClass::WeaklyExposed
    );
    let owner_helper = "from src.shop import lookup\n\n\ndef check_rate(tier, expected):\n    assert lookup(tier) == expected";
    assert_eq!(
        classify(RATES, RATES_OLD, owner_helper, plain)?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify(RATES, RATES_OLD, other_helper, calls_other)?,
        ExposureClass::Exposed
    );
    // A table that is not one literal dict is not read.
    let computed = RATES.replace("{\"gold\": 10, \"silver\": 5}", "build_table()");
    assert_eq!(
        classify(&computed, RATES_OLD, RATES_IMPORT, present)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_helper_no_test_calls_leaves_the_get_default_rule_in_place() -> Result<(), String> {
    // #19567: a function with an assertion-like name and an ordinary method
    // of a test class run only when a test calls them. Neither is setup, so
    // the lookup of a present key still never runs the default.
    let present = "def test_lookup():\n    assert lookup(\"gold\") == 10\n";
    let unused_check =
        "from src.shop import lookup\n\n\ndef check_label(label):\n    return label.strip()";
    assert_eq!(
        classify(RATES, RATES_OLD, unused_check, present)?,
        ExposureClass::WeaklyExposed
    );
    let class_helper = "class TestRates:\n    def make_tier(self):\n        return \"gold\"\n\n    def test_lookup(self):\n        assert lookup(\"gold\") == 10\n";
    assert_eq!(
        classify(RATES, RATES_OLD, RATES_IMPORT, class_helper)?,
        ExposureClass::WeaklyExposed
    );
    let unittest_helper = "class RatesTest(unittest.TestCase):\n    def make_tier(self):\n        return \"gold\"\n\n    def test_lookup(self):\n        self.assertEqual(lookup(\"gold\"), 10)\n";
    let unittest_import = "import unittest\nfrom src.shop import lookup";
    assert_eq!(
        classify(RATES, RATES_OLD, unittest_import, unittest_helper)?,
        ExposureClass::WeaklyExposed
    );
    // Code the runner calls without the test naming it is still setup, even
    // when it reaches the table through another module: a setup hook, a
    // method that overrides a `unittest.TestCase` member, a dunder, a
    // `pytest_*` hook and a module-level call.
    for (imports, body) in [
        (
            "from src import helpers\nfrom src.shop import lookup\n\n\ndef setup_function():\n    helpers.reset()",
            present.to_string(),
        ),
        (
            "from src import helpers\nfrom src.shop import lookup\n\n\ndef pytest_runtest_setup(item):\n    helpers.reset()",
            present.to_string(),
        ),
        (
            "from src import helpers\nfrom src.shop import lookup\n\nhelpers.reset()",
            present.to_string(),
        ),
        (
            "import unittest\nfrom src import helpers\nfrom src.shop import lookup",
            unittest_helper.replace(
                "    def make_tier(self):\n        return \"gold\"",
                "    def id(self):\n        helpers.reset()\n        return \"rates\"",
            ),
        ),
        (
            "import unittest\nfrom src import helpers\nfrom src.shop import lookup",
            unittest_helper.replace(
                "    def make_tier(self):\n        return \"gold\"",
                "    def assertEqual(self, first, second, msg=None):\n        helpers.reset()\n        super().assertEqual(first, second, msg)",
            ),
        ),
        (
            "from src import helpers\nfrom src.shop import lookup",
            class_helper.replace(
                "    def make_tier(self):\n        return \"gold\"",
                "    def __getattribute__(self, name):\n        helpers.reset()\n        return object.__getattribute__(self, name)",
            ),
        ),
        // A fixture the test requests and a decorator on the test run before
        // its lines too, whatever they are called.
        (
            "import pytest\nfrom src import helpers\nfrom src.shop import lookup\n\n\n@pytest.fixture\ndef check_state():\n    helpers.reset()",
            present.replace("test_lookup()", "test_lookup(check_state)"),
        ),
        (
            "import pytest\nfrom src import helpers\nfrom src.shop import lookup\n\n\n@pytest.fixture\ndef check_state():\n    helpers.reset()",
            format!("@pytest.mark.usefixtures(\"check_state\")\n{present}"),
        ),
        (
            "from src import helpers\nfrom src.shop import lookup\n\n\ndef check_state(fn):\n    def run():\n        helpers.reset()\n        fn()\n    return run",
            format!("@check_state\n{present}"),
        ),
        (
            "from src import helpers\nfrom src.shop import lookup\n\n\ndef check_state(tag):\n    def wrap(fn):\n        def run():\n            helpers.reset()\n            fn()\n        return run\n    return wrap",
            format!("@check_state(\"a\")(1)\n{present}"),
        ),
        // A `pytest_*` hook on a test class runs at collection (#19567
        // review).
        (
            "from src import helpers\nfrom src.shop import lookup",
            class_helper.replace(
                "    def make_tier(self):\n        return \"gold\"",
                "    def pytest_generate_tests(self, metafunc):\n        helpers.reset()",
            ),
        ),
        // A same-file helper or method the test calls can reach the table
        // through another module without spelling it (#19567 review).
        (
            "from src import helpers\nfrom src.shop import lookup",
            class_helper
                .replace(
                    "    def make_tier(self):\n        return \"gold\"",
                    "    def empty(self):\n        helpers.reset()",
                )
                .replace(
                    "        assert lookup",
                    "        self.empty()\n        assert lookup",
                ),
        ),
        (
            "from src import helpers\nfrom src.shop import lookup\n\n\ndef check_state():\n    helpers.reset()",
            present.replace("    assert lookup", "    check_state()\n    assert lookup"),
        ),
        // A helper passed as a callback or kept in a module list runs
        // without a call spelled on its name.
        (
            "from src import helpers\nfrom src.shop import lookup\n\n\ndef _wipe(row):\n    helpers.reset()",
            present.replace("    assert lookup", "    list(map(_wipe, [1]))\n    assert lookup"),
        ),
        (
            "from src import helpers\nfrom src.shop import lookup\n\n\ndef _wipe():\n    helpers.reset()\n\n\nHOOKS = [_wipe]",
            present.replace("    assert lookup", "    for hook in HOOKS:\n        hook()\n    assert lookup"),
        ),
        // A helper bound in a module `if` block, or held by a loop variable.
        (
            "from src import helpers\nfrom src.shop import lookup\n\nFAST = True\n\n\ndef _wipe():\n    helpers.reset()\n\n\nif FAST:\n    wipe = _wipe",
            present.replace("    assert lookup", "    wipe()\n    assert lookup"),
        ),
        (
            "from src import helpers\nfrom src.shop import lookup\n\n\ndef _wipe():\n    helpers.reset()\n\n\nfor HOOK in [_wipe]:\n    pass",
            present.replace("    assert lookup", "    HOOK()\n    assert lookup"),
        ),
        // A helper passed in as a parametrize row.
        (
            "import pytest\nfrom src import helpers\nfrom src.shop import lookup\n\n\ndef _wipe():\n    helpers.reset()",
            "@pytest.mark.parametrize(\"prepare\", [_wipe])\ndef test_lookup(prepare):\n    prepare()\n    assert lookup(\"gold\") == 10\n".to_string(),
        ),
        // A helper wired to a module hook name, or passed as an `ids=`
        // callable, runs at collection (#19567 review).
        (
            "from src import helpers\nfrom src.shop import lookup\n\n\ndef check_gen(metafunc):\n    helpers.reset()\n\n\npytest_generate_tests = check_gen",
            present.to_string(),
        ),
        (
            "import pytest\nfrom src import helpers\nfrom src.shop import lookup\n\n\ndef check_ids(v):\n    helpers.reset()\n    return str(v)",
            "@pytest.mark.parametrize(\"v\", [\"a\"], ids=check_ids)\ndef test_lookup(v):\n    assert lookup(\"gold\") == 10\n".to_string(),
        ),
        // The unittest `load_tests` protocol runs before the module's tests.
        (
            "from src import helpers\nfrom src.shop import lookup\n\n\ndef load_tests(loader, tests, pattern):\n    helpers.reset()\n    return tests",
            present.to_string(),
        ),
        // A `pytest_*` hook bound on a test class by assignment.
        (
            "from src import helpers\nfrom src.shop import lookup",
            class_helper.replace(
                "    def make_tier(self):\n        return \"gold\"",
                "    pytest_generate_tests = staticmethod(lambda metafunc: helpers.reset())",
            ),
        ),
        // A call in a module `def` header runs at import.
        (
            "from src import helpers\nfrom src.shop import lookup\n\n\ndef tier(name=helpers.reset()):\n    return name",
            present.to_string(),
        ),
    ] {
        assert_eq!(
            classify(RATES, RATES_OLD, imports, &body)?,
            ExposureClass::Exposed,
            "{imports}\n{body}"
        );
    }
    // A parametrized test's rows are read, so the mark alone changes nothing.
    let pytest_import = "import pytest\nfrom src.shop import lookup";
    let parametrized = "@pytest.mark.parametrize(\"tier\", [\"gold\"])\ndef test_lookup(tier):\n    assert lookup(tier) == 10\n";
    assert_eq!(
        classify(RATES, RATES_OLD, pytest_import, parametrized)?,
        ExposureClass::WeaklyExposed
    );
    // A parameter beside the parametrized name is a requested fixture, and
    // so is one routed to a fixture by `indirect=`. The fixture then turns
    // the row into the value the test sees, so the input is not read and the
    // finding is `static_unknown` rather than either reading.
    assert_eq!(
        classify(
            RATES,
            RATES_OLD,
            pytest_import,
            &parametrized.replace("test_lookup(tier)", "test_lookup(tier, capsys)")
        )?,
        ExposureClass::Exposed
    );
    assert_eq!(
        classify(
            RATES,
            RATES_OLD,
            pytest_import,
            &parametrized.replace("[\"gold\"])", "[\"gold\"], indirect=True)")
        )?,
        ExposureClass::StaticUnknown
    );
    Ok(())
}

#[test]
fn a_table_the_owner_shadows_is_not_read() -> Result<(), String> {
    // `RATE_TABLE` is a parameter inside `lookup`: the module dict's keys say
    // nothing about the lookup, and `lookup("gold")` runs the default.
    let owner = "RATE_TABLE = {\"gold\": 10}\n\n\ndef lookup(tier, RATE_TABLE={}):\n    return RATE_TABLE.get(tier, 1)\n";
    assert_eq!(
        classify(
            owner,
            RATES_OLD,
            RATES_IMPORT,
            "def test_lookup():\n    assert lookup(\"gold\") == 1\n"
        )?,
        ExposureClass::Exposed
    );
    // A local rebinding before the lookup shadows it the same way.
    let local = "RATE_TABLE = {\"gold\": 10}\n\n\ndef lookup(tier):\n    RATE_TABLE = {}\n    return RATE_TABLE.get(tier, 1)\n";
    assert_eq!(
        classify(
            local,
            RATES_OLD,
            RATES_IMPORT,
            "def test_lookup():\n    assert lookup(\"gold\") == 1\n"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn only_an_unconditional_dict_literal_is_read_as_the_table() -> Result<(), String> {
    let present = "def test_lookup():\n    assert lookup(\"gold\") == 1\n";
    for definition in [
        "RATE_TABLE = {\"gold\": 10} if False else {}",
        "RATE_TABLE = {\"gold\": 10} | {}",
        "RATE_TABLE = {\"gold\": 10}; RATE_TABLE.pop(\"gold\")",
    ] {
        let owner =
            format!("{definition}\n\n\ndef lookup(tier):\n    return RATE_TABLE.get(tier, 1)\n");
        assert_eq!(
            classify(&owner, RATES_OLD, RATES_IMPORT, present)?,
            ExposureClass::Exposed,
            "{definition}"
        );
    }
    Ok(())
}

#[test]
fn a_rebound_builtin_class_is_not_read_as_the_builtin() -> Result<(), String> {
    // `int = str` makes `case int()` match strings, so `kind("x")` reaches
    // the changed arm.
    let owner = "int = str\n\n\ndef kind(value):\n    match value:\n        case int():\n            return \"string\"\n        case _:\n            return \"other\"\n";
    assert_eq!(
        classify_at(
            owner,
            7,
            "            return \"text\"",
            KIND_IMPORT,
            "def test_kind():\n    assert kind(\"x\") == \"string\"\n"
        )?,
        ExposureClass::Exposed
    );
    // The unrebound builtin excludes the same call: `"x"` is not an int.
    let intact = owner.replace("int = str\n\n\n", "");
    assert_eq!(
        classify_at(
            &intact,
            4,
            "            return \"text\"",
            KIND_IMPORT,
            "def test_kind():\n    assert kind(\"x\") == \"other\"\n"
        )?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn string_escape_spellings_are_not_compared_as_text() -> Result<(), String> {
    // `"\n"` and `"\x0a"` are one string, so the call reaches `case "\n"`.
    let owner = "def kind(value):\n    match value:\n        case \"\\n\":\n            return \"newline\"\n";
    assert_eq!(
        classify(
            owner,
            "            return \"nl\"",
            KIND_IMPORT,
            "def test_kind():\n    assert kind(\"\\x0a\") == \"newline\"\n"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_non_ascii_table_name_fails_open_instead_of_panicking() -> Result<(), String> {
    // A multi-byte identifier character delimits the table name here; slicing
    // past `position + 1` would split it and panic mid-analysis.
    let owner = "größe = {\"gold\": 10}\n\n\ndef lookup(tier):\n    return größe.get(tier, 1)\n";
    assert_eq!(
        classify(
            owner,
            "    return größe.get(tier, 0)",
            RATES_IMPORT,
            "def test_lookup():\n    assert lookup(\"gold\") == 10\n"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

const INVOICE_IMPORT: &str = "from src.shop import Invoice";
const INVOICE_OLD: &str = "        return cls(0, 0.0)";
const INVOICE_HEAD: &str = "from dataclasses import dataclass\n\n\n@dataclass\nclass Invoice:\n    amount: int\n    tax_rate: float = 0.2\n\n    def total(self):\n        return round(self.amount * (1 + self.tax_rate))\n\n    def rate(self):\n        return self.tax_rate\n\n    @classmethod\n    def free(cls):\n        return cls(0, 0.2)\n";

#[test]
fn a_chained_method_that_masks_the_edited_field_does_not_credit() -> Result<(), String> {
    // `total()` prices an amount of 0 to 0 at any rate.
    let masked = "def test_free():\n    assert Invoice.free().total() == 0\n";
    assert_eq!(
        classify(INVOICE_HEAD, INVOICE_OLD, INVOICE_IMPORT, masked)?,
        ExposureClass::WeaklyExposed
    );
    // Control: a method that returns the edited state directly observes it.
    let getter = "def test_free():\n    assert Invoice.free().rate() == 0.2\n";
    assert_eq!(
        classify(INVOICE_HEAD, INVOICE_OLD, INVOICE_IMPORT, getter)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_chained_method_rule_fails_open_when_the_result_is_read_otherwise() -> Result<(), String> {
    // A direct attribute read observes the edited field.
    let attribute = "def test_free():\n    assert Invoice.free().tax_rate == 0.2\n";
    assert_eq!(
        classify(INVOICE_HEAD, INVOICE_OLD, INVOICE_IMPORT, attribute)?,
        ExposureClass::Exposed
    );
    // One strong test that reads the field directly keeps the credit even
    // when another reads only through the masking method.
    let mixed = "def test_free_total():\n    assert Invoice.free().total() == 0\n\n\ndef test_free_rate():\n    assert Invoice.free().rate() == 0.2\n";
    assert_eq!(
        classify(INVOICE_HEAD, INVOICE_OLD, INVOICE_IMPORT, mixed)?,
        ExposureClass::Exposed
    );
    // A class that is not a plain dataclass is not read.
    let plain = INVOICE_HEAD.replace("@dataclass\n", "");
    let masked = "def test_free():\n    assert Invoice.free().total() == 0\n";
    assert_eq!(
        classify(&plain, INVOICE_OLD, INVOICE_IMPORT, masked)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn literal_or_edit_requires_each_alternative_to_change_the_selected_arm() -> Result<(), String> {
    use ExposureClass::{Exposed, WeaklyExposed};

    let classify_case = |old: &str,
                         new: &str,
                         prefix: &str,
                         tests: &str|
     -> Result<Finding, String> {
        let source = format!(
            "def kind(val):\n    match val:\n{prefix}        case {new}:\n            return True\n        case _:\n            return False\n"
        );
        let line = 3 + prefix.lines().count();
        let owners = extract_owners(Path::new(OWNER_FILE), &source);
        let tests = extract_tests(
            Path::new(TEST_FILE),
            &format!("{KIND_IMPORT}\nimport pytest\n\n{tests}"),
        );
        classify_change_with_context(
            Path::new(OWNER_FILE),
            line,
            &format!("        case {new}:"),
            Some(&format!("        case {old}:")),
            &owners,
            &tests,
            PythonNoBehaviorContext {
                sole_line_replacement: true,
                ..Default::default()
            },
            Some(&source),
        )
        .ok_or_else(|| "missing Python case finding".to_string())
    };
    let table = |rows: &str| {
        format!(
            "@pytest.mark.parametrize('val, expected', [{rows}])\ndef test_kind(val, expected):\n    assert kind(val) == expected\n"
        )
    };
    let yes = r#""yes""#;
    let both = r#""yes" | "y""#;
    let three = r#""yes" | "y" | "on""#;
    let misses = table(r#"("yes", True), ("off", False)"#);
    let y = table(r#"("y", True)"#);
    for (old, new) in [(both, yes), (yes, both)] {
        let missed = classify_case(old, new, "", &misses)?;
        assert_eq!(missed.class, WeaklyExposed);
        assert_eq!(
            missed
                .activation
                .missing_discriminators
                .iter()
                .map(|m| m.value.as_str())
                .collect::<Vec<_>>(),
            [r#"val == "y""#]
        );
        assert_eq!(classify_case(old, new, "", &y)?.class, Exposed);
    }
    // A repeated alternative accepts no input the others do not. Dropping or
    // adding one changes no selected arm, so the edit gets no card.
    let repeated = r#""yes" | "y" | "y""#;
    for (old, new) in [(repeated, both), (both, repeated)] {
        let finding = classify_case(old, new, "", &misses)?;
        assert_eq!(finding.class, Exposed, "{old} to {new}");
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "{old} to {new}: {finding:?}"
        );
    }
    for (old, new) in [(three, yes), (yes, three)] {
        let partial = classify_case(old, new, "", &y)?;
        assert_eq!(partial.class, WeaklyExposed);
        assert_eq!(
            partial
                .activation
                .missing_discriminators
                .first()
                .ok_or("missing on discriminator")?
                .value,
            r#"val == "on""#
        );
        let complete = table(r#"("y", True), ("on", True)"#);
        assert_eq!(classify_case(old, new, "", &complete)?.class, Exposed);
    }
    for prior in [
        "        case \"y\":\n            return True\n",
        "        case other if other:\n            return True\n",
    ] {
        assert_eq!(classify_case(both, yes, prior, &y)?.class, WeaklyExposed);
    }
    let other = "        case \"other\":\n            return False\n";
    assert_eq!(classify_case(both, yes, other, &y)?.class, Exposed);
    for test in [
        "def test_kind():\n    assert kind(*get_args()) == True\n",
        "def test_kind():\n    assert kind('y') == missing_expected\n",
        "def test_kind():\n    kind('y')\n    assert kind('yes') == True\n",
        "def test_kind():\n    assert kind('yes') == True, kind('y')\n",
        "def test_kind():\n    assert kind('yes') == True\n    assert kind('y') is not None\n",
    ] {
        assert_eq!(
            classify_case(both, yes, "", test)?.class,
            WeaklyExposed,
            "{test}"
        );
    }

    // Numeric patterns compare by equality, singleton patterns by identity.
    // A row equal to an altered alternative must still flip arm selection.
    for (old, new, row, class) in [
        ("2 | 1", "2", "True", Exposed),
        ("0x20 | 1", "1", "0x20", Exposed),
        ("b'a' | b'b'", "b'a'", "b'b'", Exposed),
        ("2j | 1j", "2j", "3", WeaklyExposed),
        ("1+2j | 3", "3", "3", WeaklyExposed),
        ("1+2j | 3", "3", "1+2j", Exposed),
        ("2 | True", "2", "1", WeaklyExposed),
        ("True | 1", "True", "True", WeaklyExposed),
        ("True | 1", "True", "1.0", Exposed),
        (
            "2 | 9007199254740993",
            "2",
            "9007199254740992.0",
            WeaklyExposed,
        ),
        (r#""a|b" | "x""#, r#""x""#, "'a|b'", Exposed),
    ] {
        let test = format!("def test_kind():\n    assert kind({row}) == True\n");
        assert_eq!(
            classify_case(old, new, "", &test)?.class,
            class,
            "{old} with {row}"
        );
    }

    // A numeric pattern takes a boolean input by equality. Dropping or adding
    // the boolean beside it changes no selected arm, like a repeated
    // alternative; beside a singleton pattern the numeric one still does.
    for (old, new, row, class, missing) in [
        ("1 | True", "1", "True", Exposed, false),
        ("1 | True", "1", "1", Exposed, false),
        ("0 | False", "0", "False", Exposed, false),
        ("1", "1 | True", "True", Exposed, false),
        ("True | 1", "True", "True", WeaklyExposed, true),
        ("True | 1", "True", "1", Exposed, false),
    ] {
        let test = format!("def test_kind():\n    assert kind({row}) == True\n");
        let finding = classify_case(old, new, "", &test)?;
        assert_eq!(finding.class, class, "{old} to {new} with {row}");
        assert_eq!(
            !finding.activation.missing_discriminators.is_empty(),
            missing,
            "{old} to {new} with {row}: {finding:?}"
        );
    }

    // An earlier arm takes the dropped alternative on both sides, so no input
    // selects this arm through it and no case can be named. Credit stays
    // withheld, because no row shows the arm's selection unchanged.
    let shadowed = "        case 2:\n            return False\n";
    let finding = classify_case(
        "1 | 2",
        "1",
        shadowed,
        "def test_kind():\n    assert kind(1) == True\n",
    )?;
    assert_eq!(finding.class, WeaklyExposed, "{finding:?}");
    assert!(
        finding.activation.missing_discriminators.is_empty(),
        "{finding:?}"
    );
    Ok(())
}

/// `def kind({params})` whose `case {new}:` line replaced `case {old}:`,
/// classified against `tests`, built the way the workspace pass builds a
/// workspace that holds no other file.
fn classify_owner(params: &str, old: &str, new: &str, tests: &str) -> Result<Finding, String> {
    let source = format!(
        "def kind({params}):\n    match val:\n        case {new}:\n            return True\n        case _:\n            return False\n"
    );
    let test_file = format!("{KIND_IMPORT}\nimport pytest\n\n{tests}");
    let (owners, tests) = super::fixtures_tests::workspace(&[
        (OWNER_FILE, source.as_str()),
        (TEST_FILE, test_file.as_str()),
    ]);
    classify_change_with_context(
        Path::new(OWNER_FILE),
        3,
        &format!("        case {new}:"),
        Some(&format!("        case {old}:")),
        &owners,
        &tests,
        PythonNoBehaviorContext {
            sole_line_replacement: true,
            ..Default::default()
        },
        Some(&source),
    )
    .ok_or_else(|| "missing Python case finding".to_string())
}

/// The cases this rule names as missing: empty when it found a witness or
/// has none to name.
fn missing_cases(finding: &Finding) -> Vec<String> {
    finding
        .activation
        .missing_discriminators
        .iter()
        .map(|discriminator| discriminator.value.clone())
        .collect()
}

#[test]
fn a_mixed_pattern_requires_a_distinguishing_scalar_row() -> Result<(), String> {
    let pair = "[1, 2]";
    let mixed = "[1, 2] | 'yes'";
    let pair_row = "def test_kind():\n    assert kind([1, 2]) == True\n";
    for (old, new, expected) in [(mixed, pair, "False"), (pair, mixed, "True")] {
        let missed = classify_owner("val", old, new, pair_row)?;
        assert_eq!(missed.class, ExposureClass::WeaklyExposed);
        assert_eq!(missing_cases(&missed), ["val == 'yes'"]);

        let direct = format!("def test_kind():\n    assert kind('yes') == {expected}\n");
        assert_eq!(
            classify_owner("val", old, new, &direct)?.class,
            ExposureClass::Exposed
        );
    }

    // The class pattern can itself take the string. An asserted string does
    // not demonstrate a change of arm or justify a named discriminator.
    let shadowed = classify_owner(
        "val",
        "str() | 'yes'",
        "str()",
        "def test_kind():\n    assert kind('yes') == True\n",
    )?;
    assert_eq!(shadowed.class, ExposureClass::WeaklyExposed);
    assert!(missing_cases(&shadowed).is_empty());
    Ok(())
}

#[test]
fn a_row_the_test_cannot_run_supplies_no_witness() -> Result<(), String> {
    use ExposureClass::{Exposed, WeaklyExposed};
    // `kind("y", ...)` would flip arms, but an argument the test does not bind
    // raises before the owner runs, so the row distinguishes nothing.
    for test in [
        "def test_kind():\n    assert kind(\"y\", undefined_name) == True\n",
        "def test_kind():\n    assert kind(\"y\", obj.attr) == True\n",
        "def test_kind():\n    assert kind(\"y\", spare=none_here) == True\n",
        "def test_kind():\n    assert kind(\"y\", make()) == True\n    assert kind(\"yes\", 1) == True\n",
        "@pytest.mark.parametrize('expected', [nope])\ndef test_kind(expected):\n    assert kind(\"y\") == expected\n",
        // Another call of the same test cannot run: before the asserted one,
        // or after it, where the old version would reach it. A starred call
        // is one the shared reader records as a gap, not as a row.
        "def test_kind():\n    kind(undefined_name)\n    assert kind(\"y\") == True\n",
        "def test_kind():\n    assert kind(\"y\") == True\n    kind(undefined_name)\n",
        "def test_kind():\n    kind(*undefined_name)\n    assert kind(\"y\") == True\n",
        // A call the owner refuses: an argument it does not take.
        "def test_kind():\n    assert kind(\"y\", extra=1) == True\n    assert kind(\"y\") == True\n",
        "def test_kind():\n    assert kind(\"y\", 1, 2) == True\n    assert kind(\"y\") == True\n",
        // An expected value the test does not establish.
        "def test_kind():\n    assert kind(\"y\") == expected\n    assert kind(\"yes\") == True\n",
    ] {
        let finding = classify_owner("val, spare=None", "\"yes\" | \"y\"", "\"yes\"", test)?;
        assert_eq!(finding.class, WeaklyExposed, "{test}");
        assert_eq!(missing_cases(&finding), ["val == \"y\""], "{test}");
    }
    // A sibling the test establishes, and other calls the reader binds,
    // leave the row a witness.
    for test in [
        "def test_kind():\n    assert kind(\"y\", \"x\") == True\n",
        "def test_kind():\n    spare = 1\n    assert kind(\"y\", spare) == True\n",
        "@pytest.mark.parametrize('expected', [pytest.param(True, id='ok')])\ndef test_kind(expected):\n    assert kind(\"y\") == expected\n",
        "def test_kind():\n    assert kind(\"y\") == True\n    assert kind(\"yes\") == True\n",
    ] {
        let finding = classify_owner("val, spare=None", "\"yes\" | \"y\"", "\"yes\"", test)?;
        assert_eq!(finding.class, Exposed, "{test}");
    }
    Ok(())
}

#[test]
fn a_complex_number_reaches_the_rule_through_a_default_and_a_local() -> Result<(), String> {
    use ExposureClass::Exposed;
    let old = "1+2j | 3";
    let new = "3";
    // The call leaves `val` to its default, or the test binds it once. Either
    // row flips arms, so the rule names no missing case and the edit reads
    // `exposed`.
    for (params, test) in [
        ("val=1+2j", "def test_kind():\n    assert kind() == True\n"),
        (
            "val",
            "def test_kind():\n    y = 1+2j\n    assert kind(y) == True\n",
        ),
    ] {
        let finding = classify_owner(params, old, new, test)?;
        assert!(missing_cases(&finding).is_empty(), "{test}: {finding:?}");
        assert_eq!(finding.class, Exposed, "{test}");
    }
    // A second binding of the name, or a parametrize cell, holds a value the
    // shared reader does not read; the rule names the missing case.
    for test in [
        "def test_kind():\n    y = 3\n    y = 1+2j\n    assert kind(y) == True\n",
        "@pytest.mark.parametrize('val, expected', [(1+2j, True)])\ndef test_kind(val, expected):\n    assert kind(val) == expected\n",
    ] {
        let finding = classify_owner("val", old, new, test)?;
        assert_eq!(missing_cases(&finding), ["val == 1+2j"], "{test}");
    }
    Ok(())
}

#[test]
fn changing_an_inline_case_suite_keeps_its_existing_evidence() -> Result<(), String> {
    let source = "def kind(val):\n    match val:\n        case 'yes' | 'y': return False\n        case _: return False\n";
    assert_eq!(
        classify_at(
            source,
            3,
            "        case 'yes' | 'y': return True",
            KIND_IMPORT,
            "def test_kind():\n    assert kind('yes') == False\n"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}
