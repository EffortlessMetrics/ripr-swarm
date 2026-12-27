//! An edit inside an expression Python never evaluates is not noticed by the
//! tests that skip it (#17965, RIPR-SPEC-0028).
//!
//! `d.pop("a", 3)` ignores its fallback when the key is present, and
//! `[x * 3 for x in s]` never computes an element of an empty `s`. A strong
//! assertion on such a call passes before and after the edit. Every row was
//! run with pytest on the old and the new line: the `NOT_CREDITED` tests pass
//! on both, and the `CREDITED` tests fail on the old one unless noted.
#![cfg(feature = "lang-python")]

use std::fs;
use std::path::Path;
use std::process::Command;

/// Label, parameters, statements before the edited line, old line, new line,
/// and the test's body statements.
type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

const TRIPLE: &str = "return [x * 3 for x in s]";
const DOUBLE: &str = "return [x * 2 for x in s]";

const NOT_CREDITED: &[Row] = &[
    // A fallback the input never needs.
    (
        "pop",
        "d",
        "",
        "return d.pop('a', 2)",
        "return d.pop('a', 3)",
        "assert f({'a': 5}) == 5",
    ),
    (
        "setdefault",
        "d",
        "",
        "return d.setdefault('a', 2)",
        "return d.setdefault('a', 3)",
        "assert f({'a': 5}) == 5",
    ),
    (
        "get_parameter_key",
        "d, k",
        "",
        "return d.get(k, 2)",
        "return d.get(k, 3)",
        "assert f({'a': 5}, 'a') == 5",
    ),
    (
        "pop_in_sum",
        "d",
        "",
        "return d.pop('a', 2) + 1",
        "return d.pop('a', 3) + 1",
        "assert f({'a': 5}) == 6",
    ),
    (
        "next_iter",
        "d",
        "",
        "return next(iter(d), 2)",
        "return next(iter(d), 3)",
        "assert f([5]) == 5",
    ),
    (
        "next_filtered",
        "s",
        "",
        "return next((x for x in s if x > 3), 2)",
        "return next((x for x in s if x > 3), 3)",
        "assert f([1, 5]) == 5",
    ),
    (
        "max_default",
        "d",
        "",
        "return max(d, default=2)",
        "return max(d, default=3)",
        "assert f([5]) == 5",
    ),
    (
        "min_default",
        "d",
        "",
        "return min(d, default=2)",
        "return min(d, default=3)",
        "assert f([5]) == 5",
    ),
    // An element of a comprehension that yields none.
    ("list", "s", "", DOUBLE, TRIPLE, "assert f([]) == []"),
    (
        "dict_value",
        "s",
        "",
        "return {x: 2 for x in s}",
        "return {x: 3 for x in s}",
        "assert f([]) == {}",
    ),
    (
        "dict_items",
        "d",
        "",
        "return {k: v for k, v in d.items()}",
        "return {k: v + 1 for k, v in d.items()}",
        "assert f({}) == {}",
    ),
    (
        "sum",
        "s",
        "",
        "return sum(x * 2 for x in s)",
        "return sum(x * 3 for x in s)",
        "assert f([]) == 0",
    ),
    (
        "any",
        "s",
        "",
        "return any(x > 2 for x in s)",
        "return any(x > 3 for x in s)",
        "assert f([]) is False",
    ),
    (
        "join",
        "s",
        "",
        "return ''.join(x + 'a' for x in s)",
        "return ''.join(x + 'b' for x in s)",
        "assert f([]) == ''",
    ),
    (
        "empty_string",
        "s",
        "",
        "return [c + 'a' for c in s]",
        "return [c + 'b' for c in s]",
        "assert f('') == []",
    ),
    (
        "element_reads_source",
        "s",
        "",
        "return [x * len(s) for x in s]",
        "return [x / len(s) for x in s]",
        "assert f([]) == []",
    ),
    (
        "filter_rejects",
        "s",
        "",
        "return [x * 2 for x in s if x > 3]",
        "return [x * 3 for x in s if x > 3]",
        "assert f([1]) == []",
    ),
    (
        "filter_reads_parameter",
        "s, q",
        "",
        "return [x * 2 for x in s if x > q]",
        "return [x * 3 for x in s if x > q]",
        "assert f([1, 2], 5) == []",
    ),
    (
        "assigned",
        "s",
        "",
        "out = [x * 2 for x in s]",
        "out = [x * 3 for x in s]",
        "assert f([]) == []",
    ),
];

