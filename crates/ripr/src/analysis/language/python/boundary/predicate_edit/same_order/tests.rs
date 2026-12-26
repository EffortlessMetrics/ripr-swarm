#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::{operator_edit, region};
use crate::analysis::language::python::classify::{
    PythonNoBehaviorContext, classify_change_with_context,
};
use crate::analysis::language::python::module_value::ForeignWrites;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;
use std::path::Path;

/// The class of the edit `old` to `new` of the one line of `source` that
/// holds `EDIT`, with one assertion per entry of `calls`.
fn class(source: &str, old: &str, new: &str, calls: &[&str]) -> Result<ExposureClass, String> {
    class_beside("", source, old, new, calls)
}

/// [`class`] with another module of the text `other`.
fn class_beside(
    other: &str,
    source: &str,
    old: &str,
    new: &str,
    calls: &[&str],
) -> Result<ExposureClass, String> {
    let (file, test_file) = (Path::new("src/m.py"), Path::new("tests/test_m.py"));
    let at = source
        .lines()
        .position(|line| line.contains("EDIT"))
        .ok_or("the source must hold the edited line")?;
    let template = source.lines().nth(at).ok_or("the edited line")?;
    let (old_line, new_line) = (template.replace("EDIT", old), template.replace("EDIT", new));
    // An odd count of quotes above the line leaves a text open on it.
    let above: String = source.lines().take(at).collect();
    let in_text = above.matches("\"\"\"").count() % 2 == 1;
    let source = source.replace("EDIT", new);
    let tests: String = calls
        .iter()
        .enumerate()
        .map(|(index, call)| format!("def test_{index}():\n    assert {call}\n\n\n"))
        .collect();
    let tests = format!("from src.m import f\n\n\n{tests}");
    let mut owners = extract_owners(file, &source);
    let writes = ForeignWrites::scan(
        file,
        [(Path::new("src/other.py"), other)].into_iter(),
        false,
    );
    for module in owners.iter_mut().filter(|owner| owner.is_module_owner()) {
        module.foreign_writes = writes.clone();
    }
    classify_change_with_context(
        file,
        at + 1,
        &new_line,
        Some(&old_line),
        &owners,
        &extract_tests(test_file, &tests),
        PythonNoBehaviorContext {
            sole_line_replacement: true,
            new_line_in_multiline_string: in_text,
            ..Default::default()
        },
        Some(&source),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| format!("{old} -> {new} must produce a finding"))
}

const TWO: &str = "def f(n):\n    if EDIT:\n        return \"one\"\n    return \"many\"\n";
const ARMS: &str = "def f(level):\n    if level == \"major\":\n        return \"M\"\n    elif EDIT:\n        out = \"m\"\n    else:\n        out = \"o\"\n    return out\n";

#[test]
fn inputs_that_give_both_operators_the_same_answer_earn_no_credit() -> Result<(), String> {
    for (source, old, new, calls) in [
        (
            TWO,
            "n <= 1",
            "n == 1",
            vec!["f(1) == \"one\"", "f(2) == \"many\""],
        ),
        (
            TWO,
            "n >= 1",
            "n == 1",
            vec!["f(1) == \"one\"", "f(0) == \"many\""],
        ),
        (TWO, "1 >= n", "1 == n", vec!["f(1) == \"one\""]),
        (
            TWO,
            "n > 1",
            "n != 1",
            vec!["f(1) == \"many\"", "f(2) == \"one\""],
        ),
        (
            ARMS,
            "level == \"minor\"",
            "level >= \"minor\"",
            vec![
                "f(\"minor\") == \"m\"",
                "f(\"major\") == \"M\"",
                "f(\"build\") == \"o\"",
            ],
        ),
        (
            ARMS,
            "level == \"minor\" and level",
            "level >= \"minor\" and level",
            vec!["f(\"minor\") == \"m\"", "f(\"build\") == \"o\""],
        ),
        (
            "def f(n):\n    return EDIT\n",
            "n <= 1",
            "n == 1",
            vec!["f(1) is True", "f(2) is False"],
        ),
    ] {
        assert_eq!(
            class(source, old, new, &calls)?,
            ExposureClass::WeaklyExposed,
            "{old} -> {new} {calls:?}"
        );
    }
    Ok(())
}

