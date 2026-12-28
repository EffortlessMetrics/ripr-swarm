//! #15026: a single-file crate relates every inline test to a changed owner
//! by file location. Within that tier, tests that call the owner's wrapper
//! must fill the eight-row related-test window ahead of tests that only share
//! the file and sort earlier by name.

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, Finding, Mode, OutputFormat};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-related-window-near-owner-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }

    fn write(&self, relative: &str, content: &str) -> Result<(), String> {
        let target = self.0.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, content).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"sim\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n";

/// The owner has two reached callers (`score` and `score_twice`), so the
/// bounded helper chain declines and the wrapper tests stay `same_test_file`
/// rows, like strsim's `jaro_*` tests over `generic_jaro`.
fn source(owner_op: &str) -> String {
    let mut text = format!(
        "pub fn generic_score(a: &[u8], b: &[u8]) -> usize {{\n    let mut n = 0;\n    for (x, y) in a.iter().zip(b) {{\n        if x {owner_op} y {{\n            n += 1;\n        }}\n    }}\n    n\n}}\n\npub fn score(a: &str, b: &str) -> usize {{\n    generic_score(a.as_bytes(), b.as_bytes())\n}}\n\npub fn score_twice(a: &str) -> usize {{\n    2 * generic_score(a.as_bytes(), a.as_bytes())\n}}\n\npub fn bump(value: usize) -> usize {{\n    value + 1\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn generic_score_direct() {{\n        assert_eq!(generic_score(b\"ab\", b\"ab\"), 2);\n    }}\n"
    );
    for index in 0..8 {
        text.push_str(&format!(
            "\n    #[test]\n    fn bump_case_{index}() {{\n        assert_eq!(bump({index}), {});\n    }}\n",
            index + 1
        ));
    }
    for index in 0..4 {
        text.push_str(&format!(
            "\n    #[test]\n    fn score_case_{index}() {{\n        assert_eq!(score(\"a\", \"a\"), 1);\n    }}\n"
        ));
    }
    text.push_str("\n    #[test]\n    fn score_twice_case() {\n        assert_eq!(score_twice(\"a\"), 2);\n    }\n}\n");
    text
}

fn findings() -> Result<Vec<Finding>, String> {
    let scratch = Scratch::create()?;
    scratch.write("Cargo.toml", MANIFEST)?;
    let after = source("<");
    scratch.write("src/lib.rs", &after)?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -4,1 +4,1 @@\n-        if x <= y {\n+        if x < y {\n";
    scratch.write("change.diff", diff)?;
    let output = analyze_change(&scratch, LanguageId::Rust)?;
    Ok(output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == 4)
        .collect())
}

fn analyze_change(scratch: &Scratch, language: LanguageId) -> Result<ripr::CheckOutput, String> {
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![language];
    check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )
}

#[test]
fn wrapper_tests_fill_the_window_before_file_only_neighbours() -> Result<(), String> {
    let found = findings()?;
    let finding = found
        .first()
        .ok_or_else(|| "setup: no finding on the changed predicate".to_string())?;
    let names: Vec<&str> = finding
        .related_tests
        .iter()
        .map(|test| test.name.as_str())
        .collect();
    assert!(
        finding.related_tests_total() > names.len(),
        "setup: the window is capped: {names:?}"
    );
    assert!(
        finding
            .related_tests
            .iter()
            .any(|test| test.name.starts_with("bump_case_")),
        "setup: file-only rows still fill free slots: {names:?}"
    );
    let first_bump = names
        .iter()
        .position(|name| name.starts_with("bump_case_"))
        .unwrap_or(names.len());
    let wrapper_rows: Vec<usize> = names
        .iter()
        .enumerate()
        .filter(|(_, name)| name.starts_with("score_"))
        .map(|(position, _)| position)
        .collect();
    assert_eq!(
        wrapper_rows.len(),
        5,
        "every wrapper test is in the window: {names:?}"
    );
    assert!(
        wrapper_rows.iter().all(|position| *position < first_bump),
        "wrapper tests lead the file-only rows: {names:?}"
    );
    Ok(())
}

