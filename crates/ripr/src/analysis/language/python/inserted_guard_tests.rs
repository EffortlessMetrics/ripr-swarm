//! Pins for inserted `if` arms (#11739, RIPR-SPEC-0260, "Inserted arms") and
//! for the header spellings the guard walk reads.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::inserted_guard::inserted_arm_body;
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use crate::analysis::diff::ChangedLine;
use std::path::Path;

const OWNER_FILE: &str = "src/words.py";

/// The added lines `numbers` of `source`.
fn added(source: &str, numbers: &[usize]) -> Vec<ChangedLine> {
    source
        .lines()
        .enumerate()
        .filter(|(index, _)| numbers.contains(&(index + 1)))
        .map(|(index, text)| ChangedLine {
            line: index + 1,
            text: text.to_string(),
            new_side_line: index + 1,
        })
        .collect()
}

/// `inserted_arm_body` for the header on `header`, with `removed` old lines.
fn body(
    source: &str,
    header: usize,
    numbers: &[usize],
    removed: &[&str],
) -> Result<Option<usize>, String> {
    let owners = extract_owners(Path::new(OWNER_FILE), source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "f")
        .ok_or_else(|| "no owner f".to_string())?;
    let lines = added(source, numbers);
    let changed = lines
        .iter()
        .find(|line| line.line == header)
        .ok_or_else(|| "header is not an added line".to_string())?;
    let old: Vec<ChangedLine> = removed
        .iter()
        .map(|text| ChangedLine {
            line: header,
            text: (*text).to_string(),
            new_side_line: header,
        })
        .collect();
    Ok(inserted_arm_body(
        source,
        owner,
        changed,
        &lines,
        &old,
        |_| false,
    ))
}

#[test]
fn a_whole_inserted_arm_names_its_first_body_line() -> Result<(), String> {
    let plain = "def f(val):\n    y = 1\n    if not val:\n        # none\n        y = 2\n        return y\n\n    return y\n";
    assert_eq!(body(plain, 3, &[3, 4, 5, 6, 7], &[])?, Some(5));
    // The last arm of an existing chain leaves the other arms as they were.
    let chained = "def f(val):\n    if val == 1:\n        return 1\n    elif val == 2:\n        return 2\n    else:\n        return 3\n";
    assert_eq!(body(chained, 4, &[4, 5], &[])?, Some(5));
    Ok(())
}

#[test]
fn an_arm_that_held_old_code_or_has_another_arm_is_not_an_insertion() -> Result<(), String> {
    let wrapped = "def f(val):\n    y = 1\n    if not val:\n        y = 2\n    return y\n";
    // The body line was there before the edit, unpaired or moved.
    assert_eq!(body(wrapped, 3, &[3], &[])?, None);
    assert_eq!(body(wrapped, 3, &[3, 4], &["    y = 2"])?, None);
    // An `else` or `elif` arm runs for the inputs that fail the header.
    for tail in [
        "    else:\n        y = 3\n",
        "    elif val == 4:\n        y = 3\n",
    ] {
        let source =
            format!("def f(val):\n    y = 1\n    if not val:\n        y = 2\n{tail}    return y\n");
        assert_eq!(body(&source, 3, &[3, 4, 5, 6], &[])?, None, "{tail}");
    }
    // An old line that chose by a value ran for inputs the header turns away.
    for old in ["    y = 2 if val == 1 else 1", "    if val == 1:"] {
        assert_eq!(body(wrapped, 3, &[3, 4], &[old])?, None, "{old}");
    }
    assert_eq!(
        body(wrapped, 3, &[3, 4], &["    # only if needed"])?,
        Some(4)
    );
    // A new owner had no behavior to keep.
    assert_eq!(body(wrapped, 3, &[1, 2, 3, 4, 5], &[])?, None);
    // Only a branch header opens an arm.
    let looped = "def f(val):\n    y = 1\n    while val:\n        y = 2\n    return y\n";
    assert_eq!(body(looped, 3, &[3, 4], &[])?, None);
    Ok(())
}

#[test]
fn an_arm_that_changes_the_owner_by_being_there_is_not_read() -> Result<(), String> {
    for (arm, tail) in [
        // The owner becomes a generator.
        ("        yield 1\n", "    return y\n"),
        // `t`, `os` and `q` turn local, so the last line no longer finds them.
        ("        t = 2\n", "    return y + t\n"),
        ("        import os\n", "    return y + len(os.sep)\n"),
        (
            "        for q in val:\n            pass\n",
            "    return y + q\n",
        ),
        ("        global y\n", "    return y\n"),
        // Each `t` below looks like a binding and binds nothing in `f`.
        ("        t = 2\n", "    return dict(t=y) and t\n"),
        ("        t = 2\n", "    return val[t:]\n"),
        (
            "        t = 2\n",
            "    k = lambda t: t\n    return k(y) + t\n",
        ),
        (
            "        t = 2\n",
            "    k = {}\n    k[t] = 5\n    return k\n",
        ),
        (
            "        t = 2\n",
            "    def k():\n        t = 3\n        return t\n    return k() + t\n",
        ),
    ] {
        let source = format!("def f(val):\n    y = 1\n    if not val:\n{arm}{tail}");
        let lines: Vec<usize> = (3..=3 + arm.lines().count()).collect();
        assert_eq!(body(&source, 3, &lines, &[])?, None, "{arm}");
    }
    // A name the owner already binds, or one nothing else reads, changes nothing.
    for arm in ["        y = 2\n", "        val = 2\n", "        z = 2\n"] {
        let source = format!("def f(val):\n    y = 1\n    if not val:\n{arm}    return y\n");
        assert_eq!(body(&source, 3, &[3, 4], &[])?, Some(4), "{arm}");
    }
    // Two new arms that set one name do not vouch for each other.
    let twice = "def f(val):\n    if not val:\n        t = 2\n    if val == 9:\n        t = 3\n    return len(val) + t\n";
    assert_eq!(body(twice, 2, &[2, 3, 4, 5], &[])?, None);
    assert_eq!(body(twice, 4, &[2, 3, 4, 5], &[])?, None);
    // An arm that was there before does.
    assert_eq!(body(twice, 2, &[2, 3], &[])?, Some(3));
    // The same holds in a method, and when the arm is all its block holds.
    let method = "class Box:\n    def f(self, val):\n        y = 1\n        if not val:\n            y = 2\n        return y\n";
    assert_eq!(body(method, 4, &[4, 5], &[])?, Some(5));
    let sole = "def f(val):\n    y = 1\n    for item in val:\n        if not item:\n            y = 2\n    return y\n";
    assert_eq!(body(sole, 4, &[4, 5], &[])?, Some(5));
    Ok(())
}

