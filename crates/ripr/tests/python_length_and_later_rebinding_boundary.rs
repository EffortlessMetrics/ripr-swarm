//! Public-API cases for boundary inputs the Python reader could not place
//! (#20255): a condition on a sequence's length, and a parameter the owner
//! rebinds only after the changed condition. Also a table of argument lists
//! passed as `f(*args)` (#20516), and a changed condition below guards that
//! let only some calls through (#20517).
//!
//! Added flags beside unchanged comparisons (#22359) use literal calls.
//! Earlier refusal cases also carry a test that passes its input through a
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
        scratch.write("tests/__init__.py", "")?;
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
    finding_in(&Scratch::create()?, owner, before, after, tests)
}

/// [`finding`] with more files, and a test folder that is no package.
fn finding_beside(
    owner: &str,
    before: &str,
    after: &str,
    tests: &str,
    files: &[(&str, &str)],
) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    std::fs::remove_file(scratch.0.join("tests/__init__.py")).map_err(|error| error.to_string())?;
    for (name, text) in files {
        scratch.write(name, text)?;
    }
    finding_in(&scratch, owner, before, after, tests)
}

fn finding_in(
    scratch: &Scratch,
    owner: &str,
    before: &str,
    after: &str,
    tests: &str,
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
    let findings = findings_in(scratch, owner, &diff, tests)?;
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
    findings_in(&Scratch::create()?, owner, diff, tests)
}

fn findings_in(
    scratch: &Scratch,
    owner: &str,
    diff: &str,
    tests: &str,
) -> Result<Vec<Value>, String> {
    scratch.write("size.py", owner)?;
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

/// `if xs is None: xs = []` leaves the length of a list the call passes alone,
/// and gives `None` a known one (#22304).
#[test]
fn a_filled_in_missing_value_keeps_the_length_a_call_passes() -> Result<(), String> {
    let is_none = &["if xs is None:", "    xs = []"][..];
    for (name, setup) in [
        ("is None", is_none),
        (
            "a plain default",
            &["if xs is None:", "    xs = [1, 2]"][..],
        ),
        ("a call", &["if xs is None:", "    xs = list()"][..]),
        ("falsy", &["if not xs:", "    xs = []"][..]),
        ("or", &["xs = xs or []"][..]),
    ] {
        let on_the_bound = edited(setup, OLD, NEW, &(asserts(&[(FIVE, "big")]) + UNREAD))?;
        assert_eq!(
            class(&on_the_bound),
            "exposed",
            "{name}: {}",
            missing(&on_the_bound)
        );
        let off_it = edited(setup, OLD, NEW, &asserts(&[("[1]", "small"), (SIX, "big")]))?;
        assert_eq!(class(&off_it), "weakly_exposed", "{name}");
        assert!(
            missing(&off_it).contains("len(xs) == 5"),
            "{name}: {}",
            missing(&off_it)
        );
    }
    // `None` has the length of the value filled in: 0 splits `> 0` and `>= 0`.
    let filled = |argument: &str| {
        edited(
            is_none,
            "if len(xs) > 0:",
            "if len(xs) >= 0:",
            &(asserts(&[(argument, "big")]) + UNREAD),
        )
    };
    assert_eq!(class(&filled("None")?), "exposed");
    for above in [
        &["\"\"\"Pick. `xs` may be None.\"\"\""][..],
        &["count = 0", "# Fill in xs."][..],
    ] {
        let documented = edited(
            &[above, is_none].concat(),
            "if len(xs) > 0:",
            "if len(xs) >= 0:",
            &(asserts(&[("None", "big")]) + UNREAD),
        )?;
        assert_eq!(class(&documented), "exposed", "{}", missing(&documented));
    }
    assert_eq!(class(&filled("[1]")?), "weakly_exposed");
    // `None` raises in a statement above that reads it, and gets no further.
    let none_raises =
        "def test_none():\n    with pytest.raises(TypeError):\n        pick(None)\n\n\n";
    for above in [
        "ys = list(xs)",
        "if len(xs) > 9:\n        return \"huge\"",
        "ys = [x for x in xs]",
        "size = len(xs)",
        "first = xs[0]",
    ] {
        let source = format!(
            "def pick(xs):\n    {above}\n    if xs is None:\n        xs = []\n    if len(xs) >= 1:\n        return \"big\"\n    return \"small\"\n"
        );
        let found = finding(
            &source,
            "",
            "    if len(xs) >= 1:",
            &(asserts(&[("[1]", "big")]) + none_raises),
        )?;
        assert_eq!(class(&found), "weakly_exposed", "{above}");
        // The length of a list the call passes is still read.
        let found = finding(
            &source,
            "    if len(xs) > 1:",
            "    if len(xs) >= 1:",
            &(asserts(&[("[1]", "big")]) + UNREAD),
        )?;
        assert_eq!(class(&found), "exposed", "{above}: {}", missing(&found));
    }
    // An exception cannot come from the statement that fills the value in.
    let raises = "def test_raises():\n    with pytest.raises(ValueError):\n        pick([1, 2, 3, 4, 5])\n\n\ndef test_five():\n    with check():\n        assert pick([1, 2, 3, 4, 5]) == \"big\"\n\n\n";
    let found = edited(is_none, OLD, NEW, &(raises.to_string() + UNREAD))?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));
    Ok(())
}

#[test]
fn a_filled_in_value_that_may_raise_or_be_returned_is_no_witness() -> Result<(), String> {
    let fill = "    if xs is None:\n        xs = []\n";
    // `None` raises in `xs[0]`, above the condition, on both versions.
    let line = "    if len(xs) >= 2:";
    let source = format!(
        "def pick(xs):\n{fill}    first = xs[0]\n{line}\n        return \"big\"\n    raise ValueError(first)\n"
    );
    let tests = asserts(&[("[1, 2]", "big")])
        + "def test_none():\n    with pytest.raises(IndexError):\n        pick(None)\n\n\n";
    let found = finding(&source, "", line, &tests)?;
    assert_eq!(class(&found), "weakly_exposed");
    assert!(
        missing(&found).contains("len(xs) == 1"),
        "{}",
        missing(&found)
    );
    // A step that does not read the filled-in value raises for a list as well.
    let source = format!(
        "def pick(xs):\n{fill}    base = int(\"1\")\n    if len(xs) >= 1:\n        return \"big\"\n    raise ValueError(base)\n"
    );
    let tests = asserts(&[("[1]", "big"), ("[1, 1]", "big")])
        + "def test_none():\n    with pytest.raises(ValueError):\n        pick(None)\n\n\n";
    let found = finding(&source, "", "    if len(xs) >= 1:", &tests)?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));

    // An added arm that returns the value the fill gave the old return.
    let text = "    if xs is None:\n        xs = \"\"\n";
    for (fill, arm, last, tests, expected) in [
        (
            text,
            "return ''",
            "xs",
            &["pick('') == ''"][..],
            "weakly_exposed",
        ),
        (
            text,
            "return ''",
            "xs",
            &["pick(None) == ''"],
            "weakly_exposed",
        ),
        (
            text,
            "return 'b'",
            "xs + 'b'",
            &["pick('') == 'b'"],
            "weakly_exposed",
        ),
        (
            text,
            "return 'none'",
            "xs",
            &["pick('') == 'none'"],
            "exposed",
        ),
        (
            fill,
            "return []",
            "xs",
            &["pick(None) == []"][..],
            "weakly_exposed",
        ),
        (fill, "return ()", "xs", &["pick(None) == ()"], "exposed"),
        (
            "    xs = xs or []\n",
            "return []",
            "xs",
            &["pick([]) == []"],
            "weakly_exposed",
        ),
        (
            "    xs = xs or ()\n",
            "return []",
            "xs",
            &["pick([]) == []"],
            "exposed",
        ),
        (
            "    xs = xs or []\n",
            "return 'none'",
            "xs",
            &["pick([]) == 'none'"],
            "exposed",
        ),
        (
            fill,
            "return -1",
            "sum(xs)",
            &["pick(None) == -1", "pick([1]) == 1"],
            "exposed",
        ),
    ] {
        let source =
            format!("def pick(xs):\n{fill}    if len(xs) < 1:\n        {arm}\n    return {last}\n");
        let line = fill.lines().count() + 2;
        let diff = format!(
            "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -{},0 +{line},2 @@\n+    if len(xs) < 1:\n+        {arm}\n",
            line - 1
        );
        let tests: String = tests
            .iter()
            .enumerate()
            .map(|(at, test)| format!("def test_{at}():\n    assert {test}\n\n\n"))
            .collect();
        let found = findings_of(&source, &diff, &tests)?
            .into_iter()
            .find(|found| {
                found["probe"]["expression"]
                    .as_str()
                    .is_some_and(|text| text.trim() == "if len(xs) < 1:")
            })
            .ok_or_else(|| "the condition must have a finding".to_string())?;
        assert_eq!(
            class(&found),
            expected,
            "{source}{tests}{}",
            missing(&found)
        );
        assert!(
            !missing(&found).contains("len(xs) == 0"),
            "{}",
            missing(&found)
        );
    }
    Ok(())
}

#[test]
fn a_rebinding_that_may_change_a_passed_length_is_not_a_fill() -> Result<(), String> {
    for (name, setup) in [
        ("not None", &["if xs is not None:", "    xs = []"][..]),
        (
            "an empty list is replaced",
            &["if not xs:", "    xs = [1]"][..],
        ),
        ("or with an item", &["xs = xs or [1]"][..]),
        ("and", &["xs = xs and []"][..]),
        ("another test", &["if ready is None:", "    xs = []"][..]),
        (
            "a second statement",
            &["if xs is None:", "    xs = []", "    xs.append(1)"][..],
        ),
        (
            "an else that cuts",
            &["if xs is None:", "    xs = []", "else:", "    xs = xs[1:]"][..],
        ),
        (
            "a later cut",
            &["if xs is None:", "    xs = []", "xs = xs[1:]"][..],
        ),
        (
            "an unread value",
            &["if xs is None:", "    xs = defaults()"][..],
        ),
    ] {
        let found = edited(setup, OLD, NEW, &(asserts(&[(FIVE, "big")]) + UNREAD))?;
        assert_eq!(class(&found), "weakly_exposed", "{name}");
    }
    Ok(())
}

/// Replace the setup and the comparison together. The assignment can have a
/// separate finding, so select the predicate at its new coordinate (#22360).
fn changed_length_input(before: &[&str], after: &[&str], tests: &str) -> Result<Value, String> {
    let (header, setup) = after.split_last().ok_or("missing header")?;
    let mut diff = format!(
        "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -2,{} +2,{} @@\n",
        before.len(),
        after.len()
    );
    for (sign, block) in [('-', before), ('+', after)] {
        for line in block {
            diff.push_str(&format!("{sign}    {line}\n"));
        }
    }
    let findings = findings_of(&owner(setup, header), &diff, tests)?;
    let mut matched = findings.into_iter().filter(|entry| {
        entry["probe"]["line"] == after.len() + 1 && entry["probe"]["family"] == "predicate"
    });
    let (Some(found), None) = (matched.next(), matched.next()) else {
        return Err(format!("expected one predicate on {header}"));
    };
    Ok(found)
}

#[test]
fn a_changed_copy_compares_the_length_at_each_condition() -> Result<(), String> {
    let tests = "def test_a():\n    assert pick([1, 1]) == 'small'\n\ndef test_b():\n    assert pick([1, 1, 1, 1]) == 'big'\n";
    let before = ["ys = xs[1:]", "if len(ys) > 1:"];
    let after = ["ys = list(xs)", "if len(ys) > 2:"];
    let found = changed_length_input(&before, &after, tests)?;
    assert_eq!(class(&found), "weakly_exposed");
    let activation = &found["activation"];
    assert_eq!(activation["missing_discriminators"], serde_json::json!([]));
    let observed = &activation["observed_values"];
    assert_eq!(observed[0]["value"], "len(ys) = 1 before, 2 after");
    assert_eq!(observed[1]["value"], "len(ys) = 3 before, 4 after");

    // At [1, 1], both comparisons hold for two. Only the old slice gives
    // one, which changes the result. The same applies in reverse.
    let moved = ["ys = list(xs)", "if 0 < len(ys):"];
    for (old, new, expected) in [(&before, &moved, "big"), (&moved, &before, "small")] {
        let found = changed_length_input(old, new, &asserts(&[("[1, 1]", expected)]))?;
        assert_eq!(class(&found), "exposed", "{}", missing(&found));
    }
    Ok(())
}

