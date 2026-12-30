#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Assertions that cannot fail do not credit (#9691): dead branches, swallowed
//! `AssertionError`s, empty parametrize tables and module-level skips.

use super::owners_tests::extract_tests;
use super::test_activation::activation_control;
use super::*;
use std::path::Path;

fn parse(source: &str) -> Vec<PythonTest> {
    extract_tests(Path::new("tests/test_trap.py"), source)
}

fn first(source: &str) -> PythonTest {
    let mut tests = parse(source);
    assert_eq!(tests.len(), 1, "fixture must parse to one test: {source}");
    tests.remove(0)
}

fn assertion_count(body: &str) -> usize {
    first(&format!("from m import f\n\ndef test_x():\n{body}"))
        .assertions
        .len()
}

#[test]
fn given_a_constant_false_condition_when_it_guards_an_assert_then_none_is_read() {
    assert_eq!(
        assertion_count("    if False:\n        assert f(3) == 21\n"),
        0
    );
    assert_eq!(assertion_count("    if 0:\n        assert f(3) == 21\n"), 0);
    assert_eq!(
        assertion_count("    if None:\n        assert f(3) == 21\n"),
        0
    );
    assert_eq!(
        assertion_count("    while False:\n        assert f(3) == 21\n"),
        0
    );
}

#[test]
fn given_a_constant_condition_when_the_other_arm_asserts_then_only_the_live_arm_is_read() {
    assert_eq!(
        assertion_count("    if False:\n        pass\n    else:\n        assert f(3) == 21\n"),
        1
    );
    assert_eq!(
        assertion_count(
            "    if True:\n        assert f(3) == 21\n    else:\n        assert f(3) == 0\n"
        ),
        1
    );
}

#[test]
fn given_a_live_condition_when_it_guards_an_assert_then_the_assert_is_read() {
    assert_eq!(
        assertion_count("    value = f(3)\n    if value:\n        assert value == 21\n"),
        1
    );
}

#[test]
fn given_a_handler_that_swallows_assertion_errors_then_the_try_body_is_not_read() {
    for catch in [
        "AssertionError",
        "Exception",
        "BaseException",
        "(ValueError, AssertionError)",
    ] {
        let body =
            format!("    try:\n        assert f(3) == 21\n    except {catch}:\n        pass\n");
        assert_eq!(assertion_count(&body), 0, "except {catch}");
    }
    assert_eq!(
        assertion_count("    try:\n        assert f(3) == 21\n    except:\n        pass\n"),
        0
    );
}

#[test]
fn given_a_handler_that_fails_again_then_the_try_body_is_read() {
    assert_eq!(
        assertion_count(
            "    try:\n        assert f(3) == 21\n    except AssertionError:\n        raise\n"
        ),
        1
    );
    assert_eq!(
        assertion_count(
            "    try:\n        assert f(3) == 21\n    except AssertionError:\n        pytest.fail('x')\n"
        ),
        1
    );
}

#[test]
fn given_a_handler_that_asserts_or_nests_a_failure_then_the_try_body_is_read() {
    // (handler body, assertions read): a handler that asserts adds its own.
    for (handler, expected) in [
        ("assert False", 2),
        (
            "if f(1):\n            raise\n        else:\n            pass",
            1,
        ),
        ("self.assertTrue(False)", 2),
        ("self.assertIn('x', str(err))", 2),
    ] {
        let body = format!(
            "    try:\n        assert f(3) == 21\n    except AssertionError as err:\n        {handler}\n"
        );
        assert_eq!(assertion_count(&body), expected, "handler {handler}");
    }
}

#[test]
fn given_a_qualified_or_starred_catch_then_swallowing_still_hides_the_try_body() {
    assert_eq!(
        first(
            "import builtins\nfrom m import f\ndef test_x():\n    try:\n        assert f(3) == 21\n    except builtins.AssertionError:\n        pass\n"
        ).assertions.len(),
        0
    );
    assert_eq!(
        assertion_count(
            "    try:\n        assert f(3) == 21\n    except* AssertionError:\n        pass\n"
        ),
        0
    );
    assert_eq!(
        assertion_count(
            "    try:\n        assert f(3) == 21\n    except AssertionError:\n        pass\n    finally:\n        assert f(4) == 28\n"
        ),
        1
    );
}

#[test]
fn given_a_truthy_constant_loop_then_its_assert_is_read() {
    assert_eq!(
        assertion_count("    while 1:\n        assert f(3) == 21\n        break\n"),
        1
    );
}

#[test]
fn given_a_handler_for_an_unrelated_error_then_the_try_body_is_read() {
    assert_eq!(
        assertion_count(
            "    try:\n        assert f(3) == 21\n    except ValueError:\n        pass\n"
        ),
        1
    );
}

#[test]
fn given_a_try_else_or_finally_assert_then_it_is_still_read() {
    assert_eq!(
        assertion_count(
            "    try:\n        y = f(3)\n    except Exception:\n        pass\n    else:\n        assert y == 21\n"
        ),
        1
    );
}

#[test]
fn given_an_empty_parametrize_table_then_the_test_is_activation_controlled() {
    for table in ["[]", "()"] {
        let source = format!(
            "import pytest\n\n@pytest.mark.parametrize('a,b,want', {table})\ndef test_x(a, b, want):\n    assert a * b == want\n"
        );
        assert!(
            activation_control(&first(&source)).is_some(),
            "table {table}"
        );
    }
    let filled = "import pytest\n\n@pytest.mark.parametrize('a,b,want', [(3, 7, 21)])\ndef test_x(a, b, want):\n    assert a * b == want\n";
    assert_eq!(activation_control(&first(filled)), None);
}

/// #17845 follow-up: a table whose every row carries an unconditional
/// `pytest.mark.skip` runs no case (pytest reports `2 skipped`), so the test is
/// activation-controlled like a skipped test. A table with any row that runs,
/// or with an xfail row (its body still runs), is not.
#[test]
fn given_a_table_whose_every_row_is_skipped_then_the_test_is_activation_controlled() {
    let skip = "pytest.param(3, 7, 21, marks=pytest.mark.skip)";
    let skip_reason = "pytest.param(2, 2, 4, marks=pytest.mark.skip(reason='later'))";
    for rows in [
        format!("[{skip}]"),
        format!("[{skip}, {skip_reason}]"),
        format!("({skip}, pytest.param(1, 1, 1, marks=[pytest.mark.slow, pytest.mark.skip]))"),
    ] {
        let source = format!(
            "import pytest\n\n@pytest.mark.parametrize('a,b,want', {rows})\ndef test_x(a, b, want):\n    assert a * b == want\n"
        );
        assert!(activation_control(&first(&source)).is_some(), "{rows}");
        let method = format!(
            "import pytest\n\n\nclass TestX:\n    @pytest.mark.parametrize('a,b,want', {rows})\n    def test_x(self, a, b, want):\n        assert a * b == want\n"
        );
        assert!(
            activation_control(&first(&method)).is_some(),
            "method {rows}"
        );
    }
    for rows in [
        format!("[{skip}, (2, 2, 4)]"),
        format!("[{skip}, pytest.param(2, 2, 4, marks=pytest.mark.xfail)]"),
        "[pytest.param(2, 2, 4, marks=pytest.mark.xfail)]".to_string(),
        "[pytest.param(2, 2, 4, marks=pytest.mark.skipif(X, reason='r'))]".to_string(),
        format!("[{skip}, ROW]"),
    ] {
        let source = format!(
            "import pytest\n\n@pytest.mark.parametrize('a,b,want', {rows})\ndef test_x(a, b, want):\n    assert a * b == want\n"
        );
        assert_eq!(activation_control(&first(&source)), None, "{rows}");
    }
}

