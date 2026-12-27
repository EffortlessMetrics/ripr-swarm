//! Public-API cases for boundary inputs the Python reader could not place
//! (#20255): a condition on a sequence's length, and a parameter the owner
//! rebinds only after the changed condition. Also a table of argument lists
//! passed as `f(*args)` (#20516).
//!
//! Every refusal case also carries a test that passes its input through a
//! `*list(args)` row, which the reader cannot see, so a refused shape reads
//! `weakly_exposed` and only a placed boundary reads `exposed`.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

#![cfg(feature = "lang-python")]

use ripr::app::{CheckInput, Mode, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-python-length-boundary-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A related test whose input the reader cannot see.
const UNREAD: &str = "@pytest.mark.parametrize(\"args, expected\", [([[1]], \"small\")])\ndef test_rows(args, expected):\n    assert pick(*list(args)) == expected\n";

/// The one finding on `after`, for the edit that replaces the line `before`
/// by `after` (or adds `after` when `before` is empty) in `owner`, whose text
/// already holds `after`.
fn finding(owner: &str, before: &str, after: &str, tests: &str) -> Result<Value, String> {
    let package = [("tests/__init__.py", "")];
    finding_beside(owner, before, after, tests, &package)
}

fn finding_beside(
    owner: &str,
    before: &str,
    after: &str,
    tests: &str,
    files: &[(&str, &str)],
) -> Result<Value, String> {
    let line = owner
        .lines()
        .position(|text| text == after)
        .map(|at| at + 1)
        .ok_or("the owner must hold the changed line")?;
    let (range, removed) = if before.is_empty() {
        (format!("{},0", line - 1), String::new())
    } else {
        (format!("{line},1"), format!("-{before}\n"))
    };
    let diff = format!(
        "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -{range} +{line},1 @@\n{removed}+{after}\n"
    );
    let scratch = Scratch::create()?;
    scratch.write("size.py", owner)?;
    for (path, text) in files {
        scratch.write(path, text)?;
    }
    scratch.write(
        "tests/test_size.py",
        &format!("import pytest\nfrom size import pick\n\n\n{tests}"),
    )?;
    scratch.write("change.diff", &diff)?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Fast,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let findings = json["findings"].as_array().ok_or("missing findings")?;
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one finding: {json}"));
    };
    Ok(finding.clone())
}

fn class(finding: &Value) -> &str {
    finding["classification"].as_str().unwrap_or("")
}

fn missing(finding: &Value) -> &str {
    finding["missing"][0].as_str().unwrap_or("")
}

/// One exact assertion per `(argument, result)` pair, in one test.
fn asserts(calls: &[(&str, &str)]) -> String {
    let lines: String = calls
        .iter()
        .map(|(argument, result)| format!("    assert pick({argument}) == \"{result}\"\n"))
        .collect();
    format!("def test_pick():\n{lines}\n\n")
}

/// `pick(xs)` that runs `setup`, then tests `condition`.
fn owner(setup: &[&str], condition: &str) -> String {
    let setup: String = setup.iter().map(|line| format!("    {line}\n")).collect();
    format!("def pick(xs):\n{setup}    {condition}\n        return \"big\"\n    return \"small\"\n")
}

/// The finding for the condition edit `before` -> `after` behind `setup`.
fn edited(setup: &[&str], before: &str, after: &str, tests: &str) -> Result<Value, String> {
    finding(
        &owner(setup, after),
        &format!("    {before}"),
        &format!("    {after}"),
        tests,
    )
}

const FIVE: &str = "[1, 2, 3, 4, 5]";
const SIX: &str = "[1, 2, 3, 4, 5, 6]";
const OLD: &str = "if len(xs) > 5:";
const NEW: &str = "if len(xs) >= 5:";