#[test]
fn a_changed_fill_places_none_separately_from_an_empty_list() -> Result<(), String> {
    let before = ["if xs is None: xs = [1]", "if len(xs) > 0:"];
    let after = ["if xs is None:", "    xs = []", "if len(xs) >= 0:"];
    let none = asserts(&[("None", "big")]);
    let found = changed_length_input(&before, &after, &none)?;
    assert_eq!(class(&found), "weakly_exposed");
    let evidence = &found["activation"];
    assert_eq!(
        evidence["observed_values"][0]["value"],
        "len(xs) = 1 before, 0 after"
    );
    assert_eq!(evidence["missing_discriminators"], serde_json::json!([]));

    // [] still has length zero on both versions. Its assertion witnesses
    // the edit even beside the passing call on None.
    let both = asserts(&[("None", "big"), ("[]", "big")]);
    assert_eq!(
        class(&changed_length_input(&before, &after, &both)?),
        "exposed"
    );

    // Changing the fill in the other direction really switches the branch.
    let empty = ["if xs is None: xs = []", "if len(xs) > 0:"];
    let one = ["if xs is None: xs = [1]", "if len(xs) >= 0:"];
    let found = changed_length_input(&empty, &one, &none)?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));

    // An explicit else places the terminal if directly after the fill.
    // The earlier if is not the condition selecting these returns.
    let source = "def pick(xs):\n    if xs is None: xs = [1]\n    if len(xs) >= 0:\n        return 'big'\n    else:\n        return 'small'\n";
    let diff = "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -2,2 +2,2 @@\n-    if xs is None: xs = []\n-    if len(xs) > 0:\n+    if xs is None: xs = [1]\n+    if len(xs) >= 0:\n";
    let rows = findings_of(source, diff, &none)?;
    let predicate = rows
        .iter()
        .find(|f| f["probe"]["line"] == 3 && f["probe"]["family"] == "predicate")
        .ok_or_else(|| format!("missing length guard: {rows:?}"))?;
    assert_eq!(class(predicate), "exposed");
    Ok(())
}

#[test]
fn a_changed_length_needs_a_check_that_can_see_the_result() -> Result<(), String> {
    let old = ["if xs is None: xs = [1]", "if len(xs) > 0:"];
    let new = ["if xs is None: xs = []", "if len(xs) > 1:"];
    for check in [
        "assert bool(pick(None)) is True",
        "assert pick(None) in ('big', 'small')",
        "pick(None)\n    assert pick([1, 2]) == 'big'",
        "assert pick(None) == 'small'\n    assert pick(None) == 'big'",
    ] {
        let tests = format!("def test_pick():\n    {check}\n");
        let found = changed_length_input(&old, &new, &tests)?;
        assert_ne!(class(&found), "exposed", "{check}");
    }
    for tests in [
        asserts(&[("None", "small")]),
        asserts(&[("[1, 2]", "big"), ("None", "small")]),
        "import unittest\nclass TestPick(unittest.TestCase):\n    def test_pick(self):\n        self.assertEqual(pick(None), 'small')\n".into(),
    ] {
        let found = changed_length_input(&old, &new, &tests)?;
        assert_eq!(class(&found), "exposed", "{tests}: {}", missing(&found));
    }
    Ok(())
}

#[test]
fn an_unknown_old_or_new_length_cannot_use_the_other_versions_input() -> Result<(), String> {
    for changed in [
        &["ys = [v for v in xs if v]", "if len(ys) > 1:"][..],
        &["ys = xs[::2]", "if len(ys) > 1:"],
        &["xs.pop()", "ys = list(xs)", "if len(ys) > 1:"],
        &["ys = list(xs)", "ys.pop()", "if len(ys) > 1:"],
        &[
            "if len(xs) == 2:",
            "    return 'small'",
            "ys = list(xs)",
            "if len(ys) > 1:",
        ],
    ] {
        let plain = &["ys = list(xs)", "if len(ys) > 2:"][..];
        for (old, new) in [(changed, plain), (plain, changed)] {
            let found = changed_length_input(old, new, &asserts(&[("[1, 0]", "small")]))?;
            assert_eq!(class(&found), "weakly_exposed", "{old:?} -> {new:?}");
            assert_eq!(
                found["activation"]["missing_discriminators"],
                serde_json::json!([])
            );
        }
    }
    Ok(())
}

#[test]
fn a_failing_setup_is_not_a_length_witness() -> Result<(), String> {
    let suffix = ["ys = xs[1:]", "if len(ys) > 2:"];
    for (setup, input) in [
        (&["ys = sorted(xs)", "if len(ys) > 1:"][..], "[1, 'a']"),
        (&["ys = [1 / v for v in xs]", "if len(ys) > 1:"], "[0, 0]"),
        (&["v = xs[2]", "ys = list(xs)", "if len(ys) > 1:"], "[1, 2]"),
        (
            &["n = len(ys)", "ys = list(xs)", "if len(ys) > 1:"],
            "[1, 2]",
        ),
    ] {
        for (a, b) in [(setup, &suffix[..]), (&suffix[..], setup)] {
            let found = changed_length_input(a, b, &asserts(&[(input, "small")]))?;
            assert_eq!(class(&found), "weakly_exposed", "{a:?} -> {b:?}");
            assert_eq!(
                found["activation"]["observed_values"],
                serde_json::json!([])
            );
        }
    }
    Ok(())
}

#[test]
fn a_computed_decorator_can_replace_the_length_reader() -> Result<(), String> {
    for prefix in [
        "@(lambda f: lambda xs: 'small')\n",
        "adapters = [lambda f: lambda xs: 'small']\n@adapters[0]\n",
    ] {
        let start = prefix.lines().count() + 2;
        let diff = format!(
            "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -{start},2 +{start},2 @@\n-    ys = list(xs)\n-    if len(ys) > 1:\n+    ys = xs[1:]\n+    if len(ys) > 2:\n"
        );
        let body = owner(&["ys = xs[1:]"], "if len(ys) > 2:");
        let rows = findings_of(
            &format!("{prefix}{body}"),
            &diff,
            &asserts(&[("[1, 2]", "small")]),
        )?;
        let found = rows
            .iter()
            .find(|f| f["probe"]["family"] == "predicate" && f["probe"]["line"] == start + 1)
            .ok_or("missing decorated condition")?;
        assert_eq!(class(found), "weakly_exposed", "{prefix}");
    }
    Ok(())
}

#[test]
fn a_replaced_test_cannot_pin_a_changed_length_input() -> Result<(), String> {
    let old = ["ys = list(xs)", "if len(ys) > 1:"];
    let suffix = ["ys = xs[1:]", "if len(ys) > 2:"];
    let copy = ["ys = tuple(xs)", "if len(ys) > 2:"];
    let test = asserts(&[("[1, 2]", "small")]);
    let decorated = [
        format!("@(lambda f: lambda: None)\n{test}"),
        format!("def wrap(f): return lambda: None\n\n@wrap\n{test}"),
        "import unittest\n\nclass TestPick(unittest.TestCase):\n    @(lambda f: lambda self: None)\n    def test_pick(self):\n        self.assertEqual(pick([1, 2]), 'small')\n".into(),
    ];
    for after in [suffix, copy] {
        for tests in &decorated {
            let found = changed_length_input(&old, &after, tests)?;
            assert_eq!(class(&found), "weakly_exposed", "{tests}");
        }
        let active = format!("@pytest.mark.skipif(False, reason='active')\n{test}");
        let found = changed_length_input(&old, &after, &active)?;
        assert_eq!(class(&found), "exposed");
    }
    Ok(())
}

#[test]
fn the_changed_setup_must_bind_names_before_using_them() -> Result<(), String> {
    let suffix = ["ys = xs[1:]", "if len(ys) > 2:"];
    let test = asserts(&[("[1, 2]", "small")]);
    for (first, second, expected) in [
        ("print(n)", "n = len(xs)", "weakly_exposed"),
        ("print(f'count={n}')", "n = len(xs)", "weakly_exposed"),
        ("n = len(xs)", "print(n)", "exposed"),
        ("n = len(xs)", "print(f'count={n}')", "exposed"),
    ] {
        let before = [first, second, "ys = list(xs)", "if len(ys) > 1:"];
        for (a, b) in [(&before[..], &suffix[..]), (&suffix[..], &before[..])] {
            let found = changed_length_input(a, b, &test)?;
            assert_eq!(class(&found), expected, "{a:?} -> {b:?}");
        }
    }
    for (copy, expected) in [
        ("[str(str) for str in xs]", "weakly_exposed"),
        ("[str(x) for x in xs]", "exposed"),
    ] {
        let source = format!("ys = {copy}");
        let before = [source.as_str(), "if len(ys) > 1:"];
        let found = changed_length_input(&before, &suffix, &test)?;
        assert_eq!(class(&found), expected, "{copy}");
    }
    Ok(())
}

#[test]
fn a_changed_length_after_sorting_needs_comparable_items() -> Result<(), String> {
    let old = ["ys = sorted(xs)", "if len(ys) > 1:"];
    for after in [
        ["ys = sorted(xs)", "if len(ys) > 2:"],
        ["ys = xs[1:]", "if len(ys) > 2:"],
    ] {
        for (input, expected) in [
            ("[1, 2]", "exposed"),
            ("['b','a']", "exposed"),
            ("[1, 'a']", "weakly_exposed"),
        ] {
            let found = changed_length_input(&old, &after, &asserts(&[(input, "small")]))?;
            assert_eq!(class(&found), expected, "{input} with {after:?}");
        }
    }
    Ok(())
}

#[test]
fn a_class_decorator_can_replace_the_method_with_the_length_check() -> Result<(), String> {
    let old = ["ys = sorted(xs)", "if 2 < len(ys):"];
    let new = ["ys = xs[2:]", "if 1 < len(ys):"];
    let method =
        "class TestPick:\n    def test_live(self):\n        assert pick([1, 2, 3]) == 'small'\n";
    for (prefix, expected) in [
        ("", "exposed"),
        ("@pytest.mark.skipif(False, reason='active')", "exposed"),
        (
            "from pytest import mark\n@mark.skipif(False, reason='active')",
            "exposed",
        ),
        ("@(lambda cls: cls)\nclass Unrelated: pass", "exposed"),
        (
            "def wrap(cls):\n    cls.test_live = lambda self: None\n    return cls\n\n@wrap",
            "weakly_exposed",
        ),
        (
            "class StandIn:\n    def test_live(self): pass\n\n@(lambda cls: StandIn)",
            "weakly_exposed",
        ),
        (
            "wrappers = [lambda cls: type('Other', (), {'test_live': lambda self: None})]\n@wrappers[0]",
            "weakly_exposed",
        ),
    ] {
        let found = changed_length_input(&old, &new, &format!("{prefix}\n{method}"))?;
        assert_eq!(class(&found), expected, "{prefix}");
    }
    Ok(())
}

