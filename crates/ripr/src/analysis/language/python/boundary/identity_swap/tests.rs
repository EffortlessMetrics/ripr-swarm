#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #20843: `==` swapped for `is` is observed only by a value that equals the
//! other operand and is another object.

use super::super::super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::super::super::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;
use std::path::Path;

/// Classify the one `is` or `is not` of `source` (which was `==` or `!=`)
/// against a test body.
fn classify(source: &str, body: &str) -> Result<ExposureClass, String> {
    classify_run(source, body, false)
}

fn classify_run(source: &str, body: &str, warning_may_fail: bool) -> Result<ExposureClass, String> {
    let file = Path::new("m.py");
    let (index, new) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(" is "))
        .ok_or("the owner compares by identity")?;
    let old = if new.contains(" is not ") {
        new.replace(" is not ", " != ")
    } else {
        new.replace(" is ", " == ")
    };
    let owners = extract_owners(file, source);
    let mut tests = extract_tests(
        Path::new("tests/test_m.py"),
        &format!("from m import Unit, f\n\n\ndef test_f():\n    {body}\n"),
    );
    for test in &mut tests {
        test.warning_may_fail = warning_may_fail;
    }
    classify_change_with_context(
        file,
        index + 1,
        new,
        Some(&old),
        &owners,
        &tests,
        PythonNoBehaviorContext {
            sole_line_replacement: true,
            ..PythonNoBehaviorContext::default()
        },
        Some(source),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "the changed comparison must produce a finding".to_string())
}

fn branch(comparison: &str) -> String {
    format!("def f(level):\n    if {comparison}:\n        return 1\n    return 2\n")
}

const ENUM: &str = "from enum import Enum\n\n\nclass Unit(Enum):\n    ONE = 1\n    TWO = 2\n\n\ndef f(u):\n    if u is Unit.ONE:\n        return 1\n    return 2\n";

const FLAGS: &str = "ONE, TWO, SIX = range(3)\n\n\ndef kind(x):\n    return ONE if isinstance(x, int) else TWO\n\n\ndef f(x):\n    k = kind(x)\n    if k is ONE:\n        return 1\n    return 2\n";