/// #17963: the same module-level skip object works alone, in a list or
/// in a tuple. Only the marked rows are removed from a mixed table.
#[test]
fn a_named_skip_in_pytest_param_marks_controls_only_its_rows() {
    for marks in ["skip", "[skip]", "(skip,)", "[pt.mark.slow, skip]"] {
        let row = format!("pt.param(2, marks={marks})");
        let module = "import pytest as pt\nskip = pt.mark.skip(reason='disabled')\n";
        let read = |table: &str| {
            first(&format!(
                "{module}@pt.mark.parametrize('n', [{table}])\ndef test_price(n):\n    assert price(n) == 6\n"
            ))
        };
        assert_eq!(
            activation_control(&read(&row)),
            Some("pytest.mark.skip"),
            "{marks}"
        );
        let mixed = read(&format!("{row}, 3"));
        assert_eq!(activation_control(&mixed), None, "{marks}");
        let arguments = mixed.parametrize.as_ref().map(|table| {
            table
                .cases
                .iter()
                .filter_map(|case| case.get("n").map(String::as_str))
                .collect::<Vec<_>>()
        });
        assert_eq!(arguments, Some(vec!["3"]), "{marks}");
    }
}

#[test]
fn a_named_literal_true_skipif_skips_a_parameter_but_false_still_runs() {
    for marks in ["skip", "[skip]", "(skip,)"] {
        let read = |condition: &str, extra: &str| {
            first(&format!(
                "import pytest as pt\nskip = pt.mark.skipif({condition}, reason='backend')\n@pt.mark.parametrize('n', [pt.param(2, marks={marks}){extra}])\ndef test_price(n):\n    assert price(n) == 6\n"
            ))
        };
        assert_eq!(
            activation_control(&read("True", "")),
            Some("pytest.mark.skip"),
            "{marks}"
        );
        assert_eq!(activation_control(&read("False", "")), None, "{marks}");
        let mixed = read("True", ", 3");
        assert_eq!(activation_control(&mixed), None, "{marks}");
        assert!(
            mixed.parametrize.as_ref().is_some_and(|table| {
                matches!(table.cases.as_slice(), [case] if case.get("n").is_some_and(|n| n == "3"))
                    && !table.dropped_expected_failures
            }),
            "{marks}"
        );
    }
}

#[test]
fn an_inline_constant_true_skipif_needs_a_verified_pytest_import() {
    let read = |bindings: &str, marks: &str, extra: &str| {
        first(&format!(
            "import pytest\n{bindings}\n@pytest.mark.parametrize('n', [pytest.param(2, marks={marks}){extra}])\ndef test_price(n):\n    assert price(n) == 6\n"
        ))
    };
    for (bindings, marks) in [
        ("", "pytest.mark.skipif(True, reason='backend')"),
        ("why = 'backend'", "pytest.mark.skipif(True, reason=why)"),
        (
            "enabled = True\nwhy = 'backend'",
            "pytest.mark.skipif(enabled, reason=why)",
        ),
        ("", "[pytest.mark.skipif(1, reason='integer')]"),
        ("", "pytest.mark.skipif('True', reason='expression')"),
        ("skip = pytest.mark.skipif(2, reason='named')", "(skip,)"),
        (
            "from pytest import mark as m",
            "[m.skipif(True, reason='backend')]",
        ),
        (
            "import pytest as pt",
            "(pt.mark.skipif(True, reason='backend'),)",
        ),
    ] {
        assert_eq!(
            activation_control(&read(bindings, marks, "")),
            Some("pytest.mark.skip"),
            "{marks}"
        );
        let mixed = read(bindings, marks, ", 3");
        assert_eq!(activation_control(&mixed), None, "{marks}");
        assert!(
            mixed.parametrize.as_ref().is_some_and(|table|
                matches!(table.cases.as_slice(), [case] if case.get("n").is_some_and(|n| n == "3"))
            ),
            "{marks}"
        );
    }
    for (bindings, marks) in [
        ("", "pytest.mark.skipif(False, reason='active')"),
        ("", "[pytest.mark.skipif(0, reason='integer')]"),
        ("", "pytest.mark.skipif('False', reason='expression')"),
        ("", "pytest.mark.skipif('not True', reason='expression')"),
        (
            "why = str('backend')",
            "pytest.mark.skipif(True, reason=why)",
        ),
        (
            "enabled = True\nenabled = False",
            "pytest.mark.skipif(enabled, reason='active')",
        ),
        ("mark = other", "mark.skipif(True, reason='unknown')"),
        (
            "from other import mark",
            "mark.skipif(True, reason='different package')",
        ),
        (
            "from pytest import mark as m\nm = other",
            "[m.skipif(True, reason='rebound')]",
        ),
        (
            "marks = [pytest.mark.skipif(True, reason='backend')]\nmarks.clear()",
            "marks",
        ),
    ] {
        assert_eq!(
            activation_control(&read(bindings, marks, "")),
            None,
            "{marks}"
        );
    }
}

#[test]
fn a_named_skipif_can_capture_an_earlier_unshadowed_literal() {
    for binding in [
        "skip = pytest.mark.skipif(1, reason='integer')",
        "skip = pytest.mark.skipif('True', reason='expression')",
        "enabled = True\nskip = pytest.mark.skipif(enabled, reason='variable')",
        "why = 'disabled'\nskip = pytest.mark.skipif(True, reason=why)",
        "enabled = 2\nwhy = 'disabled'\nskip = pytest.mark.skipif(enabled, reason=why)",
    ] {
        let test = first(&format!(
            "import pytest\n{binding}\n@pytest.mark.parametrize('n', [pytest.param(2, marks=[skip])])\ndef test_price(n):\n    assert price(n) == 6\n"
        ));
        assert_eq!(
            activation_control(&test),
            Some("pytest.mark.skip"),
            "{binding}"
        );
    }
    let shadow = first(
        "import pytest\nenabled = True\nclass TestPrice:\n    enabled = False\n    @pytest.mark.parametrize('n', [pytest.param(2, marks=pytest.mark.skipif(enabled, reason='class'))])\n    def test_price(self, n):\n        assert price(n) == 6\n",
    );
    assert_eq!(activation_control(&shadow), None);
}