#[test]
fn a_literal_length_on_the_boundary_is_credited_beside_an_unread_row() -> Result<(), String> {
    for (name, setup, name_read, argument) in [
        ("a list", &[][..], "xs", FIVE),
        ("a tuple", &[][..], "xs", "(1, 2, 3, 4, 5)"),
        ("a string", &[][..], "xs", "\"abcde\""),
        ("nested items", &[][..], "xs", "[[1], f(2), 3, [4, 5], 6]"),
        (
            "a comprehension copy",
            &["ys = [str(x) for x in xs]"][..],
            "ys",
            FIVE,
        ),
        ("a list copy", &["ys = list(xs)"][..], "ys", FIVE),
        ("a sorted copy", &["ys = sorted(xs)"][..], "ys", FIVE),
        (
            "earlier reads",
            &[
                "# xs may be empty",
                "if not xs:",
                "    return \"none\"",
                "first = xs[0]",
            ][..],
            "xs",
            FIVE,
        ),
    ] {
        let found = edited(
            setup,
            &format!("if len({name_read}) > 5:"),
            &format!("if len({name_read}) >= 5:"),
            &(asserts(&[(argument, "big")]) + UNREAD),
        )?;
        assert_eq!(class(&found), "exposed", "{name}: {}", missing(&found));
    }
    Ok(())
}

#[test]
fn a_length_both_versions_treat_alike_is_a_named_gap() -> Result<(), String> {
    for (name, before, after, argument, result, needed) in [
        (
            "off the boundary",
            OLD,
            NEW,
            "[1, 2]",
            "small",
            "len(xs) == 5",
        ),
        // `> 5` -> `> 4` differs at 5, not where the new operands are equal.
        (
            "a moved bound",
            OLD,
            "if len(xs) > 4:",
            "[1, 2, 3, 4]",
            "small",
            "len(xs) == 5",
        ),
        // A reversed comparison is false on both sides at the bound itself.
        (
            "a reversed operator",
            OLD,
            "if len(xs) < 5:",
            FIVE,
            "small",
            "len(xs) == 4",
        ),
    ] {
        let found = edited(&[], before, after, &asserts(&[(argument, result)]))?;
        assert_eq!(class(&found), "weakly_exposed", "{name}");
        assert!(
            missing(&found).contains(needed),
            "{name}: {}",
            missing(&found)
        );
    }
    // An unread sibling call may already pass the length, so none is named as
    // the missing one, but the reason says what the read calls lack.
    let found = edited(&[], OLD, NEW, &(asserts(&[("[1, 2]", "small")]) + UNREAD))?;
    assert_eq!(class(&found), "weakly_exposed");
    assert!(
        missing(&found).contains("none passes len(xs) equal to 5 (observed: 2)"),
        "{}",
        missing(&found)
    );
    Ok(())
}

#[test]
fn a_length_the_owner_can_change_is_not_placed() -> Result<(), String> {
    for (name, setup) in [
        ("an append", &["xs.append(1)"][..]),
        ("a rebinding to a slice", &["xs = xs[1:]"][..]),
        ("a rebinding to another name", &["xs = other"][..]),
        ("an augmented assignment", &["xs += [1]"][..]),
        ("a slice store", &["xs[0:0] = [1]"][..]),
        ("a delete", &["del xs[0]"][..]),
        ("an alias", &["ys = xs", "ys.append(1)"][..]),
        ("a lambda default", &["g = lambda a=xs.append(1): 0"][..]),
        (
            "a comment-like f-string line",
            &["text = f\"\"\"", "#{xs.append(1)}\"\"\""][..],
        ),
        ("an f-string field", &["text = f\"{xs.append(1)}\""][..]),
        ("a call that takes it", &["log(xs)"][..]),
        ("a loop target", &["for xs in [xs]:", "    pass"][..]),
        (
            "a with target",
            &["with open(\"a\") as xs:", "    pass"][..],
        ),
        ("a local len", &["len = max"][..]),
        (
            "an arm that takes the bound",
            &["if len(xs) > 4:", "    return \"big\""][..],
        ),
    ] {
        let found = edited(setup, OLD, NEW, &(asserts(&[(FIVE, "big")]) + UNREAD))?;
        assert_eq!(class(&found), "weakly_exposed", "{name}");
    }
    for (name, build) in [
        ("a filtered copy", "ys = [x for x in xs if x > 1]"),
        ("a set", "ys = set(xs)"),
        ("two loops", "ys = [x for x in xs for _ in xs]"),
    ] {
        let found = edited(
            &[build],
            "if len(ys) > 5:",
            "if len(ys) >= 5:",
            &(asserts(&[(FIVE, "small")]) + UNREAD),
        )?;
        assert_eq!(class(&found), "weakly_exposed", "{name}");
    }
    for (name, argument) in [
        ("a set display", "{1, 1, 1, 1, 1}"),
        ("a starred item", "[*a, 2, 3, 4, 5]"),
        ("a comprehension", "[x for x in range(5)]"),
    ] {
        let found = edited(&[], OLD, NEW, &(asserts(&[(argument, "big")]) + UNREAD))?;
        assert_eq!(class(&found), "weakly_exposed", "{name}");
    }
    Ok(())
}

