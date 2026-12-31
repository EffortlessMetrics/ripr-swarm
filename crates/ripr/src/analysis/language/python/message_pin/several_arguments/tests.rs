#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::super::assertion_selection::PythonAssertionFocus;
use super::super::super::owners_tests::{extract_owners, extract_tests};
use super::super::super::probe_shape::classify_probe_shape;
use super::super::super::related_tests::related_test_candidates;
use super::super::python_message_pin_gap;
use super::*;

/// The gap reason for one edited line of `source`, where `new` stands, under
/// tests that expect `patterns`.
fn reason(
    source: &str,
    old: &str,
    new: &str,
    class: &str,
    patterns: &[&str],
) -> Result<Option<String>, String> {
    let line = source
        .lines()
        .position(|line| line == new)
        .ok_or_else(|| format!("{new} is not in the source"))?
        + 1;
    let owner = extract_owners(Path::new("subject.py"), source)
        .into_iter()
        .find(|owner| owner.name == "check")
        .ok_or("no owner")?;
    let mut test = "import pytest\n\nfrom subject import check\n".to_string();
    for (index, pattern) in patterns.iter().enumerate() {
        test.push_str(&format!(
            "\n\ndef test_check_{index}():\n    with pytest.raises({class}, match=\"{pattern}\"):\n        check(1)\n"
        ));
    }
    let tests = extract_tests(Path::new("tests/test_check.py"), &test);
    let candidates = related_test_candidates(&owner, &tests);
    if candidates.len() != patterns.len() {
        return Err(format!("{} related tests", candidates.len()));
    }
    let focus = PythonAssertionFocus::for_change(classify_probe_shape(new).0, new, Some(old));
    Ok(python_message_pin_gap(
        new,
        Some(old),
        &owner,
        Some(source),
        line,
        &candidates,
        &focus,
    )
    .map(|gap| gap.reason))
}

const ONE_LINE: &str =
    "def check(s):\n    if s:\n        raise ValueError(\"wrong statement\", s)\n    return 1\n";
const OLD: &str = "        raise ValueError(\"invalid statement\", s)";
const NEW: &str = "        raise ValueError(\"wrong statement\", s)";

#[test]
fn a_pattern_in_both_messages_is_a_gap_with_a_second_argument() -> Result<(), String> {
    let found = reason(ONE_LINE, OLD, NEW, "ValueError", &["statement"])?;
    let found = found.ok_or("no gap")?;
    assert!(
        found.contains(
            "the old message \"invalid statement\" and the new message \"wrong statement\" alike"
        ),
        "{found}"
    );
    Ok(())
}

#[test]
fn a_pattern_that_tells_the_messages_apart_keeps_its_credit() -> Result<(), String> {
    for pattern in ["invalid", "invalid statement", "d statement"] {
        assert_eq!(
            reason(ONE_LINE, OLD, NEW, "ValueError", &[pattern])?,
            None,
            "{pattern}"
        );
        assert_eq!(
            reason(ONE_LINE, OLD, NEW, "ValueError", &["statement", pattern])?,
            None,
            "{pattern} beside another"
        );
    }
    Ok(())
}

#[test]
fn a_pattern_that_may_cross_into_another_argument_is_not_read() -> Result<(), String> {
    // `t` ends either message, so the argument after it may finish the match.
    assert_eq!(reason(ONE_LINE, OLD, NEW, "ValueError", &["t for"])?, None);
    Ok(())
}

#[test]
fn a_pattern_for_another_argument_does_not_read_the_edit() -> Result<(), String> {
    let found = reason(ONE_LINE, OLD, NEW, "ValueError", &["zzz"])?;
    let found = found.ok_or("no gap")?;
    assert!(
        found.contains("outside the other arguments, so it does not read the changed text"),
        "{found}"
    );
    // The text a project class builds from its arguments is not known.
    let source = ONE_LINE.replace("ValueError", "ParseError");
    let (old, new) = (
        OLD.replace("ValueError", "ParseError"),
        NEW.replace("ValueError", "ParseError"),
    );
    assert_eq!(reason(&source, &old, &new, "ParseError", &["zzz"])?, None);
    assert!(reason(&source, &old, &new, "ParseError", &["statement"])?.is_some());
    Ok(())
}