#[test]
fn a_rebound_shadowed_or_conditional_param_mark_is_not_an_unconditional_skip() {
    for binding in [
        "skip = pytest.mark.skip(reason='disabled')\nskip = pytest.mark.slow",
        "skip = pytest.mark.skipif(False, reason='active')",
        "skip = pytest.mark.skipif(0, reason='integer')",
        "skip = pytest.mark.skipif('False', reason='expression')",
        "enabled = False\nskip = pytest.mark.skipif(enabled, reason='variable')",
        "skip = pytest.mark.skipif(enabled, reason='too early')\nenabled = True",
        "why = str('disabled')\nskip = pytest.mark.skipif(True, reason=why)",
        "skip = pytest.mark.skipif(True)",
        "skip = other.mark.skipif(True, reason='different library')",
        "skip = pytest.mark.xfail(True, reason='expected')",
        "skip = pytest.mark.xfail(reason='expected')",
        "skip = other.mark.skip(reason='different library')",
    ] {
        let test = first(&format!(
            "import pytest\n{binding}\n@pytest.mark.parametrize('n', [pytest.param(2, marks=[skip])])\ndef test_price(n):\n    assert price(n) == 6\n"
        ));
        assert_eq!(activation_control(&test), None, "{binding}");
        assert!(test.parametrize.is_none(), "{binding}");
    }
    let shadow = first(
        "import pytest\nskip = pytest.mark.skip(reason='disabled')\nclass TestPrice:\n    skip = pytest.mark.slow\n    @pytest.mark.parametrize('n', [pytest.param(2, marks=[skip])])\n    def test_price(self, n):\n        assert price(n) == 6\n",
    );
    assert_eq!(activation_control(&shadow), None);
}

#[test]
fn given_a_module_level_skip_then_every_test_in_the_file_is_activation_controlled() {
    for header in [
        "import pytest\npytest.importorskip('no_such_module')\n",
        "import pytest\npytest.skip('no', allow_module_level=True)\n",
        "import pytest\nnp = pytest.importorskip('no_such_module')\n",
        "from pytest import importorskip\nimportorskip('no_such_module')\n",
        "import pytest\npytestmark = pytest.mark.skip(reason='no')\n",
        "from pytest import mark\npytestmark = mark.skip(reason='no')\n",
        "import pytest\npytestmark = [pytest.mark.skipif(True, reason='no')]\n",
    ] {
        let source = format!(
            "{header}\n\ndef test_a():\n    assert 1 == 1\n\n\ndef test_b():\n    assert 2 == 2\n"
        );
        let tests = parse(&source);
        assert_eq!(tests.len(), 2, "{header}");
        assert!(
            tests.iter().all(|test| activation_control(test).is_some()),
            "{header}"
        );
    }
}

#[test]
fn an_import_error_skip_is_conditional_for_every_test_in_the_module() {
    for (import, dependency, error, skip) in [
        (
            "import pytest",
            "import optional_backend",
            "ImportError",
            "pytest.skip",
        ),
        (
            "import pytest as pt",
            "from backend import optional",
            "ImportError",
            "pt.skip",
        ),
        (
            "from pytest import skip as omit",
            "import backend",
            "ModuleNotFoundError",
            "omit",
        ),
    ] {
        let source = format!(
            "{import}\ntry:\n    {dependency}\nexcept {error}:\n    {skip}('off', allow_module_level=True)\n\ndef test_a():\n    assert 1\n\ndef test_b():\n    assert 2\n"
        );
        let tests = parse(&source);
        assert_eq!(tests.len(), 2, "{source}");
        for test in tests {
            assert_eq!(
                activation_control(&test),
                Some("pytest.skip on optional import failure"),
                "{source}"
            );
            assert_eq!(super::test_activation::never_runs(&test), None, "{source}");
        }
    }
}

#[test]
fn only_a_direct_runner_skip_on_an_optional_import_controls_collection() {
    let skip = "pytest.skip('off', allow_module_level=True)";
    for (import, dependency, error, action) in [
        ("import pytest", "import os", "ImportError", skip),
        ("import pytest", "import backend", "ImportError", "pass"),
        (
            "import pytest",
            "import backend",
            "ImportError",
            "if False:\n        pytest.skip('off', allow_module_level=True)",
        ),
        ("import pytest", "import backend", "KeyError", skip),
        (
            "import pytest",
            "import backend",
            "ImportError",
            "pytest.skip('off', allow_module_level=False)",
        ),
        (
            "import other as pytest",
            "import backend",
            "ImportError",
            skip,
        ),
        (
            "import pytest\npytest = other",
            "import backend",
            "ImportError",
            skip,
        ),
        (
            "import pytest\nImportError = OSError",
            "import backend",
            "ImportError",
            skip,
        ),
        ("import pytest", "setup()", "ImportError", skip),
    ] {
        let source = format!(
            "{import}\ntry:\n    {dependency}\nexcept {error}:\n    {action}\n\ndef test_price():\n    assert price(2) == 6\n"
        );
        assert_eq!(activation_control(&first(&source)), None, "{source}");
    }
}

fn controlled(source: &str) -> Vec<bool> {
    parse(source)
        .iter()
        .map(|test| activation_control(test).is_some())
        .collect()
}

#[test]
fn a_local_decorator_returning_a_stub_controls_only_the_replaced_test() {
    for body in ["pass", "return", "return None"] {
        let source = format!(
            "def disabled(fn):\n    def inner():\n        {body}\n    return inner\n\n\n@disabled\ndef test_price():\n    assert price(2) == 6\n"
        );
        let test = first(&source);
        assert_eq!(
            activation_control(&test),
            Some("local decorator returning a no-op function"),
            "{body}"
        );
        // The replacement is collected. It is not an unconditional skip.
        assert_eq!(super::test_activation::never_runs(&test), None);
        let sibling = "\n\ndef test_active():\n    assert price(2) == 6\n";
        assert_eq!(controlled(&(source + sibling)), vec![true, false]);
    }
}

#[test]
fn forwarding_identity_and_ambiguous_decorators_keep_the_existing_reading() {
    let stub = "def wrap(fn):\n    def inner():\n        pass\n    return inner\n";
    let test = "\n@wrap\ndef test_price():\n    assert price(2) == 6\n";
    for prefix in [
        stub.replace("pass", "return fn()"),
        stub.replace("return inner", "return fn"),
        stub.replace("inner()", "inner(value=fn())"),
        stub.replace("inner()", "inner() -> fn()"),
        stub.replace("def inner", "@register(fn)\n    def inner"),
        format!("@register\n{stub}"),
        format!("{stub}\nif enabled:\n    wrap = lambda fn: fn\n"),
        format!("{stub}\nfrom other import wrap\n"),
        "from helpers import wrap\n".to_string(),
        "def wrap(fn):\n    return fn\n".to_string(),
    ] {
        assert_eq!(
            controlled(&format!("{prefix}{test}")),
            vec![false],
            "{prefix}"
        );
    }
    for decorator in ["@wrap()", "@module.wrap", "@other\n@wrap", "@other"] {
        let source = format!("{stub}{}", test.replace("@wrap", decorator));
        assert_eq!(controlled(&source), vec![false], "{decorator}");
    }
}