/// #17225: adding a comparison leaves no single boundary. The literal
/// return values differ at five years, even though both tests expect 20.
#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_exact_return_headline_follows_the_asserted_call() -> Result<(), String> {
    use ripr::ExposureClass::{Exposed, WeaklyExposed};

    let scratch = Scratch::create()?;
    scratch.write("package.json", r#"{"type":"module"}"#)?;
    scratch.write(
        "src/pricing.ts",
        "export function discount(years: number): number {\n  return years > 5 ? 20 : years === 5 ? 15 : 0;\n}\n",
    )?;
    scratch.write(
        "change.diff",
        "diff --git a/src/pricing.ts b/src/pricing.ts\n--- a/src/pricing.ts\n+++ b/src/pricing.ts\n@@ -2 +2 @@\n-  return years >= 5 ? 20 : 0;\n+  return years > 5 ? 20 : years === 5 ? 15 : 0;\n",
    )?;
    let observed = "expect(discount(5)).toBe(20);";
    let ordinary = "expect(discount(6)).toBe(20);";
    for (first, second, separator, class, expected) in [
        (ordinary, observed, "\n", Exposed, Some(("second", 4))),
        (observed, ordinary, "\n", Exposed, Some(("first", 3))),
        // Two tests starting on one line have no unique observer location.
        (ordinary, observed, " ", Exposed, None),
        // Reaching the input outside the assertion does not read its result.
        (
            ordinary,
            "discount(5); expect(discount(6)).toBe(20);",
            "\n",
            WeaklyExposed,
            None,
        ),
        (
            ordinary,
            "expect(discount(5)).toBe(99);",
            "\n",
            WeaklyExposed,
            None,
        ),
    ] {
        scratch.write(
            "test/years.test.ts",
            &format!(
                r#"import {{ expect, it }} from 'vitest';
import {{ discount }} from '../src/pricing';
it('first', () => {{ {first} }});{separator}it('second', () => {{ {second} }});
"#
            ),
        )?;
        let output = analyze_change(&scratch, LanguageId::TypeScript)?;
        let [finding] = output.findings.as_slice() else {
            return Err(format!("expected one change for {first} / {second}"));
        };
        assert_eq!(finding.related_tests.len(), 2);
        assert_eq!(finding.class, class, "{first} / {second}");
        assert_eq!(
            finding
                .headline_related_test()
                .map(|row| (row.name.as_str(), row.line)),
            expected,
            "{first} / {second}"
        );
    }
    Ok(())
}

