//! #20310: a comparison of a value the function works out first, or one that
//! guards a `raise`, credits a test only when the test's call tells the
//! versions apart.
//!
//! `pytest` ran every row on both versions: an [`Alike`] test passes on both,
//! an [`Apart`] test passes on the old version and fails on the new one.
//!
//! Static evidence only: no row here claims a runtime mutation outcome.

#![cfg(feature = "lang-python")]

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    Alike,
    Apart,
    /// Passes on both versions through something the runs do not follow.
    Unread,
}
use Reading::{Alike, Apart, Unread};

/// The module with `@` for the changed expression, that expression before and
/// after, and the statements of the test.
type Row = (Reading, &'static str, [&'static str; 2], &'static str);

const SHIFTED: &str = "def f(n, unit=\"B\"):\n    n -= 1\n    if @:\n        return \"one\"\n    return f\"{n}{unit}\"\n";
const SCALED: &str =
    "def f(n, by):\n    n = n * by\n    if @:\n        return \"many\"\n    return \"few\"\n";
const CLAMPED: &str = "def f(n):\n    n = max(0, min(n, 100)) // 10\n    if @:\n        return \"many\"\n    return \"few\"\n";
const STRIPPED: &str =
    "def f(text):\n    text = text.strip()\n    if @:\n        return 60\n    return int(text)\n";
const FLOOR: &str = "import math\n\n\ndef f(n):\n    n = math.floor(n)\n    if @:\n        return 60\n    return n\n";
const CEIL: &str = "from math import ceil\n\n\ndef f(n):\n    n = ceil(n)\n    if @:\n        return 60\n    return n\n";
const GUARDED: &str = "def f(value):\n    if value is True:\n        raise ValueError(\"is bool\")\n    value = float(value)\n    if @:\n        raise ValueError(\"negative\")\n    return value\n";
const OWN_ERROR: &str = "class Refused(ValueError):\n    pass\n\n\ndef f(n):\n    if @:\n        raise Refused(f\"{n!r} is too much\", n)\n    return n\n";
const TWO_ERRORS: &str = "def f(n):\n    if @:\n        raise ValueError(\"low\")\n    if n < 10:\n        raise ValueError(\"small\")\n    return n\n";
const CAUSE: &str = "def f(n):\n    n = n * 3 - 1\n    if @:\n        raise ValueError(\"low\") from KeyError(n)\n    return n\n";
const OWN_MATH: &str = "class math:\n    @staticmethod\n    def floor(n):\n        return n * 2\n\n\ndef f(n):\n    n = math.floor(n)\n    if @:\n        return 60\n    return n\n";

const APART: &str = "def f(x, y):\n    return @\n";
const EITHER: &str = "def f(x, flag):\n    return @ or flag\n";
const BOTH: &str = "def f(x, flag=False):\n    return @ and flag\n";

const DISTANCE: [&str; 2] = ["x - y > 100", "x - y >= 100"];
const HUNDRED: [&str; 2] = ["x > 100", "x >= 100"];
const BOUND: [&str; 2] = ["n > 1", "n >= 1"];
const FIFTY: [&str; 2] = ["n > 50", "n >= 50"];
const FIVE: [&str; 2] = ["n > 5", "n >= 5"];
const WORD: [&str; 2] = ["text == \"min\"", "text == \"minute\""];
const SIGN: [&str; 2] = ["value < 0", "value <= 0"];
const LOW: [&str; 2] = ["n < 5", "n <= 5"];
const MUCH: [&str; 2] = ["n > 5", "n > 6"];

/// `total(2)` is 4 before and after, and `total(3)` is 6 and 5.
const DOUBLED: [&str; 2] = ["n * 2", "n + 2"];
const SIMPLE: &str = "def total(n):\n    return @\n";
const BESIDE: &str =
    "def total(n):\n    return @\n\n\nclass Box:\n    def left(self):\n        return 1\n";