#[test]
fn a_skip_mark_behind_a_module_name_controls_the_tests_it_decorates() {
    for (alias, decorator) in [
        ("needs = pytest.mark.skipif(not HAS, reason='no')", "@needs"),
        ("needs = pytest.mark.skip(reason='no')", "@needs"),
        ("needs = pytest.mark.skip", "@needs"),
        ("needs = pytest.mark.xfail(reason='no')", "@needs"),
        ("needs = unittest.skip('slow')", "@needs"),
        ("needs = unittest.skipUnless(HAS, 'no')", "@needs"),
    ] {
        let source = format!(
            "import pytest\nimport unittest\n{alias}\n\n\n{decorator}\ndef test_a():\n    assert 1 == 1\n\n\ndef test_b():\n    assert 2 == 2\n"
        );
        assert_eq!(controlled(&source), vec![true, false], "{alias}");
    }
}

#[test]
fn a_named_skip_mark_on_a_class_method_or_pytestmark_controls_its_tests() {
    let header = "import pytest\nneeds = pytest.mark.skipif(not HAS, reason='no')\n\n\n";
    // On the class: both methods. On one method: that method only.
    assert_eq!(
        controlled(&format!(
            "{header}@needs\nclass TestP:\n    def test_a(self):\n        assert 1 == 1\n\n    def test_b(self):\n        assert 2 == 2\n\n\ndef test_c():\n    assert 3 == 3\n"
        )),
        vec![true, true, false]
    );
    assert_eq!(
        controlled(&format!(
            "{header}class TestP:\n    @needs\n    def test_a(self):\n        assert 1 == 1\n\n    def test_b(self):\n        assert 2 == 2\n"
        )),
        vec![true, false]
    );
    // Module `pytestmark` naming the alias, alone or in a list.
    for mark in [
        "pytestmark = needs",
        "pytestmark = [needs]",
        "pytestmark = (needs,)",
    ] {
        assert_eq!(
            controlled(&format!(
                "{header}{mark}\n\n\ndef test_a():\n    assert 1 == 1\n\n\ndef test_b():\n    assert 2 == 2\n"
            )),
            vec![true, true],
            "{mark}"
        );
    }
    // A class-body `pytestmark`, inline or through the alias, controls that class only.
    for mark in [
        "pytestmark = pytest.mark.skip(reason='no')",
        "pytestmark = [pytest.mark.skipif(not HAS, reason='no')]",
        "pytestmark = needs",
    ] {
        assert_eq!(
            controlled(&format!(
                "{header}class TestP:\n    {mark}\n\n    def test_a(self):\n        assert 1 == 1\n\n\nclass TestQ:\n    def test_b(self):\n        assert 2 == 2\n"
            )),
            vec![true, false],
            "{mark}"
        );
    }
}

#[test]
fn class_marks_follow_local_bases_without_leaking_to_siblings() {
    for base in [
        "class Base:\n    pytestmark = pytest.mark.skip(reason='offline')",
        "class Base:\n    pytestmark = [needs]",
        "@needs\nclass Base:\n    pass",
    ] {
        let source = format!(
            "import pytest\nneeds = pytest.mark.skipif(True, reason='offline')\n\n{base}\n\nclass Left(Base): pass\nclass Right(Base): pass\nclass TestPrice(Left, Right):\n    pytestmark = []\n    def test_price(self):\n        assert 1 == 1\n\nclass TestOther:\n    def test_live(self):\n        assert 2 == 2\n"
        );
        assert_eq!(controlled(&source), vec![true, false], "{base}");
    }
    let inherited = "import pytest\nclass Base:\n    pytestmark = pytest.mark.skip(reason='offline')\n    def test_price(self):\n        assert 1 == 1\n\nclass TestPrice(Base): pass\n";
    assert_eq!(
        activation_control(&first(inherited)),
        Some("pytest.mark.skip")
    );
}

#[test]
fn inert_or_rebound_base_marks_do_not_skip_a_live_subclass() {
    for declaration in [
        "class Base:\n    pytestmark = pytest.mark.skipif(False, reason='online')",
        "class Base:\n    pytestmark = needs\nBase = object",
        "class Base:\n    pytestmark = needs\nclass Base: pass",
        "class Base:\n    pytestmark = needs\nBase.pytestmark = []",
        "class Base:\n    pytestmark = needs\n    pytestmark = []",
        "class Base:\n    needs = pytest.mark.slow\n    pytestmark = needs",
    ] {
        let source = format!(
            "import pytest\nneeds = pytest.mark.skip(reason='offline')\n{declaration}\nclass TestPrice(Base):\n    def test_price(self):\n        assert 1 == 1\n"
        );
        assert_eq!(controlled(&source), vec![false], "{declaration}");
    }
}

#[test]
fn a_name_that_is_not_one_skip_mark_controls_nothing() {
    for alias in [
        // Not a skip mark.
        "needs = pytest.mark.slow",
        "needs = pytest.mark.parametrize('n', [1])",
        "needs = functools.wraps(helper)",
        // A literal condition that never triggers.
        "needs = pytest.mark.skipif(False, reason='no')",
        // Bound twice: which mark the decorator names is not established.
        "needs = pytest.mark.skip(reason='no')\nneeds = pytest.mark.slow",
        "needs = pytest.mark.slow\nif HAS:\n    needs = pytest.mark.skip(reason='no')",
        // Not a plain single-name binding.
        "needs, other = pytest.mark.skip, pytest.mark.slow",
        "marks.needs = pytest.mark.skip(reason='no')",
    ] {
        let source = format!(
            "import functools\nimport pytest\n{alias}\n\n\n@needs\ndef test_a():\n    assert 1 == 1\n"
        );
        assert_eq!(controlled(&source), vec![false], "{alias}");
    }
    // A class-body `pytestmark` that is not a skip mark.
    assert_eq!(
        controlled(
            "import pytest\n\n\nclass TestP:\n    pytestmark = pytest.mark.slow\n\n    def test_a(self):\n        assert 1 == 1\n"
        ),
        vec![false]
    );
}

#[test]
fn given_a_guarded_or_unrelated_module_statement_then_no_test_is_controlled() {
    for header in [
        "import pytest\nif False:\n    pytest.importorskip('no_such_module')\n",
        "import pytest\npytest.skip('no')\n",
        "import pytest\npytestmark = pytest.mark.usefixtures('db')\n",
        "import pytest\npytestmark = pytest.mark.slow\n",
    ] {
        let source = format!("{header}\n\ndef test_a():\n    assert 1 == 1\n");
        let tests = parse(&source);
        assert_eq!(tests.len(), 1, "{header}");
        assert_eq!(activation_control(&tests[0]), None, "{header}");
    }
}