/// Only the named caller link changes between the two runs. All five neighbours
/// have the same relation and oracle strength in both public projections.
#[test]
fn named_caller_orders_tied_repo_rows_ahead_of_unindexed_calls() -> Result<(), String> {
    let source = include_str!("fixtures/owner_call_ranking.rs");
    let disconnected = source.replace("    twice(value)", "    beside(value)");
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/owner_call_ranking.json"))
            .map_err(|error| format!("read expected call ordering: {error}"))?;
    for (case, source) in [
        ("connected", source),
        ("disconnected", disconnected.as_str()),
    ] {
        let scratch = Scratch::create()?;
        scratch.write("Cargo.toml", MANIFEST)?;
        scratch.write("src/lib.rs", source)?;
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .arg("check")
            .arg("--root")
            .arg(&scratch.0)
            .args(["--format", "repo-exposure-json"])
            .output()
            .map_err(|error| format!("run repo-exposure check: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "{case}: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("{case}: read repo-exposure JSON: {error}"))?;
        let rows = report
            .get("seams")
            .and_then(serde_json::Value::as_array)
            .and_then(|seams| {
                seams.iter().find(|seam| {
                    seam.get("owner").and_then(serde_json::Value::as_str)
                        == Some("src/lib.rs::measured")
                        && seam.get("kind").and_then(serde_json::Value::as_str)
                            == Some("predicate_boundary")
                })
            })
            .and_then(|seam| seam.get("related_tests"))
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| format!("{case}: missing measured predicate related tests"))?;
        let actual: Vec<_> = rows
            .iter()
            .map(|row| {
                serde_json::json!([
                    row.get("name"),
                    row.get("relation_reason"),
                    row.get("relation_confidence"),
                    row.get("oracle_strength")
                ])
            })
            .collect();
        if expected.get(case).and_then(serde_json::Value::as_array) != Some(&actual) {
            return Err(format!(
                "{case}: unexpected public test ranking: {actual:?}"
            ));
        }
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn javascript_boundary_headline_follows_the_asserted_input() -> Result<(), String> {
    let scratch = Scratch::create()?;
    scratch.write("package.json", r#"{"type":"module"}"#)?;
    scratch.write(
        "index.js",
        "export function admitted(n) {\n  return n > 10;\n}\n",
    )?;
    scratch.write("change.diff", "diff --git a/index.js b/index.js\n--- a/index.js\n+++ b/index.js\n@@ -2 +2 @@\n-  return n >= 10;\n+  return n > 10;\n")?;
    // Exchange only the inputs: the credited test must change even though the
    // names, locations, call paths and oracle strengths are identical.
    for (first, second, expected) in [(20, 10, "second"), (10, 20, "first")] {
        scratch.write(
            "index.test.js",
            &format!(
                r#"import {{test}} from 'node:test';
import assert from 'node:assert/strict';
import {{admitted}} from './index.js';
test('first', () => {{
  assert.equal(admitted({first}), true);
}});
test('second', () => {{
  assert.equal(admitted({second}), true);
}});
"#
            ),
        )?;
        let output = analyze_change(&scratch, LanguageId::TypeScript)?;
        let [finding] = output.findings.as_slice() else {
            return Err(format!(
                "expected one changed predicate, got {}",
                output.findings.len()
            ));
        };
        assert_eq!(finding.related_tests.len(), 2);
        assert_eq!(
            finding.headline_related_test().map(|row| row.name.as_str()),
            Some(expected)
        );
    }
    Ok(())
}

/// The first row calls itertools.count; only the second calls the changed owner.
#[cfg(feature = "lang-python")]
#[test]
fn python_headline_uses_the_credited_count_call() -> Result<(), String> {
    let scratch = Scratch::create()?;
    scratch.write(
        "seq.py",
        "def count(seq):\n    return sum(2 for _ in seq)\n",
    )?;
    scratch.write("change.diff", "diff --git a/seq.py b/seq.py\n--- a/seq.py\n+++ b/seq.py\n@@ -2 +2 @@\n-    return sum(1 for _ in seq)\n+    return sum(2 for _ in seq)\ndiff --git a/sandbox/tests/test_core.py b/sandbox/tests/test_core.py\n--- a/sandbox/tests/test_core.py\n+++ b/sandbox/tests/test_core.py\n@@ -4 +4 @@\n-    assert next(count(1)) == 1\n+    assert next(count()) == 0\n")?;
    scratch.write(
        "sandbox/tests/test_core.py",
        "from itertools import count\n\ndef test_unzip():\n    assert next(count()) == 0\n",
    )?;
    scratch.write(
        "tests/test_seq.py",
        "from seq import count\n\ndef test_count():\n    assert count(iter([1, 2, 3, 4])) == 4\n",
    )?;
    let output = analyze_change(&scratch, LanguageId::Python)?;
    let [finding] = output.findings.as_slice() else {
        return Err(format!(
            "expected one changed generator increment, got {}",
            output.findings.len()
        ));
    };
    let names: Vec<_> = finding
        .related_tests
        .iter()
        .map(|row| row.name.as_str())
        .collect();
    assert_eq!(names, ["test_unzip", "test_count"]);
    assert_eq!(
        finding.headline_related_test().map(|row| row.name.as_str()),
        Some("test_count")
    );
    Ok(())
}

/// Calling the threshold and asserting another input in the same test does
/// not observe the change. The raw row still retains its exact-value grade.
/// The threshold call's result is discarded, so it places no boundary input
/// and the finding reads weakly exposed (#18243): no row is named as the
/// observer of the change.
#[cfg(feature = "lang-python")]
#[test]
fn python_headline_pairs_the_assertion_with_its_boundary_call() -> Result<(), String> {
    let scratch = Scratch::create()?;
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/python_module_constant_boundary_rival_control");
    for (target, source) in [
        ("change.diff", "diff.patch"),
        ("svc/a/src/pricing.py", "input/svc/a/src/pricing.py"),
    ] {
        scratch.write(
            target,
            &std::fs::read_to_string(fixture.join(source)).map_err(|e| e.to_string())?,
        )?;
    }
    scratch.write("svc/b/tests/test_pricing.py",
        "from svc.a.src.pricing import discounted_total\n\ndef test_above():\n    assert discounted_total(20000) == 18000\n\ndef test_split():\n    discounted_total(10000)\n    assert discounted_total(20000) == 18000\n")?;
    let output = analyze_change(&scratch, LanguageId::Python)?;
    let [finding] = output.findings.as_slice() else {
        return Err("expected one boundary finding".to_string());
    };
    assert_eq!(finding.related_tests.len(), 2);
    assert!(
        finding
            .related_tests
            .iter()
            .all(|row| row.oracle_strength == ripr::domain::OracleStrength::Strong)
    );
    assert_eq!(finding.class, ripr::ExposureClass::WeaklyExposed);
    assert!(
        !finding
            .evidence
            .iter()
            .any(|s| s.starts_with("related_test_observer: "))
    );
    Ok(())
}

#[cfg(feature = "lang-python")]
fn python_boundary_finding(body: &str, other: Option<&str>) -> Result<Finding, String> {
    let scratch = Scratch::create()?;
    scratch.write("src/score.py", "def eligible(n):\n    return n > 10\n")?;
    scratch.write(
        "change.diff",
        "diff --git a/src/score.py b/src/score.py\n--- a/src/score.py\n+++ b/src/score.py\n@@ -1,2 +1,2 @@\n def eligible(n):\n-    return n >= 10\n+    return n > 10\n",
    )?;
    scratch.write(
        "tests/test_score.py",
        &format!("import pytest\nfrom src.score import eligible\n\n{body}"),
    )?;
    if let Some(other) = other {
        scratch.write("tests/test_other.py", other)?;
    }
    let mut output = analyze_change(&scratch, LanguageId::Python)?;
    assert_eq!(output.findings.len(), 1);
    Ok(output.findings.remove(0))
}

#[cfg(feature = "lang-python")]
#[test]
fn python_parameter_cases_preserve_one_call_without_borrowing_another() -> Result<(), String> {
    for (inputs, assertion, expected) in [
        ("10, 20", "assert eligible(n) == True", Some("test_target")),
        ("20, 10", "assert eligible(n) == True", Some("test_target")),
        (
            "10, 20",
            "assert eligible(\n        n\n    ) == True",
            Some("test_target"),
        ),
        (
            "10, 20",
            "eligible(n); assert eligible(20) == True",
            Some("test_target"),
        ),
        ("10, 10", "assert eligible(n) == True", Some("test_target")),
        // The discarded `eligible(n)` places no boundary input (#18243):
        // the case reads like `assert eligible(20) == True` alone, weakly
        // exposed, with the test named as the nearest row to strengthen.
        (
            "10, 20",
            "eligible(n)\n    assert eligible(20) == True",
            Some("test_target"),
        ),
        ("10, 20", "assert eligible(20) == True", Some("test_target")),
        (
            "10, 20",
            "assert eligible(n) == True and eligible(20) == True",
            None,
        ),
    ] {
        let body = format!(
            "@pytest.mark.parametrize('n', [{inputs}])\ndef test_target(n):\n    {assertion}\n\ndef test_above():\n    assert eligible(30) == True\n"
        );
        let finding = python_boundary_finding(&body, None)?;
        assert_eq!(finding.related_tests.len(), 2);
        assert_eq!(
            finding
                .headline_related_test()
                .map(|test| test.name.as_str()),
            expected,
            "{body}"
        );
    }
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn python_single_boundary_test_must_assert_on_the_call() -> Result<(), String> {
    for (body, expected) in [
        // Whichever strong assertion is at the boundary names the test (#22157).
        (
            "assert eligible(20) == True\n    assert eligible(10) == True",
            Some("test_split"),
        ),
        (
            "assert eligible(20) == True\n    result = eligible(10)\n    assert result == True",
            Some("test_split"),
        ),
        (
            "assert eligible(30) == True\n    assert eligible(10) == True and eligible(20) == True",
            None,
        ),
        ("assert eligible(10) == True", Some("test_split")),
        (
            "result = eligible(10)\n    assert result == True",
            Some("test_split"),
        ),
        (
            "assert eligible(\n        10\n    ) == True",
            Some("test_split"),
        ),
        (
            "assert eligible(10) == True  # boundary",
            Some("test_split"),
        ),
        // A call that `;` joins is discarded as on its own line (#21506).
        (
            "eligible(10); assert eligible(20) == True",
            Some("test_split"),
        ),
        (
            "eligible(10); eligible(15)\n    assert eligible(20) == True",
            Some("test_split"),
        ),
        // A discarded boundary call places no input (#18243): these read
        // like the off-boundary assertion alone, weakly exposed, with the
        // test named as the nearest row to strengthen.
        (
            "eligible(10)\n    result = eligible(20)\n    assert result == True",
            Some("test_split"),
        ),
        (
            "eligible(10)\n    assert eligible(20) == True",
            Some("test_split"),
        ),
        ("assert eligible(20) == True", Some("test_split")),
    ] {
        let finding = python_boundary_finding(&format!("def test_split():\n    {body}\n"), None)?;
        let discards = body.starts_with("eligible(10)") || body == "assert eligible(20) == True";
        assert_eq!(
            finding.class == ripr::ExposureClass::WeaklyExposed,
            discards,
            "{body}"
        );
        assert_eq!(finding.related_tests.len(), 1);
        assert_eq!(
            finding
                .headline_related_test()
                .map(|test| test.name.as_str()),
            expected,
            "{body}"
        );
    }
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn python_uncertain_namesake_does_not_veto_a_located_observer() -> Result<(), String> {
    let other =
        "from src.score import eligible\ndef test_eligible():\n    assert eligible is not None\n";
    for (body, expected) in [
        ("assert eligible(10) == True", Some("tests/test_score.py")),
        ("assert eligible(10) == True and eligible(20) == True", None),
        // A discarded boundary call reads weakly exposed (#18243); the
        // nearest row stays the located test, not the namesake.
        (
            "eligible(10)\n    assert eligible(20) == True",
            Some("tests/test_score.py"),
        ),
    ] {
        let finding =
            python_boundary_finding(&format!("def test_eligible():\n    {body}\n"), Some(other))?;
        assert_eq!(finding.related_tests.len(), 2);
        assert!(finding.evidence.iter().any(|item| item == "related_test_uncertain: test_name_similarity (test_eligible) at tests/test_other.py:2"));
        assert_eq!(
            finding
                .headline_related_test()
                .and_then(|test| test.file.to_str())
                .map(|p| p.replace('\\', "/")),
            expected.map(str::to_string)
        );
    }
    Ok(())
}

/// #22157: only an assertion that compares the call's own result names a test
/// that is not named by its credited assertion.
#[cfg(feature = "lang-python")]
#[test]
fn python_second_assertion_must_compare_the_result() -> Result<(), String> {
    let good = "from src.score import eligible\n\ndef test_good():\n    assert eligible(20) == True\n    assert eligible(10) == True\n";
    for second in [
        "type(eligible(10)) == bool",
        "isinstance(eligible(10), bool) == True",
        "len([eligible(10)]) == 1",
        "eligible(10) * 0 == 0",
        "(eligible(10), 1)[1] == 1",
    ] {
        let body = format!("def test_a():\n    assert eligible(20) == True\n    assert {second}\n");
        let finding = python_boundary_finding(&body, Some(good))?;
        assert_eq!(
            finding.headline_related_test().map(|row| row.name.as_str()),
            Some("test_good"),
            "{second}"
        );
    }
    Ok(())
}

/// #22157: under an added guard, a test that expects the exception is named by
/// the call its `with` block makes, only when the block makes just that call
/// and expects the message of the added arm.
#[cfg(feature = "lang-python")]
#[test]
fn python_exception_test_is_named_by_the_call_in_its_block() -> Result<(), String> {
    let block = "with pytest.raises(ValueError, match=\"too big\"):\n        ";
    for (body, expected) in [
        (format!("{block}total(3)"), "test_total"),
        (format!("{block}total(3)  # at the limit"), "test_total"),
        (
            format!("assert total(1) == 1\n    {block}total(3)"),
            "test_total",
        ),
        (
            "with pytest.raises(\n        ValueError,\n        match=\"too big\",\n    ):\n        total(3)"
                .to_owned(),
            "test_total",
        ),
        (format!("{block}total(limit=3, name=\"b\")"), "test_total"),
        // Other code of the block, or another guard, raises.
        (format!("{block}total(3, \"b\", fail())"), "test_zero"),
        (format!("{block}total(3, note=fail())"), "test_zero"),
        (
            format!("{block}total(3); raise ValueError(\"too big\")"),
            "test_zero",
        ),
        (
            "with pytest.raises(ValueError, match=\"no name\"):\n        total(3, \"\")".to_owned(),
            "test_zero",
        ),
        // Another context manager may raise before the block runs, and a
        // regex may accept another message.
        (
            "with pytest.raises(ValueError, match=\"too big\"), limit_scope(3):\n        total(3)"
                .to_owned(),
            "test_zero",
        ),
        (
            "with pytest.raises(ValueError, match=\"too big.\"):\n        total(3)".to_owned(),
            "test_zero",
        ),
        (
            "with pytest.raises(ValueError, match=\"too big\" + \"|no name\"):\n        total(3)"
                .to_owned(),
            "test_zero",
        ),
    ] {
        // Sorted after `test_total`, so it leads only when that one is unnamed.
        let scratch = Scratch::create()?;
        scratch.write(
            "src/shop.py",
            "def total(limit, name=\"a\", note=None):\n    if not name:\n        raise ValueError(\"no name\")\n    if limit > 2:\n        raise ValueError(\"too big.\")\n    return limit\n",
        )?;
        scratch.write(
            "change.diff",
            "diff --git a/src/shop.py b/src/shop.py\n--- a/src/shop.py\n+++ b/src/shop.py\n@@ -3,0 +4,2 @@\n+    if limit > 2:\n+        raise ValueError(\"too big.\")\n",
        )?;
        let good = if expected == "test_zero" {
            format!("\ndef test_zero():\n    {block}total(3)\n")
        } else {
            String::new()
        };
        scratch.write(
            "tests/test_shop.py",
            &format!(
                "import pytest\nfrom src.shop import total\n\ndef test_total():\n    {body}\n{good}"
            ),
        )?;
        let output = analyze_change(&scratch, LanguageId::Python)?;
        let finding = output
            .findings
            .iter()
            .find(|finding| finding.probe.location.line == 4)
            .ok_or_else(|| format!("no finding on the guard: {body}"))?;
        assert_eq!(finding.class, ripr::ExposureClass::Exposed, "{body}");
        assert_eq!(
            finding.headline_related_test().map(|row| row.name.as_str()),
            Some(expected),
            "{body}"
        );
    }
    Ok(())
}

/// #22157: a method of the same name on another class does not name its test.
#[cfg(feature = "lang-python")]
#[test]
fn python_second_assertion_must_call_the_owner_class() -> Result<(), String> {
    let scratch = Scratch::create()?;
    scratch.write(
        "src/score.py",
        "class Keeper:\n    def eligible(self, n):\n        if n >= 5:\n            return 1\n        return 0\n\nclass Joiner:\n    def eligible(self, n):\n        return 1\n",
    )?;
    scratch.write(
        "change.diff",
        "diff --git a/src/score.py b/src/score.py\n--- a/src/score.py\n+++ b/src/score.py\n@@ -3 +3 @@\n-        if n > 5:\n+        if n >= 5:\n",
    )?;
    for (setup, other, owner) in [
        ("pass", "Joiner()", "Keeper()"),
        ("k = Keeper(); j = Joiner()", "j", "k"),
        ("k = Keeper()\n    j = Joiner()", "j", "k"),
    ] {
        scratch.write(
            "tests/test_score.py",
            &format!(
                "from src.score import Joiner, Keeper\n\ndef test_a():\n    {setup}\n    assert {owner}.eligible(9) == 1\n    assert {other}.eligible(5) == 1\n\ndef test_good():\n    {setup}\n    assert {owner}.eligible(9) == 1\n    assert {owner}.eligible(5) == 1\n"
            ),
        )?;
        let output = analyze_change(&scratch, LanguageId::Python)?;
        let [finding] = output.findings.as_slice() else {
            return Err(format!("expected one finding: {setup}"));
        };
        assert_eq!(finding.class, ripr::ExposureClass::Exposed, "{setup}");
        assert_eq!(
            finding.headline_related_test().map(|row| row.name.as_str()),
            Some("test_good"),
            "{setup}"
        );
    }
    Ok(())
}

/// #22256: a same-named import from another module must not credit the changed
/// owner when the test imports the owner only under an alias.
#[cfg(feature = "lang-python")]
#[test]
fn python_foreign_bare_name_does_not_expose_aliased_owner() -> Result<(), String> {
    let scratch = Scratch::create()?;
    scratch.write("src/score.py", "def eligible(n):\n    return n > 10\n")?;
    scratch.write("src/other.py", "def eligible(n):\n    return n > 10\n")?;
    scratch.write(
        "change.diff",
        "diff --git a/src/score.py b/src/score.py\n--- a/src/score.py\n+++ b/src/score.py\n@@ -1,2 +1,2 @@\n def eligible(n):\n-    return n >= 10\n+    return n > 10\n",
    )?;
    scratch.write(
        "tests/test_score.py",
        "from src.score import eligible as real\nfrom src.other import eligible\n\n\
def test_a():\n    assert real(20) == True\n    assert eligible(10) == False\n",
    )?;
    let mut output = analyze_change(&scratch, LanguageId::Python)?;
    let [finding] = output.findings.as_slice() else {
        return Err(format!(
            "expected one finding, got {}",
            output.findings.len()
        ));
    };
    assert_eq!(
        finding.class,
        ripr::ExposureClass::WeaklyExposed,
        "{finding:?}"
    );
    Ok(())
}

/// #22157: a function of the same name from another module does not name its
/// test, while an alias or a star import of the owner does.
#[cfg(feature = "lang-python")]
#[test]
fn python_second_assertion_must_call_the_owner_module() -> Result<(), String> {
    let alias = "from src.score import eligible as real\n";
    for (imports, call, expected) in [
        (
            format!("{alias}from src.other import eligible\n"),
            "eligible",
            "test_good",
        ),
        (
            format!("{alias}from src.other import *\n"),
            "eligible",
            "test_good",
        ),
        (alias.to_owned(), "real", "test_a"),
        (
            "from src.score import *\nfrom src.score import eligible as real\n".to_owned(),
            "eligible",
            "test_a",
        ),
    ] {
        let mut other = format!(
            "{imports}\ndef test_a():\n    assert {call}(20) == True\n    assert real(20) == True\n    assert {call}(10) == True\n"
        );
        if expected == "test_good" {
            other.push_str(
                "\ndef test_good():\n    assert real(20) == True\n    assert real(10) == True\n",
            );
        }
        let far = "def test_far():\n    assert eligible(30) == True\n";
        let finding = python_boundary_finding(far, Some(&other))?;
        assert_eq!(
            finding.headline_related_test().map(|row| row.name.as_str()),
            Some(expected),
            "{other}"
        );
    }
    Ok(())
}