/// Without an unread row beside them, these inputs are readable list displays
/// the reader cannot place against the condition's own computation (#20275).
#[test]
fn a_readable_list_beside_a_computed_operand_is_not_a_judged_input() -> Result<(), String> {
    for (name, setup, after, before, argument, result) in [
        (
            "a list the owner shortens first",
            &["xs.pop()"][..],
            NEW,
            OLD,
            FIVE,
            "small",
        ),
        (
            "a filtered copy",
            &["ys = [x for x in xs if x > 1]"][..],
            "if len(ys) >= 5:",
            "if len(ys) > 5:",
            FIVE,
            "small",
        ),
        (
            "an earlier arm over an item",
            &["if xs[0] == 1:", "    return \"big\""][..],
            NEW,
            OLD,
            FIVE,
            "big",
        ),
        (
            "a sum",
            &[][..],
            "if sum(xs) >= 5:",
            "if sum(xs) > 5:",
            "[1, 1]",
            "small",
        ),
        (
            "a first item",
            &[][..],
            "if xs[0] >= 5:",
            "if xs[0] > 5:",
            "[1]",
            "small",
        ),
    ] {
        let found = edited(setup, before, after, &asserts(&[(argument, result)]))?;
        assert_eq!(class(&found), "weakly_exposed", "{name}: {found}");
        assert!(
            missing(&found).contains("compares a computed operand"),
            "{name}: {found}"
        );
        assert_eq!(
            found["activation"]["missing_discriminators"]
                .as_array()
                .map(Vec::len),
            Some(0),
            "no input is named for {name}: {found}"
        );
    }
    // The controls: a length the reader places keeps both of its answers.
    let on = edited(&[], OLD, NEW, &asserts(&[(FIVE, "big")]))?;
    assert_eq!(class(&on), "exposed", "{on}");
    let off = edited(&[], OLD, NEW, &asserts(&[(SIX, "big")]))?;
    assert_eq!(class(&off), "weakly_exposed", "{off}");
    assert!(!missing(&off).contains("computed operand"), "{off}");
    Ok(())
}

#[test]
fn a_call_that_may_leave_before_the_condition_is_no_witness() -> Result<(), String> {
    for (name, setup) in [
        (
            "an arm with an else",
            &[
                "if len(xs) == 5:",
                "    return \"five\"",
                "else:",
                "    pass",
            ][..],
        ),
        (
            "a leaving elif",
            &[
                "if not xs:",
                "    pass",
                "elif len(xs) == 5:",
                "    return \"five\"",
            ][..],
        ),
        (
            "a nested return",
            &[
                "if len(xs) == 5:",
                "    if True:",
                "        return \"five\"",
            ][..],
        ),
        (
            "an unreadable condition",
            &["if FLAG:", "    return \"five\""][..],
        ),
        (
            "a compound condition",
            &["if len(xs) == 5 and FLAG:", "    return \"five\""][..],
        ),
        ("an assert", &["assert len(xs) != 5"][..]),
        ("a loop", &["for x in xs:", "    return \"five\""][..]),
    ] {
        let found = edited(setup, OLD, NEW, &(asserts(&[(FIVE, "five")]) + UNREAD))?;
        assert_eq!(class(&found), "weakly_exposed", "{name}");
        // No length is named: a call passing it may never get there.
        let found = edited(setup, OLD, NEW, &(asserts(&[("[1, 2]", "small")]) + UNREAD))?;
        assert!(
            !missing(&found).contains("len(xs) equal to"),
            "{name}: {}",
            missing(&found)
        );
    }
    // The enclosing arm must be readable too.
    let nested = |condition: &str| {
        format!(
            "def pick(xs):\n    if {condition}:\n        if len(xs) >= 5:\n            return \"big\"\n    return \"small\"\n"
        )
    };
    for (condition, expected) in [("xs", "exposed"), ("FLAG", "weakly_exposed")] {
        let found = finding(
            &nested(condition),
            "        if len(xs) > 5:",
            "        if len(xs) >= 5:",
            &(asserts(&[(FIVE, "big")]) + UNREAD),
        )?;
        assert_eq!(class(&found), expected, "{condition}");
    }
    // A name the module binds is not the builtin.
    let shadowed = format!(
        "def sorted(items):\n    items.append(0)\n\n\n{}",
        owner(&["sorted(xs)"], NEW)
    );
    let found = finding(
        &shadowed,
        &format!("    {OLD}"),
        &format!("    {NEW}"),
        &(asserts(&[(FIVE, "big")]) + UNREAD),
    )?;
    assert_eq!(class(&found), "weakly_exposed", "a shadowed sorted");
    Ok(())
}