#[test]
fn a_later_method_write_can_replace_a_length_assertion() -> Result<(), String> {
    let old = ["ys = list(xs)", "if len(ys) > 1:"];
    let method =
        "class TestPick:\n    def test_live(self):\n        assert pick([1, 2]) == 'small'\n";
    for setup in ["ys = xs[1:]", "ys = tuple(xs)"] {
        let new = [setup, "if len(ys) > 2:"];
        for (write, expected) in [
            ("TestPick.display_label = 'live'", "exposed"),
            ("TestPick.test_live = lambda self: None", "weakly_exposed"),
        ] {
            let found = changed_length_input(&old, &new, &format!("{method}\n{write}\n"))?;
            assert_eq!(class(&found), expected, "{setup}, {write}");
        }
    }
    Ok(())
}

#[test]
fn an_unknown_earlier_comparison_does_not_mean_fallthrough() -> Result<(), String> {
    let after = ["ys = xs[1:]", "if len(ys) > 2:"];
    for (earlier, expected) in [
        ("if len(xs) is 2:", "weakly_exposed"),
        ("if len(xs) is not 1:", "weakly_exposed"),
        ("if len(xs) == 2:", "weakly_exposed"),
        ("if len(xs) != 2:", "exposed"),
    ] {
        let old = [
            earlier,
            "    return 'small'",
            "ys = list(xs)",
            "if len(ys) > 1:",
        ];
        let found = changed_length_input(&old, &after, &asserts(&[("[1, 2]", "small")]))?;
        assert_eq!(class(&found), expected, "{earlier}");
    }
    Ok(())
}

#[test]
fn the_owner_and_both_copy_functions_must_keep_their_bindings() -> Result<(), String> {
    let tests = asserts(&[("[1, 2]", "small")]);
    let body = owner(&["ys = xs[1:]"], "if len(ys) > 2:");
    let source =
        format!("def staticmethod(f):\n    return lambda xs: 'small'\n\n@staticmethod\n{body}");
    let diff = "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -6,2 +6,2 @@\n-    ys = list(xs)\n-    if len(ys) > 1:\n+    ys = xs[1:]\n+    if len(ys) > 2:\n";
    let rows = findings_of(&source, diff, &tests)?;
    let header =
        |f: &&Value| f["probe"]["family"] == "predicate" && f["probe"]["file"] == "size.py";
    let found = rows
        .iter()
        .find(header)
        .ok_or("missing decorated comparison")?;
    assert_eq!(class(found), "weakly_exposed");

    // The old tuple call took a slice before the helper stopped overriding it.
    let source = format!(
        "{}\nimport helper\n",
        owner(&["ys = list(xs)"], "if len(ys) > 2:")
    );
    let diff = "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -2,2 +2,2 @@\n-    ys = tuple(xs)\n-    if len(ys) > 1:\n+    ys = list(xs)\n+    if len(ys) > 2:\ndiff --git a/helper.py b/helper.py\n--- a/helper.py\n+++ b/helper.py\n@@ -2,1 +2,1 @@\n-size.tuple = lambda xs: xs[1:]\n+VALUE = 1\n";
    let scratch = Scratch::create()?;
    scratch.write("helper.py", "import size\nVALUE = 1\n")?;
    let rows = findings_in(&scratch, &source, diff, &tests)?;
    let found = rows.iter().find(header).ok_or("missing copy comparison")?;
    assert_eq!(class(found), "weakly_exposed");
    Ok(())
}

#[test]
fn a_changed_setup_that_keeps_the_length_preserves_the_boundary() -> Result<(), String> {
    let old = ["ys = tuple(xs)", "if len(ys) > 1:"];
    let new = ["ys = list(xs)", "if len(ys) > 2:"];
    let found = changed_length_input(&old, &new, &asserts(&[("[1, 2]", "small")]))?;
    assert_eq!(class(&found), "exposed");
    let gap = changed_length_input(&old, &new, &asserts(&[("[1, 2, 3]", "big")]))?;
    assert_eq!(class(&gap), "weakly_exposed");
    assert!(missing(&gap).contains("len(xs) == 2"));

    // A real branch change still means nothing to an equality if both
    // branches return the same literal.
    let source = owner(&["ys = list(xs)"], "if len(ys) > 2:").replace("small", "big");
    let diff = "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -2,2 +2,2 @@\n-    ys = tuple(xs)\n-    if len(ys) > 1:\n+    ys = list(xs)\n+    if len(ys) > 2:\n";
    let rows = findings_of(&source, diff, &asserts(&[("[1, 1]", "big")]))?;
    let masked = rows
        .iter()
        .find(|f| f["probe"]["line"] == 3 && f["probe"]["family"] == "predicate")
        .ok_or_else(|| format!("missing length guard: {rows:?}"))?;
    assert_eq!(class(masked), "weakly_exposed");
    Ok(())
}

#[test]
fn changed_length_inputs_match_the_non_promotion_corpus() -> Result<(), String> {
    // Constrain just the changed predicates. Assignments can have their own
    // findings. This is an expected projection of the public producer.
    let project = |case: &str, found: Value| {
        serde_json::json!({
            "id": case,
            "classification": found["classification"],
            "probe": { "family": found["probe"]["family"], "line": found["probe"]["line"] },
            "missing_discriminators": found["activation"]["missing_discriminators"],
        })
    };
    let slice = changed_length_input(
        &["ys = xs[1:]", "if len(ys) > 1:"],
        &["ys = list(xs)", "if len(ys) > 2:"],
        &asserts(&[("[1, 1]", "small")]),
    )?;
    let fill = changed_length_input(
        &["if xs is None:", "    xs = [1]", "if len(xs) > 0:"],
        &["if xs is None:", "    xs = []", "if len(xs) >= 0:"],
        &asserts(&[("None", "big")]),
    )?;
    let findings = [
        project("slice_to_list", slice),
        project("changed_none_fill", fill),
    ];
    let observed = serde_json::json!({
        "kind": "python_changed_length_input_expected_test_projection",
        "summary": { "findings": findings.len() },
        "findings": findings,
    });
    let expected: Value = serde_json::from_str(include_str!(
        "../../../fixtures/evidence-promotion-honesty-corpus/reports/python-changed-length-input.json"
    )).map_err(|error| error.to_string())?;
    assert_eq!(observed, expected);
    Ok(())
}

#[test]
fn the_changed_fill_must_belong_to_the_function_the_test_calls() -> Result<(), String> {
    // A call written without xs can still receive a list. A helper or the
    // module itself can replace the declared default before the test runs.
    let source = "def pick(xs=None):\n    if xs is None: xs = []\n    if len(xs) > 1:\n        return 'big'\n    return 'small'\n";
    let diff = "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -2,2 +2,2 @@\n-    if xs is None: xs = [1]\n-    if len(xs) > 0:\n+    if xs is None: xs = []\n+    if len(xs) > 1:\n";
    let tests = asserts(&[("", "small")]);
    for (postlude, helper, expected) in [
        ("", "", "exposed"),
        ("pick.__defaults__ = ([],)\n", "", "weakly_exposed"),
        (
            "",
            "from size import pick\npick.__defaults__ = ([],)\n",
            "weakly_exposed",
        ),
        (
            "def pick(xs=None):\n    return 'small'\n",
            "",
            "weakly_exposed",
        ),
    ] {
        let scratch = Scratch::create()?;
        let prefix = if helper.is_empty() {
            ""
        } else {
            scratch.write("helper.py", helper)?;
            "import helper\n"
        };
        let rows = findings_in(
            &scratch,
            &format!("{source}\n{postlude}"),
            diff,
            &format!("{prefix}{tests}"),
        )?;
        let found = rows
            .iter()
            .find(|f| f["probe"]["line"] == 3 && f["probe"]["family"] == "predicate")
            .ok_or_else(|| format!("missing length guard: {rows:?}"))?;
        assert_eq!(
            class(found),
            expected,
            "{postlude} {helper}: {}",
            missing(found)
        );
    }
    Ok(())
}

#[test]
fn a_removed_override_cannot_invent_an_old_length() -> Result<(), String> {
    // This edit alone changes pick() from small to big. A previous write
    // to its default can already have made it big before the edit.
    let source = "def pick(xs=None):\n    if xs is None: xs = [1]\n    if len(xs) >= 0:\n        return 'big'\n    return 'small'\n";
    let owner = "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -2,2 +2,2 @@\n-    if xs is None: xs = []\n-    if len(xs) > 0:\n+    if xs is None: xs = [1]\n+    if len(xs) >= 0:\n";
    let tests = format!("import helper\n{}", asserts(&[("", "big")]));
    for (before, expected) in [
        ("size.pick.__defaults__ = ([7],)", "weakly_exposed"),
        ("size.len = lambda value: 1", "weakly_exposed"),
        ("VALUE = 0", "exposed"),
    ] {
        let scratch = Scratch::create()?;
        scratch.write("helper.py", "import size\nVALUE = 1\n")?;
        let diff = format!(
            "{owner}diff --git a/helper.py b/helper.py\n--- a/helper.py\n+++ b/helper.py\n@@ -2,1 +2,1 @@\n-{before}\n+VALUE = 1\n"
        );
        let rows = findings_in(&scratch, source, &diff, &tests)?;
        let found = rows
            .iter()
            .find(|f| {
                f["probe"]["file"] == "size.py"
                    && f["probe"]["line"] == 3
                    && f["probe"]["family"] == "predicate"
            })
            .ok_or_else(|| format!("missing length guard: {rows:?}"))?;
        assert_eq!(class(found), expected, "{before}: {}", missing(found));
    }
    Ok(())
}

#[test]
fn an_unrelated_edit_does_not_make_a_preexisting_slice_readable() -> Result<(), String> {
    let source = "# after\ndef pick(xs):\n    ys = xs[1:]\n    if len(ys) > 2:\n        return 'big'\n    return 'small'\n";
    let diff = "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -1,1 +1,1 @@\n-# before\n+# after\n@@ -4,1 +4,1 @@\n-    if len(ys) > 0:\n+    if len(ys) > 2:\n";
    let rows = findings_of(source, diff, &asserts(&[("[1, 1]", "small")]))?;
    let found = rows
        .iter()
        .find(|f| f["probe"]["line"] == 4)
        .ok_or_else(|| format!("missing length guard: {rows:?}"))?;
    assert_eq!(class(found), "weakly_exposed");
    Ok(())
}

#[test]
fn an_unpaired_comparison_in_a_wider_rewrite_is_not_an_inserted_guard() -> Result<(), String> {
    // The old headers tie in the diff matcher. The short input never
    // reaches len(ys) on the old version. The longer one enters the arm on both versions.
    let prior = [
        "if len(xs) == 2:",
        "    return 'small'",
        "ys = xs[1:]",
        "if len(ys) > 1:",
    ];
    let current = ["ys = list(xs)", "if len(ys) > 2:"];
    let tests = asserts(&[("[1, 1]", "small"), ("[1, 1, 1]", "big")]);
    for (old, new) in [(&prior[..], &current[..]), (&current[..], &prior[..])] {
        let found = changed_length_input(old, new, &tests)?;
        assert_eq!(class(&found), "weakly_exposed");
        assert_eq!(
            found["activation"]["missing_discriminators"],
            serde_json::json!([])
        );
    }
    Ok(())
}

#[test]
fn a_header_left_as_context_in_another_function_is_not_the_old_site() -> Result<(), String> {
    // Git leaves pick's old condition as unchanged context inside other.
    // Pick still has its own terminal length check on each version.
    let source = "def other(xs):\n    ys = list(xs)\n    if len(ys) > 1:\n        return 'old'\n\ndef pick(xs):\n    ys = list(xs)\n    if len(ys) > 2:\n        return 'big'\n    return 'small'\n";
    let diff = "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -1,5 +1,10 @@\n-def pick(xs):\n-    ys = xs[1:]\n+def other(xs):\n+    ys = list(xs)\n     if len(ys) > 1:\n+        return 'old'\n+\n+def pick(xs):\n+    ys = list(xs)\n+    if len(ys) > 2:\n         return 'big'\n     return 'small'\n";
    let tests = asserts(&[("[1, 1]", "small"), ("[1, 1, 1]", "big")]);
    for (threshold, expected) in [("1", "weakly_exposed"), ("0", "exposed")] {
        let replace = |text: &str| text.replace("> 1:", &format!("> {threshold}:"));
        let rows = findings_of(&replace(source), &replace(diff), &tests)?;
        let found = rows
            .iter()
            .find(|f| f["probe"]["line"] == 8 && f["probe"]["family"] == "predicate")
            .ok_or_else(|| format!("missing length guard: {rows:?}"))?;
        assert_eq!(class(found), expected);
        assert_eq!(
            found["activation"]["observed_values"][0]["value"],
            "len(ys) = 1 before, 2 after"
        );
    }
    Ok(())
}