#[test]
fn an_input_that_tells_the_operators_apart_keeps_its_reading() -> Result<(), String> {
    for (source, old, new, calls) in [
        (TWO, "n <= 1", "n == 1", vec!["f(0) == \"one\""]),
        (
            TWO,
            "n >= 1",
            "n == 1",
            vec!["f(1) == \"one\"", "f(2) == \"one\""],
        ),
        (
            ARMS,
            "level == \"minor\"",
            "level >= \"minor\"",
            vec!["f(\"minor\") == \"m\"", "f(\"patch\") == \"o\""],
        ),
        // Strings have an order too, also in a function of two returns.
        (
            "def f(level):\n    if EDIT:\n        return \"m\"\n    return \"o\"\n",
            "level == \"minor\"",
            "level >= \"minor\"",
            vec!["f(\"minor\") == \"m\"", "f(\"patch\") == \"o\""],
        ),
        // The name is bound again, so the call does not fix it.
        (
            "def f(n):\n    for n in range(n):\n        if EDIT:\n            return \"one\"\n    return \"many\"\n",
            "n <= 1",
            "n == 1",
            vec!["f(5) == \"one\""],
        ),
        // Another call runs the function with a value no test spells.
        (
            "def f(n):\n    if n > 3:\n        return f(n - 5)\n    if EDIT:\n        return \"one\"\n    return \"many\"\n",
            "n <= 1",
            "n == 1",
            vec!["f(5) == \"one\""],
        ),
    ] {
        assert_eq!(
            class(source, old, new, &calls)?,
            ExposureClass::Exposed,
            "{old} -> {new} {calls:?}"
        );
    }
    Ok(())
}

#[test]
fn a_constant_another_module_writes_is_not_fixed() -> Result<(), String> {
    let source = "LIMIT = 1\n\n\ndef f(n):\n    return EDIT\n";
    for (other, expected) in [
        ("import src.m\n\nsrc.m.LIMIT = 2\n", ExposureClass::Exposed),
        (
            "import src.m\n\nTOP = src.m.LIMIT\n",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let calls = ["f(1) is True"];
        assert_eq!(
            class_beside(other, source, "n <= LIMIT", "n == LIMIT", &calls)?,
            expected,
            "{other}"
        );
    }
    Ok(())
}

#[test]
fn only_a_changed_operator_between_equal_operands_is_read() -> Result<(), String> {
    for (old, new, expected) in [
        ("if n <= 1:", "if n == 1:", Some("n < 1")),
        ("elif n == 1:", "elif n >= 1:  # wide", Some("n > 1")),
        (
            "while not n == 1.5:",
            "while not n < 1.5:",
            Some("n <= 1.5"),
        ),
        (
            "return a and n < 'b'",
            "return a and n != 'b'",
            Some("n > 'b'"),
        ),
        // Equality alone tells these apart; the boundary rule reads them.
        ("if n < 1:", "if n <= 1:", None),
        // Everything but equality does.
        ("if n < 1:", "if n > 1:", None),
        ("if n == 1:", "if n != 1:", None),
        // More than the operator changed, or it is not one plain comparison.
        ("if n <= 1:", "if n == 2:", None),
        ("if n <= 1 and a:", "if n == 1 and b:", None),
        ("if 0 < n <= 1:", "if 0 < n == 1:", None),
        ("if len(n) <= 1:", "if len(n) == 1:", None),
        ("if n == 1:", "if n is 1:", None),
        ("elif n <= 1:", "if n == 1:", None),
        ("while n <= 1:", "if n == 1:", None),
        (
            "return n <= 1 and a == 'range: 1'",
            "return n == 1 and a == 'range: 2'",
            None,
        ),
        ("    if n <= 1:", "        if n == 1:", None),
        ("return n <= 1 \\", "return n == 1 \\", None),
    ] {
        assert_eq!(
            operator_edit(old, new)
                .and_then(|edit| region(&edit))
                .as_deref(),
            expected,
            "{old} -> {new}"
        );
    }
    Ok(())
}

/// The owner returns a text that spells the comparison, so a test of the text
/// notices the edit whatever `n` is (#21962).
#[test]
fn an_edit_inside_a_text_is_no_comparison() -> Result<(), String> {
    for line in ["    if EDIT:", "    return EDIT"] {
        let source =
            format!("def f(n):\n    return \"\"\"def g(n):\n{line}\n        pass\n\"\"\"\n");
        let text = format!(
            "f(1) == \"def g(n):\\n{}\\n        pass\\n\"",
            line.replace("EDIT", "n == 1")
        );
        assert_eq!(
            class(&source, "n <= 1", "n == 1", &[&text])?,
            ExposureClass::Exposed,
            "{line}"
        );
    }
    Ok(())
}
