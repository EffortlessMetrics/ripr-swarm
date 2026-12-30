#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for calls that raise before the changed line (#21846).
//!
//! Each shape has a row whose edit no test notices, which must read
//! `weakly_exposed`, and a twin whose tests fail on a broken line, which must
//! keep `exposed`. Both were checked with pytest on the broken line.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use super::raising_calls::ordering_raises;
use super::*;
use std::path::Path;

/// Classify the line of `owner` that holds `7` (the edit of `6`) against the
/// indented test `body`.
fn classify(owner: &str, body: &str) -> Result<ExposureClass, String> {
    classify_importing("size_of, other", owner, body)
}

fn classify_importing(names: &str, owner: &str, body: &str) -> Result<ExposureClass, String> {
    let index = owner
        .lines()
        .position(|line| line.contains('7'))
        .ok_or("owner has the edited line")?;
    let new_line = owner.lines().nth(index).ok_or("line")?;
    let head = format!("import pytest\nfrom src.m import {names}\n\n\n");
    let test = if body.contains("self.") {
        format!("{head}class TestF:\n    def test_f(self):\n{body}")
            .replace("\n    ", "\n        ")
            .replace("\n        def test_f", "\n    def test_f")
    } else {
        format!("{head}def test_f():\n{body}")
    };
    let owners = extract_owners(Path::new("src/m.py"), owner);
    let tests = extract_tests(Path::new("tests/test_m.py"), &test);
    classify_change_with_context(
        Path::new("src/m.py"),
        index + 1,
        new_line,
        Some(&new_line.replace('7', "6")),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

fn assert_class(owner: &str, body: &str, class: ExposureClass) -> Result<(), String> {
    assert_eq!(classify(owner, body)?, class, "{owner}\n{body}");
    Ok(())
}

const GUARDED: &str =
    "def size_of(size, top):\n    if size > top:\n        return 7\n    return size\n";

#[test]
fn a_call_whose_guard_comparison_raises_does_not_run_the_arm() -> Result<(), String> {
    for raising in [
        "    with pytest.raises(TypeError):\n        size_of('a', 5)\n",
        "    with pytest.raises(TypeError):\n        size_of(None, 5)\n",
        "    with pytest.raises(TypeError):\n        size_of(4, None)\n",
        "    pytest.raises(TypeError, size_of, 'a', 5)\n",
        "    self.assertRaises(TypeError, size_of, 'a', 5)\n",
        "    self.assertRaises(TypeError, size_of, 'a', 5); self.assertRaises(TypeError, size_of, None, 5)\n",
        "    self.assertRaisesRegex(TypeError, 'not supported', size_of, 'a', 5)\n",
    ] {
        let body = format!("{raising}    assert size_of(4, 5) == 4\n");
        assert_class(GUARDED, &body, ExposureClass::WeaklyExposed)?;
        let body = format!("{body}    assert size_of(9, 5) == 7\n");
        assert_class(GUARDED, &body, ExposureClass::Exposed)?;
    }
    Ok(())
}

#[test]
fn a_changed_line_that_can_raise_is_still_behind_a_raising_guard() -> Result<(), String> {
    let owner = GUARDED.replace("return 7", "return top + 7");
    let raises = "    with pytest.raises(TypeError):\n        size_of('a', 5)\n";
    assert_class(
        &owner,
        &format!("{raises}    assert size_of(4, 5) == 4\n"),
        ExposureClass::WeaklyExposed,
    )?;
    assert_class(
        &owner,
        &format!("{raises}    assert size_of(9, 5) == 12\n"),
        ExposureClass::Exposed,
    )
}

#[test]
fn a_call_that_raises_at_an_exit_or_chain_does_not_run_the_line_below() -> Result<(), String> {
    let raises = "    with pytest.raises(TypeError):\n        size_of('a')\n";
    for owner in [
        "def size_of(size):\n    if size > 3:\n        return 1\n    return 7\n",
        "def size_of(size):\n    if size > 3:\n        return 1\n    else:\n        return 7\n",
    ] {
        assert_class(
            owner,
            &format!("{raises}    assert size_of(9) == 1\n"),
            ExposureClass::WeaklyExposed,
        )?;
        assert_class(
            owner,
            &format!("{raises}    assert size_of(9) == 1\n    assert size_of(2) == 7\n"),
            ExposureClass::Exposed,
        )?;
    }
    Ok(())
}

/// Beside a raising call, every other call must be shown to leave at a loop,
/// `match` or `while` exit (#20142): a call only not shown to get past one
/// keeps the credit it had.
#[test]
fn a_raising_call_beside_a_loop_or_match_exit() -> Result<(), String> {
    let below = |exit: &str| {
        format!("def size_of(size, top):\n{exit}    if top > 3:\n        return 2\n    return 7\n")
    };
    let for_exit = below("    for item in size:\n        return item\n");
    let match_exit = below("    match size:\n        case 'a':\n            return 1\n");
    let while_exit =
        "def size_of(size, top):\n    while size > top:\n        return 1\n    return 7\n";
    let raises = |call: &str| format!("    with pytest.raises(TypeError):\n        {call}\n");
    for (owner, raising, leaving, passing) in [
        (
            for_exit.as_str(),
            "size_of([], 'x')",
            "size_of([1], 1) == 1",
            "size_of(list(''), 1) == 7",
        ),
        (
            match_exit.as_str(),
            "size_of('b', 'x')",
            "size_of('a', 1) == 1",
            "size_of('b', 1) == 7",
        ),
        (
            while_exit,
            "size_of('a', 5)",
            "size_of(9, 5) == 1",
            "size_of(4, 5) == 7",
        ),
    ] {
        let raising = raises(raising);
        assert_class(
            owner,
            &format!("{raising}    assert {leaving}\n"),
            ExposureClass::WeaklyExposed,
        )?;
        assert_class(
            owner,
            &format!("{raising}    assert {passing}\n"),
            ExposureClass::Exposed,
        )?;
    }
    Ok(())
}

#[test]
fn an_exit_whose_first_operand_is_false_raises_nothing() -> Result<(), String> {
    let owner =
        "def size_of(size, flag):\n    if flag and size > 3:\n        return 1\n    return 7\n";
    assert_class(
        owner,
        "    assert size_of('a', False) == 7\n    assert size_of(9, True) == 1\n",
        ExposureClass::Exposed,
    )
}

/// Only an ordering comparison shows where the call stopped. When the edited
/// line itself used to raise, the `raises` block is what notices the edit.
#[test]
fn a_raise_no_comparison_shows_keeps_credit() -> Result<(), String> {
    for line in ["return 7", "return int(text) + 7", "int(text); return 7"] {
        let owner = format!(
            "def size_of(text, strict=False):\n    if strict:\n        {line}\n    return text\n"
        );
        assert_class(
            &owner,
            "    with pytest.raises(ValueError):\n        size_of('bad', True)\n    assert size_of('3') == '3'\n",
            ExposureClass::Exposed,
        )?;
    }
    Ok(())
}

/// A call no row shows may enter the arm, so the finding keeps its credit.
#[test]
fn a_raising_call_beside_an_unread_path_keeps_credit() -> Result<(), String> {
    let raises = "    with pytest.raises(TypeError):\n        size_of('a', 5)\n";
    for unread in [
        "    size = size_of\n    assert size(9, 5) == 7\n",
        "    assert list(map(size_of, [9], [5])) == [7]\n",
        // Read, but by a weaker assertion of another test, which may notice.
        "\n\ndef test_larger():\n    assert size_of(9, 5)\n",
        "\n\ndef test_larger():\n    pytest.raises(ValueError, size_of, 9, 5)\n",
        "\n\ndef test_larger():\n    [pytest.raises(ValueError, size_of, 9, 5)]\n",
        "    self.assertRaisesRegex(TypeError, size_of, other, 9)\n",
        "\n\ndef test_larger():\n    pytest.raises(TypeError, other, 'size_of')\n    [pytest.raises(ValueError, size_of, 9, 5)]\n",
        "    assert size_of(4, 5) == 4\n\n\ndef larger(size):\n    return size_of(size, 5)\n\n\ndef test_larger():\n    assert larger(9) == 7\n",
    ] {
        assert_class(
            GUARDED,
            &format!("{raises}    assert size_of(4, 5) == 4\n{unread}"),
            ExposureClass::Exposed,
        )?;
    }
    // Another test that runs the line no more than these keeps nothing.
    assert_class(
        GUARDED,
        &format!(
            "{raises}    assert size_of(4, 5) == 4\n\n\ndef test_small():\n    assert size_of(3, 5)\n"
        ),
        ExposureClass::WeaklyExposed,
    )
}

/// The builtin `staticmethod` hands the arguments on; another object of that
/// name may convert them.
#[test]
fn a_decorator_that_only_borrows_the_name_staticmethod_keeps_credit() -> Result<(), String> {
    let body = "    with pytest.raises(TypeError):\n        size_of('a', 5)\n    assert size_of(4, 5) == 4\n";
    for (before, class) in [
        ("", ExposureClass::WeaklyExposed),
        (
            "from helpers import staticmethod\n\n\n",
            ExposureClass::Exposed,
        ),
        (
            "def staticmethod(call):\n    return lambda size, top: call(int(size, 16), top)\n\n\n",
            ExposureClass::Exposed,
        ),
    ] {
        assert_class(&format!("{before}@staticmethod\n{GUARDED}"), body, class)?;
    }
    Ok(())
}

/// A file may test another function of the module, unless that function can
/// lead back to the edited one.
#[test]
fn a_test_of_another_function_is_read_when_it_stays_apart() -> Result<(), String> {
    let body = "    with pytest.raises(TypeError):\n        size_of('a', 5)\n    assert size_of(4, 5) == 4\n\n\ndef test_other():\n    assert other(9) == 7\n";
    for (other, class) in [
        (
            "def other(size):\n    return size - 2\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "def other(size):\n    return size_of(size, 5)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    return TABLE['size'](size)\n\n\nTABLE = {'size': lambda size: size_of(size, 5)}\n",
            ExposureClass::Exposed,
        ),
        (
            "class Sizer:\n    def run(self, size):\n        return size_of(size, 5)\n\n\ndef other(size):\n    return Sizer().run(size)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    return other.__globals__['size_of'](size, 5)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    from service import run\n    return run(size)\n",
            ExposureClass::Exposed,
        ),
        (
            "from service import *\n\n\ndef other(size):\n    return run(size)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    return importlib.import_module('service').run(size)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    import math\n    return math.floor(size) - 2\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "def other(size):\n    return pkgutil.resolve_name('m.size_of')(size, 5)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    return globals()['size_' + 'of'](size, 5)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    return sys.modules[__name__].__dict__['size_' + 'of'](size, 5)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    return core.__dict__['size_' + 'of'](size, 5)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    return operator.attrgetter('size_' + 'of')(core)(size, 5)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    return operator.methodcaller('size_' + 'of', size, 5)(core)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    return dict(inspect.getmembers(core))['size_' + 'of'](size, 5)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    return runpy.run_path(__file__)['size_' + 'of'](size, 5)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    return sys._getframe().f_globals['size_' + 'of'](size, 5)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    return __builtins__['ev' + 'al']('size_' + 'of(size, 5)')\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    return logging.config.BaseConfigurator({}).resolve('m.size_' + 'of')(size, 5)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    call = pydoc.locate('m.size_' + 'of')\n    return call(size, 5)\n",
            ExposureClass::Exposed,
        ),
        (
            "def other(size):\n    return size - len(other.__name__) + 3\n",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        assert_class(&format!("{GUARDED}\n\n{other}"), body, class)?;
    }
    Ok(())
}

/// A function that calls the changed one is another way to it wherever a test
/// hands it on, not only where a test calls it.
#[test]
fn a_function_that_leads_to_the_owner_keeps_credit_as_a_value() -> Result<(), String> {
    let owner = format!(
        "\"\"\"size_of keeps to LIMIT.\"\"\"\n__all__ = ['size_of', 'other', 'LIMIT']\n\n\n{GUARDED}\n\ndef other(size):\n    return size_of(size, 5)\n\n\ndef run(step, size):\n    return step(size)\n\n\nLIMIT = 4\n"
    );
    let raises = "    with pytest.raises(TypeError):\n        size_of('a', 5)\n";
    for (more, class) in [
        ("assert run(other, 9) == 7", ExposureClass::Exposed),
        (
            "assert run(step=other, size=9) == 7",
            ExposureClass::Exposed,
        ),
        (
            "steps = [other]\n    assert steps[0](9) == 7",
            ExposureClass::Exposed,
        ),
        (
            "assert list(map(other, [9])) == [7]",
            ExposureClass::Exposed,
        ),
        ("assert run(abs, 9) == 9", ExposureClass::WeaklyExposed),
        ("assert LIMIT == 4", ExposureClass::WeaklyExposed),
    ] {
        let body =
            format!("{raises}    assert size_of(4, 5) == 4\n\n\ndef test_run():\n    {more}\n");
        let class_of = classify_importing("size_of, other, run, LIMIT", &owner, &body)?;
        assert_eq!(class_of, class, "{more}");
    }
    Ok(())
}

/// Without a `raises` block nothing shows that the call raised: a wrapper of
/// the same name may convert `'9'` first.
#[test]
fn an_unorderable_argument_that_is_not_expected_to_raise_keeps_credit() -> Result<(), String> {
    assert_class(
        GUARDED,
        "    assert size_of('9', 5) == 7\n    assert size_of(4, 5) == 4\n",
        ExposureClass::Exposed,
    )?;
    // A bare `raises` is not known to be pytest's.
    assert_class(
        GUARDED,
        "    with raises(TypeError):\n        size_of('a', 5)\n    assert size_of(4, 5) == 4\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn only_mixed_kinds_raise_when_ordered() {
    for (left, right) in [("'a'", "5"), ("5", "'a'"), ("None", "5"), ("None", "None")] {
        assert!(ordering_raises(left, ">", right), "{left} > {right}");
        assert!(!ordering_raises(left, "==", right), "{left} == {right}");
    }
    for (left, right) in [("True", "5"), ("1.5", "5"), ("'a'", "'b'"), ("limit", "5")] {
        assert!(!ordering_raises(left, "<=", right), "{left} <= {right}");
    }
}