#[test]
fn one_shared_object_does_not_tell_identity_from_equality() -> Result<(), String> {
    for (source, body) in [
        (branch("level is \"build\""), "assert f(\"build\") == 1"),
        (branch("level is not \"build\""), "assert f(\"build\") == 2"),
        (branch("level is 5"), "assert f(5) == 1"),
        (branch("level is int"), "assert f(int) == 1"),
        (
            branch("level is int"),
            "assert f(level=int) == 1\n    assert f(str) == 2",
        ),
        // Several tests pass builtin types.
        (
            branch("level is int"),
            "assert f(int) == 1\n\n\ndef test_other():\n    assert f(str) == 2\n    assert f(int) == 1",
        ),
        (branch("type(level) is int"), "assert f(3) == 1"),
        (branch("int is type(level)"), "assert f(3) == 1"),
        (branch("level[0] is \"-\""), "assert f(\"-x\") == 1"),
        (branch("level is \"-\""), "assert f(\"-\") == 1"),
        (branch("\"-\" is level[1:2]"), "assert f(\"x-\") == 1"),
        (branch("level[-1:] is \"\\n\""), "assert f(\"x\\n\") == 1"),
        // CPython shares a character read from another string.
        (branch("level.strip() is \"y\""), "assert f(\" y \") == 1"),
        (branch("level.strip() is \"y\""), "assert f(\"y\") == 1"),
        (
            branch("level.split(\":\")[0] is \"y\""),
            "assert f(\"y:1\") == 1",
        ),
        (
            branch("level.partition(\":\")[0] is \"y\""),
            "assert f(\"y:1\") == 1",
        ),
        (branch("chr(level) is \"a\""), "assert f(97) == 1"),
        (branch("\"\".join(level) is \"a\""), "assert f([\"a\"]) == 1"),
        (
            "def f(text):\n    for c in text.lower():\n        if c is \"-\":\n            return 1\n    return 2\n"
                .to_string(),
            "assert f(\"A-B\") == 1",
        ),
        // These hand a string back as it is.
        (branch("str(level) is \"y\""), "assert f(\"y\") == 1"),
        (branch("format(level) is \"y\""), "assert f(\"y\") == 1"),
        (branch("f\"{level}\" is \"y\""), "assert f(\"y\") == 1"),
        (
            branch("level.replace(\"x\", \"\") is \"y\""),
            "assert f(\"y\") == 1",
        ),
        (
            "def f(level):\n    low = str(level)\n    if low is \"y\":\n        return 1\n    return 2\n"
                .to_string(),
            "assert f(\"y\") == 1",
        ),
        // There is one empty string.
        (branch("level.lower() is \"\""), "assert f(\"\") == 1"),
        (
            format!(
                "{}\n\ndef h(*, t):\n    return f(t)\n",
                branch("level is \"build\"")
            ),
            "from m import h\n    assert f(\"build\") == 1\n    assert h(t=\"build\") == 1",
        ),
        // A display holds the test's own constants.
        (branch("level[0] is \"y\""), "assert f([\"y\"]) == 1"),
        (branch("level[0] is \"yes\""), "assert f([\"yes\"]) == 1"),
        (
            branch("level[0] is \"y\""),
            "assert f([\"y\"]) == 1\n\n\ndef test_other():\n    assert f(\"nn\") == 2",
        ),
        (
            branch("level[\"k\"] is \"y\""),
            "assert f({\"k\": \"y\"}) == 1",
        ),
        // A second path that hands the parameter on unchanged.
        (
            format!(
                "{}\n\ndef h(t):\n    return f(t)\n",
                branch("level is \"build\"")
            ),
            "from m import h\n    assert f(\"build\") == 1\n    assert h(\"build\") == 1",
        ),
        (ENUM.to_string(), "assert f(Unit.ONE) == 1"),
        (
            ENUM.replace(
                "    if u is Unit.ONE",
                "    ONE = Unit.ONE\n    if u is ONE",
            ),
            "assert f(Unit.ONE) == 1",
        ),
        (FLAGS.to_string(), "assert f(3) == 1"),
        (
            "_M = object()\n\n\ndef f(x=_M):\n    if x is _M:\n        return 1\n    return 2\n"
                .to_string(),
            "assert f() == 1",
        ),
    ] {
        assert_eq!(
            classify(&source, body)?,
            ExposureClass::WeaklyExposed,
            "{source}{body}"
        );
    }
    Ok(())
}