/// A boolean-literal condition that never triggers the skip leaves the test
/// running (`skipif(False)`); every other condition is evaluated at collection
/// time and keeps the control.
#[test]
fn given_a_skip_condition_that_is_a_inert_literal_then_the_test_is_not_controlled() {
    for (decorator, controlled) in [
        ("pytest.mark.skipif(False, reason='never')", false),
        ("pytest.mark.skipif(condition=False, reason='never')", false),
        ("pytest.mark.xfail(False, reason='never')", false),
        ("pytest.mark.skipif(True, reason='always')", true),
        (
            "pytest.mark.skipif(sys.platform == 'win32', reason='os')",
            true,
        ),
        ("pytest.mark.skipif(DISABLED, reason='flag')", true),
        ("pytest.mark.skipif('False', reason='string')", true),
        ("pytest.mark.skipif(not False, reason='expr')", true),
        ("pytest.mark.skip(reason='always')", true),
        ("pytest.mark.xfail(reason='unconditional')", true),
        ("pytest.mark.xfail(True, reason='always')", true),
        // The runner rejects a boolean condition without a string reason, so the
        // body never runs; a second positional is a condition, not a reason; a
        // `condition=` keyword overrides the positional one.
        ("pytest.mark.skipif(False)", true),
        ("pytest.mark.skipif(condition=False)", true),
        ("pytest.mark.skipif(False, reason=None)", true),
        ("pytest.mark.skipif(False, 'never')", true),
        ("pytest.mark.skipif(False, True, reason='r')", true),
        (
            "pytest.mark.skipif(False, sys.platform == 'win32', reason='r')",
            true,
        ),
        (
            "pytest.mark.skipif(False, reason='r', condition=True)",
            true,
        ),
        ("pytest.mark.xfail(False)", true),
        ("pytest.mark.xfail(False, run=False)", true),
        ("pytest.mark.xfail(False, True, reason='r')", true),
        ("pytest.mark.skipif(*FLAGS, reason='r')", true),
    ] {
        let source = format!(
            "import pytest\nimport sys\n\n@{decorator}\ndef test_x():\n    assert 1 == 1\n"
        );
        assert_eq!(
            activation_control(&first(&source)).is_some(),
            controlled,
            "{decorator}"
        );
    }
    for (decorator, controlled) in [
        ("unittest.skipIf(False, 'never')", false),
        ("unittest.skipUnless(True, 'never')", false),
        ("unittest.skipIf(False, reason='never')", false),
        ("unittest.skipIf(False)", true),
        ("unittest.skipIf(False, 'never', 'extra')", true),
        ("unittest.skipIf(True, 'always')", true),
        ("unittest.skipUnless(False, 'always')", true),
    ] {
        let source = format!(
            "import unittest\n\nclass T(unittest.TestCase):\n    @{decorator}\n    def test_x(self):\n        self.assertEqual(1, 1)\n"
        );
        assert_eq!(
            activation_control(&first(&source)).is_some(),
            controlled,
            "{decorator}"
        );
    }
}

#[test]
fn given_an_inert_skip_on_a_module_mark_then_the_file_stays_active() {
    let inert = "import pytest\npytestmark = pytest.mark.skipif(False, reason='never')\n\n\ndef test_a():\n    assert 1 == 1\n";
    assert_eq!(activation_control(&first(inert)), None);
    let live = "import pytest\npytestmark = [pytest.mark.skipif(False, reason='never'), pytest.mark.skip(reason='no')]\n\n\ndef test_a():\n    assert 1 == 1\n";
    assert!(activation_control(&first(live)).is_some());
}

/// `importorskip` of a module every interpreter ships never skips; an
/// installable module, a `minversion` or a `reason` is a real collection-time
/// check and keeps the control.
#[test]
fn given_importorskip_of_an_always_present_module_then_the_file_stays_active() {
    for (header, controlled) in [
        ("import pytest\npytest.importorskip('json')\n", false),
        ("import pytest\npytest.importorskip(\"math\")\n", false),
        (
            "from pytest import importorskip\nimportorskip('re')\n",
            false,
        ),
        ("import pytest\npytest.importorskip('numpy')\n", true),
        ("import pytest\nnp = pytest.importorskip('numpy')\n", true),
        ("import pytest\nj = pytest.importorskip('json')\n", false),
        (
            "import pytest\npytest.importorskip('json', minversion='99')\n",
            true,
        ),
        (
            "import pytest\npytest.importorskip('json', reason='x')\n",
            true,
        ),
        ("import pytest\npytest.importorskip(name)\n", true),
        ("import pytest\npytest.importorskip('tkinter')\n", true),
    ] {
        let source = format!("{header}\n\ndef test_a():\n    assert 1 == 1\n");
        assert_eq!(
            activation_control(&first(&source)).is_some(),
            controlled,
            "{header}"
        );
    }
}

#[test]
fn given_a_loop_over_an_empty_literal_then_its_assert_is_not_read() {
    assert_eq!(
        assertion_count("    for i in []:\n        assert f(i) == 21\n"),
        0
    );
    assert_eq!(
        assertion_count("    for i in [1]:\n        assert f(i) == 21\n"),
        1
    );
}

#[test]
fn given_a_definite_exit_before_an_assert_then_the_assert_is_not_read() {
    for exit in [
        "return",
        "raise RuntimeError('x')",
        "pytest.skip('no')",
        "pytest.fail('no')",
        "pytest.exit('no')",
        "pytest.xfail('no')",
        "os._exit(0)",
        "sys.exit(0)",
        "exit()",
        "self.skipTest('x')",
    ] {
        assert_eq!(
            assertion_count(&format!("    {exit}\n    assert f(3) == 21\n")),
            0,
            "{exit}"
        );
    }
    assert_eq!(assertion_count("    assert f(3) == 21\n    return\n"), 1);
}

#[test]
fn given_a_conditional_or_nested_exit_then_a_later_assert_is_still_read() {
    // (body, assertions read): `pytest.raises` is itself an exception assertion.
    for (body, expected) in [
        ("    if f(1):\n        return\n    assert f(3) == 21\n", 1),
        (
            "    with pytest.raises(SystemExit):\n        sys.exit(0)\n    assert f(3) == 21\n",
            2,
        ),
        (
            "    try:\n        sys.exit(0)\n    except SystemExit:\n        pass\n    assert f(3) == 21\n",
            1,
        ),
    ] {
        assert_eq!(assertion_count(body), expected, "{body}");
    }
}

#[test]
fn given_a_later_binding_of_a_test_name_then_the_earlier_definition_is_controlled() {
    for source in [
        "def test_p():\n    assert f(3) == 6\n\n\ndef test_p():\n    assert True\n",
        "def test_p():\n    assert f(3) == 6\n\n\ntest_p = None\n",
        "def test_p():\n    assert f(3) == 6\n\n\ndef test_q():\n    assert True\n\n\ntest_p = test_q\n",
        "class TestP:\n    def test_a(self):\n        assert f(3) == 6\n\n    def test_a(self):\n        assert True\n",
        "import unittest\n\n\nclass T(unittest.TestCase):\n    def test_a(self):\n        self.assertEqual(f(3), 6)\n\n    def test_a(self):\n        pass\n",
        "def test_p():\n    assert f(3) == 6\n\n\ndel test_p\n",
        "def test_p():\n    assert f(3) == 6\n\n\nfor test_p in [1]:\n    pass\n",
        "def test_p():\n    assert f(3) == 6\n\n\nwith open('x') as test_p:\n    pass\n",
        "def test_p():\n    assert f(3) == 6\n\n\ntest_p = make_test_p_helper()\n",
        // A quoted spelling is not a read of the earlier definition.
        "def test_p():\n    assert f(3) == 6\n\n\ntest_p = factory('test_p')\n",
        "def test_p():\n    assert f(3) == 6\n\n\nfrom other import test_p\n",
        "def test_p():\n    assert f(3) == 6\n\n\nfrom other import helper as test_p\n",
        "def test_p():\n    assert f(3) == 6\n\n\nimport other as test_p\n",
        "def test_p():\n    assert f(3) == 6\n\n\nimport test_p.sub\n",
        "def test_p():\n    assert f(3) == 6\n\n\n*test_p, = []\n",
    ] {
        let tests = parse(&format!("from m import f\n\n{source}"));
        assert!(activation_control(&tests[0]).is_some(), "{source}");
    }
}