const ROWS: &[Row] = &[
    (Alike, SHIFTED, BOUND, "assert f(5) == \"one\""),
    (Alike, SHIFTED, BOUND, "assert f(1) == \"0B\""),
    (Apart, SHIFTED, BOUND, "assert f(2) == \"1B\""),
    (Alike, SCALED, FIFTY, "assert f(5, 2) == \"few\""),
    (
        Alike,
        SCALED,
        FIFTY,
        "x = 1\n    assert f(x + 2, 10) == \"few\"",
    ),
    (Apart, SCALED, FIFTY, "assert f(5, 10) == \"few\""),
    (
        Apart,
        SCALED,
        FIFTY,
        "x = 3\n    assert f(x + 2, 10) == \"few\"",
    ),
    (Alike, CLAMPED, FIVE, "assert f(5) == \"few\""),
    (Alike, CLAMPED, FIVE, "assert f(-7) == \"few\""),
    (Alike, CLAMPED, FIVE, "assert f(500) == \"many\""),
    (Apart, CLAMPED, FIVE, "assert f(55) == \"few\""),
    (Alike, STRIPPED, WORD, "assert f(\" 5 \") == 5"),
    (Apart, STRIPPED, WORD, "assert f(\" min \") == 60"),
    (Alike, FLOOR, FIVE, "assert f(3.2) == 3"),
    (Apart, FLOOR, FIVE, "assert f(5.2) == 5"),
    (Alike, CEIL, FIVE, "assert f(3.2) == 4"),
    (Apart, CEIL, FIVE, "assert f(4.2) == 5"),
    (
        Alike,
        GUARDED,
        SIGN,
        "with pytest.raises(ValueError, match=\"negative\"):\n        f(-10)",
    ),
    (
        Alike,
        GUARDED,
        SIGN,
        "with pytest.raises(ValueError) as caught:\n        f(-10)\n    assert str(caught.value) == \"negative\"",
    ),
    (Alike, GUARDED, SIGN, "assert f(5) == 5.0"),
    (Apart, GUARDED, SIGN, "assert f(0) == 0.0"),
    (
        Apart,
        GUARDED,
        SIGN,
        "with pytest.raises(ValueError):\n        f(-10)\n    assert f(0) == 0.0",
    ),
    (
        Alike,
        OWN_ERROR,
        MUCH,
        "with pytest.raises(ValueError, match=\"9 is too much\"):\n        f(9)",
    ),
    (
        Apart,
        OWN_ERROR,
        MUCH,
        "with pytest.raises(ValueError, match=\"6 is too much\"):\n        f(6)",
    ),
    // One class, another text.
    (
        Apart,
        TWO_ERRORS,
        LOW,
        "with pytest.raises(ValueError, match=\"small\"):\n        f(5)",
    ),
    (
        Alike,
        TWO_ERRORS,
        LOW,
        "with pytest.raises(ValueError, match=\"small\"):\n        f(7)",
    ),
    (
        Unread,
        CAUSE,
        LOW,
        "with pytest.raises(ValueError, match=\"low\"):\n        f(1)",
    ),
    // Only another value of both arguments tells these versions apart.
    (Alike, APART, DISTANCE, "assert f(12, 3) is False"),
    (Apart, APART, DISTANCE, "assert f(103, 3) is False"),
    (Alike, EITHER, HUNDRED, "assert f(7, True) is True"),
    (Apart, EITHER, HUNDRED, "assert f(100, False) is False"),
    (Alike, BOTH, HUNDRED, "assert f(7, flag=False) is False"),
    (Apart, BOTH, HUNDRED, "assert f(100, flag=True) is False"),
    // The module's own `math`: `f(3)` compares 6.
    (Apart, OWN_MATH, ["n > 5", "n > 6"], "assert f(3) == 60"),
    // A check that may hide the difference (#23177).
    (
        Alike,
        SIMPLE,
        DOUBLED,
        "assert str(total(2)).strip() == '4'",
    ),
    (
        Alike,
        SIMPLE,
        DOUBLED,
        "assert str(total(2)).count('4') == 1",
    ),
    (
        Alike,
        SIMPLE,
        DOUBLED,
        "assert '{}'.format(total(2)) == '4'",
    ),
    (
        Alike,
        SIMPLE,
        DOUBLED,
        "assert {'a': total(3), 'b': 1}['b'] == 1",
    ),
    (
        Alike,
        SIMPLE,
        DOUBLED,
        "assert dict(a=total(3), b=1).get('b') == 1",
    ),
    (Alike, SIMPLE, DOUBLED, "assert [total(3), 1][1] == 1"),
    (Alike, SIMPLE, DOUBLED, "assert len([total(3)]) == 1"),
    (
        Alike,
        SIMPLE,
        DOUBLED,
        "assert sorted({'a': total(3)}.keys()) == ['a']",
    ),
    (
        Alike,
        SIMPLE,
        DOUBLED,
        "assert [total(n) for n in [2]] == [4]",
    ),
    (
        Alike,
        SIMPLE,
        DOUBLED,
        "assert {total(n) for n in (2,)} == {4}",
    ),
    (
        Alike,
        SIMPLE,
        DOUBLED,
        "assert {n: total(n) for n in (2,)} == {2: 4}",
    ),
    (
        Alike,
        SIMPLE,
        DOUBLED,
        "assert sum(total(n) for n in [2]) == 4",
    ),
    (
        Alike,
        SIMPLE,
        DOUBLED,
        "assert [total(n) for n in [2, 3] if n < 3] == [4]",
    ),
    (
        Alike,
        SIMPLE,
        DOUBLED,
        "xs = [2]\n    assert [total(n) for n in xs] == [4]",
    ),
    (
        Alike,
        SIMPLE,
        DOUBLED,
        "n = 3\n    assert [total(n) for n in [2]] == [4]",
    ),
    (Alike, BESIDE, DOUBLED, "assert str(total(2)) == '4'"),
    (Alike, BESIDE, DOUBLED, "assert [total(2)] == [4]"),
    (
        Apart,
        SIMPLE,
        DOUBLED,
        "assert str(total(3)).strip() == '6'",
    ),
    (
        Apart,
        SIMPLE,
        DOUBLED,
        "assert '{}'.format(total(3)) == '6'",
    ),
    (Apart, SIMPLE, DOUBLED, "assert {'a': total(3)}['a'] == 6"),
    (
        Apart,
        SIMPLE,
        DOUBLED,
        "assert dict(a=total(3), b=1) == {'a': 6, 'b': 1}",
    ),
    (Apart, SIMPLE, DOUBLED, "assert [total(3), 1][0] == 6"),
    (
        Apart,
        SIMPLE,
        DOUBLED,
        "assert [total(n) for n in (2, 3)] == [4, 6]",
    ),
    (
        Apart,
        SIMPLE,
        DOUBLED,
        "assert {total(n) for n in (2, 3)} == {4, 6}",
    ),
    (
        Apart,
        SIMPLE,
        DOUBLED,
        "assert {n: total(n) for n in (3,)} == {3: 6}",
    ),
    (
        Apart,
        SIMPLE,
        DOUBLED,
        "assert sum(total(n) for n in [2, 3]) == 10",
    ),
    (
        Apart,
        SIMPLE,
        DOUBLED,
        "n = 2\n    assert [total(n) for n in [3]] == [6]",
    ),
    (
        Apart,
        SIMPLE,
        DOUBLED,
        "xs = [2]\n    xs.append(3)\n    assert [total(n) for n in xs] == [4, 6]",
    ),
    (
        Apart,
        SIMPLE,
        DOUBLED,
        "def check():\n        assert total(3) == 6\n    check()\n    assert total(2) == 4",
    ),
];

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