/// Each test passes, or may pass, an equal value that is another object, and
/// so fails on the new code.
#[test]
fn an_equal_value_that_may_be_another_object_keeps_the_credit() -> Result<(), String> {
    for (source, body) in [
        (
            branch("level is \"build\""),
            "assert f(\"\".join([\"bu\", \"ild\"])) == 1",
        ),
        (branch("level is \"a b\""), "assert f(\"a b\") == 1"),
        (branch("level[:2] is \"##\""), "assert f(\"##x\") == 1"),
        (branch("level is 0"), "assert f(0.0) == 1"),
        // A NumPy dtype equals the builtin type it stands for.
        (branch("level.dtype is float"), "assert f(np.zeros(2)) == 1"),
        (
            branch("level is float"),
            "assert f(np.dtype(\"float64\")) == 1",
        ),
        (
            branch("level is not float"),
            "assert f(np.dtype(\"float64\")) == 2",
        ),
        (
            branch("level is float"),
            "kind = np.dtype(\"float64\")\n    assert f(kind) == 1",
        ),
        // One of several tests has another `int`.
        (
            branch("level is int"),
            "assert f(int) == 1\n\n\ndef test_other():\n    from kinds import int\n    assert f(int) == 1",
        ),
        (branch("kind(level) is int"), "assert f(3) == 1"),
        // CPython builds these one-character strings anew.
        (
            branch("level.lower() is \"y\""),
            "assert f(\"Y\") == 1\n    assert f(\"n\") == 2",
        ),
        (branch("str(level) is \"5\""), "assert f(5) == 1"),
        (branch("f\"{level}\" is \"5\""), "assert f(5) == 1"),
        (branch("level is \"5\""), "assert f(f\"{5}\") == 1"),
        (
            "def f(level):\n    low = level.lower()\n    if low is \"y\":\n        return 1\n    return 2\n"
                .to_string(),
            "assert f(\"Y\") == 1",
        ),
        (
            format!(
                "{}\n\ndef h(t):\n    return f(t)\n",
                branch("level is \"build\"")
            ),
            "from m import h\n    assert f(\"build\") == 1\n    assert h(\"BUILD\".lower()) == 1",
        ),
        // A list may hold any string.
        (
            branch("level[0] is \"y\""),
            "assert f([\"Y\".lower()]) == 1",
        ),
        // Another test reaches the owner with a value no row shows.
        (
            format!(
                "{}\n\ndef g(text):\n    return f(text.lower())\n",
                branch("level is \"build\"")
            ),
            "assert f(\"build\") == 1\n\n\ndef test_g():\n    from m import g\n    assert g(\"BUILD\") == 1",
        ),
        (branch("level is 1000"), "assert f(1000) == 1"),
        (branch("level is not []"), "assert f([]) == 2"),
        (ENUM.replace("Enum", "IntEnum"), "assert f(1) == 1"),
        (
            ENUM.replace(
                "    TWO = 2\n",
                "    TWO = 2\n\n    def __eq__(self, other):\n        return self.value == other\n",
            ),
            "assert f(1) == 1",
        ),
        (
            "LIMIT = 1000\n\n\ndef f(x):\n    if x is LIMIT:\n        return 1\n    return 2\n"
                .to_string(),
            "assert f(1000) == 1",
        ),
        (
            "def f(left, right):\n    if left is right:\n        return 1\n    return 2\n"
                .to_string(),
            "assert f([1], [1]) == 1",
        ),
        (
            FLAGS.replace("    k = kind(x)\n    if k is", "    if x is"),
            "assert f(0.0) == 1",
        ),
    ] {
        assert_eq!(
            classify(&source, body)?,
            ExposureClass::Exposed,
            "{source}{body}"
        );
    }
    Ok(())
}

/// Python warns about `is` with a literal when it compiles the module.
#[test]
fn a_run_that_fails_on_warnings_keeps_the_credit_of_a_literal() -> Result<(), String> {
    let literal = branch("level is \"build\"");
    let body = "assert f(\"build\") == 1";
    assert_eq!(classify_run(&literal, body, true)?, ExposureClass::Exposed);
    // `is Unit.ONE` raises no warning.
    assert_eq!(
        classify_run(ENUM, "assert f(Unit.ONE) == 1", true)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn another_edit_on_the_line_is_not_a_swap() {
    for (old, new) in [
        ("if a == 1:", "if a is 2:"),
        ("if a == 1:", "if a is not 1:"),
        ("if a == 1:", "if a == 1:"),
        ("if a == 1 and b:", "if a is 1 or b:"),
        ("    if a == 1:", "if a is 1:"),
    ] {
        assert!(super::swapped_comparisons(old, new).is_none(), "{new}");
    }
    let swaps = super::swapped_comparisons(
        "quote = mode == \"always\" or (",
        "quote = mode is \"always\" or (",
    );
    assert_eq!(
        swaps.map(|swaps| swaps
            .into_iter()
            .map(|swap| (swap.left, swap.right))
            .collect::<Vec<_>>()),
        Some(vec![(
            Some(super::Operand::Name("mode".to_string())),
            Some(super::Operand::Literal("\"always\"".to_string()))
        )])
    );
}
