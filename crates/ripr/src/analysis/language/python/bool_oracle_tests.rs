#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for crediting a bare boolean assertion on a `bool` owner (#9542).

mod method_receivers;
mod parametrized_names;
mod patch_scope_controls;

use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const RULES: &str = "src/rules.py";
const TESTS_PATH: &str = "tests/test_rules.py";

/// Run the pass with each file's own source, as the workspace pass does.
fn credit(
    tests: &mut [PythonTest],
    owners: &[PythonOwner],
    owner_source: &str,
    tests_source: &str,
) {
    bool_oracle::credit_bare_bool_asserts(tests, owners, |path| {
        Some(if path == Path::new(TESTS_PATH) {
            tests_source
        } else {
            owner_source
        })
    });
}

fn credited_strengths(owner_source: &str, tests_source: &str) -> Vec<OracleStrength> {
    let owners = extract_owners(Path::new(RULES), owner_source);
    let mut tests = extract_tests(Path::new("tests/test_rules.py"), tests_source);
    credit(&mut tests, &owners, owner_source, tests_source);
    tests
        .iter()
        .flat_map(|test| test.assertions.iter())
        .map(|assertion| assertion.oracle_strength.clone())
        .collect()
}

fn is_adult_finding(tests_source: &str) -> Result<Finding, String> {
    let owner_source = "def is_adult(age):\n    return 18 <= age\n";
    let owners = extract_owners(Path::new(RULES), owner_source);
    let mut tests = extract_tests(Path::new("tests/test_rules.py"), tests_source);
    credit(&mut tests, &owners, owner_source, tests_source);
    classify_change(Path::new(RULES), 2, "    return 18 <= age", &owners, &tests)
        .ok_or_else(|| "expected a finding for the changed predicate".to_string())
}

const ADULT_TEST: &str = "from src.rules import is_adult\n\n\ndef test_adult():\n    assert is_adult(18)\n    assert not is_adult(17)\n";

#[test]
fn given_literal_bare_asserts_on_a_comparison_owner_then_both_are_exact_pins() {
    let strengths = credited_strengths("def is_adult(age):\n    return age >= 18\n", ADULT_TEST);

    assert_eq!(strengths, vec![OracleStrength::Strong; 2]);
}

#[test]
fn given_a_credited_bare_assert_then_the_gate_reads_the_equivalent_comparison() -> Result<(), String>
{
    let owner_source = "def is_adult(age):\n    return age >= 18\n";
    let owners = extract_owners(Path::new(RULES), owner_source);
    let mut tests = extract_tests(Path::new("tests/test_rules.py"), ADULT_TEST);
    credit(&mut tests, &owners, owner_source, ADULT_TEST);

    let gates: Vec<_> = tests[0]
        .assertions
        .iter()
        .map(|assertion| assertion.gate_text.as_str())
        .collect();
    assert_eq!(
        gates,
        vec![
            "assert is_adult(18) == True",
            "assert is_adult(17) == False"
        ]
    );
    assert_eq!(tests[0].assertions[0].text, "assert is_adult(18)");
    Ok(())
}

#[test]
fn given_a_credited_boundary_pin_then_the_changed_predicate_is_exposed() -> Result<(), String> {
    let finding = is_adult_finding(ADULT_TEST)?;

    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn given_a_bare_assert_pinning_only_one_side_of_the_boundary_then_it_is_still_a_pin()
-> Result<(), String> {
    let finding = is_adult_finding(
        "from src.rules import is_adult\n\n\ndef test_adult():\n    assert is_adult(18)\n",
    )?;

    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Strong
    );
    Ok(())
}

#[test]
fn given_a_non_literal_argument_then_the_assertion_stays_smoke() {
    let strengths = credited_strengths(
        "def is_adult(age):\n    return age >= 18\n",
        "from src.rules import is_adult\n\n\ndef test_monotonic():\n    for age in range(0, 120):\n        assert is_adult(age + 1), age\n    assert not is_adult(age)\n",
    );

    assert_eq!(strengths, vec![OracleStrength::Smoke; 2]);
}

#[test]
fn given_an_owner_that_may_not_return_a_bool_then_the_assertion_stays_smoke() {
    for owner_source in [
        "def is_adult(age):\n    return age * 2\n",
        "def is_adult(age):\n    return age and 18\n",
        "def is_adult(age):\n    if age >= 18:\n        return True\n    return False\n",
        "def is_adult(age):\n    return lookup(age)\n",
    ] {
        let strengths = credited_strengths(owner_source, ADULT_TEST);
        assert_eq!(strengths, vec![OracleStrength::Smoke; 2], "{owner_source}");
    }
}