#[test]
fn a_raise_over_several_lines_is_read() -> Result<(), String> {
    let source =
        "def check(s):\n    raise ValueError(\n        \"wrong statement\",\n        s,\n    )\n";
    let (old, new) = (
        "        \"invalid statement\",",
        "        \"wrong statement\",",
    );
    assert!(reason(source, old, new, "ValueError", &["statement"])?.is_some());
    assert_eq!(reason(source, old, new, "ValueError", &["invalid"])?, None);
    Ok(())
}

fn read(source: &str, old: &str, line: usize) -> Option<(String, String)> {
    let new = source.lines().nth(line - 1)?;
    argument_message(new, old, Some(source), line).map(|read| (read.old, read.new))
}

#[test]
fn an_edit_of_one_text_argument_is_read_with_its_values() {
    let around = |text: &str| format!("{HOLE}{text}{HOLE}");
    for (new, old, old_text, new_text) in [
        ("raise E(1, \"b\")", "raise E(1, \"a\")", "a", "b"),
        ("raise E(\"b\", at=1)", "raise E(\"a\", at=1)", "a", "b"),
        ("raise E(1, msg=\"b\")", "raise E(1, msg=\"a\")", "a", "b"),
        (
            "raise E(\"b\", 1) from err",
            "raise E(\"a\", 1) from err",
            "a",
            "b",
        ),
        ("raise E(\"don't\", 1)", "raise E(\"do\", 1)", "do", "don't"),
        (
            "raise E(f\"b{x}\", 1)",
            "raise E(f\"a{x}\", 1)",
            "a\u{E000}",
            "b\u{E000}",
        ),
    ] {
        assert_eq!(
            read(new, old, 1),
            Some((around(old_text), around(new_text))),
            "{new}"
        );
    }
}

#[test]
fn an_edit_of_anything_else_is_not_read() {
    for (new, old) in [
        ("raise E(\"b\")", "raise E(\"a\")"),
        ("raise E(\"b\", 1)", "raise E(\"a\", 2)"),
        ("raise E(\"b\", 1)", "raise F(\"a\", 1)"),
        ("raise E(\"b\", 1)", "raise E(\"a\")"),
        ("raise E(\"b\", 1) from x", "raise E(\"a\", 1)"),
        ("raise E(\"b\", at=1)", "raise E(\"a\", to=1)"),
        ("raise E(\"b\", 'c')", "raise E(\"a\", 'd')"),
        ("raise E(b, 'c')", "raise E(a, 'c')"),
        ("raise E(f\"b{x}\", 1)", "raise E(f\"a{y}\", 1)"),
        ("raise E(f\"it's {x}\", 1)", "raise E(f\"its {x}\", 1)"),
        ("raise E(\"b\\n\", 1)", "raise E(\"a\\n\", 1)"),
        ("return E(\"b\", 1)", "return E(\"a\", 1)"),
    ] {
        assert_eq!(read(new, old, 1), None, "{new}");
    }
    // The text goes on over the next line.
    let source = "raise E(\n    \"b \"\n    \"c\", 1)\n";
    assert_eq!(read(source, "    \"a \"", 2), None);
}

#[test]
fn a_test_that_reads_the_caught_exception_is_left_alone() {
    let head = "def test_a():\n    with pytest.raises(E, match=\"a\") as caught:";
    for after in ["", "  # as before", "\n        check(1)\n    done(1)"] {
        assert!(
            !reads_caught_exception(&format!("{head}{after}")),
            "{after}"
        );
    }
    for after in [
        "\n        check(1)\n    given = caught.value.args",
        "  # why\n        check(1)\n    self.look(caught)",
    ] {
        assert!(reads_caught_exception(&format!("{head}{after}")), "{after}");
    }
    assert!(reads_caught_exception(
        "with raises(E, match=\"a\") as e: check(1)\nassert e.value.args"
    ));
}
