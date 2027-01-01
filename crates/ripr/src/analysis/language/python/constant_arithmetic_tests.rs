#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for the numeric-literal arithmetic gate (#16973): a changed literal
//! inside arithmetic over the owner's parameters is discriminated only by an
//! input the two expressions evaluate differently.

use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use rustpython_parser::ast::Mod;
use rustpython_parser::{Mode, parse};

#[test]
fn outside_names_keep_headers_and_interleaved_module_code() -> Result<(), String> {
    let source = r#"from before import ignored
@decorator
def test_first(arg: Hint = default):
    hidden()
outside()
import between
class Suite:
    async def test_method(self):
        hidden_method()
    def helper(self):
        kept()
from after import ignored_again
tail = f"{visible}"
"#;
    let rustpython_parser::ast::Mod::Module(module) =
        source_facts::parse_module_result(std::path::Path::new("test_spans.py"), source)?
    else {
        return Err("expected a Python module".to_string());
    };
    let names = constant_arithmetic::names_outside_tests(source, &module.body)
        .ok_or("expected readable names")?;
    assert_eq!(
        names.join(" "),
        "Hint Suite arg decorator default helper kept outside self tail visible"
    );
    Ok(())
}

/// Classifies `line` of `old_source` changed to `new_line`, with the
/// new-side source the diff path passes, against one test file.
fn classify_edit(
    old_source: &str,
    line: usize,
    new_line: &str,
    test_source: &str,
) -> Result<Finding, String> {
    let old_line = old_source
        .lines()
        .nth(line - 1)
        .ok_or_else(|| "the changed line should exist".to_string())?;
    let new_source = old_source.replacen(old_line, new_line, 1);
    let owners = extract_owners(Path::new("src/lib.py"), &new_source);
    let tests = extract_tests(Path::new("tests/test_lib.py"), test_source);
    classify_change_with_source(
        Path::new("src/lib.py"),
        line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        Some(&new_source),
    )
    .ok_or_else(|| "a literal change should classify".to_string())
}

const MONTHS: &str = "def months(days):\n    return round(days / 30.5)\n";

fn classify_months(asserts: &str) -> Result<Finding, String> {
    classify_edit(
        MONTHS,
        2,
        "    return round(days / 30.4)",
        &format!("from src.lib import months\n\n\ndef test_months():\n{asserts}"),
    )
}

#[test]
fn inputs_both_divisors_round_alike_do_not_expose_a_divisor_change() -> Result<(), String> {
    let finding = classify_months("    assert months(31) == 1\n    assert months(61) == 2\n")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.ripr.infect.state, StageState::Weak);
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact.value
                == "call `months` with `days` with a value that `round(days / 30.5)` and `round(days / 30.4)` evaluate differently, such as `137`"),
        "{:?}",
        finding.activation.missing_discriminators
    );
    Ok(())
}

#[test]
fn one_input_the_divisors_round_differently_keeps_the_change_exposed() -> Result<(), String> {
    let finding = classify_months("    assert months(31) == 1\n    assert months(137) == 5\n")?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.ripr.infect.state, StageState::Yes);
    Ok(())
}

#[test]
fn a_helper_read_into_its_tests_hides_no_input() -> Result<(), String> {
    // `months(31)` is 1 with both divisors, `months(137)` is not.
    let parts = [
        "{verify} => def verify(days, want):\n    assert months(days) == want\n\n\n",
        "{outer} => def outer(days, want):\n    verify(days, want)\n\n\n",
        "{alike} => def test_months():\n    verify(31, 1)\n",
        "{method} => class TestMonths:\n    def verify(self):\n        assert months(31) == 1\n\n",
    ];
    let weak = [
        "{verify}{alike}",
        "{verify}{outer}def test_months():\n    outer(31, 1)\n",
        "{method}    def test_months(self):\n        self.verify()\n",
        // A decorated test, or one with a parameter, names no other helper.
        "{verify}@pytest.mark.slow\n{alike}",
        "{verify}def test_path(tmp_path):\n    assert tmp_path\n\n\n{alike}",
        "{method}    @pytest.mark.slow\n    def test_months(self):\n        self.verify()\n",
        // Nothing in the file can run it, so it passes no input (#22204). A
        // caller outside the file is read where the whole run is known.
        "{verify}def test_months():\n    assert months(31) == 1\n",
    ];
    let exposed = [
        "{verify}def test_months():\n    verify(137, 5)\n",
        // Calls that stay, and code outside the tests, may pass any input.
        "{verify}{alike}\n\ndef test_loop():\n    for days in DAYS:\n        verify(*days)\n",
        "{verify}{alike}\n\nverify(137, 5)\n",
        "{verify}{alike}\n\nBIG = months(137)\n",
    ];
    let weak = weak.map(|tests| (tests, ExposureClass::WeaklyExposed));
    let exposed = exposed.map(|tests| (tests, ExposureClass::Exposed));
    for (tests, want) in weak.into_iter().chain(exposed) {
        let mut tests = format!("from src.lib import months\n\n\n{tests}");
        for (name, text) in parts.iter().filter_map(|part| part.split_once(" => ")) {
            tests = tests.replace(name, text);
        }
        let finding = classify_edit(MONTHS, 2, "    return round(days / 30.4)", &tests)?;
        assert_eq!(finding.class, want, "{tests}");
    }
    Ok(())
}