/// `natural_list` from the issue, with the added arm.
const NATURAL: &str = "def pick(xs):\n    ys = [str(x) for x in xs]\n    if len(ys) == 1:\n        return ys[0]\n    elif len(ys) > 5:\n        return \"big\"\n    return \"small\"\n";

#[test]
fn an_added_length_arm_needs_the_bound_and_an_input_that_enters_it() -> Result<(), String> {
    let added = |tests: &str| finding(NATURAL, "", "    elif len(ys) > 5:", tests);
    let found = added(&(asserts(&[(FIVE, "small"), (SIX, "big")]) + UNREAD))?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));
    // Five items take the old path, so nothing shows the arm runs.
    for (argument, result, needed) in [
        (FIVE, "small", "len(xs) == 6"),
        (SIX, "big", "len(xs) == 5"),
    ] {
        let found = added(&asserts(&[(argument, result)]))?;
        assert_eq!(class(&found), "weakly_exposed", "{argument}");
        assert!(missing(&found).contains(needed), "{}", missing(&found));
    }
    Ok(())
}

#[test]
fn an_earlier_arm_moves_the_length_that_enters_an_added_one() -> Result<(), String> {
    // Six items take the earlier arm, so the nearest input for the new one is
    // seven: the bound alone still never runs it.
    let source = "def pick(xs):\n    if len(xs) == 6:\n        return \"six\"\n    elif len(xs) > 5:\n        return \"big\"\n    return \"small\"\n";
    let added = |tests: &str| finding(source, "", "    elif len(xs) > 5:", tests);
    let found = added(&asserts(&[(FIVE, "small"), (SIX, "six")]))?;
    assert_eq!(class(&found), "weakly_exposed");
    assert!(
        missing(&found).contains("len(xs) == 7"),
        "{}",
        missing(&found)
    );
    let found = added(&(asserts(&[(FIVE, "small"), ("[1, 2, 3, 4, 5, 6, 7]", "big")]) + UNREAD))?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));
    Ok(())
}

#[test]
fn a_call_that_may_raise_or_pass_another_length_is_no_witness() -> Result<(), String> {
    let raises = |argument: &str| {
        format!(
            "def test_raises():\n    with pytest.raises(ValueError):\n        pick({argument})\n    assert pick([1]) == \"small\"\n\n\n"
        )
    };
    // Each step raises before the condition, on both versions.
    for step in [
        "ys = [int(x) for x in xs]",
        "ys = xs[9]",
        "ys = xs < 3",
        "ys = [x for x in 5]",
        "ys = [y for x in xs]",
        "ys, zs = list(xs)",
        "for y in 5:\n        pass",
    ] {
        let expected_error = "def test_raises():\n    with pytest.raises(Exception):\n        pick([\"a\", \"b\", \"c\", \"d\", \"e\"])\n    assert pick([1]) == \"small\"\n\n\n";
        let found = edited(&[step], OLD, NEW, &(expected_error.to_string() + UNREAD))?;
        assert_eq!(class(&found), "weakly_exposed", "{step}");
    }
    // The test may handle the exception without naming a `raises` check.
    for handled in [
        "    with contextlib.suppress(TypeError):\n        pick([1, 2, 3, 4, 5])\n",
        "    try:\n        pick([1, 2, 3, 4, 5])\n    except TypeError:\n        pass\n",
    ] {
        let tests = format!(
            "import contextlib\n\n\ndef test_handled():\n{handled}    assert pick([1]) == \"small\"\n\n\n{UNREAD}"
        );
        let found = edited(&["ys = xs < 3"], OLD, NEW, &tests)?;
        assert_eq!(class(&found), "weakly_exposed", "{handled}");
    }
    // Nothing above this condition can raise, so the arm did.
    let raising = "def pick(xs):\n    if not xs:\n        return \"none\"\n    if len(xs) >= 5:\n        raise ValueError(\"big\")\n    return \"small\"\n";
    let found = finding(
        raising,
        &format!("    {OLD}"),
        &format!("    {NEW}"),
        &(raises(FIVE) + UNREAD),
    )?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));
    // The test shortens the row's list before it passes it.
    let row = |body: &str| {
        format!(
            "@pytest.mark.parametrize(\"value\", [[1, 2, 3, 4, 5]])\ndef test_row(value):\n{body}    assert pick(value) == \"big\"\n\n\n"
        )
    };
    let keyword = row("")
        .replace("value", "xs")
        .replace("pick(xs)", "pick(xs=xs)");
    let found = edited(&[], OLD, NEW, &(keyword + UNREAD))?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));
    for (body, expected) in [("", "exposed"), ("    value.pop()\n", "weakly_exposed")] {
        let found = edited(&[], OLD, NEW, &(row(body) + UNREAD))?;
        assert_eq!(class(&found), expected, "{body:?}: {}", missing(&found));
    }
    Ok(())
}