/// Direct assertions for a flag added to an otherwise unchanged length test
/// (RIPR-SPEC-0028, #22359). The only change is the condition itself.
fn added_flag(before: &str, after: &str, tests: &str) -> Result<Value, String> {
    let after = format!("    if {after}:");
    let owner =
        format!("def pick(xs, strict=False):\n{after}\n        return 'no'\n    return 'ok'\n");
    finding(&owner, &format!("    if {before}:"), &after, tests)
}

#[test]
fn an_assertion_can_notice_a_flag_beside_an_unchanged_length() -> Result<(), String> {
    let original = "len(xs) > 2";
    let changed = "len(xs) > 2 or strict";
    let tests = "def test_no():\n    assert pick([], True) == 'no'\n\ndef test_ok():\n    assert pick([1]) == 'ok'\n";
    let found = added_flag(original, changed, tests)?;
    assert_eq!(
        found["probe"]["expression"],
        "    if len(xs) > 2 or strict:"
    );
    assert_eq!(found["related_tests_total"], 2);
    assert_eq!(class(&found), "exposed", "{found}");
    let values = found["activation"]["observed_values"]
        .as_array()
        .ok_or("missing observed inputs")?;
    assert_eq!(values.len(), 2, "{found}");
    // Line 6 asserts the empty list. The later unrelated call supplies neither fact.
    for value in ["len(xs) = 0", "strict = True"] {
        assert!(
            values.iter().any(|v| v["value"] == value && v["line"] == 6),
            "{found}"
        );
    }
    assert_eq!(
        found["activation"]["missing_discriminators"],
        serde_json::json!([])
    );
    let unittest = "import unittest\n\nclass Case(unittest.TestCase):\n    def test_no(self):\n        self.assertEqual(pick([], True), 'no')\n";
    let found = added_flag(original, changed, unittest)?;
    assert_eq!(class(&found), "exposed", "{found}");
    let found = added_flag(
        original,
        "len(xs) > 2 and strict",
        &asserts(&[("[1, 2, 3]", "ok")]),
    )?;
    assert_eq!(class(&found), "exposed", "{found}");
    let defaults = found["activation"]["observed_values"]
        .as_array()
        .ok_or("missing defaulted flag")?;
    assert!(
        defaults.iter().any(|v| v["value"] == "strict = False"),
        "{found}"
    );
    for (before, after, argument, expected) in [
        (
            "bool(len(xs) > 2)",
            "bool(len(xs) > 2 or strict)",
            "[], True",
            "no",
        ),
        (
            "not (len(xs) > 2)",
            "not (len(xs) > 2 or strict)",
            "[], True",
            "ok",
        ),
        (
            "2 < len(xs)",
            "strict or 2 < len(xs)",
            "(1,), strict=True",
            "no",
        ),
        ("len(xs) == 2", "len(xs) == 2 or strict", "[], True", "no"),
        ("len(xs) != 2", "len(xs) != 2 and strict", "[], False", "ok"),
        (
            "len(xs) <= 2",
            "strict and len(xs) <= 2",
            "'hi', False",
            "ok",
        ),
    ] {
        let found = added_flag(before, after, &asserts(&[(argument, expected)]))?;
        assert_eq!(class(&found), "exposed", "{after}: {found}");
    }
    Ok(())
}

#[test]
fn the_flag_and_length_must_switch_the_same_asserted_call() -> Result<(), String> {
    let before = "len(xs) > 2";
    let after = "len(xs) > 2 or strict";
    for tests in [
        asserts(&[("[1, 2, 3], True", "no"), ("[], False", "ok")]),
        asserts(&[("[], True", "neither")]),
        "def test_msg():\n    assert pick([1]) == 'ok', pick([], True)\n".into(),
        "import unittest\n\nclass Case(unittest.TestCase):\n    def test_msg(self):\n        self.assertEqual(pick([1]), 'ok', msg=pick([], True))\n".into(),
        "def test_unused():\n    pick([], True)\n    assert pick([1]) == 'ok'\n".into(),
        "def test_type():\n    assert isinstance(pick([], True), str) is True\n".into(),
        "def test_same():\n    assert (pick([1]), pick([], True))[0] == 'ok'\n".into(),
        asserts(&[("[], True", "no"), ("[1]", "neither")]),
    ] {
        let found = added_flag(before, after, &tests)?;
        assert_eq!(class(&found), "weakly_exposed", "{tests}: {found}");
    }
    let found = added_flag(
        before,
        after,
        &asserts(&[("[1]", "ok"), ("[], True", "no")]),
    )?;
    assert_eq!(class(&found), "exposed", "{found}");
    for (before, after, argument, result) in [
        (
            "bool(len(xs) > 2)",
            "bool(len(xs) > 2 or strict)",
            "[1,2,3], True",
            "no",
        ),
        (
            "not (len(xs) > 2)",
            "not (len(xs) > 2 or strict)",
            "[], False",
            "no",
        ),
        (before, "strict and len(xs) > 2", "[], False", "ok"),
        (before, "len(xs) > 2 and strict", "[1,2,3], True", "no"),
        (
            "len(xs) == 2",
            "len(xs) == 2 or strict",
            "[1,2], True",
            "no",
        ),
        (
            "len(xs) != 2",
            "len(xs) != 2 and strict",
            "[1,2], False",
            "ok",
        ),
        (before, "len(xs) > 3 or strict", "[], True", "no"),
        (before, "not (len(xs) > 2 or strict)", "[], True", "ok"),
    ] {
        let found = added_flag(before, after, &asserts(&[(argument, result)]))?;
        assert_eq!(class(&found), "weakly_exposed", "{after}: {found}");
    }
    Ok(())
}

#[test]
fn an_opaque_length_or_an_identical_return_cannot_witness_the_flag() -> Result<(), String> {
    let old = "    if len(xs) > 2:";
    let new = "    if len(xs) > 2 or strict:";
    for (prefix, setup, other) in [
        ("def len(xs):\n    return 5\n\n", "", "ok"),
        ("", "    xs.extend([1, 2, 3])\n", "ok"),
        ("", "    if strict:\n        return 'no'\n", "ok"),
        ("", "", "no"),
    ] {
        let owner = format!(
            "{prefix}def pick(xs, strict=False):\n{setup}{new}\n        return 'no'\n    return '{other}'\n"
        );
        let found = finding(&owner, old, new, &asserts(&[("[], True", "no")]))?;
        assert_eq!(class(&found), "weakly_exposed", "{owner}: {found}");
    }
    let owner = "def pick(xs, strict=False, bool=lambda x: True):\n    if bool(len(xs) > 2 or strict):\n        return 'no'\n    return 'ok'\n";
    let found = finding(
        owner,
        "    if bool(len(xs) > 2):",
        "    if bool(len(xs) > 2 or strict):",
        &asserts(&[("[], True", "no")]),
    )?;
    assert_eq!(class(&found), "weakly_exposed", "{found}");
    // A tuple assignment can bind the builtin on a different line from '='.
    // sum([3]) already exceeds two. The replacement bool always returns True.
    for (prefix, old, new) in [
        ("(\n    len,\n    other,\n) = sum, 0\n", old, new),
        (
            "(\n    bool,\n    other,\n) = (lambda x: True), 0\n",
            "    if bool(len(xs) > 2):",
            "    if bool(len(xs) > 2 or strict):",
        ),
    ] {
        let owner = format!(
            "{prefix}\ndef pick(xs, strict=False):\n{new}\n        return 'no'\n    return 'ok'\n"
        );
        let found = finding(&owner, old, new, &asserts(&[("[3], True", "no")]))?;
        assert_eq!(class(&found), "weakly_exposed", "{owner}: {found}");
    }
    // The name _1 is a default expression, not a spelling of the integer 1.
    // A literal override still makes the two returns different.
    for (default, checks, expected) in [
        ("_1", "assert pick([3], True) == 0", "weakly_exposed"),
        ("_1", "assert pick([3], True, 1) == 1", "exposed"),
        ("1_000", "assert pick([3], True) == 1000", "exposed"),
        (
            "_1",
            "assert pick([3], True, 1) == 1\n    assert pick([3], True) == 1",
            "weakly_exposed",
        ),
    ] {
        let owner = format!(
            "_1 = 0\n\ndef pick(xs, strict=False, out={default}):\n{new}\n        return out\n    return 0\n"
        );
        let tests = format!("def test_pick():\n    {checks}\n");
        let found = finding(&owner, old, new, &tests)?;
        assert_eq!(class(&found), expected, "{owner}: {tests}: {found}");
    }
    Ok(())
}

#[test]
fn a_shadowed_builtin_or_test_name_cannot_witness_a_flag() -> Result<(), String> {
    let old = "    if len(xs) > 2:";
    let new = "    if len(xs) > 2 or strict:";
    let tests = asserts(&[("[2, 2], True", "no")]);
    // U+2113 in an identifier folds to 'l'. The old branch already runs
    // when the builtin is replaced by sum. The same applies to a folded
    // spelling of bool that always returns True.
    let plain = "xs, strict=False";
    let wrapped = "    if bool(len(xs) > 2):";
    let changed = "    if bool(len(xs) > 2 or strict):";
    for (prefix, args, before, after) in [
        ("\u{2113}en = sum\n", plain, old, new),
        ("", "xs, strict=False, \u{2113}en=sum", old, new),
        ("\u{ff42}ool = lambda x: True\n", plain, wrapped, changed),
        // A variadic parameter can hide a builtin on a separate line. Both
        // calls then raise before their return values can be checked.
        ("", "\n    xs,\n    strict=False,\n    *len,\n", old, new),
        (
            "",
            "\n    xs,\n    strict=False,\n    **bool,\n",
            wrapped,
            changed,
        ),
    ] {
        let owner =
            format!("{prefix}def pick({args}):\n{after}\n        return 'no'\n    return 'ok'\n");
        let found = finding(&owner, before, after, &tests)?;
        assert_eq!(class(&found), "weakly_exposed", "{owner}: {found}");
    }
    let owner = format!("def pick({plain}):\n{new}\n        return 'no'\n    return 'ok'\n");
    let shadow = format!("\u{ff50}ick = lambda *args: 'no'\n\n{tests}");
    let found = finding(&owner, old, new, &shadow)?;
    assert_eq!(class(&found), "weakly_exposed", "{found}");
    // Spelling the same text in prose binds nothing.
    let owner = format!("'\u{2113}en = sum'\n{owner}");
    let found = finding(&owner, old, new, &format!("# {shadow}"))?;
    assert_eq!(class(&found), "exposed", "{found}");
    Ok(())
}

