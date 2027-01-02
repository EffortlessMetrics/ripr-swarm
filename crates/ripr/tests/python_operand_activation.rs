//! An `and`/`or` operand edit is noticed only by a call that activates the
//! operand (#18855, #18856, RIPR-SPEC-0028).
//!
//! `return name.startswith("a") or name.endswith("z")` evaluates its second
//! operand only when the first is false, and `if value == 1 and not gnu:`
//! differs from `if value == 1:` only when `gnu` is true. A strong assertion
//! on a call that skips the edited operand, or gives the old and the new
//! chain the same truth value, passes on both versions and read `exposed`.
#![cfg(feature = "lang-python")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SERIAL: AtomicU64 = AtomicU64::new(0);

/// One probe: label, old line, new line, the line after it (empty for a
/// `return` chain), the test's assertion, and the expected class.
type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

fn classes_for(row: &Row) -> Result<Vec<String>, String> {
    Ok(findings_for(row)?
        .iter()
        .filter_map(|finding| finding.get("classification"))
        .filter_map(serde_json::Value::as_str)
        .map(str::to_string)
        .collect())
}

/// Every finding of the row's project.
fn findings_for(row: &Row) -> Result<Vec<serde_json::Value>, String> {
    findings_with(row, &[])
}

/// Every finding of the row's project with `extra` files beside it.
fn findings_with(row: &Row, extra: &[(&str, &str)]) -> Result<Vec<serde_json::Value>, String> {
    let (label, old, new, arm, assertion, _) = *row;
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-py-operand-{label}-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).map_err(|error| format!("mkdir src: {error}"))?;
    fs::create_dir_all(root.join("tests")).map_err(|error| format!("mkdir tests: {error}"))?;
    let tail = if arm.is_empty() {
        String::new()
    } else {
        format!("        {arm}\n    return \"no\"\n")
    };
    let source = format!("def check(a, b, name=\"x\", flag=False):\n    {new}\n{tail}");
    let context = if arm.is_empty() {
        String::new()
    } else {
        format!("         {arm}\n")
    };
    let lines = if arm.is_empty() { 2 } else { 3 };
    let diff = format!(
        "diff --git a/src/rules.py b/src/rules.py\n--- a/src/rules.py\n+++ b/src/rules.py\n@@ -1,{lines} +1,{lines} @@\n def check(a, b, name=\"x\", flag=False):\n-    {old}\n+    {new}\n{context}"
    );
    let test = format!("from rules import check\n\n\ndef test_check():\n    assert {assertion}\n");
    let files = [
        ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
        (
            "pyproject.toml",
            "[tool.pytest.ini_options]\npythonpath = [\"src\"]\n",
        ),
        ("src/rules.py", source.as_str()),
        ("tests/test_rules.py", test.as_str()),
        ("change.diff", diff.as_str()),
    ];
    for (path, text) in files.into_iter().chain(extra.iter().copied()) {
        fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    let findings = check_findings(&root);
    let _ = fs::remove_dir_all(&root);
    findings
}

/// Every finding of the JSON report.
fn check_findings(root: &Path) -> Result<Vec<serde_json::Value>, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args([
            "check",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--format",
            "json",
        ])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let report: serde_json::Value = serde_json::from_str(&stdout)
        .map_err(|error| format!("parse check JSON: {error}\n{stdout}"))?;
    report
        .get("findings")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .ok_or_else(|| format!("no findings array:\n{stdout}"))
}

/// Read the only finding for the changed line in a one-module project.
fn one_finding(
    source: &str,
    test: &str,
    (old, new): (&str, &str),
) -> Result<serde_json::Value, String> {
    let root = tempfile::tempdir().map_err(|error| format!("tempdir: {error}"))?;
    let root = root.path();
    let line = source
        .lines()
        .position(|line| line == new)
        .ok_or_else(|| format!("`{new}` is not a source line"))?
        + 1;
    let diff = format!(
        "diff --git a/subject.py b/subject.py\n--- a/subject.py\n+++ b/subject.py\n@@ -{line} +{line} @@\n-{old}\n+{new}\n"
    );
    for (path, text) in [
        ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
        ("subject.py", source),
        ("test_subject.py", test),
        ("change.diff", diff.as_str()),
    ] {
        fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    let findings = check_findings(root)?;
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one finding, got {findings:?}"));
    };
    Ok(finding.clone())
}