#[test]
fn a_worked_out_operand_and_a_raise_are_read_on_both_versions() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-rebound-20310-{}", std::process::id()));
    let mut patch = String::new();
    write(
        &root.join("ripr.toml"),
        "[languages]\nenabled = [\"python\"]\n",
    )?;
    write(
        &root.join("pyproject.toml"),
        "[tool.pytest.ini_options]\npythonpath = [\"src\"]\n",
    )?;
    for (index, (_, source, change, test)) in ROWS.iter().enumerate() {
        let line = source
            .lines()
            .position(|line| line.contains('@') && !line.contains("@static"))
            .ok_or("a row must change a line")?;
        let of = |text: &str| {
            source
                .lines()
                .enumerate()
                .map(|(at, held)| {
                    if at == line {
                        held.replace('@', text) + "\n"
                    } else {
                        format!("{held}\n")
                    }
                })
                .collect::<String>()
        };
        let (before, after) = (of(change[0]), of(change[1]));
        write(&root.join(format!("src/m{index}.py")), &after)?;
        let owner = if source.contains("def total(") {
            "total"
        } else {
            "f"
        };
        write(
            &root.join(format!("tests/test_m{index}.py")),
            &format!(
                "import pytest\n\nfrom m{index} import {owner}\n\n\ndef test_f():\n    {test}\n"
            ),
        )?;
        let at = |text: &str| text.lines().nth(line).unwrap_or_default().to_string();
        let number = line + 1;
        patch.push_str(&format!(
            "diff --git a/src/m{index}.py b/src/m{index}.py\n--- a/src/m{index}.py\n+++ b/src/m{index}.py\n@@ -{number} +{number} @@\n-{}\n+{}\n",
            at(&before),
            at(&after)
        ));
    }
    write(&root.join("change.patch"), &patch)?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root"])
        .arg(&root)
        .arg("--diff")
        .arg(root.join("change.patch"))
        .args(["--format", "json"])
        .output()
        .map_err(|error| format!("run ripr: {error}"));
    let _ = std::fs::remove_dir_all(&root);
    let output = output?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "parse check report: {error}: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report
        .get("findings")
        .and_then(Value::as_array)
        .ok_or("report has no findings")?;
    let mut wrong = Vec::new();
    for (index, (reading, _, change, test)) in ROWS.iter().enumerate() {
        let classes: Vec<&str> = findings
            .iter()
            .filter(|finding| {
                finding
                    .pointer("/probe/file")
                    .and_then(Value::as_str)
                    .is_some_and(|file| file.ends_with(&format!("/m{index}.py")))
            })
            .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
            .collect();
        let expected = match reading {
            Alike => "weakly_exposed",
            Apart | Unread => "exposed",
        };
        if classes != [expected] {
            wrong.push(format!(
                "{index} {reading:?} {} with {test}: {classes:?}",
                change[1]
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
