#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for a class beside the owner (#22099).
//!
//! Each blind row has a test that passes on every broken form of the edited
//! line, checked with pytest, and must read `weakly_exposed`. Each other row
//! has a test that fails on one, often through the class, and must keep
//! `exposed`.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const EDIT: &str = " == 2";
const CHECK: &str = "def check(first, second):\n    return bool(first or second == 2)\n";
const RUNNER: &str =
    "\n\nclass Runner:\n    def run_it(self, second):\n        return check(0, second)\n";
const BLIND: &str = "    assert check(1, 0) is True\n";

/// Classify the edit that adds `== 2` to a line of `module` against the test
/// files `tests`, each a list of imported names and an indented test body.
fn classify(module: &str, tests: &[(&str, &str)]) -> Result<ExposureClass, String> {
    classify_edit(module, (EDIT, ""), tests)
}

/// Classify the edit that puts `new` in the place of `old` in `module`, which
/// holds `new`.
fn classify_edit(
    module: &str,
    (new, old): (&str, &str),
    tests: &[(&str, &str)],
) -> Result<ExposureClass, String> {
    let index = module
        .lines()
        .position(|line| line.contains(new))
        .ok_or("module has the edited line")?;
    let new_line = module.lines().nth(index).ok_or("line")?;
    let owners = extract_owners(Path::new("src/m.py"), module);
    let tests: Vec<_> = tests
        .iter()
        .enumerate()
        .flat_map(|(at, (names, body))| {
            let file = format!("tests/test_{}.py", ["m", "other"][at]);
            let text = format!("from src.m import {names}\n\n\ndef test_f():\n{body}");
            extract_tests(Path::new(&file), &text)
        })
        .collect();
    classify_change_with_context(
        Path::new("src/m.py"),
        index + 1,
        new_line,
        Some(&new_line.replace(new, old)),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(module),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

fn assert_class(module: &str, tests: &[(&str, &str)], class: ExposureClass) -> Result<(), String> {
    assert_eq!(classify(module, tests)?, class, "{module}\n{tests:?}");
    Ok(())
}

#[test]
fn a_class_beside_the_function_hides_no_blind_test() -> Result<(), String> {
    for class in [
        "",
        "class Conf:\n    size = 3\n\n\n",
        "class Bad(ValueError):\n    pass\n\n\n",
        "import enum\n\n\nclass Kind(enum.Enum):\n    ONE = 1\n\n\n",
        "class Conf:\n    def __init__(self, size):\n        self.size = size\n\n\nMAIN = Conf(4)\n\n\n",
        "from dataclasses import dataclass\n\n\n@dataclass\nclass Conf:\n    size: int = 3\n\n\n",
    ] {
        let module = format!("{class}{CHECK}");
        assert_class(&module, &[("check", BLIND)], ExposureClass::WeaklyExposed)?;
        let read = format!("{BLIND}    assert check(0, 5) is False\n");
        assert_class(&module, &[("check", &read)], ExposureClass::Exposed)?;
    }
    // A class that calls the function runs nothing until a test uses it.
    let module = format!("{CHECK}{RUNNER}");
    assert_class(&module, &[("check", BLIND)], ExposureClass::WeaklyExposed)
}

#[test]
fn a_class_that_reaches_the_function_keeps_credit() -> Result<(), String> {
    let through = format!("{BLIND}    assert Runner().run_it(5) is False\n");
    let module = format!("{CHECK}{RUNNER}");
    assert_class(
        &module,
        &[("check, Runner", &through)],
        ExposureClass::Exposed,
    )?;
    // From another test file, whose calls no row holds.
    let other = "    assert Runner().run_it(5) is False\n";
    assert_class(
        &module,
        &[("check", BLIND), ("Runner", other)],
        ExposureClass::Exposed,
    )?;
    // The same through a star import, with or without a class (#21863).
    let star = "    assert (-Runner()).run_it(5) is False\n";
    let alias = "    judge = check\n    assert judge(0, 5) is False\n";
    for (module, other) in [(module.as_str(), star), (CHECK, alias)] {
        assert_class(
            module,
            &[("check", BLIND), ("*", other)],
            ExposureClass::Exposed,
        )?;
    }
    // A name only the module's `__getattr__` answers for.
    let lazy = format!("{CHECK}\n\ndef __getattr__(name):\n    return check(0, 5)\n");
    let through = format!("{BLIND}    assert lazy is False\n");
    assert_class(&lazy, &[("check, lazy", &through)], ExposureClass::Exposed)?;
    // Built while the module loads: a call, a decorator, a base class.
    let module = format!("{CHECK}{RUNNER}\n\nrunner = Runner()\n");
    let through = format!("{BLIND}    assert runner.run_it(5) is False\n");
    assert_class(
        &module,
        &[("check, runner", &through)],
        ExposureClass::Exposed,
    )?;
    let through = format!("{BLIND}    assert SEEN[0].run_it(5) is False\n");
    let decorated = RUNNER.replace("class", "@keep\nclass");
    let keep = "SEEN = []\n\n\ndef keep(kind):\n    SEEN.append(kind())\n    return kind\n\n\n";
    let module = format!("{keep}{CHECK}{decorated}");
    assert_class(
        &module,
        &[("check, SEEN", &through)],
        ExposureClass::Exposed,
    )?;
    let child = RUNNER.replace("Runner", "Runner(Base)");
    let base = "SEEN = []\n\n\nclass Base:\n    def __init_subclass__(cls):\n        SEEN.append(cls())\n\n\n";
    let module = format!("{base}{CHECK}{child}");
    assert_class(
        &module,
        &[("check, SEEN", &through)],
        ExposureClass::Exposed,
    )
}

/// `Box` with the edited method, after the class lines `extra`.
fn boxed(extra: &str) -> String {
    format!(
        "class Box:\n{extra}    def check(self, first, second):\n        return bool(first or second == 2)\n"
    )
}

const BOX_BLIND: &str = "    box = Box()\n    assert box.check(1, 0) is True\n";

/// A method is not read yet: a test may hand its object to code of another
/// module, whose calls no row shows, so even a blind test keeps `exposed`.
#[test]
fn a_method_keeps_the_existing_reading() -> Result<(), String> {
    for (extra, body) in [
        ("", BOX_BLIND),
        ("", "    assert Box.check(None, 1, 0) is True\n"),
        ("    size = 3\n\n", BOX_BLIND),
    ] {
        assert_class(&boxed(extra), &[("Box", body)], ExposureClass::Exposed)?;
    }
    let fixed = boxed("    @staticmethod\n").replace("self, ", "");
    let body = "    assert Box.check(1, 0) is True\n";
    assert_class(&fixed, &[("Box", body)], ExposureClass::Exposed)
}

/// A test may build an object of a class that never leads to the function and
/// call its methods; a docstring that mentions the function runs nothing.
#[test]
fn a_test_may_use_a_class_that_stays_apart() -> Result<(), String> {
    let conf = "class Conf:\n    \"\"\"Sizes for the check rule.\"\"\"\n\n    def size_of(self):\n        return 3\n\n\n";
    let module = format!("{conf}{CHECK}");
    for used in [
        "    assert Conf().size_of() == 3\n",
        "    conf = Conf()\n    assert conf.size_of() == 3\n",
    ] {
        let body = format!("{BLIND}{used}");
        assert_class(
            &module,
            &[("check, Conf", &body)],
            ExposureClass::WeaklyExposed,
        )?;
        let read = format!("{body}    assert check(0, 5) is False\n");
        assert_class(&module, &[("check, Conf", &read)], ExposureClass::Exposed)?;
    }
    Ok(())
}

#[test]
fn a_function_that_runs_itself_again_through_a_class_keeps_credit() -> Result<(), String> {
    // `Probe` calls the function back without a call that names a method.
    for (method, probe) in [
        ("    @property\n    def ok(self):\n", "Probe().ok"),
        ("    def __neg__(self):\n", "-Probe()"),
        ("    def __bool__(self):\n", "bool(Probe())"),
    ] {
        for (helper, asked) in [
            (String::new(), probe),
            (format!("def ask():\n    return {probe}\n\n\n"), "ask()"),
        ] {
            let module = format!(
                "class Probe:\n{method}        return check(0, 5)\n\n\n{helper}def check(first, second):\n    if first and {asked}:\n        return False\n    return bool(first or second == 2)\n"
            );
            assert_class(&module, &[("check", BLIND)], ExposureClass::Exposed)?;
        }
    }
    // The same function beside a class that leads nowhere is read.
    let apart = "class Probe:\n    ok = False\n\n\ndef check(first, second):\n    if first and Probe().ok:\n        return False\n    return bool(first or second == 2)\n";
    assert_class(apart, &[("check", BLIND)], ExposureClass::WeaklyExposed)
}

#[test]
fn a_registry_that_never_names_the_function_keeps_credit() -> Result<(), String> {
    let keep = "SEEN = []\n\n\ndef keep(found):\n    SEEN.append(found)\n    return found\n\n\n";
    let run_all = "\n\ndef run_all():\n    return [found() for found in SEEN]\n";
    let low = "\n\n@keep\ndef low():\n    return check(0, 5)\n";
    let body = format!("{BLIND}    assert run_all() == [False]\n");
    let module = format!("{keep}{CHECK}{low}{run_all}");
    assert_class(
        &module,
        &[("check, run_all", &body)],
        ExposureClass::Exposed,
    )?;
    // The function finds itself in the registry.
    let again = CHECK.replace(
        "    return",
        "    if first and not SEEN[0]():\n        return False\n    return",
    );
    let module = format!("{keep}{again}{low}");
    assert_class(&module, &[("check", BLIND)], ExposureClass::Exposed)?;
    // A hook keeps the class that holds it.
    let hook = "SEEN = []\n\n\nclass Keep:\n    def __set_name__(self, owner, label):\n        SEEN.append(owner)\n\n\nclass Probe:\n    keep = Keep()\n\n    def __call__(self):\n        return check(0, 5)\n\n\n";
    let again = again.replace("SEEN[0]()", "SEEN[0]()()");
    let module = format!("{hook}{again}");
    assert_class(&module, &[("check", BLIND)], ExposureClass::Exposed)
}

#[test]
fn a_test_that_uses_a_reaching_definition_without_a_call_keeps_credit() -> Result<(), String> {
    let probe = "\n\nclass Probe:\n    def __class_getitem__(cls, second):\n        return check(0, second)\n";
    let body = format!("{BLIND}    assert Probe[5] is False\n");
    let module = format!("{CHECK}{probe}");
    assert_class(&module, &[("check, Probe", &body)], ExposureClass::Exposed)?;
    let judge = "\n\ndef judge(second):\n    return check(0, second)\n";
    let body = format!("{BLIND}    assert max([5, 2], key=judge) == 2\n");
    let module = format!("{CHECK}{judge}");
    assert_class(&module, &[("check, judge", &body)], ExposureClass::Exposed)
}

/// `size % 3` to `size % 4` answers alike for 1 and 2 (#23150). The module's
/// class and a test of another function are no way to the changed one.
#[test]
fn a_changed_number_is_judged_beside_a_class_and_other_tests() -> Result<(), String> {
    const TOTAL: &str = "def total(size):\n    return size % 4\n";
    const OTHER: &str = "\n\ndef other(n):\n    return n\n";
    let edit = ("% 4", "% 3");
    let blind = "    assert total(1) == 1\n";
    let more = "    assert other(1) == 1\n    assert total(2) == 2\n";
    let good = "    assert total(1) == 1\n    assert total(3) == 3\n";
    let class = "\n\nclass Box:\n    def __init__(self, n):\n        self.n = n\n";
    let reaching = "\n\nclass Box:\n    def run(self, n):\n        return total(n)\n";
    let through = "    assert total(1) == 1\n    assert Box().run(3) == 3\n";
    let value = "    assert total(1) == 1\n    assert list(map(total, [3])) == [3]\n";
    let raises = "    assert total(1) == 1\n    pytest.raises(TypeError, total, None)\n";
    let weak = ExposureClass::WeaklyExposed;
    for (beside, names, body, expected) in [
        ("", "total", blind, &weak),
        (class, "total", blind, &weak),
        (class, "total, Box", blind, &weak),
        (OTHER, "total, other", more, &weak),
        (class, "total", good, &ExposureClass::Exposed),
        (OTHER, "total, other", good, &ExposureClass::Exposed),
        (reaching, "total, Box", through, &ExposureClass::Exposed),
        (class, "total", value, &ExposureClass::Exposed),
        // The rows do not hold the input of a `raises` that is handed the
        // function.
        (class, "total", raises, &ExposureClass::Exposed),
    ] {
        let module = format!("{TOTAL}{beside}");
        let class = classify_edit(&module, edit, &[(names, body)])?;
        assert_eq!(&class, expected, "{module}\n{body}");
    }
    // Another file's test, through a definition that leads to the function.
    let module = format!("{TOTAL}{reaching}");
    let other = "    assert Box().run(3) == 3\n";
    let class = classify_edit(&module, edit, &[("total", blind), ("Box", other)])?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

/// #23136: the helper is read as the call it hands back, so it earns what the
/// call written by hand earns, beside a class too.
#[test]
fn a_helper_that_hands_the_result_back_is_read_as_the_call() -> Result<(), String> {
    let module = "def total(size):\n    return size % 4\n\n\nclass Box:\n    def left(self):\n        return 1\n";
    let run = "\n\n\ndef run(size):\n    return total(size)\n";
    for (body, helper, class) in [
        ("assert total(3) == 3", "", ExposureClass::Exposed),
        ("assert run(3) == 3", run, ExposureClass::Exposed),
        (
            "got = run(3)\n    assert got == 3",
            run,
            ExposureClass::Exposed,
        ),
        ("assert run(1) == 1", run, ExposureClass::WeaklyExposed),
        (
            "assert run(3) is not None",
            run,
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert run(3) == 1",
            "\n\n\ndef run(size):\n    return total(1)\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert run(3) == 0",
            "\n\n\ndef run(size):\n    return total(size) - total(size)\n",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let test = format!("    {body}{helper}\n");
        let tests = [("total", test.as_str())];
        let got = classify_edit(module, ("% 4", "% 3"), &tests)?;
        assert_eq!(got, class, "{test}");
    }
    Ok(())
}

/// A second test without a strong assertion stands in no row. It keeps the
/// credit unless it can be shown to pass on both versions (#23150).
#[test]
fn a_second_test_that_may_notice_keeps_the_credit() -> Result<(), String> {
    const TOTAL: &str = "def total(size):\n    return size % 4\n";
    const PARTS: &str = "def total(size):\n    return 10 // (size % 4)\n";
    let class = "\n\nclass Box:\n    def __init__(self, n):\n        self.n = n\n";
    let first = "    assert total(1) == 1\n";
    let parts = "    assert total(1) == 10\n";
    let (weak, seen) = (ExposureClass::WeaklyExposed, ExposureClass::Exposed);
    for (module, first, second, expected) in [
        (TOTAL, first, "    assert total(3)\n", &seen),
        (TOTAL, first, "    assert total(3) in (3, 9)\n", &seen),
        (TOTAL, first, "    assert total(3) > 1\n", &seen),
        (TOTAL, first, "    assert total(3) is 3\n", &seen),
        (
            TOTAL,
            first,
            "    found = total(3)\n    assert found\n",
            &seen,
        ),
        (
            TOTAL,
            first,
            "    if not total(3):\n        raise AssertionError\n",
            &seen,
        ),
        (
            TOTAL,
            first,
            "    assert all(total(n) == n for n in (2, 3))\n",
            &seen,
        ),
        (
            PARTS,
            parts,
            "    with pytest.raises(ZeroDivisionError):\n        total(4)\n",
            &seen,
        ),
        (PARTS, parts, "    total(3)\n", &seen),
        // These pass on both versions.
        (TOTAL, first, "    assert total(2)\n", &weak),
        (TOTAL, first, "    total(3)\n", &weak),
        (TOTAL, first, "    assert total(3) >= 0\n", &weak),
        (TOTAL, first, "    assert total(3) in (0, 3)\n", &weak),
        (TOTAL, first, "    assert abs(total(3)) < 9\n", &weak),
        (
            TOTAL,
            first,
            "    found = total(3)\n    found = 5\n    assert found < 9\n",
            &weak,
        ),
        (TOTAL, first, "    assert abs(total(3)) > 2\n", &seen),
        (TOTAL, first, "    assert total(3) is not None\n", &weak),
        (
            TOTAL,
            first,
            "    assert isinstance(total(3), int)\n",
            &weak,
        ),
        (
            TOTAL,
            first,
            "    found = total(3)\n    assert found < 9\n",
            &weak,
        ),
        (
            TOTAL,
            first,
            "    with pytest.raises(TypeError):\n        total(None)\n",
            &weak,
        ),
        // A loop, and the methods of `unittest`.
        (
            TOTAL,
            first,
            "    for n in range(5):\n        assert total(n) >= 0\n",
            &weak,
        ),
        (
            TOTAL,
            first,
            "    for n in [1, 3]:\n        assert total(n) <= n\n",
            &weak,
        ),
        (
            TOTAL,
            first,
            "    assert all(total(n) >= 0 for n in range(5))\n",
            &weak,
        ),
        (TOTAL, first, "    assert total(3) in range(9)\n", &weak),
        (
            TOTAL,
            first,
            "    self.assertGreaterEqual(total(3), 0)\n",
            &weak,
        ),
        (TOTAL, first, "    self.assertLess(total(3), 9)\n", &weak),
        (
            TOTAL,
            first,
            "    self.assertIsInstance(total(3), int)\n",
            &weak,
        ),
        (TOTAL, first, "    self.assertIsNotNone(total(3))\n", &weak),
        (
            TOTAL,
            first,
            "    for n in range(5):\n        with self.subTest(n=n):\n            self.assertLess(total(n), 9)\n",
            &weak,
        ),
        (
            TOTAL,
            first,
            "    for n in range(5):\n        assert total(n) < 3\n",
            &seen,
        ),
        (
            TOTAL,
            first,
            "    for n in range(3, 0, -1):\n        assert total(n)\n",
            &seen,
        ),
        (
            TOTAL,
            first,
            "    assert all(total(n) < 3 for n in range(5))\n",
            &seen,
        ),
        (TOTAL, first, "    assert total(3) in range(1, 9)\n", &seen),
        (TOTAL, first, "    self.assertGreater(total(3), 0)\n", &seen),
        (
            TOTAL,
            first,
            "    self.assertLessEqual(total(3), 2)\n",
            &seen,
        ),
        (
            TOTAL,
            first,
            "    for n in range(2):\n        n += 2\n        assert total(n) > 0\n",
            &seen,
        ),
    ] {
        for beside in ["", class] {
            let module = format!("{module}{beside}");
            let class = classify_edit(
                &module,
                ("% 4", "% 3"),
                &[("total", first), ("total", second)],
            )?;
            assert_eq!(&class, expected, "{module}\n{second}");
        }
    }
    Ok(())
}