/// Runs one changed module with its test and requires a single
/// `weakly_exposed` finding that carries no repair card.
fn expect_weak_without_card(
    source: &str,
    test: &str,
    (old, new): (&str, &str),
) -> Result<serde_json::Value, String> {
    let finding = one_finding(source, test, (old, new))?;
    if finding["classification"] != "weakly_exposed" || !finding["python_repair_card"].is_null() {
        return Err(format!(
            "expected weakly_exposed without a repair card, got {finding}"
        ));
    }
    Ok(finding)
}

/// Compare calls that leave at an earlier guard with calls reaching the same
/// changed operand (#22311). A guard can explain a weak finding without
/// strengthening observation or replacing the input that separates the chains.
fn guarded_operand(
    wrapped: bool,
    guard: &str,
    assertions: &str,
) -> Result<serde_json::Value, String> {
    let (old, new) = if wrapped {
        ("    return bool(a or b)", "    return bool(a or b == 2)")
    } else {
        ("    return a or b", "    return a or b == 2")
    };
    one_finding(
        &format!("def check(a, b):\n    if {guard}:\n        return False\n{new}\n"),
        &format!("from subject import check\n\n\ndef test_check():\n    assert {assertions}\n"),
        (old, new),
    )
}

#[test]
fn a_call_leaving_before_the_chain_names_the_earlier_exit() -> Result<(), String> {
    for wrapped in [false, true] {
        let finding = guarded_operand(wrapped, "a > 5", "check(9, 0) is False")?;
        assert_eq!(finding["probe"]["line"], 4);
        assert_eq!(finding["classification"], "weakly_exposed");
        assert_eq!(finding["ripr"]["observe"]["state"], "weak");
        assert_eq!(finding["ripr"]["infect"]["state"], "weak");
        let facts = &finding["missing_discriminators"];
        assert_eq!(finding["activation"]["missing_discriminators"], *facts);
        let difference = if wrapped {
            "exactly one of `b` and `b == 2` is true"
        } else {
            "`b` and `b == 2` differ"
        };
        let input =
            format!("call `check` with inputs where {difference} and every other operand is false");
        assert_eq!(facts[0]["value"], input);
        assert_eq!(
            finding["python_repair_card"]["missing_discriminator"],
            input
        );
        for reason in [&finding["missing"][0], &facts[0]["reason"]] {
            let reason = reason.as_str().ok_or("missing reason")?;
            assert!(
                reason.contains("`a > 5`") && reason.contains("before the changed line"),
                "{reason}"
            );
        }
        assert!(!finding.to_string().contains("an operand before"));
        assert!(!finding.to_string().contains("reach the changed condition"));
    }
    Ok(())
}

#[test]
fn the_operand_reason_depends_on_which_calls_reach_the_chain() -> Result<(), String> {
    for wrapped in [false, true] {
        let short = guarded_operand(wrapped, "a > 5", "check(1, 0) == 1")?;
        assert_eq!(short["classification"], "weakly_exposed");
        assert!(
            short["missing"][0]
                .as_str()
                .ok_or("short circuit")?
                .contains("every strong related call lets an operand before `b == 2` decide")
        );
        for (guard, assertions) in [
            ("a > 5", "check(9, 0) is False\n    assert check(1, 0) == 1"),
            ("abs(a) > 5", "check(9, 0) is False"),
        ] {
            let finding = guarded_operand(wrapped, guard, assertions)?;
            assert_eq!(finding["classification"], "weakly_exposed");
            let reason = &finding["missing_discriminators"][0]["reason"];
            assert!(
                reason
                    .as_str()
                    .ok_or("conditional reach")?
                    .contains("if it reaches the chain"),
                "{reason}"
            );
            assert!(
                !finding
                    .to_string()
                    .contains("every strong related call lets")
            );
            assert!(!finding.to_string().contains("exits the owner"));
        }
        let caught = guarded_operand(
            wrapped,
            "a > 5",
            "check(9, 0) is False\n    assert check(0, 1) == 1",
        )?;
        assert_eq!(caught["classification"], "exposed");
        assert_eq!(caught["missing_discriminators"], serde_json::json!([]));
        assert!(caught["python_repair_card"].is_null());
    }
    Ok(())
}