#[test]
fn given_distinct_or_wrapping_bindings_then_no_test_is_shadowed() {
    for source in [
        "def test_p():\n    assert f(3) == 6\n\n\ndef test_q():\n    assert f(3) == 6\n",
        "def test_p():\n    assert f(3) == 6\n\n\ntest_p = pytest.mark.slow(test_p)\n",
        "def test_p():\n    assert f(3) == 6\n\n\nhelper = None\n",
        "def test_p():\n    assert f(3) == 6\n\n\ntest_p = wrap(test_p)\n",
        "def test_p():\n    assert f(3) == 6\n\n\nfor test_p in [test_p]:\n    pass\n",
        "def test_p():\n    assert f(3) == 6\n\n\nwith test_p() as test_p:\n    pass\n",
        "def test_p():\n    assert f(3) == 6\n\n\ndel other\n",
        // An empty literal iterable never rebinds the target.
        "def test_p():\n    assert f(3) == 6\n\n\nfor test_p in []:\n    pass\n",
        "def test_p():\n    assert f(3) == 6\n\n\nimport other\n",
        "class TestP:\n    def test_a(self):\n        assert f(3) == 6\n\n\nclass TestP(TestP):\n    pass\n",
    ] {
        let tests = parse(&format!("import pytest\nfrom m import f\n\n{source}"));
        assert!(
            tests.iter().all(|test| activation_control(test).is_none()),
            "{source}"
        );
    }
}

#[test]
fn ordered_handler_reraise_before_broad_swallow_keeps_assertion() {
    assert_eq!(
        assertion_count(
            "    try:\n        assert f(2) == 4\n    except AssertionError:\n        raise\n    except Exception:\n        pass\n"
        ),
        1,
        "the first matching handler re-raises; the later swallower never runs"
    );
}

#[test]
fn ordered_handler_first_match_controls_swallowing() {
    for (handlers, expected) in [
        (
            "except Exception:\n        pass\n    except AssertionError:\n        raise",
            0,
        ),
        (
            "except ValueError:\n        raise\n    except AssertionError:\n        raise\n    except Exception:\n        pass",
            1,
        ),
        (
            "except (ValueError, TypeError):\n        raise\n    except Exception:\n        pass",
            0,
        ),
        ("except ValueError:\n        pass", 1),
        (
            "except ():\n        pass\n    except AssertionError:\n        raise\n    except:\n        pass",
            1,
        ),
        (
            "except (ValueError, AssertionError):\n        raise\n    except Exception:\n        pass",
            1,
        ),
        (
            "except* AssertionError:\n        raise\n    except* Exception:\n        pass",
            1,
        ),
    ] {
        assert_eq!(
            assertion_count(&format!(
                "    try:\n        assert f(2) == 4\n    {handlers}\n"
            )),
            expected,
            "{handlers}"
        );
    }
}

#[test]
fn ordered_handler_unknown_types_keep_an_unresolved_assertion() {
    for kind in [
        "ProjectError",
        "project.Error",
        "choose_error()",
        "(ValueError, ProjectError)",
        "(AssertionError, ProjectError)",
        "((AssertionError,),)",
    ] {
        let test = first(&format!(
            "from m import f\ndef test_x():\n    try:\n        assert f(2) == 4\n    except {kind}:\n        raise\n    except Exception:\n        pass\n"
        ));
        assert_eq!(test.assertions.len(), 1, "{kind}");
        assert_eq!(
            test.assertions[0].oracle_strength,
            crate::domain::OracleStrength::Unknown,
            "{kind}"
        );
        assert_eq!(
            test.assertion_admission,
            super::admission::PythonAssertionAdmission::Unresolved,
            "{kind}"
        );
    }
    // A later unknown handler cannot affect an earlier definite match.
    assert_eq!(
        assertion_count(
            "    try:\n        assert f(2) == 4\n    except AssertionError:\n        pass\n    except ProjectError:\n        raise\n"
        ),
        0
    );
}

#[test]
fn ordered_handler_rebound_names_do_not_establish_a_match_or_nonmatch() {
    for (header, parameters, prefix, kind) in [
        ("ValueError = AssertionError\n", "", "", "ValueError"),
        ("class ValueError(Exception): pass\n", "", "", "ValueError"),
        ("from project import ValueError\n", "", "", "ValueError"),
        ("", "ValueError", "", "ValueError"),
        ("", "", "    ValueError = AssertionError\n", "ValueError"),
        (
            "",
            "",
            "    try:\n        pass\n    except Exception as ValueError:\n        pass\n",
            "ValueError",
        ),
        (
            "def replace():\n    global ValueError\n    ValueError = AssertionError\n",
            "",
            "",
            "ValueError",
        ),
        ("from project import *\n", "", "", "ValueError"),
        (
            "globals()['ValueError'] = AssertionError\n",
            "",
            "",
            "ValueError",
        ),
        (
            "__builtins__['ValueError'] = AssertionError\n",
            "",
            "",
            "ValueError",
        ),
        (
            "helper.__globals__['ValueError'] = AssertionError\n",
            "",
            "",
            "ValueError",
        ),
        (
            "frame.f_builtins['ValueError'] = AssertionError\n",
            "",
            "",
            "ValueError",
        ),
        (
            "if (ValueError := AssertionError): pass\n",
            "",
            "",
            "ValueError",
        ),
        (
            "match obj:\n    case ValueError: pass\n",
            "",
            "",
            "ValueError",
        ),
        ("Exception = ValueError\n", "", "", "Exception"),
        (
            "import builtins\nbuiltins.AssertionError = ValueError\n",
            "",
            "",
            "builtins.AssertionError",
        ),
        (
            "import builtins\nbuiltins = project\n",
            "",
            "",
            "builtins.AssertionError",
        ),
        (
            "import builtins\nalias = builtins\n",
            "",
            "",
            "AssertionError",
        ),
        ("", "", "", "builtins.AssertionError"),
    ] {
        let source = format!(
            "from m import f\n{header}\ndef test_x({parameters}):\n{prefix}    try:\n        assert f(2) == 4\n    except {kind}:\n        raise\n    except Exception:\n        pass\n"
        );
        let test = first(&source);
        assert_eq!(test.assertions.len(), 1, "{source}");
        assert_eq!(
            test.assertions[0].oracle_strength,
            crate::domain::OracleStrength::Unknown,
            "{source}"
        );
    }
}

