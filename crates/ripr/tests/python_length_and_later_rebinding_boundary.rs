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
    let findings = findings_of(owner, &diff, tests)?;
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one finding: {findings:?}"));
    };
    Ok(finding.clone())
}

/// The finding on `line` when the diff adds all of `owner`.
fn in_a_new_function(owner: &str, line: &str, tests: &str) -> Result<Value, String> {
    let added: String = owner.lines().map(|text| format!("+{text}\n")).collect();
    let diff = format!(
        "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -0,0 +1,{} @@\n{added}",
        owner.lines().count()
    );
    findings_of(owner, &diff, tests)?
        .into_iter()
        .find(|finding| {
            finding["probe"]["expression"]
                .as_str()
                .is_some_and(|text| text.trim() == line.trim())
        })
        .ok_or_else(|| format!("no finding on `{line}`"))
}

/// Every finding for `diff` over `owner` and `tests`.
fn findings_of(owner: &str, diff: &str, tests: &str) -> Result<Vec<Value>, String> {
    let scratch = Scratch::create()?;
    scratch.write("size.py", owner)?;
    scratch.write("tests/__init__.py", "")?;
    scratch.write(
        "tests/test_size.py",
        &format!("import pytest\nfrom size import pick\n\n\n{tests}"),
    )?;
    scratch.write("change.diff", diff)?;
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
    json["findings"]
        .as_array()
        .cloned()
        .ok_or_else(|| format!("missing findings: {json}"))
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
fn every_missing_length_of_an_added_condition_is_named_at_once() -> Result<(), String> {
    let added = |tests: &str| finding(NATURAL, "", "    elif len(ys) > 5:", tests);
    let found = added(&asserts(&[("[1, 2]", "small")]))?;
    assert_eq!(class(&found), "weakly_exposed");
    assert!(
        missing(&found).contains(
            "`len(xs) == 5 and 6, one assertion each`. No strong related test call places len(xs) equal to 5, and none equal to 6; observed len(xs) values: 2"
        ),
        "{}",
        missing(&found)
    );
    // An unread call may pass either one, so neither is the missing input.
    let found = added(&(asserts(&[("[1, 2]", "small")]) + UNREAD))?;
    assert_eq!(class(&found), "weakly_exposed");
    assert!(
        missing(&found)
            .contains("none passes len(xs) equal to 5, and none equal to 6 (observed: 2)")
            && !missing(&found).contains("one assertion each"),
        "{}",
        missing(&found)
    );
    Ok(())
}

#[test]
fn an_added_inclusive_condition_over_old_code_needs_a_length_that_stays_out() -> Result<(), String>
{
    for (condition, tests, expected) in [
        (
            "if len(xs) <= 5:",
            vec![(FIVE, "big")],
            Some("len(xs) == 6"),
        ),
        (
            "if len(xs) <= 5:",
            vec![(SIX, "small")],
            Some("len(xs) == 5"),
        ),
        (
            "if len(xs) <= 5:",
            vec![(FIVE, "big"), (SIX, "small")],
            None,
        ),
        (
            "if len(xs) >= 5:",
            vec![(FIVE, "big")],
            Some("len(xs) == 4"),
        ),
        (
            "if len(xs) >= 5:",
            vec![(FIVE, "big"), ("[1]", "small")],
            None,
        ),
        // No length stays out of this one.
        ("if len(xs) >= 0:", vec![("[]", "big")], None),
    ] {
        let line = format!("    {condition}");
        let read = |extra: &str| finding(&owner(&[], condition), "", &line, extra);
        let found = match expected {
            Some(_) => read(&asserts(&tests))?,
            None => read(&(asserts(&tests) + UNREAD))?,
        };
        let class_expected = if expected.is_some() {
            "weakly_exposed"
        } else {
            "exposed"
        };
        assert_eq!(
            class(&found),
            class_expected,
            "{condition} {tests:?}: {}",
            missing(&found)
        );
        if let Some(needed) = expected {
            assert!(
                missing(&found).contains(&format!("`{needed}`")),
                "{}",
                missing(&found)
            );
        }
    }
    Ok(())
}

#[test]
fn a_condition_put_around_old_code_needs_a_length_on_each_side() -> Result<(), String> {
    const EACH: &str = "`len(xs) == 5 and 6, one assertion each`";
    // The old line tested nothing: `return "big"` or `else:` became the header.
    let wrapped = |condition: &str, old: &str, tests: &str| {
        finding(
            &owner(&[], condition),
            old,
            &format!("    {condition}"),
            tests,
        )
    };
    for old in ["    return \"big\"", "    else:"] {
        for (condition, entering, out) in [
            ("if len(xs) <= 5:", FIVE, SIX),
            ("if len(xs) > 5:", SIX, FIVE),
        ] {
            let found = wrapped(condition, old, &asserts(&[(entering, "big")]))?;
            assert_eq!(class(&found), "weakly_exposed", "{condition} {old}");
            let both = asserts(&[(entering, "big"), (out, "small")]);
            let found = wrapped(condition, old, &(both + UNREAD))?;
            assert_eq!(class(&found), "exposed", "{}", missing(&found));
        }
        let found = wrapped("if len(xs) > 5:", old, &asserts(&[("[1]", "small")]))?;
        assert!(missing(&found).contains(EACH), "{}", missing(&found));
    }
    // An earlier arm takes the nearest length that stays out.
    let taken = |tests: &str| {
        finding(
            &owner(
                &["if len(xs) == 6:", "    return \"six\""],
                "if len(xs) <= 5:",
            ),
            "",
            "    if len(xs) <= 5:",
            tests,
        )
    };
    let found = taken(&asserts(&[(FIVE, "big"), (SIX, "six")]))?;
    assert_eq!(class(&found), "weakly_exposed");
    assert!(
        missing(&found).contains("`len(xs) == 7`"),
        "{}",
        missing(&found)
    );
    let found = taken(&(asserts(&[(FIVE, "big"), ("[1, 2, 3, 4, 5, 6, 7]", "small")]) + UNREAD))?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));
    Ok(())
}

