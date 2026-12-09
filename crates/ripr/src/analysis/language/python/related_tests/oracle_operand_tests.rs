#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::{exception_body_calls, oracle_operand_calls, oracle_operand_names};

#[test]
fn exception_body_call_is_read_after_the_assertion_item() {
    let item = "pytest.raises(ValueError, match=\"blank\")";
    for (body, expected) in [
        ("\nutils.sign(0)", true),
        ("\nvalue = 1\n        utils.sign(value)", true),
        ("\nwrap(utils.sign(0))", true),
        (
            "\nutils.sign(0)\nassert str(excinfo.value) == \"blank\"",
            true,
        ),
        ("\nutils.sign(\n            0\n        )", true),
        ("\nnote = \"lambda\"\n        utils.sign(0)", true),
        ("\nnote = 1  # lambda\n        utils.sign(0)", true),
        ("", false),
        // The rule 14 comparison runs after the error was raised.
        (
            "\nother(0)\nassert str(excinfo.value) == utils.sign(1)",
            false,
        ),
        (
            "\nother(0)\n        more(0)\nassert utils.sign(1) == str(excinfo.value)",
            false,
        ),
        // A triple-quoted string opened on an earlier line.
        (
            "\nnote = \"\"\"\n        utils.sign(0)\n        \"\"\"\n        other(0)",
            false,
        ),
        ("\nmyutils.sign(0)", false),
        ("\nother.utils.sign(0)", false),
        ("\nutils.signed(0)", false),
        ("\n# utils.sign(0)\nother(0)", false),
        ("\nother(\"utils.sign(0)\")", false),
        ("\ncheck = lambda: utils.sign(0)", false),
        ("\ndef check():\n    utils.sign(0)", false),
        ("\nasync def check():\n    utils.sign(0)", false),
        ("\nclass Check:\n    value = utils.sign(0)", false),
    ] {
        let gate = format!("{item}{body}");
        assert_eq!(
            exception_body_calls(&gate, item, None, "utils.sign"),
            expected,
            "{gate}"
        );
    }
    // The item's own arguments are not its body, and a gate text that
    // does not start with the item is not read.
    assert!(!exception_body_calls(
        "pytest.raises(ValueError, utils.sign(0))",
        "pytest.raises(ValueError, utils.sign(0))",
        None,
        "utils.sign"
    ));
    assert!(!exception_body_calls(
        "assert utils.sign(0) == 0",
        "assert utils.sign(0) == 0, \"message\"",
        None,
        "utils.sign"
    ));
}

#[test]
fn owner_call_or_local_must_be_an_asserted_operand() {
    for (text, expected) in [
        ("assert utils.sign(0) == 0", true),
        ("assert utils.sign(0)[\"k\"] == 0", true),
        ("self.assertEqual(utils.sign(0), 0)", true),
        ("assert always_true(utils.sign(0)) == True", false),
        ("self.assertTrue(always_true(utils.sign(0)))", false),
        ("assert myutils.sign(0) == 0", false),
        ("assert list(utils.sign(0)) == []", true),
        ("self.assertEqual(list(utils.sign(0)), [])", true),
        ("self.assertEqual(sorted(list(utils.sign(0))), [])", true),
        ("assert always_true(list(utils.sign(0))) == True", false),
        ("assert list(always_true(utils.sign(0))) == []", false),
        ("assert list(utils.sign(0), 1) == []", false),
        ("assert x.list(utils.sign(0)) == []", false),
        ("assert list(utils.sign(0),) == []", false),
        ("assert list(*utils.sign(0)) == []", false),
        ("assert sorted(utils.sign(0), reverse=True) == []", false),
        ("assert tuple(utils.sign(0), 1) == ()", false),
        ("assert set(utils.sign(0))", true),
        ("assert frozenset(utils.sign(0)) == frozenset()", true),
        ("assert list(utils.sign(0))[0] == 1", true),
    ] {
        assert_eq!(oracle_operand_calls(text, "utils.sign"), expected, "{text}");
    }
    for (text, expected) in [
        ("assert rate == 0.15", true),
        ("self.assertEqual(rate, 0.15)", true),
        ("assert always_true(rate)", false),
        ("assert self.rate == 0.15", false),
        ("assert rated == 0.15", false),
    ] {
        assert_eq!(oracle_operand_names(text, "rate"), expected, "{text}");
    }
}