#[test]
fn ordered_handler_qualified_builtin_requires_its_unmodified_import() {
    for (handler, expected) in [("raise", 1), ("pass", 0)] {
        let source = format!(
            "import builtins\nfrom m import f\ndef test_x():\n    try:\n        assert f(2) == 4\n    except builtins.AssertionError:\n        {handler}\n    except Exception:\n        pass\n"
        );
        assert_eq!(first(&source).assertions.len(), expected, "{source}");
    }
}

#[test]
fn ordered_handler_classification_distinguishes_reraise_swallow_and_unknown() -> Result<(), String>
{
    use crate::domain::ExposureClass;
    let file = Path::new("m.py");
    let source = "def f(x):\n    return x * 2\n";
    let owners = super::owners_tests::extract_owners(file, source);
    assert_eq!(owners.iter().filter(|owner| owner.name == "f").count(), 1);
    for (kind, body, expected) in [
        ("AssertionError", "raise", ExposureClass::Exposed),
        ("AssertionError", "pass", ExposureClass::WeaklyExposed),
        ("ProjectError", "raise", ExposureClass::StaticUnknown),
        ("ProjectError", "pass", ExposureClass::StaticUnknown),
    ] {
        let tests = parse(&format!(
            "from m import f\ndef test_x():\n    try:\n        assert f(2) == 4\n    except {kind}:\n        {body}\n    except Exception:\n        pass\n"
        ));
        assert_eq!(tests.len(), 1);
        let finding = super::classify::classify_change_with_source(
            file,
            2,
            "    return x * 2",
            Some("    return x * 3"),
            &owners,
            &tests,
            Some(source),
        )
        .ok_or("fixture must classify its changed return")?;
        assert_eq!(finding.class, expected, "{kind}: {body}: {finding:?}");
    }
    Ok(())
}

fn strong_exact_count(imports: &str, body: &str) -> usize {
    first(&format!(
        "{imports}from m import f\n\ndef test_x():\n{body}"
    ))
    .assertions
    .iter()
    .filter(|assertion| {
        assertion.oracle_kind == OracleKind::ExactValue
            && assertion.oracle_strength == OracleStrength::Strong
    })
    .count()
}

#[test]
fn given_a_with_that_swallows_assertion_errors_when_it_wraps_an_assert_then_no_strong_oracle_is_read()
 {
    // #17971: the assert cannot fail under suppress, and must fail under raises.
    for (imports, header) in [
        (
            "import contextlib\n",
            "    with contextlib.suppress(AssertionError):\n",
        ),
        (
            "from contextlib import suppress\n",
            "    with suppress(ValueError, AssertionError):\n",
        ),
        (
            "import pytest\n",
            "    with pytest.raises(AssertionError):\n",
        ),
        ("import pytest\n", "    with pytest.raises(Exception):\n"),
        (
            "import unittest\n",
            "    with self.assertRaises(BaseException):\n",
        ),
    ] {
        let body = format!("{header}        assert f(3) == 21\n");
        assert_eq!(strong_exact_count(imports, &body), 0, "{header}");
    }
}

#[test]
fn given_a_with_whose_exception_type_is_unbounded_when_it_wraps_an_assert_then_it_is_not_strong() {
    let body = "    with pytest.raises(make_error()):\n        assert f(3) == 21\n";
    assert_eq!(strong_exact_count("import pytest\n", body), 0);
}

#[test]
fn given_a_with_that_cannot_swallow_assertion_errors_then_the_assert_stays_strong() {
    for (imports, header) in [
        ("", "    with open('x') as handle:\n"),
        (
            "import contextlib\n",
            "    with contextlib.suppress(KeyError):\n",
        ),
        ("import pytest\n", "    with pytest.raises(KeyError):\n"),
    ] {
        let body = format!("{header}        assert f(3) == 21\n");
        assert_eq!(strong_exact_count(imports, &body), 1, "{header}");
    }
    assert_eq!(strong_exact_count("", "    assert f(3) == 21\n"), 1);
}

#[test]
fn given_a_raises_block_when_an_assert_follows_the_raising_statement_then_it_is_not_read() {
    // #17971: `1 / 0` raises, so the assert after it never runs.
    let after =
        "    with pytest.raises(ZeroDivisionError):\n        1 / 0\n        assert f(3) == 21\n";
    assert_eq!(strong_exact_count("import pytest\n", after), 0);
    // #18162 carry-over: a trailing non-raising statement does not move the
    // raise to the end of the block.
    let trailing = "    with pytest.raises(ZeroDivisionError):\n        1 / 0\n        assert f(3) == 21\n        pass\n";
    assert_eq!(strong_exact_count("import pytest\n", trailing), 0);
    // A statement that cannot raise does not end the live prefix.
    let before = "    with pytest.raises(ZeroDivisionError):\n        value = 3\n        assert f(3) == 21\n        1 / 0\n";
    assert_eq!(strong_exact_count("import pytest\n", before), 1);
}

#[test]
fn given_a_raises_block_when_the_first_raising_statement_is_compound_then_its_asserts_are_not_read()
{
    // #17971 review: a raise nested in the first compound statement ends the
    // block there, so the assert after it in the same body never runs.
    for body in [
        "        if True:\n            1 / 0\n            assert f(3) == 21\n",
        "        with open('x'):\n            1 / 0\n            assert f(3) == 21\n",
        "        try:\n            1 / 0\n            assert f(3) == 21\n        finally:\n            pass\n",
        "        for _ in range(1):\n            1 / 0\n            assert f(3) == 21\n",
    ] {
        let source = format!("    with pytest.raises(ZeroDivisionError):\n{body}");
        assert_eq!(strong_exact_count("import pytest\n", &source), 0, "{body}");
    }
}

#[test]
fn given_a_raises_block_when_a_binding_can_raise_then_it_ends_the_read_prefix() {
    // `d[5] = 1` can raise IndexError and `x = y` can raise NameError.
    for line in [
        "        d[5] = 1\n",
        "        x = y\n",
        "        x: int = y\n",
    ] {
        let source =
            format!("    with pytest.raises(IndexError):\n{line}        assert f(3) == 21\n");
        assert_eq!(strong_exact_count("import pytest\n", &source), 0, "{line}");
    }
    let literal = "    with pytest.raises(IndexError):\n        x = 3\n        y: int = 4\n        assert f(3) == 21\n";
    assert_eq!(strong_exact_count("import pytest\n", literal), 1);
}

#[test]
fn given_a_suppress_block_when_an_assert_follows_a_raising_statement_then_it_is_not_read() {
    // #17971 review: a suppressed raise leaves the block, so the assert after
    // `1 / 0` or a call never runs.
    for line in ["        1 / 0\n", "        g()\n"] {
        let source = format!(
            "    with contextlib.suppress(ZeroDivisionError):\n{line}        assert f(3) == 21\n"
        );
        assert_eq!(
            strong_exact_count("import contextlib\n", &source),
            0,
            "{line}"
        );
    }
}