/// An earlier unconditional return still rules out *every* input (#20142),
/// even beside a guard that already sends the observed call away (#22311).
#[test]
fn an_operand_after_an_unconditional_exit_has_no_test_input() -> Result<(), String> {
    for guard in ["", "    if a > 5:\n        return False\n"] {
        let old = "    return a or b";
        let new = "    return a or b == 2";
        let finding = expect_weak_without_card(
            &format!("def check(a, b):\n{guard}    return False\n{new}\n"),
            "from subject import check\n\ndef test_early():\n    assert check(9, 0) is False\n",
            (old, new),
        )?;
        assert_eq!(finding["ripr"]["observe"]["state"], "weak");
        assert_eq!(finding["missing_discriminators"], serde_json::json!([]));
        let reason = finding["missing"][0].as_str().ok_or("missing reason")?;
        assert!(
            reason.contains("no test input can run the changed line"),
            "{reason}"
        );
    }
    Ok(())
}

/// The skipped operand compares receiver state, which no test input binds
/// (#18217). The finding stays weak and must not turn into a repair card that
/// asks only for a call reaching the operand.
#[test]
fn a_skipped_operand_on_receiver_state_offers_no_repair_card() -> Result<(), String> {
    expect_weak_without_card(
        "class Gate:\n    def __init__(self, x):\n        self.x = x\n\n    def ok(self, flag):\n        if flag and self.x > 4:\n            return 1\n        return 0\n",
        "from subject import Gate\n\n\ndef test_ok():\n    assert Gate(5).ok(False) == 0\n",
        (
            "        if flag and self.x > 3:",
            "        if flag and self.x > 4:",
        ),
    )
    .map(|_| ())
}

/// A condition of several comparisons has no bounded repair start (#13790),
/// and the refusal reads its reason from the finding. The skipped operand
/// must not replace that reason, under `or` or under `and`.
#[test]
fn a_skipped_operand_beside_another_comparison_keeps_the_repair_refusal() -> Result<(), String> {
    for (old, new, call) in [
        ("    if a < 0 or b > 1:", "    if a < 0 or b >= 1:", "-1, 0"),
        (
            "    if a > 0 and b > 1:",
            "    if a > 0 and b >= 1:",
            "0, 5",
        ),
        ("    if a < 0 or b > 1:", "    if a < 0 or b >= 1:", "5, 0"),
    ] {
        let source = format!("def check(a, b):\n{new}\n        return 1\n    return 1 - 1\n");
        let expected = i32::from(call == "-1, 0");
        let finding = expect_weak_without_card(
            &source,
            &format!(
                "from subject import check\n\n\ndef test_check():\n    assert check({call}) == {expected}\n"
            ),
            (old, new),
        )?;
        let missing = finding["missing"].to_string();
        if !missing.contains("holds 2 relational comparisons") {
            return Err(format!("`{new}` with ({call}) lost its reason: {finding}"));
        }
    }
    Ok(())
}

