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
