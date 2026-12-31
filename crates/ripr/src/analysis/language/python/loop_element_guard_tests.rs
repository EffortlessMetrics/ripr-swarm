//! Pins for guards on a loop element (#11739, RIPR-SPEC-0260, "Understood
//! guard forms"): rows no element of which enters the guard stop crediting
//! `exposed`, and every row that may enter it keeps the credit.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_FILE: &str = "src/words.py";

/// Classify the owner's `out.append("x")` line, edited from `"w"`, against
/// one `assert expand(..) == ..` test.
fn classify_marker(owner: &str, call: &str, expected: &str) -> Result<ExposureClass, String> {
    let (index, new_line) = owner
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("\"x\""))
        .ok_or_else(|| "owner has no marked line".to_string())?;
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let tests = extract_tests(
        Path::new("tests/test_words.py"),
        &format!(
            "from src.words import expand\n\n\ndef test_expand():\n    assert {call} == {expected}\n"
        ),
    );
    classify_change_with_context(
        Path::new(OWNER_FILE),
        index + 1,
        new_line,
        Some(&new_line.replace("\"x\"", "\"w\"")),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

/// `expand` with `before` ahead of the loop, a guard on each element, and
/// `after` closing the loop body.
fn guarded(before: &str, guard: &str, after: &str) -> String {
    format!(
        "def expand(args):\n    out = []\n{before}    for arg in args:\n        if {guard}:\n            out.append(\"x\")\n        out.append(arg)\n{after}    return out\n"
    )
}

#[test]
fn a_guard_no_loop_element_enters_does_not_credit() -> Result<(), String> {
    for (guard, call) in [
        ("not arg", "expand([\"a\", \"b\"])"),
        ("arg is None", "expand([\"a\"])"),
        ("arg == \"z\"", "expand((\"a\", \"b\"))"),
        ("arg in (\"p\", \"q\")", "expand([\"a\"])"),
        ("arg > 5", "expand([1, 2])"),
        ("isinstance(arg, int)", "expand([\"a\"])"),
        ("arg.startswith(\"-\")", "expand([\"a\"])"),
        ("not arg or arg == \"z\"", "expand([\"a\"])"),
        ("len(arg) > 3", "expand([\"a\"])"),
    ] {
        assert_eq!(
            classify_marker(&guarded("", guard, ""), call, "[\"a\"]")?,
            ExposureClass::WeaklyExposed,
            "{guard} for {call}"
        );
    }
    // The next iteration binds the element again, so a later rebinding does
    // not reach the guard.
    assert_eq!(
        classify_marker(
            &guarded("", "not arg", "        arg = arg[1:]\n"),
            "expand([\"a\"])",
            "[\"a\"]"
        )?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_guard_some_loop_element_enters_keeps_exposed() -> Result<(), String> {
    for (guard, call) in [
        ("not arg", "expand([\"a\", \"\"])"),
        ("arg is None", "expand([\"a\", None])"),
        ("arg > 5", "expand((1, 9))"),
        ("isinstance(arg, int)", "expand([\"a\", 1])"),
        ("arg.startswith(\"-\")", "expand([\"-a\"])"),
        // A string's characters and a computed element are not read.
        ("arg == \"z\"", "expand(\"ab\")"),
        ("not arg", "expand([\"a\", str()])"),
    ] {
        assert_eq!(
            classify_marker(&guarded("", guard, ""), call, "[\"a\"]")?,
            ExposureClass::Exposed,
            "{guard} for {call}"
        );
    }
    Ok(())
}

#[test]
fn a_loop_that_may_bind_another_value_keeps_exposed() -> Result<(), String> {
    let shadowed = format!(
        "def len(value):\n    return 9\n\n\n{}",
        guarded("", "len(arg) > 3", "")
    );
    for owner in [
        // The list grows, or is another list, before or inside the loop.
        guarded("    args.append(\"\")\n", "not arg", ""),
        guarded("    more = args\n    more.append(\"\")\n", "not arg", ""),
        guarded("    args = [arg[1:] for arg in args]\n", "not arg", ""),
        guarded("", "not arg", "        if len(args) < 2:\n            args.append(\"\")\n"),
        // The element changes before the guard, or in a loop inside.
        guarded("", "not arg", "").replace(
            "    for arg in args:\n",
            "    for arg in args:\n        arg = arg[1:]\n",
        ),
        "def expand(args):\n    out = []\n    for arg in args:\n        while arg:\n            arg = arg[1:]\n            if not arg:\n                out.append(\"x\")\n    return out\n".to_string(),
        shadowed,
    ] {
        assert_eq!(
            classify_marker(&owner, "expand([\"a\"])", "[\"a\"]")?,
            ExposureClass::Exposed,
            "{owner}"
        );
    }
    Ok(())
}