#[test]
fn the_flag_needs_the_original_function_and_defaults() -> Result<(), String> {
    let old = "    if len(xs) > 2:";
    let new = "    if len(xs) > 2 or strict:";
    let source =
        format!("def pick(xs, strict=False, out=1):\n{new}\n        return out\n    return 0\n");
    let pin = |n| format!("def test_pick():\n    assert pick([], True) == {n}\n");
    let found = finding(&source, old, new, &pin(1))?;
    assert_eq!(class(&found), "exposed", "{found}");
    let replaced = format!("{source}\npick.__defaults__ = (False, 0)\n");
    let found = finding(&replaced, old, new, &pin(0))?;
    assert_eq!(class(&found), "weakly_exposed", "{found}");
    // The imported file discovers the function at import time without
    // naming it. The writes make both versions return zero. Reading the
    // default tuple leaves the new return at one.
    for (action, target, expected) in [
        ("fn.__defaults__ = (False, 0)", 0, "weakly_exposed"),
        ("fn.__\u{ff44}efaults__ = (False, 0)", 0, "weakly_exposed"),
        (
            "fn.__code__ = (lambda xs, strict=False, out=1: 0).__code__",
            0,
            "weakly_exposed",
        ),
        ("fn.__kwdefaults__.update(out=0)", 0, "weakly_exposed"),
        ("saved = fn.__defaults__", 1, "exposed"),
    ] {
        let scratch = Scratch::create()?;
        scratch.write(
            "adapt.py",
            &format!("import size\nimport inspect\nfor name, fn in inspect.getmembers(size, inspect.isfunction):\n    {action}\n"),
        )?;
        let mut owner = format!("{source}\nimport adapt\n");
        if action.contains("__kwdefaults__") {
            owner = owner.replace("out=1", "*, out=1");
        }
        let found = finding_in(&scratch, &owner, old, new, &pin(target))?;
        assert_eq!(class(&found), expected, "{action}: {found}");
    }
    Ok(())
}

#[test]
fn a_helper_can_replace_a_builtin_used_by_the_length_check() -> Result<(), String> {
    let plain = ("    if len(xs) > 2:", "    if len(xs) > 2 or strict:");
    let wrapped = (
        "    if bool(len(xs) > 2):",
        "    if bool(len(xs) > 2 or strict):",
    );
    for ((old, new), assignment, expected) in [
        (plain, "m.len = sum", "weakly_exposed"),
        (plain, "m.\u{2113}en = sum", "weakly_exposed"),
        (wrapped, "m.bool = lambda value: True", "weakly_exposed"),
        // The plain condition never calls bool. A spelling in a comment
        // does not replace a name either.
        (plain, "m.bool = lambda value: True", "exposed"),
        (plain, "# m.\u{2113}en = sum", "exposed"),
    ] {
        let scratch = Scratch::create()?;
        scratch.write("adapt.py", &format!("import size as m\n{assignment}\n"))?;
        let owner = format!(
            "def pick(xs, strict=False):\n{new}\n        return 'no'\n    return 'ok'\n\nimport adapt\n"
        );
        let found = finding_in(&scratch, &owner, old, new, &asserts(&[("[3], True", "no")]))?;
        assert_eq!(class(&found), expected, "{assignment}: {found}");
    }
    Ok(())
}

#[test]
fn unittest_siblings_must_pass_on_the_same_version() -> Result<(), String> {
    let method = |receiver, body: &str| {
        let body = body.replace('\n', "\n        ");
        format!(
            "import unittest\n\nclass Case(unittest.TestCase):\n    def test_no({receiver}):\n        {body}\n"
        )
    };
    let selected = "self.assertEqual(pick([], True), 'no')";
    let passes = "self.assertEqual(pick([1]), 'ok')";
    let fails = "self.assertEqual(pick([1]), 'no')";
    for (receiver, body, expected) in [
        ("self", format!("{passes}\n{selected}"), "exposed"),
        ("self", format!("{selected}\n{passes}"), "exposed"),
        ("self", format!("{fails}\n{selected}"), "weakly_exposed"),
        ("self", format!("{selected}\n{fails}"), "weakly_exposed"),
        ("self", format!("self = None\n{selected}"), "weakly_exposed"),
        ("self, missing", selected.to_string(), "weakly_exposed"),
        ("self, *, missing", selected.to_string(), "weakly_exposed"),
        ("self, optional=None", selected.to_string(), "exposed"),
        ("other", selected.to_string(), "weakly_exposed"),
        (
            "self",
            format!("{selected}\nself.assertEqual(pick([], True), 'ok')"),
            "weakly_exposed",
        ),
    ] {
        let found = added_flag(
            "len(xs) > 2",
            "len(xs) > 2 or strict",
            &method(receiver, &body),
        )?;
        assert_eq!(class(&found), expected, "{body}: {found}");
    }
    for (declaration, receiver) in [
        ("@classmethod", "self"),
        ("@staticmethod", "self=None"),
        ("def \u{ff41}ssertEqual(self, a, b): pass", "self"),
    ] {
        let tests = method(receiver, &format!("{passes}\n{selected}")).replace(
            "    def test_no",
            &format!("    {declaration}\n    def test_no"),
        );
        let found = added_flag("len(xs) > 2", "len(xs) > 2 or strict", &tests)?;
        assert_eq!(class(&found), "weakly_exposed", "{tests}: {found}");
    }
    // Widening equality still reads only bare assert pins.
    for (body, expected) in [
        ("assert pick(3) == 'ok'\nassert pick(1) == 'no'", "exposed"),
        (
            "self.assertEqual(pick(3), 'ok')\nself.assertEqual(pick(1), 'no')",
            "weakly_exposed",
        ),
    ] {
        let found = added_flag("xs == 2", "xs <= 2", &method("self", body))?;
        assert_eq!(class(&found), expected, "{body}: {found}");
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
            "def pick(xs):\n    check(\"pick\")\n    if len(xs) <= 5:\n        return \"big\"\n    {out}\n"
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

/// The length at the bound raises, so only a test that expects an exception
/// can pass it. A line above that only reports does not hide it (#22262).
#[test]
fn a_reporting_line_above_does_not_hide_an_expected_exception() -> Result<(), String> {
    let line = "    if len(xs) > 5:";
    let tests = asserts(&[(SIX, "big")])
        + "def test_five():\n    with pytest.raises(ValueError, match=\"short\"):\n        pick([1, 2, 3, 4, 5])\n\n\n";
    let read = |module: &str, step: &str| {
        finding(
            &format!(
                "{module}def pick(xs):\n    {step}\n{line}\n        return \"big\"\n    return abort()\n"
            ),
            "",
            line,
            &tests,
        )
    };
    let logger = "import logging\n\naudit = logging.getLogger(__name__)\n\n\n";
    for step in [
        "print(\"pick\")",
        "print(\"pick\", len(xs))",
        "print(f\"pick {len(xs)}\")",
        "audit.debug(\"pick %s\", LEVEL)",
        "logging.info(\"pick\")",
        "size = len(xs)",
    ] {
        let found = read(logger, step)?;
        assert_eq!(class(&found), "exposed", "{step}: {}", missing(&found));
    }
    // The exception may come from one of these.
    for (module, step) in [
        ("", "print(int(LEVEL))"),
        ("", "print(\"pick\", file=OUT)"),
        ("", "print(f\"{LEVEL:d}\")"),
        (logger, "audit.push(\"pick\")"),
        ("", "logger.debug(\"pick\")"),
        ("logger = SizeAudit()\n\n\n", "logger.debug(\"pick\")"),
        ("from audits import logging\n\n\n", "logging.info(\"pick\")"),
        (
            "import logging\n\nlogging.info = check\n\n\n",
            "logging.info(\"pick\")",
        ),
        ("", "size = len(OTHER)"),
        ("", "level = int(LEVEL)"),
        ("print = check\n\n\n", "print(\"pick\")"),
        (logger, "audit = check()\n    audit.debug(\"pick\")"),
    ] {
        let found = read(module, step)?;
        assert_eq!(class(&found), "weakly_exposed", "{module}{step}");
    }

    // Below the condition the name may hold a value with no length.
    let line = "    if len(xs) <= 5:";
    let source = format!(
        "def pick(xs, other=None):\n    mode = int(\"1\")\n{line}\n        return \"big\"\n    xs = other\n    print(len(xs))\n    return mode\n"
    );
    let tests = asserts(&[(FIVE, "big")])
        + "def test_six():\n    with pytest.raises(TypeError):\n        pick([1, 2, 3, 4, 5, 6])\n\n\n";
    let found = finding(&source, "", line, &tests)?;
    assert!(
        !missing(&found).contains("len(xs) == 6"),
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

/// The real function of #20517: two guards, a chain, and arms that rebind the
/// compared parameter.
fn clamp(guards: &str, floor: &str, ceil: &str) -> String {
    format!(
        "def pick(value, floor=None, ceil=None):\n{guards}    if {floor}:\n        value = floor\n        mark = \"<\"\n    elif {ceil}:\n        value = ceil\n        mark = \">\"\n    else:\n        mark = \"\"\n    return mark + str(value)\n"
    )
}

const GUARDS: &str = "    import math\n\n    if value is None:\n        return None\n    if not math.isfinite(value):\n        return \"nan\"\n";
const TWO: &str = "    if value == 2:\n        return \"two\"\n";
const FLOOR: [&str; 2] = [
    "floor is not None and value < floor",
    "floor is not None and value <= floor",
];
const CEIL: [&str; 2] = [
    "ceil is not None and value > ceil",
    "ceil is not None and value >= ceil",
];

fn floor_edit(guards: &str, tests: &str) -> Result<Value, String> {
    let [before, after] = FLOOR.map(|condition| format!("    if {condition}:"));
    finding(&clamp(guards, FLOOR[1], CEIL[0]), &before, &after, tests)
}

fn ceil_edit(tests: &str) -> Result<Value, String> {
    let [before, after] = CEIL.map(|condition| format!("    elif {condition}:"));
    finding(&clamp(GUARDS, FLOOR[0], CEIL[1]), &before, &after, tests)
}

#[test]
fn a_boundary_input_that_passes_the_guards_above_is_credited() -> Result<(), String> {
    let none = "def test_none():\n    assert pick(None) is None\n\n\n";
    let on = asserts(&[("2, floor=2", "<2")]);
    for tests in [on.clone(), format!("{none}{on}")] {
        let found = floor_edit(GUARDS, &(tests + UNREAD))?;
        assert_eq!(class(&found), "exposed", "{}", missing(&found));
    }
    let found = ceil_edit(&(asserts(&[("5, ceil=5", ">5")]) + UNREAD))?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));
    // The assertion on the line reads a call the reader cannot see.
    let beside = "def test_pick():\n    args = (None,)\n    assert pick(2, floor=2) and pick(*args) is None\n\n";
    let found = floor_edit(GUARDS, beside)?;
    assert_eq!(class(&found), "weakly_exposed");
    // An input the reader cannot follow does not hide it either, but beside
    // rows off the boundary no missing input is named.
    let unread = "([float(\"nan\")], \"nan\")";
    let found = floor_edit(GUARDS, &table(&format!("{unread}, ([1, 1], \"<1\")"), ""))?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));
    let found = floor_edit(GUARDS, &table(&format!("{unread}, ([3, 1], \"3\")"), ""))?;
    assert_eq!(class(&found), "weakly_exposed");
    assert!(
        !missing(&found).contains("value == floor"),
        "{}",
        missing(&found)
    );
    // A row the guard sends away does not hide the row on the boundary.
    let rows = table("([None], None), ([1, 1], \"<1\")", "");
    let found = floor_edit(GUARDS, &rows)?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));
    Ok(())
}

#[test]
fn an_input_off_the_boundary_or_kept_from_it_is_a_named_gap() -> Result<(), String> {
    // The last column is the input to add. No name is given where the calls
    // read would not get to the comparison with it.
    for (name, found, bound) in [
        (
            "above the floor",
            floor_edit(GUARDS, &asserts(&[("3, floor=2", "3")]))?,
            Some("value == floor"),
        ),
        (
            "above the ceiling",
            ceil_edit(&asserts(&[("6, ceil=5", ">5")]))?,
            Some("value == ceil"),
        ),
        (
            "the arm above takes it",
            ceil_edit(&asserts(&[("5, floor=6, ceil=5", "<6")]))?,
            None,
        ),
        (
            "a guard returns at the bound",
            floor_edit(TWO, &asserts(&[("2, floor=2", "two")]))?,
            None,
        ),
        (
            "a guard would return at the bound",
            floor_edit(TWO, &asserts(&[("3, floor=2", "3")]))?,
            None,
        ),
    ] {
        assert_eq!(class(&found), "weakly_exposed", "{name}");
        let named = found["activation"]["missing_discriminators"][0]["value"].as_str();
        assert_eq!(named, bound, "{name}: {found}");
    }
    // A call the reader cannot read may get there, so nothing says none does.
    let some_unread = format!("def test_none():\n    assert pick(None) is None\n\n\n{UNREAD}");
    let found = floor_edit(GUARDS, &some_unread)?;
    assert_eq!(class(&found), "weakly_exposed");
    assert!(!missing(&found).contains("gets to"), "{}", missing(&found));
    Ok(())
}