/// `bool(...)`, `not (...)` and plain parentheses around the whole chain hide
/// no operand (#21863). Each `weakly_exposed` row's test passes on both lines,
/// and each `exposed` row's test fails on the old one.
#[test]
fn an_operand_inside_a_wrapped_chain_is_read_like_a_plain_one() -> Result<(), String> {
    const OR: (&str, &str) = ("return bool(a or b)", "return bool(a or b == 2)");
    const COMMA: (&str, &str) = ("return bool(a or b,)", "return bool(a or b == 2,)");
    const NOT: (&str, &str) = ("return not (a and b)", "return not (a and b == 2)");
    const GROUP: (&str, &str) = ("if (a or b):", "if (a or b == 2):");
    const WRAPPED: (&str, &str) = ("return a or b", "return bool(a or b)");
    const NOT_BOOL: (&str, &str) = ("return not bool(a and b)", "return not bool(a and b == 2)");
    let rows = [
        (
            "bool-skipped",
            OR,
            "",
            "check(1, 0) is True",
            "weakly_exposed",
        ),
        ("bool-same", OR, "", "check(0, 2) is True", "weakly_exposed"),
        (
            "bool-trailing-comma",
            COMMA,
            "",
            "check(1, 0) is True",
            "weakly_exposed",
        ),
        (
            "bool-trailing-comma-differs",
            COMMA,
            "",
            "check(0, 1) is False",
            "exposed",
        ),
        ("bool-differs", OR, "", "check(0, 1) is False", "exposed"),
        (
            "not-skipped",
            NOT,
            "",
            "check(0, 5) is True",
            "weakly_exposed",
        ),
        ("not-differs", NOT, "", "check(1, 5) is True", "exposed"),
        (
            "group-skipped",
            GROUP,
            "return \"yes\"",
            "check(1, 0) == \"yes\"",
            "weakly_exposed",
        ),
        (
            "group-differs",
            GROUP,
            "return \"yes\"",
            "check(0, 1) == \"no\"",
            "exposed",
        ),
        // Parentheses hand back the operand itself: 2 and True are both true,
        // and the test tells them apart.
        (
            "group-value-differs",
            ("return (a or b)", "return (a or b == 2)"),
            "",
            "check(0, 2) is True",
            "exposed",
        ),
        (
            "not-bool-skipped",
            NOT_BOOL,
            "",
            "check(0, 5) is True",
            "weakly_exposed",
        ),
        // A weaker assertion pins a bool too, so its call counts: here it is
        // the one that tells the versions apart.
        (
            "second-test-differs",
            OR,
            "",
            "check(1, 0) is True\n\n\ndef test_other():\n    assert not check(0, 5)",
            "exposed",
        ),
        (
            "second-test-skipped",
            OR,
            "",
            "check(1, 0) is True\n\n\ndef test_other():\n    assert check(1, 3)",
            "weakly_exposed",
        ),
        // A path whose inputs are not shown may activate the operand.
        (
            "second-test-unread",
            OR,
            "",
            "check(1, 0) is True\n\n\ndef test_other():\n    assert not any(map(check, [0], [5]))",
            "exposed",
        ),
        // The edit adds the wrapper, which is not an edit of one operand.
        (
            "wrapper-added",
            WRAPPED,
            "",
            "check(1, 0) is True",
            "exposed",
        ),
    ];
    let mut failures = Vec::new();
    for (label, (old, new), arm, assertion, expected) in rows {
        let classes = classes_for(&(label, old, new, arm, assertion, expected))?;
        if classes != [expected] {
            failures.push(format!("{label}: expected {expected}, got {classes:?}"));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

/// Under `bool(...)` two different operands can still read the same, so the
/// advice asks for inputs where their truth differs, not their value.
/// A returned text that shows a chain is data: every call returns the changed
/// text, whatever its arguments.
#[test]
fn a_chain_inside_a_returned_text_is_no_operand() -> Result<(), String> {
    for (old, new) in [
        ("if (a or b):", "if (a or c):"),
        ("return a or b", "return a or c"),
    ] {
        let source = format!("def check(a, b):\n    return \"\"\"\n{new}\n\"\"\"\n");
        let diff = format!(
            "diff --git a/src/rules.py b/src/rules.py\n--- a/src/rules.py\n+++ b/src/rules.py\n@@ -3 +3 @@\n-{old}\n+{new}\n"
        );
        let test = format!(
            "from rules import check\n\n\ndef test_check():\n    assert check(1, 0) == \"\\n{old}\\n\"\n"
        );
        let findings = findings_with(
            &("text", old, new, "", "True", ""),
            &[
                ("src/rules.py", &source),
                ("tests/test_rules.py", &test),
                ("change.diff", &diff),
            ],
        )?;
        let text = serde_json::to_string(&findings).map_err(|error| error.to_string())?;
        if findings.is_empty() || text.contains("decides") || text.contains("weakly_exposed") {
            return Err(format!("`{new}` in a text was read as code: {text}"));
        }
    }
    Ok(())
}

#[test]
fn a_wrapped_operand_asks_for_a_different_truth() -> Result<(), String> {
    let findings = findings_for(&(
        "truth-advice",
        "return bool(a or b)",
        "return bool(a or b == 2)",
        "",
        "check(1, 0) is True",
        "weakly_exposed",
    ))?;
    let text = serde_json::to_string(&findings).map_err(|error| error.to_string())?;
    if text.contains("exactly one of `b` and `b == 2` is true") {
        Ok(())
    } else {
        Err(format!("the advice does not name the truth: {text}"))
    }
}

/// `-> bool` and `flag: bool` bind nothing, so typed code is read alike; a
/// `bool` the file may rebind is not read (#21863).
#[test]
fn a_bool_annotation_leaves_the_wrapped_operand_readable() -> Result<(), String> {
    for (other, expected) in [
        (
            "def other(size: bool) -> bool:\n    return size\n",
            "weakly_exposed",
        ),
        // Another function's parameter hides nothing in `check`, and both
        // versions give `check(1, 0)` the same `True` (#21137).
        (
            "def other(size, bool=str):\n    return size\n",
            "weakly_exposed",
        ),
        ("bool: type = str\n", "exposed"),
        (
            "def other(size):\n    \"\"\"Say so.\n\n    Returns:\n        bool: True if set.\n    \"\"\"\n    return size\n",
            "weakly_exposed",
        ),
        (
            "def flags(values):\n    return [v for v in values if isinstance(v, bool)]\n",
            "weakly_exposed",
        ),
    ] {
        let row = (
            "annotated",
            "return bool(a or b)",
            "return bool(a or b == 2)",
            "",
            "check(1, 0) is True",
            expected,
        );
        let source = format!(
            "def check(a, b, name=\"x\", flag=False):\n    return bool(a or b == 2)\n\n\n{other}"
        );
        let findings = findings_with(&row, &[("src/rules.py", source.as_str())])?;
        let classes: Vec<_> = findings
            .iter()
            .filter_map(|finding| finding.get("classification")?.as_str())
            .collect();
        if classes != [expected] {
            return Err(format!(
                "expected {expected}, got {classes:?} beside\n{other}"
            ));
        }
    }
    Ok(())
}

/// The noticing test sits in another file and reaches the owner through a
/// method of another module, so no direct call shows its input (#21863).
#[test]
fn a_wrapped_operand_reached_through_another_module_keeps_credit() -> Result<(), String> {
    let row = |assertion| {
        (
            "other-module",
            "return bool(a or b)",
            "return bool(a or b == 2)",
            "",
            assertion,
            "",
        )
    };
    let service = "from rules import check\n\n\nclass Service:\n    def run(self, size):\n        return check(0, size)\n";
    let noticing =
        "from service import Service\n\n\ndef test_run():\n    assert Service().run(5) is True\n";
    // A method that calls the function keeps the reading by itself (#20411), so
    // the control calls it from a plain function that no test runs.
    let plain = "from rules import check\n\n\ndef run(size):\n    return check(0, size)\n";
    let unrelated = "def test_other():\n    assert 1 + 1 == 2\n";
    for (service, test, expected) in [
        (service, noticing, "exposed"),
        (plain, unrelated, "weakly_exposed"),
    ] {
        let findings = findings_with(
            &row("check(1, 0) is True"),
            &[("src/service.py", service), ("tests/test_service.py", test)],
        )?;
        let classes: Vec<_> = findings
            .iter()
            .filter_map(|finding| finding.get("classification")?.as_str())
            .collect();
        if classes != [expected] {
            return Err(format!("expected {expected}, got {classes:?} for\n{test}"));
        }
    }
    Ok(())
}

/// Each `exposed` row's native test passes on the old line and stops
/// passing on the new one. Each `weakly_exposed` row's test passes on both,
/// except the rows labelled `not-credited`: there the test does catch the
/// edit, and ripr read `weakly_exposed` before this gate and still does. The
/// gate only withholds credit; it grants none.
#[test]
fn an_operand_edit_is_noticed_only_by_a_call_that_activates_it() -> Result<(), String> {
    let rows: [Row; 22] = [
        (
            "or-rewrite-skipped",
            "return name.startswith(\"a\") or name.endswith(\"z\")",
            "return name.startswith(\"a\") or name.endswith(\"y\")",
            "",
            "check(0, 0, name=\"abc\")",
            "weakly_exposed",
        ),
        (
            "or-rewrite-evaluated-not-credited",
            "return name.startswith(\"a\") or name.endswith(\"z\")",
            "return name.startswith(\"a\") or name.endswith(\"y\")",
            "",
            "check(0, 0, name=\"xyz\")",
            "weakly_exposed",
        ),
        (
            "and-added-true",
            "if a == 1:",
            "if a == 1 and not flag:",
            "return \"yes\"",
            "check(1, 0, flag=False) == \"yes\"",
            "weakly_exposed",
        ),
        (
            "and-added-false",
            "if a == 1:",
            "if a == 1 and not flag:",
            "return \"yes\"",
            "check(1, 0, flag=True) == \"yes\"",
            "exposed",
        ),
        (
            "and-dropped-true",
            "if a == 1 and not flag:",
            "if a == 1:",
            "return \"yes\"",
            "check(1, 0, flag=False) == \"yes\"",
            "weakly_exposed",
        ),
        (
            "and-dropped-false",
            "if a == 1 and not flag:",
            "if a == 1:",
            "return \"yes\"",
            "check(1, 0, flag=True) == \"no\"",
            "exposed",
        ),
        (
            "or-added-skipped",
            "if a > 5:",
            "if a > 5 or b > 5:",
            "return \"yes\"",
            "check(6, 0) == \"yes\"",
            "weakly_exposed",
        ),
        (
            "or-added-false",
            "if a > 5:",
            "if a > 5 or b > 5:",
            "return \"yes\"",
            "check(5, 0) == \"no\"",
            "weakly_exposed",
        ),
        (
            "or-added-true-not-credited",
            "if a > 5:",
            "if a > 5 or b > 5:",
            "return \"yes\"",
            "check(5, 9) == \"no\"",
            "weakly_exposed",
        ),
        (
            "and-rewrite-skipped",
            "if a > 0 and b > 0:",
            "if a > 0 and b > 1:",
            "return \"yes\"",
            "check(0, 1) == \"no\"",
            "weakly_exposed",
        ),
        (
            "and-rewrite-evaluated-not-credited",
            "if a > 0 and b > 0:",
            "if a > 0 and b > 1:",
            "return \"yes\"",
            "check(1, 1) == \"yes\"",
            "weakly_exposed",
        ),
        (
            "or-rewrite-masked-by-later",
            "if a > 0 or b > 0:",
            "if a > 1 or b > 0:",
            "return \"yes\"",
            "check(1, 5) == \"yes\"",
            "weakly_exposed",
        ),
        (
            "or-rewrite-not-masked-not-credited",
            "if a > 0 or b > 0:",
            "if a > 1 or b > 0:",
            "return \"yes\"",
            "check(1, 0) == \"yes\"",
            "weakly_exposed",
        ),
        (
            "return-and-added-true",
            "return a > 0",
            "return a > 0 and b > 0",
            "",
            "check(1, 1) is True",
            "weakly_exposed",
        ),
        (
            "return-and-added-false",
            "return a > 0",
            "return a > 0 and b > 0",
            "",
            "check(1, 0) is True",
            "exposed",
        ),
        (
            "affix-rewrite-skipped",
            "if a > 0 and name.startswith(\"p\"):",
            "if a > 0 and name.startswith(\"q\"):",
            "return \"yes\"",
            "check(0, 0, name=\"pq\") == \"no\"",
            "weakly_exposed",
        ),
        (
            "affix-rewrite-evaluated-not-credited",
            "if a > 0 and name.startswith(\"p\"):",
            "if a > 0 and name.startswith(\"q\"):",
            "return \"yes\"",
            "check(1, 0, name=\"pq\") == \"yes\"",
            "weakly_exposed",
        ),
        (
            "and-added-one-call-false",
            "if a == 1:",
            "if a == 1 and not flag:",
            "return \"yes\"",
            "check(1, 0, flag=False) == \"yes\" and check(1, 0, flag=True) == \"yes\"",
            "exposed",
        ),
        (
            "and-added-default-true",
            "if a == 1:",
            "if a == 1 and not flag:",
            "return \"yes\"",
            "check(1, 0) == \"yes\"",
            "weakly_exposed",
        ),
        (
            "and-added-positional-false",
            "if a == 1:",
            "if a == 1 and not flag:",
            "return \"yes\"",
            "check(1, 0, \"x\", True) == \"yes\"",
            "exposed",
        ),
        (
            "return-or-rewrite-skipped",
            "return a or b",
            "return a or name",
            "",
            "check(3, 1) == 3",
            "weakly_exposed",
        ),
        (
            "or-rewrite-skipped-by-string",
            "if name == \"x\" or a > 0:",
            "if name == \"x\" or a > 1:",
            "return \"yes\"",
            "check(1, 0, name=\"x\") == \"yes\"",
            "weakly_exposed",
        ),
    ];
    let mut wrong = Vec::new();
    for row in &rows {
        let classes = classes_for(row)?;
        if classes != [row.5] {
            wrong.push(format!(
                "{}: `{}` -> `{}` with `assert {}`: expected one {} finding, got {classes:?}",
                row.0, row.1, row.2, row.4, row.5
            ));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

/// #23265: an edited limit asks for the number where the two versions differ,
/// and a test at that number is credited.
#[test]
fn an_edited_limit_names_the_number_that_separates_the_versions() -> Result<(), String> {
    for (old, new, blind, asked, number) in [
        (
            "if flag and a > 100:",
            "if flag and a >= 100:",
            "check(500, 0, flag=True) == \"yes\"",
            "check(100, 0, flag=True) == \"yes\"",
            100,
        ),
        (
            "if flag and a < -1:",
            "if flag and a <= -1:",
            "check(-9, 0, flag=True) == \"yes\"",
            "check(-1, 0, flag=True) == \"yes\"",
            -1,
        ),
    ] {
        let row = |assertion, class| -> Row {
            ("limit-number", old, new, "return \"yes\"", assertion, class)
        };
        let findings = findings_for(&row(blind, "weakly_exposed"))?;
        let value = serde_json::to_string(&findings).map_err(|error| error.to_string())?;
        let wanted = format!(
            "call `check` with inputs where `a` is {number} and every other operand is true"
        );
        if !value.contains(&wanted) {
            return Err(format!("the advice does not name the number: {value}"));
        }
        let classes = classes_for(&row(asked, "exposed"))?;
        if classes != ["exposed"] {
            return Err(format!(
                "{asked}: the asked test is not credited: {classes:?}"
            ));
        }
    }
    Ok(())
}