#[test]
fn a_rebinding_below_the_condition_leaves_the_argument_placeable() -> Result<(), String> {
    let clamp = |setup: &str, operator: &str| {
        format!(
            "def pick(value, floor=None):\n{setup}    if floor is not None and value {operator} floor:\n        value = floor\n        return \"low\"\n    return \"ok\"\n"
        )
    };
    let before = "    if floor is not None and value < floor:";
    let after = "    if floor is not None and value <= floor:";
    let read = |setup: &str, tests: &str| finding(&clamp(setup, "<="), before, after, tests);

    for setup in ["", "    \"\"\"Clamp.\"\"\"\n"] {
        let found = read(setup, &(asserts(&[("2, floor=2", "low")]) + UNREAD))?;
        assert_eq!(class(&found), "exposed", "{}", missing(&found));
    }
    // Away from the boundary both versions return the same value.
    let found = read("", &asserts(&[("1, floor=2", "low")]))?;
    assert_eq!(class(&found), "weakly_exposed");
    assert!(
        missing(&found).contains("value == floor"),
        "{}",
        missing(&found)
    );

    for (name, setup) in [
        ("a rebinding above", "    value = value + 1\n"),
        (
            "a walrus above",
            "    if (value := value + 1) > 9:\n        return \"x\"\n",
        ),
        (
            "a handler name above",
            "    try:\n        pass\n    except ValueError as value:\n        pass\n",
        ),
        (
            "a return above",
            "    if value == 2:\n        return \"ok\"\n",
        ),
        ("the other operand changed above", "    floor = 1\n"),
        ("a step that may raise above", "    int(value)\n"),
    ] {
        let found = read(setup, &(asserts(&[("2, floor=2", "ok")]) + UNREAD))?;
        assert_eq!(class(&found), "weakly_exposed", "{name}");
    }
    Ok(())
}

#[test]
fn a_condition_a_loop_reads_again_keeps_the_rebound_answer() -> Result<(), String> {
    // A condition that binds the operand, and one whose text appears twice.
    for (source, before, after) in [
        (
            "def pick(value, floor):\n    if (value := value + 1) <= floor:\n        return \"low\"\n    return \"ok\"\n",
            "    if (value := value + 1) < floor:",
            "    if (value := value + 1) <= floor:",
        ),
        (
            "def pick(value, floor):\n    if value <= floor:\n        value = value + 1\n        if value <= floor:\n            return \"low\"\n    return \"ok\"\n",
            "        if value < floor:",
            "        if value <= floor:",
        ),
    ] {
        let found = finding(
            source,
            before,
            after,
            &(asserts(&[("2, 2", "ok")]) + UNREAD),
        )?;
        assert_eq!(class(&found), "weakly_exposed", "{source}");
    }
    let looped = "def pick(value, floor):\n    while value != 0:\n        if value <= floor:\n            return \"low\"\n        value -= 1\n    return \"ok\"\n";
    let found = finding(
        looped,
        "        if value < floor:",
        "        if value <= floor:",
        &(asserts(&[("2, 2", "low")]) + UNREAD),
    )?;
    assert_eq!(class(&found), "weakly_exposed");
    assert!(
        missing(&found).contains("is rebound inside"),
        "{}",
        missing(&found)
    );
    Ok(())
}