#[test]
fn a_helper_another_test_file_may_call_keeps_the_credit() -> Result<(), String> {
    let first = "from src.lib import months\n\n\ndef verify(days, want):\n    assert months(days) == want\n\n\ndef test_months():\n    verify(31, 1)\n";
    let new_source = MONTHS.replace("30.5", "30.4");
    let owners = extract_owners(Path::new("src/lib.py"), &new_source);
    let reach = [
        "from tests.test_lib import verify",
        "from .test_lib import verify",
        "from tests import test_lib",
        "import tests.test_lib as lib",
        "from test_lib import verify",
        "from tests.util import verify",
        "try:\n    from .test_lib import verify\nexcept ImportError:\n    pass",
        "def run():\n    from tests.test_lib import verify\n    verify(137, 5)",
    ];
    let apart = ["from shared.checks import verify", "import json"];
    let reach = reach.map(|import| (import, ExposureClass::Exposed));
    let apart = apart.map(|import| (import, ExposureClass::WeaklyExposed));
    for (import, want) in reach.into_iter().chain(apart) {
        let second = format!("{import}\n\n\ndef test_other():\n    verify(137, 5)\n");
        let mut tests = extract_tests(Path::new("tests/test_lib.py"), first);
        tests.extend(extract_tests(Path::new("tests/test_more.py"), &second));
        let finding = classify_change_with_source(
            Path::new("src/lib.py"),
            2,
            "    return round(days / 30.4)",
            Some("    return round(days / 30.5)"),
            &owners,
            &tests,
            Some(&new_source),
        )
        .ok_or("the change should classify")?;
        assert_eq!(finding.class, want, "{import}");
    }
    Ok(())
}

#[test]
fn an_assigned_value_both_versions_compute_alike_is_not_exposed() -> Result<(), String> {
    let finding = classify_edit(
        "def months(days):\n    n = round(days / 30.5)\n    return n\n",
        2,
        "    n = round(days / 30.4)",
        "from src.lib import months\n\n\ndef test_months():\n    assert months(31) == 1\n",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn integer_and_two_parameter_arithmetic_is_evaluated_per_call() -> Result<(), String> {
    let source = "def scale(a, b):\n    return a * 2 + b // 10\n";
    let agree = classify_edit(
        source,
        2,
        "    return a * 3 + b // 11",
        "from src.lib import scale\n\n\ndef test_scale():\n    assert scale(0, 5) == 0\n",
    )?;
    assert_eq!(agree.class, ExposureClass::WeaklyExposed);
    let differ = classify_edit(
        source,
        2,
        "    return a * 3 + b // 11",
        "from src.lib import scale\n\n\ndef test_scale():\n    assert scale(0, 5) == 0\n    assert scale(1, 5) == 3\n",
    )?;
    assert_eq!(differ.class, ExposureClass::Exposed);
    Ok(())
}

const PRETTY_SIZE: &str = "def pretty_size(size: int) -> str:\n    if size < 1024:\n        return f\"{size} bytes\"\n    elif size < 1024**2:\n        return f\"{round(size / 1024, 2)} KB\"\n    else:\n        return f\"{round(size / 1024 / 1024, 2)} MB\"\n";

fn classify_pretty_size(rows: &str) -> Result<Finding, String> {
    classify_edit(
        PRETTY_SIZE,
        7,
        "        return f\"{round(size / 1024 / 1024, 0)} MB\"",
        &format!(
            "import pytest\nfrom src.lib import pretty_size\n\n\n@pytest.mark.parametrize(\"size,expected\", {rows})\ndef test_pretty_size(size, expected):\n    assert pretty_size(size) == expected\n"
        ),
    )
}

#[test]
fn an_input_every_interpolated_round_count_computes_alike_is_not_exposed() -> Result<(), String> {
    // The mealie shape from #16973: `1024*1024` is exactly one megabyte,
    // where both digit counts render `1.0 MB`; an input just above one
    // megabyte would discriminate them.
    let finding =
        classify_pretty_size("[(1, \"1 bytes\"), (1024, \"1.0 KB\"), (1024*1024, \"1.0 MB\")]")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.ripr.infect.state, StageState::Weak);
    Ok(())
}

#[test]
fn an_input_the_interpolated_round_counts_split_keeps_exposed() -> Result<(), String> {
    let finding = classify_pretty_size(
        "[(1, \"1 bytes\"), (1024, \"1.0 KB\"), (1024*1024, \"1.0 MB\"), (1024*1024 + 5243, \"1.0 MB\")]",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.ripr.infect.state, StageState::Yes);
    Ok(())
}

#[test]
fn a_two_argument_round_over_arithmetic_is_evaluated_per_call() -> Result<(), String> {
    let finding = classify_edit(
        "def scale(x):\n    return round(x / 100, 2)\n",
        2,
        "    return round(x / 100, 0)",
        "from src.lib import scale\n\n\ndef test_scale():\n    assert scale(0) == 0.0\n",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact.value.contains("such as `1`")),
        "{:?}",
        finding.activation.missing_discriminators
    );
    Ok(())
}

#[test]
fn interpolation_shapes_the_rule_cannot_decide_keep_exposed() -> Result<(), String> {
    for (source, new_line, assertion) in [
        // A negative digit count is outside the bounded two-argument round
        // model.
        (
            "def scale(x):\n    return round(x * 100, -1)\n",
            "    return round(x * 100, -2)",
            "    assert scale(0) == 0\n",
        ),
        // A float digit count raises in Python rather than indexing as its
        // integral value.
        (
            "def scale(x):\n    return round(x / 100, 2)\n",
            "    return round(x / 100, 2.0)",
            "    assert scale(0) == 0.0\n",
        ),
        // Two replacement fields can concatenate ambiguously.
        (
            "def scale(x):\n    return f\"{round(x / 100, 2)}-{x}\"\n",
            "    return f\"{round(x / 100, 0)}-{x}\"",
            "    assert scale(0) == \"0.0-0\"\n",
        ),
        // A format spec or conversion is user formatting, not plain `str`.
        (
            "def scale(x):\n    return f\"{round(x / 100, 2):.2f}\"\n",
            "    return f\"{round(x / 100, 0):.2f}\"",
            "    assert scale(0) == \"0.00\"\n",
        ),
    ] {
        let finding = classify_edit(
            source,
            2,
            new_line,
            &format!("from src.lib import scale\n\n\ndef test_scale():\n{assertion}"),
        )?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{source}");
    }
    Ok(())
}