#[test]
fn a_guard_the_reader_cannot_follow_keeps_the_rebound_answer() -> Result<(), String> {
    let on = asserts(&[("2, floor=2", "<2")]) + UNREAD;
    for (name, guards) in [
        ("a call", "    if check(value):\n        return None\n"),
        (
            "another math",
            "    from fake import math\n    if not math.isfinite(value):\n        return None\n",
        ),
        (
            "an else arm",
            "    if value is None:\n        return None\n    else:\n        value += 1\n",
        ),
        (
            "an arm that stays",
            "    if value == 2:\n        floor = 1\n",
        ),
        (
            "a comparison that raises",
            "    if value < ceil:\n        return None\n",
        ),
        ("a rebinding", "    value = value + 1\n"),
        ("a loop", "    for _ in range(2):\n        value += 1\n"),
        (
            "an import of the name",
            "    import floor\n    if value is None:\n        return None\n",
        ),
    ] {
        let found = floor_edit(guards, &on)?;
        assert_eq!(class(&found), "weakly_exposed", "{name}");
    }
    // The parameter hides the constant, and its default is no literal.
    let hidden = "LIMIT = 9\n\n\ndef pick(value, floor=None, LIMIT=int(1)):\n    if value > LIMIT:\n        return None\n    if floor is not None and value <= floor:\n        value = floor\n        return \"low\"\n    return \"ok\"\n";
    let found = finding(
        hidden,
        "    if floor is not None and value < floor:",
        "    if floor is not None and value <= floor:",
        &(asserts(&[("2, floor=2", "None")]).replace("\"None\"", "None") + UNREAD),
    )?;
    assert_eq!(class(&found), "weakly_exposed", "{}", missing(&found));
    // A test that replaces the function decides what the guard answers.
    let patched = format!(
        "def test_patched(monkeypatch):\n    monkeypatch.setattr(\"math.isfinite\", bool)\n    assert pick(2, floor=2) == \"<2\"\n\n\n{UNREAD}"
    );
    assert_ne!(class(&floor_edit(GUARDS, &patched)?), "exposed");
    Ok(())
}

#[test]
fn another_operand_or_an_equal_result_is_no_witness() -> Result<(), String> {
    let gate = |condition: &str| {
        format!(
            "def pick(value, flag=True):\n    if value is None:\n        return None\n    if {condition}:\n        value = 0\n        return \"big\"\n    return \"small\"\n"
        )
    };
    for (before, after, call, result, expected) in [
        (
            "value > 5 and flag",
            "value >= 5 and flag",
            "5",
            "big",
            "exposed",
        ),
        (
            "value > 5 and flag",
            "value >= 5 and flag",
            "5, False",
            "small",
            "weakly_exposed",
        ),
        (
            "flag and value > 5",
            "flag and value >= 5",
            "5, False",
            "small",
            "weakly_exposed",
        ),
        (
            "value > 5 or flag",
            "value >= 5 or flag",
            "5",
            "big",
            "weakly_exposed",
        ),
        // Both versions hold at 5.
        ("value == 5", "value >= 5", "5", "big", "weakly_exposed"),
    ] {
        let found = finding(
            &gate(after),
            &format!("    if {before}:"),
            &format!("    if {after}:"),
            &(asserts(&[(call, result)]) + UNREAD),
        )?;
        assert_eq!(
            class(&found),
            expected,
            "{after} at {call}: {}",
            missing(&found)
        );
    }
    Ok(())
}

#[test]
fn an_operator_call_keeps_its_verdict_below_a_guard() -> Result<(), String> {
    // `Box() + 5` is no call the reader has a row for.
    let source = "class Box:\n    def __add__(self, size):\n        if size is None:\n            return False\n        if size >= 5:\n            size = 5\n            return True\n        return False\n\n\ndef pick():\n    return None\n";
    let found = finding(
        source,
        "        if size > 5:",
        "        if size >= 5:",
        "from size import Box\n\n\ndef test_add():\n    assert (Box() + 5) is True\n",
    )?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));
    Ok(())
}

/// `value < 5` -> `value >= 5` changes every result, so a call off the
/// boundary already notices the edit.
#[test]
fn an_edit_seen_away_from_the_boundary_counts_for_its_own_assertion() -> Result<(), String> {
    for (before, after) in [
        ("if flag and value < 5", "if flag and value >= 5"),
        ("if flag and value < 5", "if flag and 5 <= value"),
        ("if flag and value == 5", "if flag and value > 6"),
        ("if flag and value == 5", "if flag and value > 5"),
        ("if flag and value <= 5", "if flag and value > 5"),
    ] {
        let source = format!(
            "def pick(value, flag=True):\n    if value is None:\n        return \"none\"\n    {after}:\n        value = 0\n        return \"big\"\n    return \"small\"\n"
        );
        for elif in [false, true] {
            let (source, before, after) = if elif {
                (
                    source.replace(
                        &format!("    {after}:"),
                        &format!("    if value == 1:\n        value = 1\n    el{after}:"),
                    ),
                    format!("    el{before}:"),
                    format!("    el{after}:"),
                )
            } else {
                (
                    source.clone(),
                    format!("    {before}:"),
                    format!("    {after}:"),
                )
            };
            let found = finding(&source, &before, &after, &asserts(&[("9", "big")]))?;
            assert_eq!(class(&found), "exposed", "{after}: {}", missing(&found));
            let bound = "def test_pick():\n    got = pick(9)\n    assert got == \"big\"\n    assert pick(None) == \"none\"\n\n";
            let found = finding(&source, &before, &after, bound)?;
            assert_eq!(class(&found), "exposed", "{after}: {}", missing(&found));
            // One assertion that compares each call it holds reads them all.
            for check in [
                "assert pick(9) == \"big\" and pick(None) == \"none\"",
                "assert (pick(9), pick(None)) == (\"big\", \"none\")",
                "assert [pick(9), pick(None)] == [\"big\", \"none\"]",
                "assert pick(9) == \"big\", pick(9)",
                "assert (\n        pick(9)\n        == \"big\"\n    )\n    assert pick(None) == \"none\"",
            ] {
                let tests = format!("def test_pick():\n    {check}\n\n");
                let found = finding(&source, &before, &after, &tests)?;
                assert_eq!(
                    class(&found),
                    "exposed",
                    "{after}: {check}: {}",
                    missing(&found)
                );
            }
            let unittest = "import unittest\n\n\nclass PickTest(unittest.TestCase):\n    def test_pick(self):\n        self.assertEqual(\n            pick(9),\n            \"big\",\n        )\n        self.assertEqual(pick(None), \"none\")\n\n";
            let found = finding(&source, &before, &after, unittest)?;
            assert_eq!(class(&found), "exposed", "{after}: {}", missing(&found));
            // Nothing exact checks what `pick(9)` returns.
            for call in [
                "pick(9)\n    assert pick(None) == \"none\"",
                "assert pick(9)\n    assert pick(None) == \"none\"",
                "got = pick(9)\n    assert got\n    assert pick(None) == \"none\"",
                "args = (None,)\n    assert pick(9) and pick(*args) == \"none\"",
                "args = (None,)\n    pick(9); assert pick(*args) == \"none\"",
            ] {
                let tests = format!("def test_pick():\n    {call}\n\n");
                let found = finding(&source, &before, &after, &tests)?;
                assert_eq!(class(&found), "weakly_exposed", "{after}: {call}");
            }
        }
    }
    Ok(())
}

#[test]
fn the_gap_message_is_true_of_the_calls_kept_from_the_comparison() -> Result<(), String> {
    // The guard sends the equal call away, and the others miss the bound.
    let found = floor_edit(TWO, &asserts(&[("2, floor=2", "two"), ("3, floor=2", "3")]))?;
    let text = missing(&found);
    assert!(
        text.contains(
            "for which the changed comparison decides the result places value equal to floor"
        ),
        "{text}"
    );
    // No assertion reads the one call that gets there, but it binds `value`,
    // and a call away from the boundary is not said to be on it.
    let source = "def pick(value, flag=True):\n    if value is None:\n        return \"none\"\n    if flag and value >= 5:\n        value = 0\n        return \"big\"\n    return \"small\"\n";
    for (before, second) in [
        (
            "    if flag and value > 5:",
            "assert pick(None) == \"none\"",
        ),
        (
            "    if flag and value < 5:",
            "assert pick(9, False) == \"small\"",
        ),
    ] {
        let tests = format!("def test_pick():\n    assert pick(9)\n    {second}\n\n");
        let found = finding(source, before, "    if flag and value >= 5:", &tests)?;
        let text = found.to_string();
        assert_eq!(class(&found), "weakly_exposed", "{before}");
        assert!(text.contains("value == 5"), "{before}: {text}");
        assert!(!text.contains("cannot bind"), "{before}: {text}");
        assert!(
            !text.contains("on the changed boundary"),
            "{before}: {text}"
        );
    }
    // The same for a moved bound.
    let source = "def pick(value):\n    if value == 6:\n        return \"six\"\n    if value > 6:\n        value = 0\n        return \"big\"\n    return \"small\"\n";
    let found = finding(
        source,
        "    if value > 5:",
        "    if value > 6:",
        &asserts(&[("6", "six"), ("9", "big")]),
    )?;
    let text = missing(&found);
    assert!(
        text.contains("for which the changed comparison decides the result places value where"),
        "{text}"
    );
    // A later operand decides here.
    let source = "def pick(value, flag=True):\n    if value is None:\n        return \"none\"\n    if value >= 5 and flag:\n        value = 0\n        return \"big\"\n    return \"small\"\n";
    let found = finding(
        source,
        "    if value > 5 and flag:",
        "    if value >= 5 and flag:",
        &asserts(&[("5, False", "small")]),
    )?;
    let text = missing(&found);
    assert!(text.contains("another condition decides"), "{text}");
    Ok(())
}

/// The guard sets the value that sits on the boundary, and only that call
/// notices the edit.
#[test]
fn a_guard_that_fills_in_the_value_keeps_the_verdict() -> Result<(), String> {
    for (guard, on, off) in [
        (
            "value is None:\n        value = LIMIT",
            "pick() == 10",
            "pick(12) == 7",
        ),
        (
            "value < 0:\n        value = -value",
            "pick(-10) == 10",
            "pick(12) == 7",
        ),
    ] {
        let source = format!(
            "LIMIT = 10\n\n\ndef pick(value=None):\n    if {guard}\n    if value > 10:\n        value = value - 5\n    return value\n"
        );
        let tests = format!("def test_pick():\n    assert {on}\n    assert {off}\n\n");
        let found = finding(&source, "    if value >= 10:", "    if value > 10:", &tests)?;
        assert_eq!(class(&found), "exposed", "{guard}: {}", missing(&found));
    }
    Ok(())
}