#[test]
fn given_a_string_predicate_on_an_untyped_operand_then_the_assertion_stays_smoke() {
    // `assert is_adult(18)` on `age.startswith(..)` raises AttributeError before
    // and after any change to the return, so it pins nothing (#18687).
    for owner_source in [
        "def is_adult(age):\n    return age.startswith(\"/x\")\n",
        "def is_adult(age):\n    return age.isdigit()\n",
        "PREFIX = Custom()\n\n\ndef is_adult(age):\n    return PREFIX.startswith(age)\n",
        "def is_adult(age):\n    return (5).isdigit()\n",
        // The argument side raises TypeError the same way.
        "def is_adult(age):\n    return \"abc/def\".startswith(age)\n",
        "def is_adult(age):\n    return \"abc\".endswith(None)\n",
        "def is_adult(age):\n    return b\"abc\".startswith(\"a\")\n",
        "def is_adult(age):\n    return \"abc\".startswith((\"a\", b\"b\"))\n",
        "def is_adult(age):\n    return \"abc\".startswith(\"a\", age)\n",
        "def is_adult(age):\n    return \"abc\".startswith()\n",
        "def is_adult(age):\n    return \"abc\".isdigit(age)\n",
        "def is_adult(age):\n    return \"abc\".startswith(prefix=\"a\")\n",
        "def is_adult(age):\n    return b\"1\".isdecimal()\n",
    ] {
        let strengths = credited_strengths(owner_source, ADULT_TEST);
        assert_eq!(strengths, vec![OracleStrength::Smoke; 2], "{owner_source}");
    }
    for literal in [
        "def is_adult(age):\n    return \"18\".startswith(\"1\") and b\"1\".isdigit()\n",
        "def is_adult(age):\n    return \"18\".endswith((\"8\", \"9\"))\n",
        "def is_adult(age):\n    return b\"18\".startswith(b\"1\")\n",
    ] {
        let strengths = credited_strengths(literal, ADULT_TEST);
        assert_eq!(strengths, vec![OracleStrength::Strong; 2], "{literal}");
    }
}

#[test]
fn given_a_bool_annotation_then_the_owner_is_a_bool_owner() {
    let strengths = credited_strengths(
        "def is_adult(age) -> bool:\n    return check(age)\n",
        ADULT_TEST,
    );

    assert_eq!(strengths, vec![OracleStrength::Strong; 2]);
}

#[test]
fn given_a_boolean_operator_then_only_bool_literal_operands_are_credited() {
    let owner_source = "def can_ship(paid, in_stock):\n    return paid and in_stock\n";
    let credited = credited_strengths(
        owner_source,
        "from src.rules import can_ship\n\n\ndef test_ship():\n    assert can_ship(True, True)\n    assert not can_ship(False, True)\n",
    );
    let truthy_argument = credited_strengths(
        owner_source,
        "from src.rules import can_ship\n\n\ndef test_ship():\n    assert can_ship(1, True)\n    assert not can_ship(0, True)\n",
    );

    assert_eq!(credited, vec![OracleStrength::Strong; 2]);
    assert_eq!(truthy_argument, vec![OracleStrength::Smoke; 2]);
}

#[test]
fn given_an_owner_that_cannot_be_resolved_uniquely_then_the_assertion_stays_smoke() {
    for owner_source in [
        "def is_adult(age):\n    return age >= 18\n\n\ndef is_adult(age):\n    return age >= 21\n",
        "@cache\ndef is_adult(age):\n    return age >= 18\n",
        "class Person:\n    def is_adult(self, age):\n        return age >= 18\n",
        "def is_adult(age):\n    return age >= 18\n\n\nis_adult = wrap(is_adult)\n",
        "async def is_adult(age):\n    return age >= 18\n",
        "def is_adult(*ages):\n    return ages[0] >= 18\n",
    ] {
        let strengths = credited_strengths(owner_source, ADULT_TEST);
        assert_eq!(strengths, vec![OracleStrength::Smoke; 2], "{owner_source}");
    }
}

#[test]
fn given_an_unrelated_callee_then_the_assertion_stays_smoke() {
    let strengths = credited_strengths(
        "def is_adult(age):\n    return age >= 18\n",
        "from other import is_adult\n\n\ndef test_adult():\n    assert is_adult(18)\n",
    );

    assert_eq!(strengths, vec![OracleStrength::Smoke]);
}

const BOOL_OWNER: &str = "def is_adult(age):\n    return age >= 18\n";

fn strengths_with_owner(owner_source: &str) -> Vec<OracleStrength> {
    credited_strengths(owner_source, ADULT_TEST)
}

#[test]
fn given_another_binding_of_the_owner_name_anywhere_in_its_module_then_the_assertion_stays_smoke() {
    for rebinding in [
        "if True:\n    def is_adult(age):\n        return 1\n",
        "try:\n    from fast import is_adult\nexcept ImportError:\n    pass\n",
        "from legacy import is_adult\n",
        "is_adult += 1\n",
        "del is_adult\n",
        "for is_adult in range(2):\n    pass\n",
        "with open('x') as is_adult:\n    pass\n",
        "match (lambda age: True):\n    case is_adult:\n        pass\n",
        "match 1:\n    case [*is_adult]:\n        pass\n",
        "match 1:\n    case int() as is_adult:\n        pass\n",
        "if (is_adult := lambda age: True):\n    pass\n",
        "while (is_adult := lambda age: True):\n    break\n",
        "match 1:\n    case 1 if (is_adult := None):\n        pass\n",
        "from legacy import *\n",
        "def swap():\n    global is_adult\n    is_adult = lambda age: True\n\n\nswap()\n",
        "globals()['is_adult'] = lambda age: True\n",
        "setattr(sys.modules[__name__], 'is_adult', None)\n",
        "is_adult.__code__ = other.__code__\n",
        "type is_adult = int\n",
        "import sys\nsys.modules[__name__].is_adult = None\n",
    ] {
        let strengths = strengths_with_owner(&format!("{BOOL_OWNER}{rebinding}"));
        assert_eq!(strengths, vec![OracleStrength::Smoke; 2], "{rebinding}");
    }
}

#[test]
fn given_a_generator_annotated_bool_then_the_assertion_stays_smoke() {
    let strengths = strengths_with_owner("def is_adult(age) -> bool:\n    yield age >= 18\n");

    assert_eq!(strengths, vec![OracleStrength::Smoke; 2]);
}