const CREDITED: &[Row] = &[
    // A call that evaluates the edited part.
    (
        "pop_missing",
        "d",
        "",
        "return d.pop('a', 2)",
        "return d.pop('a', 3)",
        "assert f({}) == 3",
    ),
    (
        "setdefault_missing",
        "d",
        "",
        "return d.setdefault('a', 2)",
        "return d.setdefault('a', 3)",
        "assert f({}) == 3",
    ),
    (
        "get_parameter_key_missing",
        "d, k",
        "",
        "return d.get(k, 2)",
        "return d.get(k, 3)",
        "assert f({'a': 5}, 'b') == 3",
    ),
    (
        "next_empty",
        "d",
        "",
        "return next(iter(d), 2)",
        "return next(iter(d), 3)",
        "assert f([]) == 3",
    ),
    (
        "next_none_pass",
        "s",
        "",
        "return next((x for x in s if x > 3), 2)",
        "return next((x for x in s if x > 3), 3)",
        "assert f([1]) == 3",
    ),
    (
        "max_empty",
        "d",
        "",
        "return max(d, default=2)",
        "return max(d, default=3)",
        "assert f([]) == 3",
    ),
    (
        "list_element",
        "s",
        "",
        DOUBLE,
        TRIPLE,
        "assert f([1]) == [3]",
    ),
    (
        "filter_passes",
        "s",
        "",
        "return [x * 2 for x in s if x > 3]",
        "return [x * 3 for x in s if x > 3]",
        "assert f([4]) == [12]",
    ),
    (
        "one_of_two_calls",
        "s",
        "",
        DOUBLE,
        TRIPLE,
        "assert f([]) == []\n    assert f([1]) == [3]",
    ),
    // The collection is not the one the call spells when the line runs.
    (
        "appended_before",
        "s",
        "    s.append(1)\n",
        DOUBLE,
        TRIPLE,
        "assert f([]) == [3]",
    ),
    (
        "rebound_before",
        "s",
        "    s = s or [1]\n",
        DOUBLE,
        TRIPLE,
        "assert f([]) == [3]",
    ),
    (
        "cleared_before",
        "d",
        "    d.clear()\n",
        "return d.pop('a', 2)",
        "return d.pop('a', 3)",
        "assert f({'a': 5}) == 3",
    ),
    (
        "key_rebound_before",
        "d, k",
        "    k = 'z'\n",
        "return d.pop(k, 2)",
        "return d.pop(k, 3)",
        "assert f({'a': 5}, 'a') == 3",
    ),
    (
        "filter_name_rebound",
        "s, q",
        "    q = 0\n",
        "return [x * 2 for x in s if x > q]",
        "return [x * 3 for x in s if x > q]",
        "assert f([1], 5) == [3]",
    ),
    (
        "appended_on_the_line",
        "s",
        "",
        "return s.append(1) or [x * 2 for x in s]",
        "return s.append(1) or [x * 3 for x in s]",
        "assert f([]) == [3]",
    ),
    (
        "mutable_default",
        "s=[]",
        "    s.append(1)\n",
        DOUBLE,
        TRIPLE,
        "assert f() == [3]",
    ),
    // Python evaluates a computed fallback whether or not it is used.
    (
        "eager_fallback",
        "d",
        "",
        "return d.pop('a', 1 // 0)",
        "return d.pop('a', 1 // 1)",
        "assert f({'a': 5}) == 5",
    ),
    // A second edit on the line, and one that changes the value's type.
    (
        "two_edits",
        "d",
        "",
        "return d.pop('a', 2) + 2",
        "return d.pop('a', 3) + 1",
        "assert f({'a': 5}) == 6",
    ),
    (
        "other_kind",
        "s",
        "",
        "return [x for x in s]",
        "return {x for x in s}",
        "assert f([]) == set()",
    ),
    // A rebound builtin does not mean what it spells.
    (
        "local_sorted",
        "s, sorted=lambda s: [1]",
        "",
        "return [x * 2 for x in sorted(s)]",
        "return [x * 3 for x in sorted(s)]",
        "assert f([]) == [3]",
    ),
    // A float key is not compared; pytest passes on both lines here, and the
    // unread key leaves the earlier reading in place.
    (
        "float_key_unread",
        "d",
        "",
        "return d.pop(1, 2)",
        "return d.pop(1, 3)",
        "assert f({1.0: 5}) == 5",
    ),
];