/// One test that passes each row of a table as `pick(*args)`.
fn table(rows: &str, setup: &str) -> String {
    format!(
        "@pytest.mark.parametrize(\"args, expected\", [{rows}])\ndef test_rows(args, expected):\n{setup}    assert pick(*args) == expected\n"
    )
}

const NUMBER: &str =
    "def pick(size, extra=0):\n    if size >= 5:\n        return \"big\"\n    return \"small\"\n";

fn number(tests: &str) -> Result<Value, String> {
    finding(NUMBER, "    if size > 5:", "    if size >= 5:", tests)
}

#[test]
fn a_table_row_passed_as_the_whole_argument_list_places_its_items() -> Result<(), String> {
    for rows in [
        "([5], \"big\"), ([1], \"small\")",
        "((5, 1), \"big\")",
        "([1], \"small\"), ([int(\"9\")], \"big\"), ([5,], \"big\")",
        "([LIMIT], \"big\")",
    ] {
        let tests = format!("LIMIT = 5\n\n\n{}", table(rows, ""));
        assert_eq!(class(&number(&tests)?), "exposed", "{rows}");
    }
    let rows = format!("([{FIVE}], \"big\"), ([[1]], \"small\")");
    assert_eq!(class(&edited(&[], OLD, NEW, &table(&rows, ""))?), "exposed");
    Ok(())
}

#[test]
fn a_table_without_the_bound_names_the_missing_input() -> Result<(), String> {
    let found = number(&table("([9], \"big\"), ([1, 5], \"small\")", ""))?;
    assert_eq!(class(&found), "weakly_exposed");
    assert!(missing(&found).contains("size == 5"), "{}", missing(&found));
    let rows = format!("([{SIX}], \"big\"), ([[1]], \"small\")");
    let found = edited(&[], OLD, NEW, &table(&rows, ""))?;
    assert_eq!(class(&found), "weakly_exposed");
    assert!(
        missing(&found).contains("len(xs) == 5"),
        "{}",
        missing(&found)
    );
    Ok(())
}

#[test]
fn a_row_the_test_may_change_or_that_is_not_spelled_out_is_not_placed() -> Result<(), String> {
    for (name, rows, setup) in [
        ("an item is replaced", "([5], \"big\")", "    args[0] = 9\n"),
        (
            "the list grows",
            "([5], \"big\")",
            "    args.insert(0, 9)\n",
        ),
        ("the name is rebound", "([5], \"big\")", "    args = [9]\n"),
        ("a starred item", "([*[5]], \"big\")", ""),
        ("a sum of lists", "([5] + [], \"big\")", ""),
        (
            "a skipped row",
            "pytest.param([5], \"big\", marks=pytest.mark.skip), ([1], \"small\")",
            "",
        ),
        // The row reads the module's `LIMIT`, not the test's.
        (
            "a test local of an item's name",
            "([LIMIT], \"big\")",
            "    LIMIT = 5\n",
        ),
    ] {
        let tests = format!("LIMIT = 9\n\n\n{}", table(rows, setup));
        assert_eq!(class(&number(&tests)?), "weakly_exposed", "{name}");
    }
    Ok(())
}

#[test]
fn a_table_that_never_enters_the_changed_arm_does_not_credit_it() -> Result<(), String> {
    let arm = |rows: &str| {
        finding(
            "def pick(size):\n    if size > 5:\n        return \"large\"\n    return \"small\"\n",
            "        return \"big\"",
            "        return \"large\"",
            &table(rows, ""),
        )
    };
    assert_eq!(class(&arm("([1], \"small\")")?), "weakly_exposed");
    assert_eq!(
        class(&arm("([1], \"small\"), ([9], \"large\")")?),
        "exposed"
    );
    Ok(())
}

#[test]
fn a_table_whose_boundary_stays_unplaced_fails_closed() -> Result<(), String> {
    // Neither owner lets a row's item stand for the value it compares: both
    // versions return the same for every row.
    for (name, source, rows) in [
        (
            "changed first",
            "def pick(size):\n    size = size + 5\n    if size >= 5:\n        return \"big\"\n    return \"small\"\n",
            "([5], \"big\")",
        ),
        (
            "called again",
            "def pick(size):\n    if size >= 5:\n        return \"big\"\n    if size < -20:\n        return pick(size + 20)\n    return \"small\"\n",
            "([4], \"small\")",
        ),
    ] {
        let found = finding(
            source,
            "    if size > 5:",
            "    if size >= 5:",
            &table(rows, ""),
        )?;
        assert_eq!(class(&found), "weakly_exposed", "{name}");
    }
    Ok(())
}