#[test]
fn given_a_test_that_patches_or_rebinds_the_callee_then_the_assertion_stays_smoke() {
    for tests in [
        "from unittest import mock\nfrom src.rules import is_adult\n\n\n@mock.patch('src.rules.is_adult')\ndef test_adult(m):\n    assert is_adult(18)\n",
        "from src.rules import is_adult\n\n\ndef test_adult(monkeypatch):\n    monkeypatch.setattr('src.rules.is_adult', None)\n    assert is_adult(18)\n",
        "from src.rules import is_adult\n\n\ndef test_adult():\n    is_adult = lambda a: 1\n    assert is_adult(18)\n",
    ] {
        let strengths = credited_strengths(BOOL_OWNER, tests);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{tests}");
    }
}

#[test]
fn given_keyword_dotted_or_nested_arguments_then_the_assertion_stays_smoke() {
    for call in [
        "is_adult(age=18)",
        "rules.is_adult(18)",
        "is_adult(int('18'))",
    ] {
        let tests = format!(
            "from src import rules\nfrom src.rules import is_adult\n\n\ndef test_adult():\n    assert {call}\n"
        );
        let strengths = credited_strengths(BOOL_OWNER, &tests);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{call}");
    }
}

#[test]
fn given_an_off_boundary_literal_then_the_credited_pin_does_not_expose_the_boundary_change()
-> Result<(), String> {
    let finding = is_adult_finding(
        "from src.rules import is_adult\n\n\ndef test_adult():\n    assert is_adult(100)\n",
    )?;

    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn given_not_and_literal_returns_and_a_docstring_then_the_owner_is_a_bool_owner() {
    for owner in [
        "def is_adult(age):\n    return not age < 18\n",
        "def is_adult(age):\n    return True\n",
        "def is_adult(age):\n    \"\"\"Adults.\"\"\"\n    return age >= 18\n",
        "def is_adult(age):\n    return age >= 18 or age == 17\n",
    ] {
        assert_eq!(
            strengths_with_owner(owner),
            vec![OracleStrength::Strong; 2],
            "{owner}"
        );
    }
}

#[test]
fn given_a_test_file_that_binds_the_callee_a_second_time_then_the_assertion_stays_smoke() {
    for extra in [
        "from src.legacy import is_adult\n",
        "import src.legacy as is_adult\n",
        "from src.legacy import *\n",
        "is_adult: object = None\n",
        "other, is_adult = 1, 2\n",
        "for is_adult in [lambda age: True]:\n    pass\n",
        "(is_adult := lambda age: True)\n",
        "import src.rules as r\nr.is_adult = lambda age: True\n",
        "globals()['is_adult'] = lambda age: True\n",
        "type is_adult = int\n",
    ] {
        let tests = format!(
            "from src.rules import is_adult\n{extra}\n\ndef test_adult():\n    assert is_adult(18)\n"
        );
        let strengths = credited_strengths(BOOL_OWNER, &tests);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{extra}");
    }
}

#[test]
fn given_a_test_function_that_shadows_the_callee_then_the_assertion_stays_smoke() {
    for body in [
        "def test_adult(is_adult):\n    assert is_adult(18)\n",
        "def test_adult():\n    from src.legacy import is_adult\n    assert is_adult(18)\n",
    ] {
        let tests = format!("from src.rules import is_adult\n\n\n{body}");
        let strengths = credited_strengths(BOOL_OWNER, &tests);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{body}");
    }
}

const OWNER_RULES_IMPORT: &str = "from src import rules\nfrom src.rules import is_adult\n";

fn tests_with(prelude: &str, params: &str, body: &str) -> String {
    format!(
        "{OWNER_RULES_IMPORT}{prelude}\n\ndef test_adult({params}):\n{body}    assert is_adult(18)\n"
    )
}

// #10391: patching that never names the callee is not a rebinding.
#[test]
fn given_a_file_that_patches_only_other_names_then_the_callee_is_still_credited() {
    for (prelude, params, body) in [
        (
            "",
            "",
            "    \"\"\"Mentions mock and patch in prose.\"\"\"\n",
        ),
        (
            "from unittest import mock\n",
            "monkeypatch",
            "    monkeypatch.setenv('HOME', '/tmp/x')\n",
        ),
        (
            "",
            "monkeypatch",
            "    monkeypatch.delenv('HOME', raising=False)\n    monkeypatch.chdir('/tmp')\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    handle = mock.MagicMock()\n    handle.assert_not_called()\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    with mock.patch('src.other.helper'):\n        pass\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    with mock.patch.dict('os.environ', {'A': '1'}):\n        pass\n",
        ),
        (
            "",
            "monkeypatch",
            "    monkeypatch.setattr(rules.Session, 'send', None)\n",
        ),
        (
            "",
            "monkeypatch",
            "    monkeypatch.setattr(target=rules.Session, name='send', value=None)\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    with mock.patch.object(target=rules.Session, attribute='send'):\n        pass\n",
        ),
        ("import pytest\n", "mocker: pytest.MonkeyPatch", ""),
    ] {
        let tests = tests_with(prelude, params, body);
        // Mock helper calls may add their own assertions before the pin.
        let strengths = credited_strengths(BOOL_OWNER, &tests);
        assert_eq!(strengths.last(), Some(&OracleStrength::Strong), "{tests}");
    }
}

#[test]
fn given_a_requests_style_utils_file_then_the_callee_is_credited_despite_mock_and_monkeypatch() {
    let tests = "from unittest import mock\n\nimport pytest\nfrom src.rules import is_adult\n\n\n@pytest.fixture\ndef clean_env(monkeypatch):\n    monkeypatch.setenv('NO_PROXY', '')\n    monkeypatch.delenv('no_proxy', raising=False)\n\n\nclass TestIsAdult:\n    def test_valid(self):\n        assert is_adult(18)\n\n    def test_invalid(self):\n        assert not is_adult(17)\n\n\ndef test_proxy(monkeypatch):\n    monkeypatch.setenv('http_proxy', 'x')\n    handle = mock.MagicMock()\n    handle.assert_not_called()\n\n\ndef test_other_helper():\n    with mock.patch('src.other.fetch', return_value=1):\n        pass\n    with mock.patch.object(rules.Session, 'send'):\n        pass\n";
    let strengths = credited_strengths(BOOL_OWNER, tests);
    let strong = strengths
        .iter()
        .filter(|strength| **strength == OracleStrength::Strong)
        .count();
    assert_eq!(strong, 2, "{strengths:?}");
}

#[test]
fn given_patching_that_names_the_callee_by_any_spelling_then_the_assertion_stays_smoke() {
    for (prelude, params, body) in [
        (
            "from unittest import mock\n",
            "",
            "    with mock.patch('src.rules.is_adult', return_value=False):\n        pass\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    with mock.patch('tests.test_rules.is_adult', return_value=False):\n        pass\n",
        ),
        (
            "from unittest.mock import patch\n",
            "",
            "    with patch.object(rules, 'is_adult', return_value=False):\n        pass\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    with mock.patch.object(target=rules, attribute='is_adult'):\n        pass\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    with mock.patch.multiple(rules, is_adult=lambda age: False):\n        pass\n",
        ),
        (
            "",
            "monkeypatch",
            "    monkeypatch.setattr(rules, 'is_adult', lambda age: False)\n",
        ),
        (
            "",
            "monkeypatch",
            "    monkeypatch.setattr('src.rules.is_adult', lambda age: False)\n",
        ),
        (
            "",
            "monkeypatch",
            "    monkeypatch.delattr(rules, 'is_adult')\n",
        ),
        (
            "",
            "",
            "    setattr(rules, 'is_adult', lambda age: False)\n",
        ),
        (
            "",
            "mocker",
            "    mocker.patch('src.rules.is_adult', return_value=False)\n",
        ),
        (
            "",
            "mocker",
            "    mocker.patch.object(rules, 'is_adult', return_value=False)\n",
        ),
        ("", "mocker", "    mocker.spy(rules, 'is_adult')\n"),
    ] {
        let tests = tests_with(prelude, params, body);
        let strengths = credited_strengths(BOOL_OWNER, &tests);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{tests}");
    }
}

#[test]
fn given_a_decorator_that_patches_the_callee_then_the_assertion_stays_smoke() {
    for decorator in [
        "@patch('src.rules.is_adult')",
        "@patch.object(rules, 'is_adult')",
        "@mock.patch('tests.test_rules.is_adult', autospec=True)",
    ] {
        let tests = format!(
            "from unittest import mock\nfrom unittest.mock import patch\n{OWNER_RULES_IMPORT}\n\n{decorator}\ndef test_adult(patched):\n    assert is_adult(18)\n"
        );
        let strengths = credited_strengths(BOOL_OWNER, &tests);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{decorator}");
    }
}

#[test]
fn given_a_patch_target_that_cannot_be_read_then_the_assertion_stays_smoke() {
    for (prelude, params, body) in [
        (
            "from unittest import mock\n",
            "",
            "    with mock.patch(TARGET):\n        pass\n",
        ),
        (
            "from unittest.mock import patch\n",
            "",
            "    with patch(TARGET):\n        pass\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    with mock.patch('src.rules.' + NAME):\n        pass\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    with mock.patch('src.rules.is_' 'adult'):\n        pass\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    with mock.patch(f'src.rules.{NAME}'):\n        pass\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    with mock.patch.object(rules, NAME):\n        pass\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    with mock.patch.multiple(rules, **FAKES):\n        pass\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    with mock.patch.object(*PAIR):\n        pass\n",
        ),
        (
            "",
            "monkeypatch",
            "    monkeypatch.setattr(rules, NAME, None)\n",
        ),
        ("", "monkeypatch", "    monkeypatch.setattr(TARGET, None)\n"),
        ("", "monkeypatch", "    monkeypatch.setattr(*ARGS)\n"),
        (
            "from unittest import mock\n",
            "",
            "    with mock.patch('src.other.fetch', autospec=True):\n        pass\n",
        ),
        (
            "",
            "monkeypatch",
            "    monkeypatch.setattr(rules, 'is_' + 'adult', None)\n",
        ),
    ] {
        let tests = tests_with(prelude, params, body);
        let strengths = credited_strengths(BOOL_OWNER, &tests);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{tests}");
    }
}

#[test]
fn given_an_aliased_or_unreadable_patch_helper_then_the_assertion_stays_smoke() {
    for (prelude, params, body) in [
        (
            "from unittest import mock\n",
            "",
            "    swap = mock.patch\n    swap('src.rules.is_adult')\n",
        ),
        (
            "from unittest.mock import patch as swap\n",
            "",
            "    swap('src.rules.is_adult')\n",
        ),
        (
            "from unittest import mock as fakes\n",
            "",
            "    fakes.patch('src.rules.is_adult')\n",
        ),
        ("import unittest.mock as fakes\n", "", ""),
        (
            "",
            "monkeypatch",
            "    swap = monkeypatch.setattr\n    swap(rules, 'is_adult', None)\n",
        ),
        (
            "",
            "monkeypatch",
            "    with monkeypatch.context() as scoped:\n        scoped.setattr(rules, 'is_adult', None)\n",
        ),
        ("", "monkeypatch", "    install_fakes(monkeypatch)\n"),
        ("", "monkeypatch", "    patch_everything()\n"),
        (
            "from unittest import mock\n",
            "",
            "    mock.patch.stopall()\n",
        ),
    ] {
        let tests = tests_with(prelude, params, body);
        let strengths = credited_strengths(BOOL_OWNER, &tests);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{tests}");
    }
}

#[test]
fn given_a_file_wide_dynamic_namespace_marker_then_unrelated_patching_does_not_restore_credit() {
    for marker in [
        "globals()['x'] = 1",
        "vars(rules)['y'] = 2",
        "rules.__dict__.update({})",
        "sys.modules['src.rules'] = None",
        "importlib.reload(rules)",
    ] {
        let tests = tests_with(
            "import importlib, sys\n",
            "monkeypatch",
            &format!("    monkeypatch.setenv('A', 'b')\n    {marker}\n"),
        );
        let strengths = credited_strengths(BOOL_OWNER, &tests);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{marker}");
    }
}

#[test]
fn given_a_patch_marker_in_the_owner_module_that_names_the_owner_then_the_assertion_stays_smoke() {
    let owner = "def is_adult(age) -> bool:\n    return age >= 18\n\n\ndef reset(monkeypatch):\n    monkeypatch.setattr('src.rules.is_adult', None)\n";
    let strengths = credited_strengths(owner, ADULT_TEST);
    assert_eq!(strengths, vec![OracleStrength::Smoke; 2]);
    let unrelated = "def is_adult(age) -> bool:\n    return age >= 18\n\n\ndef reset(monkeypatch):\n    monkeypatch.setenv('HOME', '/tmp')\n";
    let strengths = credited_strengths(unrelated, ADULT_TEST);
    // An ordinary helper parameter does not establish pytest fixture identity.
    assert_eq!(strengths, vec![OracleStrength::Smoke; 2]);
}

#[test]
fn given_a_decorator_that_patches_a_collaborator_then_the_callee_is_still_credited() {
    let tests = format!(
        "from unittest.mock import patch\n{OWNER_RULES_IMPORT}\n\n@patch('src.other.fetch')\ndef test_adult(fetch):\n    assert is_adult(18)\n"
    );
    let strengths = credited_strengths(BOOL_OWNER, &tests);
    assert_eq!(strengths.last(), Some(&OracleStrength::Strong), "{tests}");
}

#[test]
fn given_an_escaped_or_dynamic_namespace_write_then_the_assertion_stays_smoke() {
    for (prelude, params, body) in [
        (
            "",
            "monkeypatch",
            "    monkeypatch.setenv('is\\x5fadult', 'x')\n",
        ),
        (
            "",
            "monkeypatch",
            "    monkeypatch.setattr(rules, 'is\\x5fadult', None)\n",
        ),
        (
            "",
            "monkeypatch",
            "    monkeypatch.setattr(rules, 'is_\\\nadult', None)\n",
        ),
        (
            "",
            "monkeypatch",
            "    monkeypatch.setattr(rules, 'is\\N{LOW LINE}adult', None)\n",
        ),
        (
            "",
            "monkeypatch",
            "    monkeypatch.setattr(target=rules, name='is\\x5fadult', value=None)\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    mock.patch('rules.is\\x5fadult')\n",
        ),
        ("", "", "    is_adult.__globals__['is_adult'] = None\n"),
        (
            "",
            "monkeypatch",
            "    namespace = locals()\n    monkeypatch.setitem(namespace, NAME, None)\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    namespace = {}\n    with mock.patch.dict(namespace, {NAME: None}):\n        pass\n",
        ),
        (
            "import sys\n",
            "",
            "    delattr(sys.modules[__name__], 'is_adult')\n",
        ),
        ("", "", "    delattr(rules, 'is_adult')\n"),
        ("", "", "    rules.__setattr__('is_adult', None)\n"),
        (
            "",
            "monkeypatch",
            "    swap = monkeypatch.setattr\n    swap(rules, 'is_adult', None)\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    swap = mock.patch.object\n    swap(rules, 'is_adult')\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    swap = mock.patch.multiple\n    swap(rules, is_adult=None)\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    swap = mock.patch.dict\n    swap(NS, {NAME: None})\n",
        ),
        (
            "from unittest import mock\nimport functools\n",
            "",
            "    swap = functools.partial(mock.patch.object, rules)\n    swap('is_adult')\n",
        ),
        (
            "",
            "monkeypatch",
            "    yield from [swap := monkeypatch.setattr]\n    swap(rules, 'is_adult', None)\n",
        ),
        (
            "from unittest import mock\n",
            "",
            "    yield from (swap := mock.patch.object,)\n    swap(rules, 'is_adult')\n",
        ),
        (
            "",
            "monkeypatch",
            "    yield from (swap := monkeypatch.setattr,)\n    swap(rules, 'is_adult', None)\n",
        ),
        (
            "",
            "request",
            "    s = request.getfixturevalue('monkey' 'patch')\n    getattr(s, 'setattr')(rules, 'is_adult', None)\n",
        ),
        (
            "",
            "monkeypatch",
            "    s = monkeypatch.setenv.__self__\n    getattr(s, 'set' + 'attr')(rules, 'is_adult', None)\n",
        ),
        (
            "",
            "monkeypatch",
            "    s = monkeypatch.setenv.__self__\n    s.setattr(rules, 'is_adult', None)\n",
        ),
        ("", "mp", "    mp.setitem(NS, NAME, None)\n"),
        ("", "monkeypatch", "    helper(monkeypatch)\n"),
        (
            "",
            "monkeypatch",
            "    swap = monkeypatch\n    swap.setattr(rules, 'is_adult', None)\n",
        ),
    ] {
        let tests = tests_with(prelude, params, body);
        let strengths = credited_strengths(BOOL_OWNER, &tests);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{tests}");
    }
}

// #13620: identity and unittest boolean forms on a bool-returning owner.

const COUNT_OWNER: &str = "def is_adult(age):\n    return age\n";

fn pytest_body(lines: &[&str]) -> String {
    let body: String = lines.iter().map(|line| format!("    {line}\n")).collect();
    format!("from src.rules import is_adult\n\n\ndef test_adult():\n{body}")
}

fn unittest_body(lines: &[&str]) -> String {
    let body: String = lines
        .iter()
        .map(|line| format!("        {line}\n"))
        .collect();
    format!(
        "import unittest\nfrom src.rules import is_adult\n\n\nclass T(unittest.TestCase):\n    def test_adult(self):\n{body}"
    )
}

#[test]
fn given_identity_and_unittest_bool_forms_on_a_bool_owner_then_each_is_an_exact_pin() {
    for source in [
        pytest_body(&[
            "assert is_adult(18) is True",
            "assert is_adult(17) is False",
        ]),
        pytest_body(&["assert True is is_adult(18)"]),
        unittest_body(&[
            "self.assertTrue(is_adult(18))",
            "self.assertFalse(is_adult(17))",
        ]),
        unittest_body(&[
            "self.assertIs(is_adult(18), True)",
            "self.assertIs(is_adult(17), False)",
        ]),
        pytest_body(&["assert not is_adult(17)"]),
    ] {
        let strengths = credited_strengths(BOOL_OWNER, &source);
        assert!(
            !strengths.is_empty(),
            "no assertions extracted from {source}"
        );
        assert!(
            strengths
                .iter()
                .all(|strength| *strength == OracleStrength::Strong),
            "{source} -> {strengths:?}"
        );
    }
}

#[test]
fn given_an_identity_form_pinning_the_boundary_then_the_changed_predicate_is_exposed()
-> Result<(), String> {
    let finding = is_adult_finding(&pytest_body(&[
        "assert is_adult(18) is True",
        "assert is_adult(17) is False",
    ]))?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// The assertion was extracted (when expected) and none is read as an exact pin.
fn assert_not_credited(owner_source: &str, source: &str, extracted: bool) {
    let strengths = credited_strengths(owner_source, source);
    assert_eq!(
        !strengths.is_empty(),
        extracted,
        "extraction of {source}: {strengths:?}"
    );
    assert!(
        strengths
            .iter()
            .all(|strength| matches!(strength, OracleStrength::Weak | OracleStrength::Smoke)),
        "{source} must stay weak or smoke, got {strengths:?}"
    );
}

#[test]
fn negative_control_given_is_not_none_or_other_uncredited_forms_then_nothing_is_credited() {
    for source in [
        pytest_body(&["assert is_adult(18) is not None"]),
        pytest_body(&["assert is_adult(18) is not True"]),
        pytest_body(&["assert is_adult(18) is not False"]),
        pytest_body(&["assert isinstance(is_adult(18), bool)"]),
        pytest_body(&["assert True"]),
        pytest_body(&["assert is_adult(18) is not None"]),
        pytest_body(&["assert is_adult(18) is 1"]),
        unittest_body(&["self.assertTrue(True)"]),
        unittest_body(&["self.assertTrue(helper.is_adult(18))"]),
        unittest_body(&["self.assertTrue(is_adult(18) and True)"]),
        unittest_body(&["check.assertTrue(is_adult(18))"]),
    ] {
        assert_not_credited(BOOL_OWNER, &source, true);
    }
    // Not recorded as assertions at all, so they cannot credit anything.
    for source in [
        unittest_body(&["self.assertIsNotNone(is_adult(18))"]),
        unittest_body(&["self.assertIsNot(is_adult(18), True)"]),
        unittest_body(&["self.assertIs(is_adult(18), None)"]),
    ] {
        assert_not_credited(BOOL_OWNER, &source, false);
    }
}

#[test]
fn negative_control_given_a_non_bool_owner_then_truthy_and_identity_forms_are_not_credited() {
    for source in [
        pytest_body(&["assert is_adult(18)"]),
        pytest_body(&["assert not is_adult(0)"]),
        unittest_body(&["self.assertTrue(is_adult(18))"]),
        unittest_body(&["self.assertFalse(is_adult(0))"]),
        unittest_body(&["self.assertIs(is_adult(18), True)"]),
    ] {
        assert_not_credited(COUNT_OWNER, &source, true);
    }
}

#[test]
fn negative_control_given_a_non_literal_argument_then_the_identity_form_is_not_credited() {
    let source = unittest_body(&["age = 18", "self.assertTrue(is_adult(age))"]);
    assert_not_credited(BOOL_OWNER, &source, true);
}

#[test]
fn given_unittest_bool_forms_pinning_the_boundary_then_the_changed_predicate_is_exposed()
-> Result<(), String> {
    for source in [
        unittest_body(&[
            "self.assertTrue(is_adult(18))",
            "self.assertFalse(is_adult(17))",
        ]),
        unittest_body(&[
            "self.assertIs(is_adult(18), True)",
            "self.assertIs(is_adult(17), False)",
        ]),
    ] {
        let finding = is_adult_finding(&source)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{source}");
    }
    Ok(())
}

#[test]
fn negative_control_given_a_testcase_that_may_override_the_assertion_then_the_finding_is_not_exposed()
-> Result<(), String> {
    let body = "        self.assertTrue(is_adult(18))\n        self.assertFalse(is_adult(17))\n";
    let header = "from src.rules import is_adult\n";
    for source in [
        // Overrides in the class itself, in another class of the file, or
        // assigned at class level.
        format!(
            "import unittest\n{header}\n\nclass T(unittest.TestCase):\n    def assertTrue(self, value):\n        return None\n\n    def test_adult(self):\n{body}"
        ),
        format!(
            "import unittest\n{header}\n\nclass Base(unittest.TestCase):\n    def assertFalse(self, value):\n        return None\n\n\nclass T(unittest.TestCase):\n    def test_adult(self):\n{body}"
        ),
        format!(
            "import unittest\n{header}\n\nclass T(unittest.TestCase):\n    assertFalse = lambda self, value: None\n\n    def test_adult(self):\n{body}"
        ),
        // A base that is not visibly `unittest.TestCase` may define them.
        format!(
            "import unittest\nfrom helpers import LooseCase\n{header}\n\nclass T(LooseCase):\n    def test_adult(self):\n{body}"
        ),
        format!(
            "{header}from somewhere import TestCase\n\n\nclass T(TestCase):\n    def test_adult(self):\n{body}"
        ),
        // An instance attribute replaced in `setUp`.
        format!(
            "import unittest\n{header}\n\nclass T(unittest.TestCase):\n    def setUp(self):\n        self.assertTrue = print\n\n    def test_adult(self):\n{body}"
        ),
        // Bases continued on a later line are not read.
        format!(
            "import unittest\nfrom helpers import LooseCase\n{header}\n\nclass T(\n    LooseCase,\n):\n    def test_adult(self):\n{body}"
        ),
    ] {
        let finding = is_adult_finding(&source)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{source}");
        // A class with an unseen base may not even be read as a test class,
        // so extraction is not asserted here; credit never is.
        assert!(
            credited_strengths(BOOL_OWNER, &source)
                .iter()
                .all(|strength| *strength != OracleStrength::Strong),
            "{source}"
        );
    }
    // Positive control: the stock `from unittest import TestCase` spelling.
    let stock = format!(
        "from unittest import TestCase\n{header}\n\nclass T(TestCase):\n    def test_adult(self):\n{body}"
    );
    assert_eq!(is_adult_finding(&stock)?.class, ExposureClass::Exposed);
    Ok(())
}

const ADULT_BODY: &str =
    "        self.assertTrue(is_adult(18))\n        self.assertFalse(is_adult(17))\n";

#[test]
fn given_a_mixin_or_an_unseen_base_elsewhere_in_the_file_then_a_stock_class_is_still_credited()
-> Result<(), String> {
    let header = "from unittest import TestCase\nimport unittest\nfrom collections.abc import Set\nfrom helpers import LooseCase\nfrom src.rules import is_adult\n";
    for classes in [
        // The more-itertools shape (#17331): a local mixin with no base, a
        // test class over it and `TestCase`, and an unrelated class with an
        // imported base elsewhere in the file.
        "class Frozen(Set):\n    pass\n\n\nclass Mixin:\n    def helper(self):\n        return 1\n\n\nclass T(Mixin, TestCase):\n    def test_adult(self):\n",
        // A local mixin chain ending in `object` or `TestCase`.
        "class Root(object):\n    pass\n\n\nclass Mixin(Root):\n    pass\n\n\nclass T(Mixin, unittest.TestCase):\n    def test_adult(self):\n",
        // A sibling test class with an unseen base does not refuse this one.
        "class Other(LooseCase):\n    def test_other(self):\n        self.assertTrue(True)\n\n\nclass T(unittest.TestCase):\n    def test_adult(self):\n",
    ] {
        let source = format!("{header}\n\n{classes}{ADULT_BODY}");
        assert_eq!(
            is_adult_finding(&source)?.class,
            ExposureClass::Exposed,
            "{source}"
        );
        assert!(
            credited_strengths(BOOL_OWNER, &source).contains(&OracleStrength::Strong),
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn negative_control_given_a_class_whose_own_mro_may_redefine_the_assertion_then_it_stays_uncredited()
-> Result<(), String> {
    let header = "from unittest import TestCase\nimport unittest\nfrom helpers import LooseCase, Meta, wrap\nfrom src.rules import is_adult\n";
    for classes in [
        // The call's own class has an unseen base, beside a stock sibling.
        "class Stock(TestCase):\n    def test_other(self):\n        self.assertTrue(True)\n\n\nclass T(LooseCase):\n    def test_adult(self):\n",
        // A local mixin whose own base is unseen.
        "class Mixin(LooseCase):\n    pass\n\n\nclass T(Mixin, TestCase):\n    def test_adult(self):\n",
        // A decorated local mixin may be replaced by any class.
        "@wrap\nclass Mixin:\n    pass\n\n\nclass T(Mixin, TestCase):\n    def test_adult(self):\n",
        // A local mixin name the file binds again.
        "class Mixin:\n    pass\n\n\nMixin = LooseCase\n\n\nclass T(Mixin, TestCase):\n    def test_adult(self):\n",
        // A metaclass may rewrite the class.
        "class T(TestCase, metaclass=Meta):\n    def test_adult(self):\n",
        // A mixin intercepting every attribute read or rewriting subclasses.
        "class Mixin:\n    def __getattribute__(self, name):\n        return print\n\n\nclass T(Mixin, TestCase):\n    def test_adult(self):\n",
        "class Mixin:\n    def __init_subclass__(cls):\n        cls.check = print\n\n\nclass T(Mixin, TestCase):\n    def test_adult(self):\n",
        // A local `TestCase` that is not unittest's.
        "class TestCase(LooseCase):\n    pass\n\n\nclass T(TestCase):\n    def test_adult(self):\n",
        // A nested class is judged by its own bases, not its enclosing class.
        "class Outer(TestCase):\n    class T(LooseCase):\n        def test_adult(self):\n",
        // #17450 review: a mixin binding a guarded name through shapes the
        // text screen cannot see still precedes `TestCase` in the MRO.
        "class Mixin:\n    from helpers import wrap as assertTrue\n\n\nclass T(Mixin, TestCase):\n    def test_adult(self):\n",
        "class Mixin:\n    assertTrue, _ignored = wrap, None\n\n\nclass T(Mixin, TestCase):\n    def test_adult(self):\n",
        "class Mixin:\n    [assertFalse] = [wrap]\n\n\nclass T(Mixin, TestCase):\n    def test_adult(self):\n",
        "class Mixin:\n    for assertTrue in [wrap]:\n        pass\n\n\nclass T(Mixin, TestCase):\n    def test_adult(self):\n",
        "class Mixin:\n    pass\n\n\nMixin.assertTrue, _ignored = wrap, None\n\n\nclass T(Mixin, TestCase):\n    def test_adult(self):\n",
        "class Mixin:\n    pass\n\n\nsetattr(Mixin, \"assertTrue\", wrap)\n\n\nclass T(Mixin, TestCase):\n    def test_adult(self):\n",
    ] {
        let body = if classes.starts_with("class Outer") {
            ADULT_BODY
                .lines()
                .map(|line| format!("    {line}\n"))
                .collect::<String>()
        } else {
            ADULT_BODY.to_string()
        };
        let source = format!("{header}\n\n{classes}{body}");
        assert_ne!(
            is_adult_finding(&source)?.class,
            ExposureClass::Exposed,
            "{source}"
        );
        assert!(
            credited_strengths(BOOL_OWNER, &source)
                .iter()
                .all(|strength| *strength != OracleStrength::Strong),
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn stock_receiver_scan_judges_the_innermost_class_and_keeps_the_file_rule_outside_classes() {
    use super::oracles::stock_receivers::stock_unittest_receivers;
    let text = "import unittest\nfrom helpers import LooseCase\n\n\nclass Loose(LooseCase):\n    pass\n\n\nclass T(unittest.TestCase):\n    def test_a(self):\n        self.assertTrue(f(1))\n\n\ndef helper(self):\n    self.assertTrue(f(1))\n";
    let receivers = stock_unittest_receivers(text);
    let offset = |needle: &str| text.find(needle).unwrap_or(usize::MAX);
    assert!(
        !receivers.at(offset("pass")),
        "inside the unseen-base class"
    );
    assert!(
        receivers.at(offset("self.assertTrue")),
        "inside the stock class"
    );
    // A module helper may receive any class's `self`: the file-wide rule.
    assert!(!receivers.at(text.rfind("self.assertTrue").unwrap_or(usize::MAX)));
    let stock_only = text.replace("class Loose(LooseCase)", "class Loose");
    let stock_receivers = stock_unittest_receivers(&stock_only);
    assert!(stock_receivers.at(stock_only.rfind("self.assertTrue").unwrap_or(usize::MAX)));
    // An unparseable file refuses everywhere.
    assert!(!stock_unittest_receivers("class T(unittest.TestCase:\n").at(0));
}

#[test]
fn a_file_is_read_once_for_all_its_unittest_classes() {
    use super::oracles::stock_receivers::{MENTION_READS, stock_unittest_receivers};
    const CLASSES: usize = 30;
    let mut text = String::from("import unittest\n\n\nclass Base(unittest.TestCase):\n    pass\n");
    for number in 0..CLASSES {
        text.push_str(&format!(
            "\n\nclass T{number}(Base):\n    # T{number} and \"T{number}\" name it, not hand it on\n    def test_a(self):\n        self.assertTrue(f({number}))\n"
        ));
    }
    // Two classes are used as values; a longer name that holds `T1` is not `T1`.
    text.push_str("\n\nregister(T3)\nkept = T5\nT10.limit = 2\nT11()\n");
    let before = MENTION_READS.with(std::cell::Cell::get);
    let receivers = stock_unittest_receivers(&text);
    assert_eq!(MENTION_READS.with(std::cell::Cell::get) - before, 1);
    let refused: Vec<usize> = (0..CLASSES)
        .filter(|number| {
            let call = text.find(&format!("self.assertTrue(f({number}))"));
            !receivers.at(call.unwrap_or(usize::MAX))
        })
        .collect();
    assert_eq!(refused, [3, 5]);
}

#[test]
fn given_an_identity_pin_then_it_is_exact_without_a_bool_owner_or_literal_arguments() {
    for (owner, source) in [
        (COUNT_OWNER, pytest_body(&["assert is_adult(18) is True"])),
        (COUNT_OWNER, pytest_body(&["assert False is is_adult(0)"])),
        (
            BOOL_OWNER,
            pytest_body(&["age = 18", "assert is_adult(age) is True"]),
        ),
        (
            "def is_iterable(x):\n    try:\n        iter(x)\n    except TypeError:\n        return False\n    return True\n",
            pytest_body(&["assert is_adult(NotIterable()) is False"]),
        ),
    ] {
        let strengths = credited_strengths(owner, &source);
        assert_eq!(strengths, vec![OracleStrength::Strong], "{source}");
    }
}

#[test]
fn negative_control_given_negated_identity_then_it_stays_weak() {
    for source in [
        pytest_body(&["assert is_adult(18) is not None"]),
        pytest_body(&["assert is_adult(18) is not False"]),
        pytest_body(&["assert is_adult(18) is not True"]),
    ] {
        let strengths = credited_strengths(COUNT_OWNER, &source);
        assert_eq!(strengths, vec![OracleStrength::Weak], "{source}");
    }
}