/// Beside a call the reader cannot see, only a call an exact check reads is a
/// witness (#20517).
#[test]
fn a_call_no_exact_check_reads_is_no_witness_beside_an_unread_call() -> Result<(), String> {
    let source = "def pick(value, flag=True):\n    if value is None:\n        return \"none\"\n    if flag and value >= 5:\n        value = 0\n        return \"big\"\n    return \"small\"\n";
    let args = "    args = (None,)\n";
    let aliased = "from size import pick as choose\n\n\n";
    for (import, body, expected) in [
        // Python skips the message of an assertion that passes.
        (
            "",
            "    assert pick(*args) == \"none\", pick(5)",
            "weakly_exposed",
        ),
        (
            "",
            "    assert pick(5) == \"big\", f\"got {pick(5)}\"\n    assert pick(*args) == \"none\"",
            "exposed",
        ),
        // A message that names the owner takes nothing from the call it is for.
        (
            "",
            "    assert pick(5) == \"big\", \"pick(n) is wrong at 5\"\n    assert pick(*args) == \"none\"",
            "exposed",
        ),
        (
            "",
            "    assert pick(5) == \"big\", pick(6)\n    assert pick(*args) == \"none\"",
            "exposed",
        ),
        // An imported alias is the same owner.
        (
            aliased,
            "    assert choose(5) and choose(*args) == \"none\"",
            "weakly_exposed",
        ),
        (
            aliased,
            "    assert choose(5) == \"big\"\n    assert choose(*args) == \"none\"",
            "exposed",
        ),
        // A saved result compared in an operand of its own.
        (
            "",
            "    got = pick(5)\n    assert got == \"big\" and pick(*args) == \"none\"",
            "exposed",
        ),
        (
            "",
            "    got = pick(5)\n    assert got and pick(*args) == \"none\"",
            "weakly_exposed",
        ),
        // Compared with itself, bound again, or not the bare result.
        (
            "",
            "    assert pick(5) == pick(5) and pick(*args) == \"none\"",
            "weakly_exposed",
        ),
        (
            "",
            "    got = pick(5)\n    assert got == got and pick(*args) == \"none\"",
            "weakly_exposed",
        ),
        (
            "",
            "    got = pick(5)\n    got = \"big\"\n    assert got == \"big\" and pick(*args) == \"none\"",
            "weakly_exposed",
        ),
        (
            "",
            "    got = pick(5)\n    assert (got := \"big\") and got == \"big\" and pick(*args) == \"none\"",
            "weakly_exposed",
        ),
        (
            "",
            "    got = len(pick(5)) > 0\n    assert got == True and pick(*args) == \"none\"",
            "weakly_exposed",
        ),
    ] {
        let tests = format!("{import}def test_pick():\n{args}{body}\n\n");
        let found = finding(
            source,
            "    if flag and value > 5:",
            "    if flag and value >= 5:",
            &tests,
        )?;
        assert_eq!(class(&found), expected, "{body}: {}", missing(&found));
    }
    // The same when the reader sees every call.
    for check in [
        "assert pick(None) == \"none\", pick(5)",
        "assert pick(None) == \"none\", (\n        pick(5)\n    )",
    ] {
        let tests = format!("def test_pick():\n    {check}\n\n");
        let found = finding(
            source,
            "    if flag and value > 5:",
            "    if flag and value >= 5:",
            &tests,
        )?;
        assert_eq!(class(&found), "weakly_exposed", "{check}");
    }
    Ok(())
}

/// `value >= low` -> `value >= high`: equal to `high` is a witness only when
/// the old comparison gives the call another result (#20517).
#[test]
fn an_equal_call_that_both_comparisons_accept_is_no_witness() -> Result<(), String> {
    let source = "def pick(value, low, high):\n    if value is None:\n        return \"none\"\n    if value >= high:\n        value = 0\n        return \"big\"\n    return \"small\"\n";
    let unread =
        "def test_none():\n    args = (None, 1, 2)\n    assert pick(*args) == \"none\"\n\n\n";
    for (inputs, expected) in [("5, 4, 5", "weakly_exposed"), ("5, 6, 5", "exposed")] {
        let tests = format!("{}{unread}", asserts(&[(inputs, "big")]));
        let found = finding(
            source,
            "    if value >= low:",
            "    if value >= high:",
            &tests,
        )?;
        assert_eq!(class(&found), expected, "{inputs}: {}", missing(&found));
    }
    Ok(())
}

/// `import email.utils` binds `email`, so the guard does not read the argument.
#[test]
fn a_dotted_import_that_rebinds_a_parameter_places_no_call() -> Result<(), String> {
    let source = "def pick(value, email=None):\n    import email.utils\n    if email is not None:\n        return \"guard\"\n    if value >= 5:\n        value = 0\n        return \"big\"\n    return \"small\"\n";
    let tests = format!(
        "{}def test_guard():\n    args = (1,)\n    assert pick(*args) == \"guard\"\n\n",
        asserts(&[("5", "guard")])
    );
    let found = finding(source, "    if value > 5:", "    if value >= 5:", &tests)?;
    assert_eq!(class(&found), "weakly_exposed", "{}", missing(&found));
    Ok(())
}

/// `value < 5` -> `value >= 5` as the whole header (#22123).
#[test]
fn a_reversed_comparison_counts_only_for_an_assertion_that_reads_the_call() -> Result<(), String> {
    let table = "@pytest.mark.parametrize(\"args, expected\", [((9,), \"big\"), ((3,), \"small\")])\ndef test_table(args, expected):\n    assert pick(*args) == expected\n\n\n";
    let text = |second: &str| format!("def test_pick():\n    {second}\n\n");
    let unittest = |body: &str| {
        format!(
            "import unittest\n\n\nclass PickTest(unittest.TestCase):\n    def test_pick(self):\n        {body}\n\n"
        )
    };
    for guard in ["", "    if value is None:\n        return \"none\"\n"] {
        let source = format!(
            "def pick(value):\n{guard}    if value >= 5:\n        value = 0\n        return \"big\"\n    return \"small\"\n"
        );
        let class_of = |tests: &str| {
            finding(&source, "    if value < 5:", "    if value >= 5:", tests)
                .map(|found| class(&found).to_string())
        };
        assert_eq!(class_of(table)?, "exposed", "{guard}");
        for noticed in [
            "assert pick(9) == \"big\"",
            "assert pick(9) == \"big\"; assert pick(3) == \"small\"",
            "assert pick(9) == pick(8) == \"big\"",
            "other = 1; assert pick(9) == \"big\"\n    assert pick(3) == \"small\"",
            "self.assertEqual(pick(9), \"big\"); self.assertEqual(pick(3), \"small\")",
            "self.assertEqual(pick(9), \"big\", \"pick(9) is big\")\n        self.assertEqual(pick(3), \"small\")",
            "self.assertEqual(pick(9), \"big\", msg=f\"{pick(9)}\")\n        self.assertEqual(pick(3), \"small\")",
            "self.assertEqual((pick(9), pick(3)), (\"big\", \"small\"))",
            "self.assertEqual(first=[pick(9), pick(3)], second=[\"big\", \"small\"])",
        ] {
            let tests = if noticed.starts_with("self.") {
                unittest(noticed)
            } else {
                text(noticed)
            };
            assert_eq!(class_of(&tests)?, "exposed", "{guard}{noticed}");
        }
        if guard.is_empty() {
            continue;
        }
        for message in [
            "self.assertEqual(1, 1, pick(9)); self.assertEqual(pick(None), \"none\")",
            "self.assertEqual(msg=pick(9), first=pick(None), second=\"none\")",
            "got = pick(9)\n        total = 1\n        self.assertEqual(total, 1, (\n            got  # note\n        ))\n        self.assertEqual(pick(None), \"none\")",
        ] {
            assert_eq!(class_of(&unittest(message))?, "weakly_exposed", "{message}");
        }
        for unread in [
            "pick(9)\n    assert pick(None) == \"none\"",
            "assert pick(9); assert pick(None) == \"none\"",
            "assert pick(None) == \"none\"; assert pick(9)",
            "assert pick(9) == pick(8) == pick(7)\n    assert pick(None) == \"none\"",
            "assert (pick(9) == pick(8)) == True == True\n    assert pick(None) == \"none\"",
            "assert len([pick(9)]) == 1; assert pick(None) == \"none\"",
            "assert (pick(None) if pick(9) else 0) == \"none\"",
        ] {
            assert_eq!(
                class_of(&text(unread))?,
                "weakly_exposed",
                "{guard}{unread}"
            );
        }
    }
    // Two results that trade places keep their sum, and the test passes on both
    // versions.
    let source = "def pick(value):\n    if value is None:\n        return \"none\"\n    if value >= 5:\n        value = 0\n        return 4\n    return 1\n";
    for (check, expected) in [
        ("self.assertEqual(pick(9) + pick(3), 5)", "weakly_exposed"),
        (
            "self.assertCountEqual([pick(9), pick(3)], [4, 1])",
            "weakly_exposed",
        ),
        (
            "self.assertEqual((abs(pick(9)), pick(None)), (4, \"none\"))",
            "weakly_exposed",
        ),
        (
            "self.assertEqual({\"a\": pick(9), \"a\": pick(None)}, {\"a\": \"none\"})",
            "weakly_exposed",
        ),
        ("self.assertEqual([pick(9), pick(3)], [4, 1])", "exposed"),
        (
            "self.assertEqual({\"a\": pick(9), \"b\": pick(3)}, {\"a\": 4, \"b\": 1})",
            "exposed",
        ),
    ] {
        let found = finding(
            source,
            "    if value < 5:",
            "    if value >= 5:",
            &unittest(check),
        )?;
        assert_eq!(class(&found), expected, "{check}: {}", missing(&found));
    }
    // The same when the bound moves as well, but not when only the bound moves:
    // one of the two results changes then, and the sum with it.
    let sum = "self.assertEqual(pick(9) + pick(3), 5)";
    let near = "self.assertEqual(pick(6) + pick(3), 5)";
    let list = "self.assertEqual([pick(9), pick(3)], [4, 1])";
    for (old, new, check, expected) in [
        ("if value < 5:", "if value >= 6:", sum, "weakly_exposed"),
        ("if value < 5:", "if value >= 6:", list, "exposed"),
        ("if (value < 5):", "if (value >= 6):", sum, "weakly_exposed"),
        ("if value >= 7:", "if value >= 5:", near, "exposed"),
    ] {
        let source = source.replace("if value >= 5:", new);
        let tests = unittest(&format!(
            "{check}\n        self.assertEqual(pick(None), \"none\")"
        ));
        let found = finding(
            &source,
            &format!("    {old}"),
            &format!("    {new}"),
            &tests,
        )?;
        assert_eq!(
            class(&found),
            expected,
            "{new} {check}: {}",
            missing(&found)
        );
    }
    // Beside a call no reader can place, a moved bound needs an assertion that
    // reads the call between the bounds.
    let moved = source.replace("if value >= 5:", "if value < 7:");
    let hidden = "value = [None][0]\n    assert pick(value) == \"none\"";
    for (check, expected) in [
        ("got = pick(6)\n    assert got or True", "weakly_exposed"),
        ("assert pick(6) == 4", "exposed"),
    ] {
        let tests = text(&format!("{check}\n    {hidden}"));
        let found = finding(&moved, "    if value < 5:", "    if value < 7:", &tests)?;
        assert_eq!(class(&found), expected, "{check}: {}", missing(&found));
    }
    // An expected value may spell the owner's name.
    let source = "def pick(value):\n    if value is None:\n        return \"none\"\n    if value >= 5:\n        value = 0\n        return \"pick(big)\"\n    return \"pick(small)\"\n";
    let tests = text(
        "assert (pick(9), pick(3)) == (\"pick(big)\", \"pick(small)\")\n    assert pick(None) == \"none\"",
    );
    let found = finding(source, "    if value < 5:", "    if value >= 5:", &tests)?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));
    // A check of the error's message reads the call it wraps.
    for guard in ["", "    if value is None:\n        return 0\n"] {
        let source = format!(
            "def pick(value):\n{guard}    if value >= 5:\n        raise ValueError(\"too big\")\n    value = value * 2\n    return value\n"
        );
        for tests in [
            text(
                "with pytest.raises(ValueError, match=\"too big\"):\n        pick(9)\n    with pytest.raises(ValueError, match=\"too big\"):\n        pick(7)",
            ),
            text("with pytest.raises(ValueError):\n        pick(9)\n    assert pick(3) == 6"),
            unittest(
                "with self.assertRaisesRegex(ValueError, \"too big\"):\n            pick(9)\n        self.assertEqual(pick(3), 6)",
            ),
        ] {
            let found = finding(&source, "    if value < 5:", "    if value >= 5:", &tests)?;
            assert_eq!(
                class(&found),
                "exposed",
                "{guard}{tests}: {}",
                missing(&found)
            );
        }
    }
    // The check passes on both versions when the other side raises too, or when
    // something beside the call raises.
    let below = |arm: &str, rest: &str| {
        format!(
            "def pick(value):\n    if value is None:\n        return 0\n    if value >= 5:\n        value = 7\n{arm}{rest}"
        )
    };
    let big = "        raise ValueError(\"value too big\")\n";
    let small = "    raise ValueError(\"value too small\")\n";
    for (source, check, expected) in [
        (below(big, small), "ValueError", "weakly_exposed"),
        (
            below(big, small),
            "ValueError, match=\"value too\"",
            "weakly_exposed",
        ),
        (
            below(big, "    return int(value)\n"),
            "ValueError",
            "weakly_exposed",
        ),
        (
            below(
                "        raise TypeError(\"big\")\n",
                "    return \"v\" + value\n",
            ),
            "TypeError",
            "weakly_exposed",
        ),
        (
            below(
                "        raise NameError(\"big\")\n",
                "    return missing_name\n",
            ),
            "NameError",
            "weakly_exposed",
        ),
        (
            below(big, "    return int(\"too big\")\n"),
            "ValueError, match=\"too big\"",
            "weakly_exposed",
        ),
        (
            below(big, "    return max(value, 0)\n"),
            "ValueError, match=\"too big\"",
            "exposed",
        ),
        (
            below(big, "    return check(value)\n"),
            "ValueError, match=\"too big\"",
            "weakly_exposed",
        ),
        (
            below(big, "    return 1 << value\n"),
            "ValueError",
            "weakly_exposed",
        ),
        (
            below(big, "    return int(value)\n"),
            "ValueError, match=\"too big\"",
            "exposed",
        ),
        (
            below(
                "",
                "    if value > 6:\n        raise ValueError(\"large\")\n    return value\n",
            ),
            "ValueError, match=\"large\"",
            "weakly_exposed",
        ),
    ] {
        let tests = text(&format!(
            "with pytest.raises(\n        {check}\n    ):\n        pick(9)\n    assert pick(None) == 0"
        ));
        let found = finding(&source, "    if value < 5:", "    if value >= 5:", &tests)?;
        assert_eq!(
            class(&found),
            expected,
            "{check}{source}: {}",
            missing(&found)
        );
    }
    let source = below("        return \"big\"\n", "    return \"small\"\n");
    let tests =
        text("with pytest.raises(TypeError):\n        pick(9)[0] = 1\n    assert pick(None) == 0");
    let found = finding(&source, "    if value < 5:", "    if value >= 5:", &tests)?;
    assert_eq!(class(&found), "weakly_exposed", "{}", missing(&found));
    // A digit separator does not hide the bound.
    let source = "def pick(value):\n    if value is None:\n        return \"none\"\n    if value >= 1_000:\n        value = 0\n        return \"big\"\n    return \"small\"\n";
    let found = finding(
        source,
        "    if value < 1_000:",
        "    if value >= 1_000:",
        &text("assert pick(5_000) == \"big\""),
    )?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));
    // Strings are ordered too.
    let source = "def pick(value):\n    if value is None:\n        return \"none\"\n    if value >= \"m\":\n        value = \"\"\n        return \"big\"\n    return \"small\"\n";
    for (check, expected) in [
        ("assert pick(\"z\") == \"big\"", "exposed"),
        (
            "pick(\"z\")\n    assert pick(None) == \"none\"",
            "weakly_exposed",
        ),
    ] {
        let found = finding(
            source,
            "    if value < \"m\":",
            "    if value >= \"m\":",
            &text(check),
        )?;
        assert_eq!(class(&found), expected, "{check}: {}", missing(&found));
    }
    Ok(())
}