/// Every shape the rule cannot evaluate both ways keeps the verdict the
/// other rules give: here `exposed`, as on main.
#[test]
fn shapes_the_evaluator_cannot_decide_keep_the_exposed_verdict() -> Result<(), String> {
    let cases: &[(&str, &str, &str, &str)] = &[
        // A module constant the expression reads.
        (
            "K = 2\n\n\ndef f(a):\n    return a * 2 + K\n",
            "    return a * 3 + K",
            "f",
            "    assert f(0) == 2\n",
        ),
        // A call the evaluator does not model.
        (
            "def f(a):\n    return abs(a * 2)\n",
            "    return abs(a * 3)",
            "f",
            "    assert f(0) == 0\n",
        ),
        // `2` and `2.0` are equal but print differently.
        (
            "def f(a):\n    return a * 2\n",
            "    return a * 2.0",
            "f",
            "    assert f(1) == 2\n",
        ),
        // `0.0` and `-0.0` are equal but print differently.
        (
            "def f(a):\n    return a * 0.0\n",
            "    return a * -0.0",
            "f",
            "    assert f(1) == 0\n",
        ),
        // The parameter is rebound before the changed line.
        (
            "def f(a):\n    a = a + 1\n    return a * 2\n",
            "    return a * 3",
            "f",
            "    assert f(-1) == 0\n",
        ),
        // The old version raises for the test input.
        (
            "def f(x):\n    return 10 / (x - 1)\n",
            "    return 10 / (x - 2)",
            "f",
            "    assert f(1) == -10.0\n",
        ),
        // A string argument the arithmetic does not model.
        (
            "def f(x):\n    return x * 2\n",
            "    return x * 3",
            "f",
            "    assert f(\"\") == \"\"\n",
        ),
        // A recursive owner can pass the line a value no test spells.
        (
            "def f(x):\n    return f(x - 1) if x > 0 else x * 2\n",
            "    return f(x - 1) if x > 0 else x * 3",
            "f",
            "    assert f(0) == 0\n",
        ),
        // A literal-only expression differs on every input.
        (
            "def f(a):\n    return 2\n",
            "    return 3",
            "f",
            "    assert f(1) == 3\n",
        ),
    ];
    for (source, new_line, name, asserts) in cases {
        let finding = classify_edit(
            source,
            source
                .lines()
                .position(|line| line.trim_start().starts_with("return"))
                .map(|index| index + 1)
                .ok_or_else(|| format!("{source:?} should hold a return"))?,
            new_line,
            &format!("from src.lib import {name}\n\n\ndef test_it():\n{asserts}"),
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{source:?} -> {new_line:?}"
        );
    }
    Ok(())
}

/// A returned comparison whose operator changes, on an input off the edge and
/// on the edge (#22036).
#[test]
fn a_changed_operator_in_a_returned_comparison_needs_an_input_on_the_edge() -> Result<(), String> {
    for (old, new) in [
        ("0 <= n < 10", "0 <= n <= 10"),
        ("(0 <= n < 10)", "(0 <= n <= 10)"),
        ("not 0 <= n < 10", "not 0 <= n <= 10"),
        ("not n < 10", "not n <= 10"),
        ("(n < 10)", "(n <= 10)"),
        ("bool(n < 10)", "bool(n <= 10)"),
        ("n < 10", "n <= 10  # the limit counts too"),
        ("n < 10  # was", "n <= 10  # n < 10 before"),
        ("0 <= n < 10", "0 <= n <= 10  # both ends"),
    ] {
        let read = |input: i64| {
            classify_edit(
                &format!("def f(n):\n    return {old}\n"),
                2,
                &format!("    return {new}"),
                &format!(
                    "from src.lib import f\n\n\ndef test_f():\n    assert f({input}) == True\n"
                ),
            )
        };
        let (off, on) = (read(3)?, read(10)?);
        assert_eq!(off.class, ExposureClass::WeaklyExposed, "{old} -> {new}");
        assert_eq!(on.class, ExposureClass::Exposed, "{old} -> {new}");
    }
    Ok(())
}

#[test]
fn a_changed_operator_reads_every_operand_of_the_chain() -> Result<(), String> {
    let read = |arguments: &str| {
        classify_edit(
            "def f(low, n, high):\n    return low <= n < high\n",
            2,
            "    return low <= n <= high",
            &format!(
                "from src.lib import f\n\n\ndef test_f():\n    assert f({arguments}) == True\n"
            ),
        )
        .map(|finding| finding.class)
    };
    assert_eq!(read("0, 3, 10")?, ExposureClass::WeaklyExposed);
    // On the edge, but the first comparison already fails.
    assert_eq!(read("20, 10, 10")?, ExposureClass::WeaklyExposed);
    assert_eq!(read("0, 10, 10")?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_shadowed_round_is_not_read_as_the_builtin() -> Result<(), String> {
    let finding = classify_edit(
        "from helpers import round\n\n\ndef months(days):\n    return round(days / 30.5)\n",
        5,
        "    return round(days / 30.4)",
        "from src.lib import months\n\n\ndef test_months():\n    assert months(31) == 1\n",
    )?;
    assert_ne!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        !finding
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact.value.contains("evaluate differently")),
        "{:?}",
        finding.activation.missing_discriminators
    );
    Ok(())
}