/// #21949: the table never enters the changed arm, and another test may do so
/// by a way that spells no call of the function.
#[test]
fn a_table_is_not_every_call_when_another_test_runs_the_function_by_another_way()
-> Result<(), String> {
    let source = "def pick(size):\n    if size > 5:\n        return \"large\"\n    return \"small\"\n\n\ndef show(size):\n    return \"<\" + pick(size) + \">\"\n\n\ndef same(size):\n    return pick(size)\n";
    for (name, other, expected) in [
        (
            "a caller",
            "def test_show():\n    assert show(9) == \"<large>\"\n",
            "exposed",
        ),
        (
            "a setup hook",
            "class TestBig:\n    def setup_method(self):\n        self.found = pick(9)\n\n    def test_found(self):\n        assert self.found == \"large\"\n",
            "exposed",
        ),
        (
            "a fixture",
            "@pytest.fixture\ndef found():\n    return pick(9)\n\n\ndef test_found(found):\n    assert found == \"large\"\n",
            "exposed",
        ),
        (
            "a helper beside the tests",
            "from tests.helpers import found\n\n\ndef test_found():\n    assert found() == \"large\"\n",
            "exposed",
        ),
        (
            "another name for the function",
            "def test_big():\n    run = pick\n    assert run(9) == \"large\"\n",
            "exposed",
        ),
        (
            "the function handed to another one",
            "def test_big():\n    assert list(map(pick, [9])) == [\"large\"]\n",
            "exposed",
        ),
        (
            "the function handed on through its module",
            "def test_big():\n    import size\n\n    assert list(map(size.pick, [9])) == [\"large\"]\n",
            "exposed",
        ),
        (
            "a keyword of another call",
            "def test_other():\n    assert dict(pick=3) == {\"pick\": 3}\n",
            "weakly_exposed",
        ),
        (
            "a field of another object",
            "def test_other():\n    class Record:\n        pick = 4\n\n    assert Record.pick == 4\n",
            "weakly_exposed",
        ),
        (
            "a field of the function",
            "def test_other():\n    assert pick.__name__ == \"pick\"\n",
            "weakly_exposed",
        ),
        (
            "an import inside a test",
            "def test_small():\n    from size import pick\n\n    assert pick(1) == \"small\"\n",
            "weakly_exposed",
        ),
        (
            "the function named in a string",
            "def test_small():\n    \"\"\"What pick says.\"\"\"\n    assert pick(1) == \"small\"  # not pick\n",
            "weakly_exposed",
        ),
        (
            "a caller nobody checks",
            "def test_show():\n    show(9)\n",
            "weakly_exposed",
        ),
        (
            "a forwarder with an input that misses too",
            "def test_same():\n    assert same(1) == \"small\"\n",
            "weakly_exposed",
        ),
    ] {
        let tests = format!(
            "from size import same, show\n\n\n{}\n\n{other}",
            table("([1], \"small\")", "")
        );
        let found = finding(
            source,
            "        return \"big\"",
            "        return \"large\"",
            &tests,
        )?;
        assert_eq!(class(&found), expected, "{name}");
    }
    Ok(())
}