#[test]
fn given_a_suppress_spelling_then_its_import_binding_decides_the_credit() {
    // #17971 review: the binding, not the spelling, says what swallows.
    let wrapped = |header: &str| format!("{header}        assert f(3) == 21\n");
    // `suppress as quiet` swallows under another name.
    let quiet = wrapped("    with quiet(AssertionError):\n");
    assert_eq!(
        strong_exact_count("from contextlib import suppress as quiet\n", &quiet),
        0
    );
    // An aliased module still names `contextlib.suppress`; a KeyError catch
    // cannot swallow the assert.
    let aliased = wrapped("    with cl.suppress(KeyError):\n");
    assert_eq!(strong_exact_count("import contextlib as cl\n", &aliased), 1);
    // `nullcontext as suppress` lets the failure out: the assert is kept, not
    // dropped as swallowed, but no binding proves which object it is.
    for imports in [
        "from contextlib import nullcontext as suppress\n",
        "from mylib import suppress\n",
        "from contextlib import suppress\nsuppress = make_manager()\n",
    ] {
        let test = first(&format!(
            "{imports}from m import f\n\ndef test_x():\n{}",
            wrapped("    with suppress(AssertionError):\n")
        ));
        assert_eq!(test.assertions.len(), 1, "{imports}");
        assert_eq!(
            test.assertions[0].oracle_strength,
            OracleStrength::Unknown,
            "{imports}"
        );
    }
}

#[test]
fn given_an_aliased_or_prebuilt_suppress_manager_then_the_assert_is_not_strong() {
    // #17971 third review: aliases through assignments, a subclass, and a
    // manager built before the `with` keep the body assert below strong.
    for (prelude, header) in [
        (
            "from contextlib import suppress\ns = suppress\nt = s\n",
            "    with t(AssertionError):\n",
        ),
        (
            "import contextlib\nclass Quiet(contextlib.suppress):\n    pass\n",
            "    with Quiet(AssertionError):\n",
        ),
        (
            "from contextlib import suppress\ncm = suppress(AssertionError)\n",
            "    with cm:\n",
        ),
    ] {
        let test = first(&format!(
            "{prelude}from m import f\n\ndef test_x():\n{header}        assert f(3) == 21\n"
        ));
        assert_eq!(test.assertions.len(), 1, "{prelude}");
        assert_eq!(
            test.assertions[0].oracle_strength,
            OracleStrength::Unknown,
            "{prelude}"
        );
    }
    // An ordinary prebuilt manager keeps full credit.
    assert_eq!(
        strong_exact_count(
            "import threading\nlock = threading.Lock()\n",
            "    with lock:\n        assert f(3) == 21\n"
        ),
        1
    );
}

#[test]
fn decorators_use_imports_that_reached_the_definition() {
    let extract = |imports: &str| {
        first(&format!(
            "{imports}\n@guarded_mark.skip(reason='blocked')\ndef test_fee():\n    assert fee(10) == 30\n"
        ))
    };
    for imports in [
        "if True:\n    from pytest import mark as guarded_mark",
        "if False:\n    pass\nelse:\n    from pytest import mark as guarded_mark",
        "try:\n    from pytest import mark as guarded_mark\nexcept ImportError:\n    raise",
        "from pytest import mark as guarded_mark\nif True:\n    from custom import marks as other\n    x = 1",
        "from pytest import mark as guarded_mark\nif False:\n    import custom as guarded_mark\n    x = 1",
        "import pytest\nfrom pytest import mark as guarded_mark\nif True:\n    from functools import wraps as guarded_mark\nguarded_mark = pytest.mark",
        "if True:\n    from pytest import mark as guarded_mark\ntry:\n    import optional\nexcept ImportError:\n    guarded_mark = Running()",
        "if True:\n    from pytest import mark as guarded_mark\nif enabled:\n    guarded_mark = Running()",
        "try:\n    from pytest import mark as guarded_mark\n    import optional_dependency\nexcept ImportError:\n    pass",
    ] {
        assert!(activation_control(&extract(imports)).is_some(), "{imports}");
    }
    for imports in [
        "from custom import marks as guarded_mark\nif False:\n    from pytest import mark as guarded_mark",
        "from custom import marks as guarded_mark\nif enabled:\n    from pytest import mark as guarded_mark",
        "try:\n    from pytest import mark as guarded_mark\nexcept ImportError:\n    from custom import marks as guarded_mark",
        "try:\n    import optional_dependency\n    from pytest import mark as guarded_mark\nexcept ImportError:\n    pass",
        "try:\n    from pytest import mark as guarded_mark\n    import other as guarded_mark\nexcept ImportError:\n    pass",
        "try:\n    from .pytest import mark as guarded_mark\n    import optional_dependency\nexcept ImportError:\n    pass",
        "if True:\n    from pytest import mark as guarded_mark\n    guarded_mark = custom_mark",
        "from pytest import mark as guarded_mark\nif True:\n    from custom import marks as guarded_mark\n    x = 1",
        "from pytest import mark as guarded_mark\ntry:\n    x = 1\n    import custom as guarded_mark\nexcept ImportError:\n    raise",
        "if True:\n    from pytest import mark as guarded_mark\nfrom custom import marks as guarded_mark",
        "if True:\n    from pytest import mark as guarded_mark\nguarded_mark = Running()",
        "try:\n    from pytest import mark as guarded_mark\nexcept ImportError:\n    raise\nguarded_mark = Running()",
    ] {
        assert!(activation_control(&extract(imports)).is_none(), "{imports}");
    }
}

#[test]
fn an_optional_import_at_test_entry_withholds_only_that_tests_credit() {
    let module = "import pytest as pt\nfrom pytest import importorskip as optional\n";
    for (body, gated) in [
        ("pt.importorskip('optional_dep')", true),
        ("m = optional('optional_dep')", true),
        ("pt.importorskip('os')", false),
        ("pt.importorskip('os', reason='needs stdlib')", false),
        ("optional('pytest')", false),
        ("pt.importorskip('pytest', minversion='999')", true),
        ("optional('optional_dep', reason='needs dependency')", true),
        ("if False:\n        pt.importorskip('optional_dep')", false),
        (
            "assert answer() == 1\n    pt.importorskip('optional_dep')",
            false,
        ),
        ("pt = shim\n    pt.importorskip('optional_dep')", false),
    ] {
        let tests = parse(&format!(
            "{module}\ndef test_one():\n    {body}\n    assert answer() == 2\n\ndef test_control():\n    assert answer() == 2\n"
        ));
        assert_eq!(activation_control(&tests[0]).is_some(), gated, "{body}");
        assert!(activation_control(&tests[1]).is_none());
    }
    for declaration in ["pt = Shim()", "from shim import runner as pt"] {
        let test = first(&format!(
            "import pytest as pt\n{declaration}\ndef test_fee():\n    pt.importorskip('missing')\n    assert fee(10) == 30\n"
        ));
        assert!(activation_control(&test).is_none(), "{declaration}");
    }
}