/// The row reader reads only direct owner calls, so a test that reaches the
/// owner any other way may pass a separating input no row shows (#17164
/// review). Each shape here reaches `months` with `137`, which `/30.5` and
/// `/30.4` round differently, and keeps the exposed verdict.
#[test]
fn a_test_reaching_the_owner_another_way_keeps_the_exposed_verdict() -> Result<(), String> {
    let shapes = [
        // A file-local helper in the same test.
        "def twice(d):\n    return 2 * months(d)\n\n\ndef test_months():\n    assert months(31) == 1\n    assert twice(137) == 10\n",
        // The owner passed to `map` as a value.
        "def test_months():\n    assert months(31) == 1\n    assert list(map(months, [137])) == [5]\n",
        // The owner as a sort key.
        "def test_months():\n    assert months(31) == 1\n    assert sorted([137], key=months) == [137]\n",
        // A helper with a branch, called from another test in the file.
        "def twice(n):\n    if n > 0:\n        return 2 * months(n)\n    return 0\n\n\ndef test_months():\n    assert months(31) == 1\n\n\ndef test_twice():\n    assert twice(137) == 10\n",
        // A lambda wrapping the owner.
        "def test_months():\n    assert months(31) == 1\n    f = lambda d: months(d)\n    assert f(137) == 5\n",
        // A module-level call a test asserts.
        "EXPECTED = months(137)\n\n\ndef test_months():\n    assert months(31) == 1\n    assert EXPECTED == 5\n",
        // A unittest `setUp` that stores the owner's result.
        "import unittest\n\n\nclass TestMonths(unittest.TestCase):\n    def setUp(self):\n        self.big = months(137)\n\n    def test_months(self):\n        self.assertEqual(months(31), 1)\n        self.assertEqual(self.big, 5)\n",
        // The owner imported again under another name.
        "from src.lib import months as m\n\nEXPECTED = m(137)\n\n\ndef test_months():\n    assert months(31) == 1\n    assert EXPECTED == 5\n",
        // A value a test helper module computes.
        "from tests.helpers import BIG\n\n\ndef test_months():\n    assert months(31) == 1\n    assert BIG == 5\n",
        // The same value from `conftest.py`.
        "from conftest import BIG\n\n\ndef test_months():\n    assert months(31) == 1\n    assert BIG == 5\n",
        // A class attribute.
        "class TestMonths:\n    BIG = months(137)\n\n    def test_months(self):\n        assert months(31) == 1\n        assert self.BIG == 5\n",
        // An f-string whose replacement field calls the owner.
        "def test_months():\n    assert months(31) == 1\n    assert f\"{months(137)}\" == \"5\"\n",
        // An f-string outside the test function.
        "EXPECTED = f\"{months(137)}\"\n\n\ndef test_months():\n    assert months(31) == 1\n    assert EXPECTED == \"5\"\n",
    ];
    for shape in shapes {
        let finding = classify_months_file(shape)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{shape}");
        assert!(
            !finding
                .activation
                .missing_discriminators
                .iter()
                .any(|fact| fact.value.contains("evaluate differently")),
            "{shape}: {:?}",
            finding.activation.missing_discriminators
        );
    }
    // A source-module caller tested from another test file.
    let source = "def months(days):\n    return round(days / 30.5)\n\n\ndef twice(d):\n    return 2 * months(d)\n";
    let new_source = source.replacen("30.5", "30.4", 1);
    let owners = extract_owners(Path::new("src/lib.py"), &new_source);
    let mut tests = extract_tests(
        Path::new("tests/test_lib.py"),
        "from src.lib import months\n\n\ndef test_months():\n    assert months(31) == 1\n",
    );
    tests.extend(extract_tests(
        Path::new("tests/test_twice.py"),
        "from src.lib import twice\n\n\ndef test_twice():\n    assert twice(137) == 10\n",
    ));
    let finding = classify_change_with_source(
        Path::new("src/lib.py"),
        2,
        "    return round(days / 30.4)",
        Some("    return round(days / 30.5)"),
        &owners,
        &tests,
        Some(&new_source),
    )
    .ok_or_else(|| "a literal change should classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed);

    // The package gives the function another name (#20411).
    let source = "def months(days):\n    return round(days / 30.4)\n";
    let owners = extract_owners(Path::new("pkg/core.py"), source);
    for (called, class) in [
        ("label(137) == 4", ExposureClass::Exposed),
        ("label is not None", ExposureClass::WeaklyExposed),
    ] {
        let mut tests = extract_tests(
            Path::new("tests/test_core.py"),
            "from pkg.core import months\n\n\ndef test_months():\n    assert months(31) == 1\n",
        );
        tests.extend(extract_tests(
            Path::new("tests/test_label.py"),
            &format!("from pkg import label\n\n\ndef test_label():\n    assert {called}\n"),
        ));
        let finding = classify_change_with_source(
            Path::new("pkg/core.py"),
            2,
            "    return round(days / 30.4)",
            Some("    return round(days / 30.5)"),
            &owners,
            &tests,
            Some(source),
        )
        .ok_or_else(|| "a literal change should classify".to_string())?;
        assert_eq!(finding.class, class, "{called}");
    }

    // A source-module caller the caller walk leaves unfollowed (#18927): it
    // sits past the walk's caller bound, and its test passes the separating
    // input.
    let wide = related_tests::MAX_HELPER_CALLERS + 1;
    let mut source = String::from("def months(days):\n    return round(days / 30.5)\n");
    for index in 0..wide {
        source.push_str(&format!("\n\ndef c{index:03}(d):\n    return months(d)\n"));
    }
    let last = wide - 1;
    let new_source = source.replacen("30.5", "30.4", 1);
    let owners = extract_owners(Path::new("src/lib.py"), &new_source);
    let mut tests = extract_tests(
        Path::new("tests/test_lib.py"),
        "from src.lib import months\n\n\ndef test_months():\n    assert months(31) == 1\n",
    );
    tests.extend(extract_tests(
        Path::new("tests/test_wide.py"),
        &format!(
            "from src.lib import c{last:03}\n\n\ndef test_wide():\n    assert c{last:03}(137) == 5\n"
        ),
    ));
    let finding = classify_change_with_source(
        Path::new("src/lib.py"),
        2,
        "    return round(days / 30.4)",
        Some("    return round(days / 30.5)"),
        &owners,
        &tests,
        Some(&new_source),
    )
    .ok_or_else(|| "a literal change should classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed);

    // A source-module caller six calls up, tested from another file (#18927).
    let mut source = String::from("def months(days):\n    return round(days / 30.5)\n");
    let mut callee = "months".to_string();
    for hop in 1..=6 {
        source.push_str(&format!("\n\ndef f{hop}(d):\n    return {callee}(d)\n"));
        callee = format!("f{hop}");
    }
    let new_source = source.replacen("30.5", "30.4", 1);
    let owners = extract_owners(Path::new("src/lib.py"), &new_source);
    let mut tests = extract_tests(
        Path::new("tests/test_lib.py"),
        "from src.lib import months\n\n\ndef test_months():\n    assert months(31) == 1\n",
    );
    tests.extend(extract_tests(
        Path::new("tests/test_deep.py"),
        "from src.lib import f6\n\n\ndef test_deep():\n    assert f6(137) == 5\n",
    ));
    let finding = classify_change_with_source(
        Path::new("src/lib.py"),
        2,
        "    return round(days / 30.4)",
        Some("    return round(days / 30.5)"),
        &owners,
        &tests,
        Some(&new_source),
    )
    .ok_or_else(|| "a literal change should classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed);

    // The same six-call test under an unconditional skip passes no input, so
    // it is not another path and the missing input is named (Devin review of
    // #19080); a `skipif` may run and keeps the verdict.
    for (mark, class) in [
        (
            "@pytest.mark.skip(reason='slow')",
            ExposureClass::WeaklyExposed,
        ),
        (
            "@pytest.mark.skipif(FLAG, reason='slow')",
            ExposureClass::Exposed,
        ),
    ] {
        let mut tests = extract_tests(
            Path::new("tests/test_lib.py"),
            "from src.lib import months\n\n\ndef test_months():\n    assert months(31) == 1\n    assert months(61) == 2\n",
        );
        tests.extend(extract_tests(
            Path::new("tests/test_deep.py"),
            &format!(
                "import pytest\nfrom src.lib import f6\n\nFLAG = True\n\n\n{mark}\ndef test_deep():\n    assert f6(137) == 5\n"
            ),
        ));
        let finding = classify_change_with_source(
            Path::new("src/lib.py"),
            2,
            "    return round(days / 30.4)",
            Some("    return round(days / 30.5)"),
            &owners,
            &tests,
            Some(&new_source),
        )
        .ok_or_else(|| "a literal change should classify".to_string())?;
        assert_eq!(finding.class, class, "{mark}");
    }

    // A function on the way up is defined twice, so the walk stops at it
    // (review of #19080). Both definitions call on, the far test still
    // reaches the owner with the separating input, and the verdict is kept.
    let mut source = String::from("def months(days):\n    return round(days / 30.5)\n");
    let mut callee = "months".to_string();
    for hop in 1..=4 {
        source.push_str(&format!("\n\ndef f{hop}(d):\n    return {callee}(d)\n"));
        callee = format!("f{hop}");
    }
    source.push_str("\n\ndef f1(d):\n    return months(d)\n");
    let new_source = source.replacen("30.5", "30.4", 1);
    let owners = extract_owners(Path::new("src/lib.py"), &new_source);
    let mut tests = extract_tests(
        Path::new("tests/test_lib.py"),
        "from src.lib import months\n\n\ndef test_months():\n    assert months(31) == 1\n    assert months(61) == 2\n",
    );
    tests.extend(extract_tests(
        Path::new("tests/test_deep.py"),
        "from src.lib import f4\n\n\ndef test_deep():\n    assert f4(137) == 5\n",
    ));
    let finding = classify_change_with_source(
        Path::new("src/lib.py"),
        2,
        "    return round(days / 30.4)",
        Some("    return round(days / 30.5)"),
        &owners,
        &tests,
        Some(&new_source),
    )
    .ok_or_else(|| "a literal change should classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed);

    // More functions of other modules call the owner than the walk follows,
    // and a test of one passes the separating input.
    let new_source = MONTHS.replacen("30.5", "30.4", 1);
    let mut owners = extract_owners(Path::new("src/lib.py"), &new_source);
    for index in 0..=related_tests::MAX_CROSS_MODULE_CALLERS {
        owners.extend(extract_owners(
            Path::new(&format!("app{index}/app.py")),
            "from src.lib import months\n\n\ndef checkout(d):\n    return months(d)\n",
        ));
    }
    let mut tests = extract_tests(
        Path::new("tests/test_lib.py"),
        "from src.lib import months\n\n\ndef test_months():\n    assert months(31) == 1\n",
    );
    tests.extend(extract_tests(
        Path::new("app0/tests/test_app.py"),
        "from app0.app import checkout\n\n\ndef test_checkout():\n    assert checkout(137) == 5\n",
    ));
    let finding = classify_change_with_source(
        Path::new("src/lib.py"),
        2,
        "    return round(days / 30.4)",
        Some("    return round(days / 30.5)"),
        &owners,
        &tests,
        Some(&new_source),
    )
    .ok_or_else(|| "a literal change should classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

fn classify_months_file(test_source: &str) -> Result<Finding, String> {
    classify_edit(
        MONTHS,
        2,
        "    return round(days / 30.4)",
        &format!("from src.lib import months\n\n\n{test_source}"),
    )
}

#[test]
fn a_qualified_or_aliased_owner_call_keeps_the_demotion() -> Result<(), String> {
    // The row reader resolves these spellings, so the path check reads
    // them as direct owner calls (#17164 review).
    for test_source in [
        "import src.lib\n\n\ndef test_months():\n    assert src.lib.months(31) == 1\n    assert src.lib.months(61) == 2\n",
        "import src.lib as lib\n\n\ndef test_months():\n    assert lib.months(31) == 1\n    assert lib.months(61) == 2\n",
        "from src.lib import months as m\n\n\ndef test_months():\n    assert m(31) == 1\n    assert m(61) == 2\n",
    ] {
        let finding = classify_edit(MONTHS, 2, "    return round(days / 30.4)", test_source)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{test_source}");
    }
    // An alias read as a value, or a call of another module function, is a
    // path no row reads.
    for test_source in [
        "from src.lib import months as m\n\n\ndef test_months():\n    assert m(31) == 1\n    f = m\n    assert f(137) == 5\n",
        "import src.lib as lib\n\n\ndef test_months():\n    assert lib.months(31) == 1\n    assert lib.twice(137) == 10\n",
    ] {
        let finding = classify_edit(
            "def months(days):\n    return round(days / 30.5)\n\n\ndef twice(d):\n    return 2 * months(d)\n",
            2,
            "    return round(days / 30.4)",
            test_source,
        )?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{test_source}");
    }
    Ok(())
}

#[test]
fn an_owner_call_the_owner_module_runs_at_import_keeps_the_exposed_verdict() -> Result<(), String> {
    for (source, test_source) in [
        (
            "def months(days):\n    return round(days / 30.5)\n\n\nBIG = months(137)\n",
            "from src.lib import months, BIG\n\n\ndef test_months():\n    assert months(31) == 1\n    assert BIG == 5\n",
        ),
        (
            "def months(days):\n    return round(days / 30.5)\n\n\nclass Rates:\n    BIG = months(137)\n",
            "from src.lib import months, Rates\n\n\ndef test_months():\n    assert months(31) == 1\n    assert Rates.BIG == 5\n",
        ),
    ] {
        let finding = classify_edit(source, 2, "    return round(days / 30.4)", test_source)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{source}");
    }
    Ok(())
}

/// A function of the owner's module that calls the owner back reaches the
/// changed line with an input no test row spells (#19538): `months(1)` is 0
/// under both divisors and returns `default_months()`, which returns
/// `months(137)`, 4 before the edit and 5 after it. The test separates the
/// versions, so the rows `months(1)` shows do not decide the edit.
#[test]
fn a_module_function_that_calls_the_owner_back_keeps_the_exposed_verdict() -> Result<(), String> {
    const REENTERED: &str = "def months(days):\n    n = round(days / 30.5)\n    if n == 0:\n        return default_months()\n    return n\n\n\ndef default_months():\n    return months(137)\n";
    let finding = classify_edit(
        REENTERED,
        2,
        "    n = round(days / 30.4)",
        "from src.lib import months\n\n\ndef test_months():\n    assert months(1) == 4\n",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.activation.missing_discriminators
    );
    assert!(
        !finding
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact.value.contains("evaluate differently")),
        "{:?}",
        finding.activation.missing_discriminators
    );
    // Control: the same owner with no caller in its module is demoted, so
    // the verdict above comes from the re-entry gate.
    let control = classify_edit(
        "def months(days):\n    n = round(days / 30.5)\n    if n == 0:\n        return 0\n    return n\n",
        2,
        "    n = round(days / 30.4)",
        "from src.lib import months\n\n\ndef test_months():\n    assert months(1) == 0\n",
    )?;
    assert_eq!(control.class, ExposureClass::WeaklyExposed);
    Ok(())
}

/// Only a call back through a function the owner itself calls is a
/// re-entry (#19538 review). The owner `count` calls `fallback()`; a
/// fallback that reaches another object's `count` method
/// (`"a-b".count("-")`, `text.count(sep)`, `[1][0].count(1)`), names
/// `count(` in a comment, docstring or f-string text outside a field, or a
/// caller the owner never reaches (`total()`, a helper whose own tests the
/// caller scans read) leaves `count(0)`, 0 under both versions, at
/// `weakly_exposed`. A fallback that calls the owner back, bare, through
/// the module's own import, in an f-string field or two calls deep keeps
/// `exposed`.
#[test]
fn only_a_call_back_from_a_function_the_owner_calls_keeps_exposed() -> Result<(), String> {
    const OWNER: &str = "def count(groups):\n    n = groups * 2\n    if n == 0:\n        return fallback()\n    return n\n";
    const TEST: &str =
        "from src.lib import count\n\n\ndef test_count():\n    assert count(0) == 1\n";
    let classify = |siblings: &str| {
        classify_edit(&format!("{OWNER}{siblings}"), 2, "    n = groups * 3", TEST)
    };
    let unrelated = classify(
        "\n\ndef fallback():\n    \"\"\"Unlike count(groups), counts dashes.\"\"\"\n    # count(1) is not called here\n    label = f\"{1} accounts, {{count(1)}}\"\n    return \"a-b\".count(\"-\") + split_count(label, \" \")\n\n\ndef split_count(text, sep):\n    return text.count(sep) + [1][0].count(1)\n\n\ndef total():\n    return count(4)\n",
    )?;
    assert_eq!(
        unrelated.class,
        ExposureClass::WeaklyExposed,
        "{:?}",
        unrelated.activation.missing_discriminators
    );
    for reentry in [
        "\n\ndef fallback():\n    return count(4)\n",
        "\n\nimport src.lib\n\n\ndef fallback():\n    return src.lib.count(4)\n",
        "\n\nfrom src import lib as here\n\n\ndef fallback():\n    return here.count(4)\n",
        "\n\ndef fallback():\n    return int(f\"{count(4)}\")\n",
        "\n\ndef fallback():\n    return deeper()\n\n\ndef deeper():\n    return count(4)\n",
    ] {
        let finding = classify(reentry)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{reentry}");
    }
    Ok(())
}

#[test]
fn a_line_some_calls_skip_names_no_input() -> Result<(), String> {
    // Under a guard, or after an early return, the expressions can differ
    // at an input whose call never runs the line (#17164 review): the
    // demotion stands, but no input is named as a repair target.
    for (source, line, new_line, test_source) in [
        (
            "def scale(x):\n    if x == 0:\n        return x * 2\n    return x\n",
            3,
            "        return x * 3",
            "from src.lib import scale\n\n\ndef test_scale():\n    assert scale(0) == 0\n",
        ),
        (
            "def months(days):\n    if days > 100:\n        return 0\n    return round(days / 30.5)\n",
            4,
            "    return round(days / 30.4)",
            "from src.lib import months\n\n\ndef test_months():\n    assert months(31) == 1\n    assert months(61) == 2\n",
        ),
        // An assignment that raises at `x == 1` before the changed return,
        // the first input where `x * 2` and `x * 3` differ (#17251 review).
        (
            "def scale(x):\n    unused = 1 / (x - 1)\n    return x * 2\n",
            3,
            "    return x * 3",
            "from src.lib import scale\n\n\ndef test_scale():\n    assert scale(0) == 0\n",
        ),
    ] {
        let finding = classify_edit(source, line, new_line, test_source)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{source}");
        assert!(
            finding
                .activation
                .missing_discriminators
                .iter()
                .any(|fact| fact.value.contains("evaluate differently")
                    && !fact.value.contains("such as")),
            "{source}: {:?}",
            finding.activation.missing_discriminators
        );
    }
    Ok(())
}

#[test]
fn a_changed_return_after_only_constant_bindings_names_an_input() -> Result<(), String> {
    // Control for the raising-assignment case above: a docstring and a
    // constant bound to a name cannot leave first, so an input is named.
    for source in [
        "def scale(x):\n    return x * 2\n",
        "def scale(x):\n    \"\"\"Doc.\"\"\"\n    unused = 1\n    return x * 2\n",
    ] {
        let line = source.lines().count();
        let finding = classify_edit(
            source,
            line,
            "    return x * 3",
            "from src.lib import scale\n\n\ndef test_scale():\n    assert scale(0) == 0\n",
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{source}");
        assert!(
            finding
                .activation
                .missing_discriminators
                .iter()
                .any(|fact| fact.value.contains("such as")),
            "{source}: {:?}",
            finding.activation.missing_discriminators
        );
    }
    Ok(())
}

#[test]
fn owner_calls_the_scans_cannot_read_keep_the_exposed_verdict() -> Result<(), String> {
    // Each reaches `months` with `137` where no row reads it (#17251
    // review), so the gate keeps the other rules' verdict and names no
    // missing input.
    for (source, test_source) in [
        // A default the owner module evaluates at import.
        (
            "def months(days):\n    return round(days / 30.5)\n\n\ndef captured(value=months(137)):\n    return value\n",
            "from src.lib import months, captured\n\n\ndef test_months():\n    assert months(31) == 1\n    assert captured.__defaults__[0] == 5\n",
        ),
        // A quoted f-string replacement field in the owner module.
        (
            "def months(days):\n    return round(days / 30.5)\n\n\nBIG = f'\"{months(137)}\"'\n",
            "from src.lib import months, BIG\n\n\ndef test_months():\n    assert months(31) == 1\n    assert BIG == '\"5\"'\n",
        ),
        (
            "def months(days):\n    return round(days / 30.5)\n\n\nBIG = f\"'{months(137)}'\"\n",
            "from src.lib import months, BIG\n\n\ndef test_months():\n    assert months(31) == 1\n    assert BIG == \"'5'\"\n",
        ),
        // The owner module bound to another name in the test body.
        (
            MONTHS,
            "import src.lib\n\n\ndef test_months():\n    assert src.lib.months(31) == 1\n    m = src.lib\n    assert m.months(137) == 5\n",
        ),
    ] {
        let finding = classify_edit(source, 2, "    return round(days / 30.4)", test_source)?;
        assert_ne!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{source}\n{test_source}"
        );
        assert!(
            !finding
                .activation
                .missing_discriminators
                .iter()
                .any(|fact| fact.value.contains("evaluate differently")),
            "{source}\n{test_source}: {:?}",
            finding.activation.missing_discriminators
        );
    }
    Ok(())
}

/// Classifies `line` of `old_source` changed to `new_line` against one
/// test file, or None when the change emits no probe.
fn probe_for_edit(
    old_source: &str,
    line: usize,
    new_line: &str,
    test_source: &str,
) -> Result<Option<Finding>, String> {
    let old_line = old_source
        .lines()
        .nth(line - 1)
        .ok_or_else(|| "the changed line should exist".to_string())?;
    let new_source = old_source.replacen(old_line, new_line, 1);
    let owners = extract_owners(Path::new("src/lib.py"), &new_source);
    let tests = extract_tests(Path::new("tests/test_lib.py"), test_source);
    Ok(classify_change_with_source(
        Path::new("src/lib.py"),
        line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        Some(&new_source),
    ))
}

#[test]
fn a_literal_change_every_call_evaluates_alike_emits_no_probe() -> Result<(), String> {
    // Each name the changed expression reads is bound to a constant before
    // it on every call, and both versions compute the same value there, so
    // the edit changes no behavior (#17255).
    const SCALE_TEST: &str =
        "from src.lib import scale\n\n\ndef test_scale():\n    assert scale(4) == 0\n";
    for (source, line, new_line) in [
        (
            "def scale(x):\n    x = 0\n    return x * 2\n",
            3,
            "    return x * 3",
        ),
        (
            "def scale(x):\n    \"\"\"Doc.\"\"\"\n    x: int = 0\n    y = 1\n    return x * 2\n",
            5,
            "    return x * 3",
        ),
        (
            "def scale(x):\n    x = 0\n    return round(x / 30.5)\n",
            3,
            "    return round(x / 30.4)",
        ),
        (
            "def scale(x):\n    x = 0.5\n    return x * 2\n",
            3,
            "    return x * 2.0",
        ),
        (
            "def scale(x):\n    x = 0\n    y = x * 2\n    return y\n",
            3,
            "    y = x * 3",
        ),
    ] {
        let finding = probe_for_edit(source, line, new_line, SCALE_TEST)?;
        assert!(finding.is_none(), "{source}: {finding:?}");
    }
    // Controls: a value the versions compute differently, a type change, a
    // binding a call may skip or raise past, a name no constant binds, and a
    // constant bound after the line all keep the probe.
    for (source, line, new_line) in [
        (
            "def scale(x):\n    x = 1\n    return x * 2\n",
            3,
            "    return x * 3",
        ),
        (
            "def scale(x):\n    x = 1\n    return x * 2\n",
            3,
            "    return x * 2.0",
        ),
        (
            "def scale(x):\n    if x > 9:\n        x = 0\n    return x * 2\n",
            4,
            "    return x * 3",
        ),
        (
            "def scale(x):\n    x = int(0)\n    return x * 2\n",
            3,
            "    return x * 3",
        ),
        ("def scale(x):\n    return x * 2\n", 2, "    return x * 3"),
        // A name bound to another name, not a constant.
        (
            "def scale(x):\n    y = x\n    return y * 2\n",
            3,
            "    return y * 3",
        ),
        (
            "def scale(x):\n    y = 0\n    return x * 2 + y\n",
            3,
            "    return x * 3 + y",
        ),
    ] {
        let finding = probe_for_edit(source, line, new_line, SCALE_TEST)?;
        assert!(finding.is_some(), "{source}");
    }
    Ok(())
}

/// The names a file spells outside the bodies of the functions `select`
/// picks, read the way the production paths read them (#17318). None when
/// the file does not parse or does not lex.
fn names_outside_source(source: &str, select: impl Fn(&str) -> bool) -> Option<Vec<String>> {
    let Ok(Mod::Module(module)) = parse(source, Mode::Module, "<names-outside>") else {
        return None;
    };
    super::constant_arithmetic::names_outside(source, &module.body, select)
}

/// The same read, with the refusal of a file that does not lex named.
fn names_outside_read(source: &str, select: impl Fn(&str) -> bool) -> Result<Vec<String>, String> {
    names_outside_source(source, select).ok_or_else(|| "the file should lex".to_string())
}

#[test]
fn names_outside_a_test_file_keeps_the_code_that_runs_at_import() -> Result<(), String> {
    let source = "\
import os
from sys import argv

CONST = os.environ

@decorator
def test_one(value: int = 3) -> str:
    helper = value + 1

    def inner():
        return helper

    return f\"{inner()}\"

def helper():
    return 1

class C:
    def test_two(self):
        return 2

    def other(self):
        return 3
";
    let names = names_outside_read(source, |name| name.starts_with("test"))?;
    // The imports, the two selected bodies and the selected names are
    // skipped; the decorators, the parameters, the annotations, the class
    // body and the module code are read.
    assert_eq!(
        names,
        vec![
            "C",
            "CONST",
            "decorator",
            "environ",
            "helper",
            "int",
            "os",
            "other",
            "self",
            "str",
            "value",
        ]
    );
    Ok(())
}

/// `def cost(price)` beside another module's `def price()` names no function.
#[test]
fn names_outside_leaves_out_the_parameters_of_a_selected_function() -> Result<(), String> {
    let source = "def cost(price, *rest, qty=LIMIT, **more):\n    return price\n\ndef test_cost(price):\n    pass\n";
    let names = names_outside_read(source, |_| true)?;
    assert_eq!(names, vec!["LIMIT", "price"]);
    let names = names_outside_read(source, |name| name == "cost")?;
    assert_eq!(names, vec!["LIMIT", "price", "test_cost"]);
    Ok(())
}

#[test]
fn names_outside_an_import_before_a_selected_body_is_still_skipped() -> Result<(), String> {
    let source = "\
import os

def test_one():
    return os.environ
";
    let names = names_outside_read(source, |name| name.starts_with("test"))?;
    assert_eq!(names, Vec::<String>::new());
    Ok(())
}

#[test]
fn names_outside_an_owner_module_skips_every_function_body() -> Result<(), String> {
    let source = "\
import os

def helper():
    return 1

X = os.environ
";
    let names = names_outside_read(source, |_| true)?;
    assert_eq!(names, vec!["X", "environ", "os"]);
    Ok(())
}

#[test]
fn names_outside_reads_an_f_string_replacement_field() -> Result<(), String> {
    let source = "X = f\"{os.environ}\"\n";
    let names = names_outside_read(source, |_| true)?;
    assert_eq!(names, vec!["X", "environ", "os"]);
    Ok(())
}

#[test]
fn names_outside_is_uncertain_when_an_f_string_quotes_its_field() {
    let source = "X = f'\"{os.environ}\"'\n";
    assert!(names_outside_source(source, |_| true).is_none());
}

/// A test file with `functions` selected test bodies, each one a skipped
/// range and a definition range.
fn generated_large_python_test_file(functions: usize) -> String {
    let mut text = String::new();
    for index in 0..functions {
        text.push_str(&format!(
            "def test_{index}():\n    assert {index} == {index}\n"
        ));
    }
    text
}

#[test]
fn names_outside_stays_linear_on_a_large_test_file() {
    // The walk rescanned every skipped and definition range for every
    // token, so the cost grew with the square of the number of selected
    // functions (#17318). Compare 1,000 with 2,000 functions on the same
    // runner instead of bounding seconds, so runner speed cancels out.
    crate::testing::scale::Retry::Paired.assert_growth_within(
        "constant arithmetic names outside",
        1_000,
        2_000,
        3,
        |functions| {
            let source = generated_large_python_test_file(functions);
            let names = names_outside_read(&source, |name| name.starts_with("test"));
            assert_eq!(names, Ok(Vec::<String>::new()));
        },
    );
}