/// The findings `ripr check` reports for one row.
fn findings(row: &Row) -> Result<Vec<serde_json::Value>, String> {
    let (label, parameters, before, old, new, body) = *row;
    let directory = tempfile::tempdir().map_err(|error| format!("{label}: tempdir: {error}"))?;
    let root = directory.path();
    let after = if new.starts_with("out = ") {
        "    return out\n"
    } else {
        ""
    };
    let source = format!("def f({parameters}):\n{before}    {new}\n{after}");
    let line = before.lines().count() + 2;
    let diff = format!(
        "diff --git a/subject.py b/subject.py\n--- a/subject.py\n+++ b/subject.py\n@@ -{line} +{line} @@\n-    {old}\n+    {new}\n"
    );
    let test = format!("from subject import f\n\n\ndef test_f():\n    {body}\n");
    for (path, text) in [
        ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
        ("subject.py", source.as_str()),
        ("test_subject.py", test.as_str()),
        ("change.diff", diff.as_str()),
    ] {
        fs::write(root.join(path), text)
            .map_err(|error| format!("{label}: write {path}: {error}"))?;
    }
    check(root).map_err(|error| format!("{label}: {error}"))
}

fn check(root: &Path) -> Result<Vec<serde_json::Value>, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--root", ".", "--diff", "change.diff"])
        .args(["--format", "json"])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: serde_json::Value = serde_json::from_str(&stdout)
        .map_err(|error| format!("parse check JSON: {error}\n{stdout}"))?;
    report
        .get("findings")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .ok_or_else(|| format!("no findings array:\n{stdout}"))
}

/// Every row's one finding reads `class`; all mismatches are reported.
fn assert_class(rows: &[Row], class: &str) -> Result<(), String> {
    let mut wrong = Vec::new();
    for row in rows {
        let found = findings(row)?;
        let classes: Vec<_> = found
            .iter()
            .filter_map(|finding| finding["classification"].as_str())
            .collect();
        if classes != [class] {
            wrong.push(format!("{}: {classes:?}", row.0));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(format!("expected {class}:\n{}", wrong.join("\n")))
    }
}

#[test]
fn an_edit_no_call_evaluates_is_not_credited() -> Result<(), String> {
    assert_class(NOT_CREDITED, "weakly_exposed")
}

#[test]
fn an_edit_a_call_may_evaluate_keeps_its_credit() -> Result<(), String> {
    assert_class(CREDITED, "exposed")
}

/// The missing input is one that makes Python evaluate the edited part.
#[test]
fn the_missing_input_reaches_the_edited_part() -> Result<(), String> {
    for (label, expected) in [
        ("pop", "call `f` with `d` without the key 'a'"),
        (
            "get_parameter_key",
            "call `f` with a `k` that `d` does not hold",
        ),
        ("next_iter", "call `f` with an empty `d`"),
        (
            "next_filtered",
            "call `f` with `s` with no element that passes `if x > 3`",
        ),
        ("list", "call `f` with `s` holding at least one element"),
        (
            "filter_rejects",
            "call `f` with `s` holding an element that passes `if x > 3`",
        ),
    ] {
        let row = NOT_CREDITED
            .iter()
            .find(|row| row.0 == label)
            .ok_or_else(|| format!("no row {label}"))?;
        let found = findings(row)?;
        let value = found
            .first()
            .and_then(|finding| finding["missing_discriminators"][0]["value"].as_str())
            .ok_or_else(|| format!("{label}: no missing discriminator: {found:?}"))?;
        if value != expected {
            return Err(format!("{label}: {value}"));
        }
    }
    Ok(())
}