#[test]
fn an_operand_that_may_raise_settles_nothing_after_it() {
    // `d["k"]` is the operand no reader answers.
    let reads = |operand: &str| match operand {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    };
    for (condition, expected) in [
        ("no and d[\"k\"]", Some(false)),
        ("d[\"k\"] and no", None),
        ("yes and d[\"k\"] and no", None),
        ("yes and no and d[\"k\"]", Some(false)),
        ("(d[\"k\"] and no)", None),
        ("not (no and d[\"k\"])", Some(true)),
        ("not (d[\"k\"] and no)", None),
        ("yes or d[\"k\"]", Some(true)),
        ("no or d[\"k\"]", None),
        ("no or no and d[\"k\"]", Some(false)),
    ] {
        assert_eq!(
            super::guard_atoms::holds_in_order(condition, &reads),
            expected,
            "{condition}"
        );
    }
}

/// Classify the owner's `n += 7` line, edited from `n += 6`, against
/// `assert f(..) == ..`.
fn classify_step(owner: &str, call: &str, expected: &str) -> Result<ExposureClass, String> {
    let (index, new_line) = owner
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("+= 7"))
        .ok_or_else(|| "owner has no marked line".to_string())?;
    classify_change_with_context(
        Path::new(OWNER_FILE),
        index + 1,
        new_line,
        Some(&new_line.replace('7', "6")),
        &extract_owners(Path::new(OWNER_FILE), owner),
        &extract_tests(
            Path::new("tests/test_words.py"),
            &format!(
                "from src.words import f\n\n\ndef test_f():\n    assert {call} == {expected}\n"
            ),
        ),
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

/// `f` with `before`, then `header` around the marked line.
fn stepped(before: &str, header: &str) -> String {
    format!("def f(val):\n    n = 0\n{before}    {header}\n        n += 7\n    return n\n")
}

#[test]
fn a_header_with_a_comment_an_earlier_test_or_a_not_atom_is_read() -> Result<(), String> {
    let big = "    if val > 5:  # big\n        n = 1\n";
    for (before, header, call) in [
        ("", "if val > 5:  # big", "f(1)"),
        ("", "while val > 5 and n < 7:  # big", "f(1)"),
        ("", "for y in val:  # each", "f([])"),
        (big, "else:", "f(9)"),
        // `if val:` tests `val`; it is not the annotation `val: ...`.
        ("    if val:\n        pass\n", "if val == 3:", "f(1)"),
        ("    while val:\n        break\n", "if val == 3:", "f(1)"),
        (
            "    for y in val:\n        pass\n",
            "if val == \"q\":",
            "f(\"a\")",
        ),
        ("", "if not isinstance(val, str):", "f(\"a\")"),
        ("", "if not val.startswith(\"a\"):", "f(\"ab\")"),
    ] {
        assert_eq!(
            classify_step(&stepped(before, header), call, "0")?,
            ExposureClass::WeaklyExposed,
            "{before}{header} for {call}"
        );
    }
    Ok(())
}

#[test]
fn an_entered_or_rebound_guard_keeps_exposed() -> Result<(), String> {
    let big = "    if val > 5:  # big\n        n = 1\n";
    for (before, header, call) in [
        ("", "if val > 5:  # big", "f(9)"),
        ("", "if val == \"#\":  # hash", "f(\"#\")"),
        (big, "else:", "f(1)"),
        ("    if val:\n        val = 3\n", "if val == 3:", "f(1)"),
        ("    if val: val = 3\n", "if val == 3:", "f(1)"),
        (
            "    if val:\n        val: int = 3\n",
            "if val == 3:",
            "f(1)",
        ),
        ("    if (val := 3):\n        pass\n", "if val == 3:", "f(1)"),
        (
            "    while val:\n        val = val[1:]\n",
            "if val == \"\":",
            "f(\"a\")",
        ),
        (
            "    with open(val) as val:\n        pass\n",
            "if val != 3:",
            "f(3)",
        ),
        (
            "    for val in \"aq\":\n        pass\n",
            "if val == \"q\":",
            "f(\"a\")",
        ),
        ("", "if not isinstance(val, int):", "f(\"a\")"),
    ] {
        assert_eq!(
            classify_step(&stepped(before, header), call, "7")?,
            ExposureClass::Exposed,
            "{before}{header} for {call}"
        );
    }
    Ok(())
}