/// A test that expects an exception from the call with six items.
fn raising(body: &str) -> String {
    format!(
        "def test_six():\n    {}\n\n\n",
        body.replace("CALL", "pick([1, 2, 3, 4, 5, 6])")
            .replace('\n', "\n    ")
    )
}

#[test]
fn a_length_that_stays_out_and_raises_is_not_asked_for_again() -> Result<(), String> {
    const RAISES: &str =
        "    if len(xs) <= 5:\n        return \"big\"\n    raise ValueError(\"too many\")\n";
    let line = "    if len(xs) <= 5:";
    let five = asserts(&[(FIVE, "big")]);
    // `int` may raise above the condition, so the length of that call is unread.
    for step in [
        "",
        "    total = 0\n",
        "    total = []\n",
        "    total = ()\n",
        "    total = {}\n",
        "    total = int(\"1\")\n",
    ] {
        let source = format!("def pick(xs):\n{step}{RAISES}");
        let read = |tests: &str| finding(&source, "", line, tests);
        let found = read(&five)?;
        assert!(
            missing(&found).contains("`len(xs) == 6`"),
            "{step}: {}",
            missing(&found)
        );
        for check in [
            "with pytest.raises(ValueError, match=\"too many\"):\n    CALL",
            "with pytest.raises(ValueError):\n    CALL",
            "with pytest.raises(ValueError):\n    # too many\n    CALL",
            "with pytest.raises(\n    ValueError\n):\n    CALL",
            "with pytest.raises(ValueError): CALL",
            "try:\n    CALL\n    assert False\nexcept ValueError:\n    pass",
            "pytest.raises(ValueError, pick, [1, 2, 3, 4, 5, 6])",
            "unittest.TestCase().assertRaises(ValueError, pick, [1, 2, 3, 4, 5, 6])",
        ] {
            let found = read(&(five.clone() + &raising(check)))?;
            assert_eq!(
                class(&found),
                "exposed",
                "{step} {check}: {}",
                missing(&found)
            );
        }
    }
    // A step that cannot raise leaves a call beside a `with` readable.
    let beside = raising("with contextlib.suppress(OSError):\n    pass\nassert CALL == \"small\"");
    for (step, expected) in [
        ("0", "exposed"),
        ("[]", "exposed"),
        ("()", "exposed"),
        ("{}", "exposed"),
        ("int(\"1\")", "weakly_exposed"),
    ] {
        let source = format!(
            "def pick(xs):\n    total = {step}\n    if len(xs) > 5:\n        return \"small\"\n    return \"big\"\n"
        );
        let tests = five.clone() + &beside;
        let found = finding(&source, "", "    if len(xs) > 5:", &tests)?;
        assert_eq!(class(&found), expected, "{step}: {}", missing(&found));
    }
    // `int` raises above the condition and the side that stays out returns.
    let source = "def pick(xs):\n    ys = [int(x) for x in xs]\n    if len(xs) <= 5:\n        return \"big\"\n    return \"small\"\n";
    let early = raising("with pytest.raises(ValueError):\n    pick([1, 2, 3, 4, 5, \"bad\"])");
    let found = finding(source, "", line, &(five.clone() + &early))?;
    assert_eq!(class(&found), "weakly_exposed");
    // No test can assert a result on a side that raises, however it raises.
    for out in ["return abort()", "return xs[10]", "assert False"] {
        let source = format!(
            "def pick(xs):\n    print(\"pick\")\n    if len(xs) <= 5:\n        return \"big\"\n    {out}\n"
        );
        let six = raising("with pytest.raises(Exception):\n    CALL");
        let found = finding(&source, "", line, &(five.clone() + &six))?;
        assert_eq!(class(&found), "exposed", "{out}: {}", missing(&found));
    }
    // Only the other argument is unread: this call enters.
    let source = "def pick(xs, mode=\"1\"):\n    if len(xs) <= 5:\n        return mode\n    return \"small\"\n";
    let first = asserts(&[(FIVE, "1")]);
    let entering = "def test_mode(mode):\n    with pytest.raises(ValueError):\n        pick([1, 2, 3], mode)\n\n\n";
    let found = finding(source, "", line, &(first + entering))?;
    assert_eq!(class(&found), "weakly_exposed");
    // The length is not a literal at the call.
    let source = format!("def pick(xs):\n{RAISES}");
    for unread in ["pick(items)", "pick(list(range(6)))"] {
        let body =
            format!("items = [1, 2, 3, 4, 5, 6]\nwith pytest.raises(ValueError):\n    {unread}");
        let found = finding(&source, "", line, &(five.clone() + &raising(&body)))?;
        assert_eq!(class(&found), "exposed", "{unread}: {}", missing(&found));
    }
    // The bound of `<` stays out too, and still needs a strong assertion: a
    // call whose exception is swallowed shows nothing.
    let strict = source.replace("<= 5", "< 6");
    for loose in [
        "with contextlib.suppress(Exception):\n    CALL",
        "try:\n    CALL\nexcept Exception:\n    pass",
        "# never raises\nCALL",
    ] {
        let tests = five.clone() + &raising(loose);
        let found = finding(&strict, "", "    if len(xs) < 6:", &tests)?;
        assert_eq!(class(&found), "weakly_exposed", "{loose}");
    }
    let pinned = raising("with pytest.raises(ValueError, match=\"too many\"):\n    CALL");
    let found = finding(
        &strict,
        "",
        "    if len(xs) < 6:",
        &(five.clone() + &pinned),
    )?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));
    // An empty result is asserted without a comparison.
    let empty = source.replace("raise ValueError(\"too many\")", "return None");
    for (body, expected) in [
        ("assert CALL is None", "exposed"),
        ("assert not CALL", "exposed"),
        ("assert not CALL, \"six\"  # none", "exposed"),
        ("unittest.TestCase().assertIsNone(CALL)", "exposed"),
        ("unittest.TestCase().assertFalse(CALL, \"six\")", "exposed"),
        ("assert (\n    CALL\n    is None\n)", "exposed"),
        (
            "assert not pick(\n    [1, 2, 3, 4, 5, 6]\n), (\n    \"six\"\n)",
            "exposed",
        ),
        (
            "unittest.TestCase().assertFalse(\n    CALL,\n    \"six\",\n)",
            "exposed",
        ),
        ("assert CALL is not False", "weakly_exposed"),
        // None of these asserts that the call gives an empty result.
        ("assert not CALL == 99", "weakly_exposed"),
        ("assert not CALL or True", "weakly_exposed"),
        ("assert not print(CALL)", "weakly_exposed"),
        ("assert not other.pick(CALL)", "weakly_exposed"),
        ("assert not other.pick(\n    CALL\n)", "weakly_exposed"),
        ("assert not other.pick(), CALL", "weakly_exposed"),
        (
            "with contextlib.nullcontext():\n    assert not CALL",
            "exposed",
        ),
        ("for _ in [1]:\n    assert not CALL", "exposed"),
        // None of these runs.
        ("for _ in []:\n    assert not CALL", "weakly_exposed"),
        (
            "if sys.version_info < (3,):\n    assert not CALL",
            "weakly_exposed",
        ),
        ("def inner():\n    assert not CALL", "weakly_exposed"),
        (
            "unittest.TestCase().assertFalse(CALL == 99)",
            "weakly_exposed",
        ),
    ] {
        let found = finding(&empty, "", line, &(five.clone() + &raising(body)))?;
        assert_eq!(class(&found), expected, "{body}: {}", missing(&found));
    }
    for body in [
        "assert CALL is None",
        "with pytest.raises(ValueError):\n    CALL",
    ] {
        let skipped = format!("@pytest.mark.skip\n{}", raising(body));
        let found = finding(&empty, "", line, &(five.clone() + &skipped))?;
        assert_eq!(class(&found), "weakly_exposed", "{body}");
    }
    // The exception expected here is another call's.
    let source = format!("def pick(xs):\n{RAISES}");
    let other = "def test_other():\n    with pytest.raises(ValueError):\n        int(\"x\")\n\n\n";
    let found = finding(&source, "", line, &(five + other))?;
    assert_eq!(class(&found), "weakly_exposed");
    Ok(())
}