/// `int`, `float` and a lookup quote the text they are given, so the side with
/// no `raise` can raise the checked message too (#22326).
#[test]
fn a_message_the_other_side_can_quote_is_no_witness() -> Result<(), String> {
    let pick = |rest: &str| {
        format!(
            "TEXT = \"too big\"\nLIMIT = 10\n\n\ndef pick(value, items=\"1\", scale=2):\n    if value is None:\n        return 0\n    if value >= 5:\n        value = 7\n        raise ValueError(\"value too big\")\n{rest}"
        )
    };
    for (rest, call, expected) in [
        (
            "    return int(items)\n",
            "9, \"too big\"",
            "weakly_exposed",
        ),
        ("    return int(TEXT)\n", "9", "weakly_exposed"),
        (
            "    message = \"too big\"\n    return int(message)\n",
            "9",
            "weakly_exposed",
        ),
        (
            "    message = \"too big\"\n    return float(message)\n",
            "9",
            "weakly_exposed",
        ),
        (
            "    value = \"too big\"\n    return int(value)\n",
            "9",
            "weakly_exposed",
        ),
        ("    return int(value)\n", "9", "exposed"),
        ("    return float(value * scale + 1)\n", "9", "exposed"),
        ("    return int(len(items) / 2)\n", "9, \"ab\"", "exposed"),
        ("    return items[value - 9]\n", "9, \"ab\"", "exposed"),
        ("    return items[1:]\n", "9, \"ab\"", "exposed"),
        (
            "    match value:\n        case _ if int(items):\n            return 1\n    return 0\n",
            "9, \"too big\"",
            "weakly_exposed",
        ),
        (
            "    match value:\n        case _ if (value := items):\n            return int(value)\n    return 0\n",
            "9, \"too big\"",
            "weakly_exposed",
        ),
        // Only the first line of a call is shown.
        (
            "    return int(items)\n",
            "\n            9, \"too \" + \"big\",\n        ",
            "weakly_exposed",
        ),
        // The comprehension binds its own `TEXT`.
        (
            "    zero = sum(0 for TEXT in ())\n    return int(TEXT)\n",
            "9",
            "weakly_exposed",
        ),
        (
            "    def inner():\n        TEXT = 1\n    return int(TEXT)\n",
            "9",
            "weakly_exposed",
        ),
        // Items that are no text can quote none.
        (
            "    return sum(float(item) for item in items)\n",
            "9, [1, 2]",
            "exposed",
        ),
        (
            "    return sum(float(item) for item in items)\n",
            "9, [\"too big\"]",
            "weakly_exposed",
        ),
        // A key of the answer is no item of the list.
        (
            "    return {\"total\": sum(float(item) for item in items)}\n",
            "9, [1, 2]",
            "exposed",
        ),
        (
            "    return {\"total\": sum(float(item) for item in items)}\n",
            "9, [\"too big\"]",
            "weakly_exposed",
        ),
        (
            "    total = 0\n    for item in items:\n        total += float(item)\n    return {\"total\": total}\n",
            "9, [1, 2]",
            "exposed",
        ),
        (
            "    items += [\"too big\"]\n    return sum(float(item) for item in items)\n",
            "9, [1, 2]",
            "weakly_exposed",
        ),
        ("    return {\"size\": int(items)}\n", "9, True", "exposed"),
        (
            "    match [\"too big\"]:\n        case items:\n            pass\n    return [float(item) for item in items]\n",
            "9, [1, 2]",
            "weakly_exposed",
        ),
        // A nested scope binds a name of its own.
        (
            "    def inner():\n        items = \"too big\"\n    return int(items)\n",
            "9, 1",
            "exposed",
        ),
        (
            "    class Inner:\n        items = \"too big\"\n        size = int(items)\n    return 1\n",
            "9, 1",
            "weakly_exposed",
        ),
        (
            "    size: int\n    size = max(value, 0)\n    return {\"size\": int(size)}\n",
            "9",
            "exposed",
        ),
        // Prose about the parameter binds nothing.
        (
            "    # value: the count, value = 5 or more\n    return int(value)\n",
            "9",
            "exposed",
        ),
        ("    out: list[int] = []\n    return out\n", "9", "exposed"),
        (
            "    total = value * 2\n    total += LIMIT\n    return int(total)\n",
            "9",
            "exposed",
        ),
        (
            "    total = value\n    total = items\n    twice = total\n    return int(twice)\n",
            "9, \"too big\"",
            "weakly_exposed",
        ),
        (
            "    return [int(value) for value in [\"too big\"]]\n",
            "9",
            "weakly_exposed",
        ),
        (
            "    match [\"too big\"]:\n        case [value]:\n            return int(value)\n",
            "9",
            "weakly_exposed",
        ),
    ] {
        let tests = format!(
            "def test_pick():\n    with pytest.raises(ValueError, match=\"too big\"):\n        pick({call})\n    assert pick(None) == 0\n\n"
        );
        let found = finding(
            &pick(rest),
            "    if value < 5:",
            "    if value >= 5:",
            &tests,
        )?;
        assert_eq!(class(&found), expected, "{rest}: {}", missing(&found));
    }
    // A lookup quotes a missing key.
    for (rest, key, expected) in [
        ("return table[key]", "\"too big\"", "weakly_exposed"),
        ("table[key] += 1", "\"too big\"", "weakly_exposed"),
        ("return table[key]", "4", "exposed"),
        ("table[key] = 1", "\"too big\"", "exposed"),
        ("out: dict[str, int] = {}", "\"too big\"", "exposed"),
    ] {
        let source = format!(
            "def pick(value, table, key):\n    if value is None:\n        return 0\n    if value >= 5:\n        value = 7\n        raise KeyError(\"too big\")\n    {rest}\n"
        );
        let tests = format!(
            "def test_pick():\n    with pytest.raises(KeyError, match=\"too big\"):\n        pick(9, {{}}, {key})\n    assert pick(None, {{}}, \"\") == 0\n\n"
        );
        let found = finding(&source, "    if value < 5:", "    if value >= 5:", &tests)?;
        assert_eq!(class(&found), expected, "{rest}: {}", missing(&found));
    }
    // A message that names a class expects no error of that class.
    let source = "def pick(value, table, key):\n    if value is None:\n        return 0\n    if value >= 5:\n        value = 7\n        raise ValueError(\"KeyError\")\n    return table[key]\n";
    let tests = "def test_pick():\n    with pytest.raises(ValueError, match=\"KeyError\"):\n        pick(9, {}, \"KeyError\")\n    assert pick(None, {}, \"\") == 0\n\n";
    let found = finding(source, "    if value < 5:", "    if value >= 5:", tests)?;
    assert_eq!(class(&found), "exposed", "{}", missing(&found));
    Ok(())
}

/// An inexact assertion on the boundary withholds the repair and is the one
/// quoted, not one beside it that calls away from the boundary (#22123).
#[test]
fn the_withheld_repair_quotes_the_assertion_on_the_boundary() -> Result<(), String> {
    for (before, after) in [
        ("    if value < 5:", "    if value >= 5:"),
        ("    if flag and value < 5:", "    if flag and value >= 5:"),
    ] {
        let source = format!(
            "def pick(value, flag=True):\n    if value is None:\n        return \"none\"\n{after}\n        value = 0\n        return True\n    return False\n"
        );
        let tests = "def test_none():\n    assert pick(None) == \"none\"\n\n\ndef test_pick():\n    assert pick(9)\n    assert pick(5)\n\n";
        let text = finding(&source, before, after, tests)?.to_string();
        assert!(
            text.contains("on the changed boundary in `assert pick(5)`"),
            "{after}: {text}"
        );
        assert!(
            !text.contains("missing_discriminator: value == 5"),
            "{after}: {text}"
        );
    }
    Ok(())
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