/// #21949: direct calls never enter the changed arm. When another test may do
/// so by a way that no reader follows, the finding stays weak but names no
/// missing input and offers no repair card; otherwise it names the input.
#[test]
fn no_input_is_asked_for_when_another_test_may_already_pass_it() -> Result<(), String> {
    let source = "def pick(size):\n    if size > 5:\n        return \"large\"\n    return \"small\"\n\n\ndef show(size):\n    return \"<\" + pick(size) + \">\"\n\n\ndef same(size):\n    return pick(size)\n";
    for (name, other, route) in [
        (
            "a caller",
            "def test_show():\n    assert show(9) == \"<large>\"\n",
            Some("`test_show` in tests/test_size.py reaches `pick` through `show`"),
        ),
        (
            "a setup hook",
            "class TestBig:\n    def setup_method(self):\n        self.found = pick(9)\n\n    def test_found(self):\n        assert self.found == \"large\"\n",
            Some("code outside the test functions of tests/test_size.py"),
        ),
        (
            "a fixture",
            "@pytest.fixture\ndef found():\n    return pick(9)\n\n\ndef test_found(found):\n    assert found == \"large\"\n",
            Some("`pick`"),
        ),
        (
            "a helper beside the tests",
            "from tests.helpers import found\n\n\ndef test_found():\n    assert found() == \"large\"\n",
            Some("uses a helper module that may call `pick`"),
        ),
        (
            "another name for the function",
            "def test_big():\n    run = pick\n    assert run(9) == \"large\"\n",
            Some("`test_big` in tests/test_size.py hands on or stores `pick`"),
        ),
        ("no other test", "", None),
        (
            "a caller nobody checks",
            "def test_show():\n    show(9)\n",
            None,
        ),
        (
            "a forwarder with an input that misses too",
            "def test_same():\n    assert same(1) == \"small\"\n",
            None,
        ),
    ] {
        let tests = format!(
            "from size import same, show\n\n\ndef test_small():\n    assert pick(1) == \"small\"\n\n\n{other}"
        );
        let found = finding(
            source,
            "        return \"big\"",
            "        return \"large\"",
            &tests,
        )?;
        assert_eq!(class(&found), "weakly_exposed", "{name}");
        let asked = !found["missing_discriminators"]
            .as_array()
            .is_none_or(Vec::is_empty);
        assert_eq!(asked, route.is_none(), "{name}: {found}");
        assert_eq!(
            found
                .get("python_repair_card")
                .is_some_and(|card| !card.is_null()),
            route.is_none(),
            "{name}: {found}"
        );
        if let Some(route) = route {
            assert!(
                found["missing"].to_string().contains(route),
                "{name}: {found}"
            );
        }
    }
    Ok(())
}

/// #22073 review: pytest puts a test folder without `__init__.py` on the
/// path, so a helper there is imported by its bare name.
#[test]
fn a_table_is_not_every_call_beside_a_helper_imported_by_its_bare_name() -> Result<(), String> {
    let source =
        "def pick(size):\n    if size > 5:\n        return \"large\"\n    return \"small\"\n";
    let helper = "from size import pick\n\n\ndef found():\n    return pick(9)\n";
    let check = "def test_found():\n    assert found() == \"large\"\n";
    let by_module = "def test_found():\n    assert helpers.found() == \"large\"\n";
    for (name, import, other, files, expected) in [
        (
            "from",
            "from helpers import found",
            check,
            vec![("tests/helpers.py", helper)],
            "exposed",
        ),
        (
            "import",
            "import helpers",
            by_module,
            vec![("tests/helpers.py", helper)],
            "exposed",
        ),
        (
            "unused",
            "from helpers import found",
            "",
            vec![("tests/helpers.py", helper)],
            "weakly_exposed",
        ),
        (
            "a source module that never calls the function",
            "from label import tag",
            "def test_tag():\n    assert tag() == \"tag\"\n",
            vec![("label.py", "def tag():\n    return \"tag\"\n")],
            "weakly_exposed",
        ),
        (
            "not in the tree",
            "import helpers",
            by_module,
            Vec::new(),
            "weakly_exposed",
        ),
    ] {
        let tests = format!("{import}\n\n\n{}\n\n{other}", table("([1], \"small\")", ""));
        let found = finding_beside(
            source,
            "        return \"big\"",
            "        return \"large\"",
            &tests,
            &files,
        )?;
        assert_eq!(class(&found), expected, "{name}");
    }
    Ok(())
}

/// The function's own module, imported by its bare name from the project root,
/// is not test support: the input that tells the two divisors apart is still
/// missing. A module beside the tests that shadows a standard one is.
#[test]
fn the_functions_own_module_is_no_helper_for_a_changed_divisor() -> Result<(), String> {
    let source = "def pick(days):\n    return round(days / 30.4)\n";
    let tests = "import math\n\n\ndef test_pick():\n    assert pick(31) == 1\n";
    for (name, others, expected) in [
        ("no helper", &[][..], "weakly_exposed"),
        (
            "a shadowed module",
            &[("tests/math.py", "VALUE = 1\n")][..],
            "exposed",
        ),
    ] {
        let found = finding_beside(
            source,
            "    return round(days / 30.5)",
            "    return round(days / 30.4)",
            tests,
            others,
        )?;
        assert_eq!(class(&found), expected, "{name}");
    }
    Ok(())
}