#[test]
fn a_method_whose_length_raises_is_read_like_a_function() -> Result<(), String> {
    for (decorator, receiver) in [
        ("", "self, "),
        ("    @staticmethod\n", ""),
        ("    @classmethod\n", "cls, "),
    ] {
        let source = format!(
            "class Box:\n{decorator}    def pick({receiver}xs):\n        if len(xs) <= 5:\n            return \"big\"\n        raise ValueError(\"too many\")\n"
        );
        let five = format!("def test_five():\n    assert Box().pick({FIVE}) == \"big\"\n\n\n");
        let six = format!(
            "def test_six():\n    with pytest.raises(ValueError):\n        Box().pick({SIX})\n\n\n"
        );
        let read = |tests: &str| {
            finding(
                &source,
                "",
                "        if len(xs) <= 5:",
                &format!("from size import Box\n\n\n{tests}"),
            )
        };
        let found = read(&five)?;
        assert!(
            missing(&found).contains("`len(xs) == 6`"),
            "{receiver}: {}",
            missing(&found)
        );
        let found = read(&(five + &six))?;
        assert_eq!(class(&found), "exposed", "{receiver}: {}", missing(&found));
    }
    Ok(())
}

#[test]
fn a_new_function_has_no_old_code_behind_its_condition() -> Result<(), String> {
    let source =
        "def pick(xs):\n    if len(xs) >= 5:\n        return \"big\"\n    return \"small\"\n";
    let found = in_a_new_function(source, "    if len(xs) >= 5:", &asserts(&[(FIVE, "big")]))?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));
    let found = in_a_new_function(
        source,
        "    if len(xs) >= 5:",
        &asserts(&[("[1]", "small")]),
    )?;
    assert!(
        missing(&found).contains("`len(xs) == 5`"),
        "{}",
        missing(&found)
    );
    // It stays new when an old comment names it.
    let added: String = source.lines().map(|text| format!("+{text}\n")).collect();
    let diff = format!(
        "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -1,1 +1,4 @@\n-# TODO: implement pick\n{added}"
    );
    let findings = findings_of(source, &diff, &asserts(&[(FIVE, "big")]))?;
    let found = findings
        .iter()
        .find(|finding| {
            finding["probe"]["expression"]
                .as_str()
                .is_some_and(|text| text.trim() == "if len(xs) >= 5:")
        })
        .ok_or("the new condition has a finding")?;
    assert_eq!(class(found), "exposed", "{}", missing(found));
    // A changed `def` line is no new function: the old body ran for every length.
    let diff = "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -1,2 +1,4 @@\n-def pick(xs, extra):\n-    return \"small\"\n+def pick(xs):\n+    if len(xs) >= 5:\n+        return \"big\"\n+    return \"small\"\n";
    let found = findings_of(source, diff, &asserts(&[(FIVE, "big")]))?
        .into_iter()
        .find(|finding| missing(finding).contains("len(xs)"))
        .ok_or("the changed function keeps its old code")?;
    assert_eq!(class(&found), "weakly_exposed");
    assert!(
        missing(&found).contains("`len(xs) == 4`"),
        "{}",
        missing(&found)
    );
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
