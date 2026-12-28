//! RIPR-SPEC-0027 / #21930. An inserted return guard needs an asserted call that both enters
//! the guard and tells the two results apart. Exercise the real CLI and packet.

use super::rows;
use serde_json::Value;
use std::fs;

fn inspect(old: &str, new: &str, tail: &str, assertions: &str) -> Result<Vec<Value>, String> {
    inspect_after("", old, new, tail, assertions)
}

fn inspect_after(
    prefix: &str,
    old: &str,
    new: &str,
    tail: &str,
    assertions: &str,
) -> Result<Vec<Value>, String> {
    let head = format!("export function f(v: number) {{{prefix}");
    let body = if tail.is_empty() {
        "}\n".to_owned()
    } else {
        format!("  return {tail};\n}}\n")
    };
    let hunk = |prefix: char, lines: &str| {
        lines
            .lines()
            .map(|line| format!("{prefix}{line}\n"))
            .collect::<String>()
    };
    let diff = format!(
        "diff --git a/f.ts b/f.ts\n--- a/f.ts\n+++ b/f.ts\n@@ -1,{} +1,{} @@\n{}{}{}{}",
        body.lines().count() + head.lines().count() + old.lines().count(),
        body.lines().count() + head.lines().count() + new.lines().count(),
        hunk(' ', &head),
        hunk('-', old),
        hunk('+', new),
        hunk(' ', &body)
    );
    let mut test = "import { expect, test } from 'vitest';\nimport { f } from './f';\n".to_owned();
    for (i, body) in assertions.split("\n\n").enumerate() {
        test.push_str(&format!("test('check{i}', () => {{\n{body}\n}});\n"));
    }
    run_check(
        format!("{head}\n{new}\n{body}"),
        test,
        diff,
        head.lines().count() + 1,
    )
}

fn run_check(
    source: String,
    test: String,
    diff: String,
    first_line: usize,
) -> Result<Vec<Value>, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let root = dir.path();
    for (file, contents) in [
        (
            "ripr.toml",
            "[languages]\nenabled = ['typescript']\n".to_owned(),
        ),
        (
            "package.json",
            r#"{"type":"module","devDependencies":{"vitest":"*"}}"#.to_owned(),
        ),
        ("f.ts", source),
        ("f.test.ts", test),
        ("change.diff", diff),
    ] {
        fs::write(root.join(file), contents).map_err(|e| e.to_string())?;
    }
    let output = rows::run(
        root,
        &["check", "--format", "json", "--diff", "change.diff"],
    )?;
    let report: Value = serde_json::from_str(&output).map_err(|e| e.to_string())?;
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    assert_eq!(
        findings.first().ok_or("missing guard")?["probe"]["line"],
        first_line
    );
    let finding = &findings[0];
    let ready = finding["preview_actionability"]["repair_packet_ready"] == true;
    let withheld_exact = finding["classification"] == "weakly_exposed"
        && finding["missing_discriminators"][0]["value"].is_string()
        && finding["related_tests"].as_array().is_some_and(
            |rows| matches!(rows.as_slice(), [row] if row["oracle_strength"] == "strong"),
        );
    if ready || withheld_exact {
        let missing = finding["missing_discriminators"][0]["value"]
            .as_str()
            .ok_or("missing input")?;
        let id = finding["id"].as_str().ok_or("missing finding id")?;
        let text = rows::run(
            root,
            &["explain", "--format", "agent", "--diff", "change.diff", id],
        )?;
        if ready {
            assert!(text.contains(&format!("|missing={missing}|")), "{text}");
            assert!(
                text.contains("\nopen=preview-language evidence is advisory"),
                "{text}"
            );
            if let Some(returned) = findings.get(1)
                && returned["classification"] == "reachable_unrevealed"
            {
                let human = rows::run(
                    root,
                    &["check", "--format", "human", "--diff", "change.diff"],
                )?;
                assert!(human.contains(missing), "{human}");
                assert!(
                    returned["recommended_next_step"]
                        .as_str()
                        .is_some_and(|step| step.contains(missing))
                );
                assert!(returned["typescript_repair_packet"].is_null());
                assert_eq!(
                    returned["preview_actionability"]["repair_packet_ready"],
                    false
                );
            }
        } else {
            assert!(
                text.contains("\nstop=") && !text.contains("\nopen="),
                "{text}"
            );
        }
    }
    Ok(findings.clone())
}

fn added(condition: &str, arm: &str, tail: &str, assertions: &str) -> Result<Vec<Value>, String> {
    let guard = format!("  if ({condition}) {{\n    return {arm};\n  }}");
    let findings = inspect("", &guard, tail, assertions)?;
    assert_eq!(findings.len(), 2, "{condition}");
    assert_eq!(findings[1]["probe"]["line"], 3);
    Ok(findings)
}

fn advises(finding: &Value, input: i64) {
    let missing = format!("v == {input}");
    let shape = format!("expect(f({input})).toBe(expected)");
    assert_eq!(finding["classification"], "weakly_exposed");
    assert_eq!(finding["missing_discriminators"][0]["value"], missing);
    assert_eq!(
        finding["typescript_repair_packet"]["missing_discriminator"],
        missing
    );
    assert_eq!(
        finding["typescript_repair_packet"]["assertion_shape"],
        shape
    );
    assert_eq!(
        finding["preview_actionability"]["repair_packet_ready"],
        true
    );
    assert_eq!(
        finding["preview_actionability"]["authority_boundary"],
        "preview_advisory_only"
    );
    assert!(
        finding["preview_actionability"]["repair_route"]
            .as_str()
            .is_some_and(|route| route.contains(&shape))
    );
}

#[test]
fn an_input_at_a_strict_bound_cannot_witness_the_insertion() -> Result<(), String> {
    for (guard, assertion, witness) in [
        ("v < 0", "expect(f(50)).toBe(100);", -1),
        ("v < 0", "expect(f(0)).toBe(0);", -1),
        ("v > 100", "expect(f(100)).toBe(200);", 101),
        ("100 < v", "expect(f(100)).toBe(200);", 101),
        ("-3 > v", "expect(f(-3)).toBe(-6);", -4),
        ("v <= 0", "expect(f(0)).toBe(0);", -1),
    ] {
        let findings = added(guard, "0", "v * 2", assertion)?;
        advises(&findings[0], witness);
        assert_ne!(findings[1]["classification"], "exposed", "{guard}");
    }
    Ok(())
}

#[test]
fn actual_separating_calls_clear_both_findings() -> Result<(), String> {
    for (guard, assertion) in [
        ("v < 0", "expect(f(-1)).toBe(0);"),
        ("v < 0", "expect(f(-8)).toBe(-16);"),
        ("0 > v", "expect(f(-1)).toBe(0);"),
        ("v > 100", "expect(f(101)).toBe(0);"),
        ("100 <= v", "expect(f(100)).toBe(0);"),
        ("v <= 0", "expect(f(-1)).toBe(0);"),
    ] {
        for finding in added(guard, "0", "v * 2", assertion)? {
            assert_eq!(finding["classification"], "exposed", "{guard}: {assertion}");
            assert!(finding["typescript_repair_packet"].is_null());
        }
    }
    Ok(())
}

#[test]
fn guard_entry_alone_does_not_prove_output_change() -> Result<(), String> {
    for tail in ["v + 1", "v === -1 ? 0 : v * 2"] {
        let equal = added("v < 0", "0", tail, "expect(f(-1)).toBe(0);")?;
        if tail == "v + 1" {
            advises(&equal[0], -2);
        } else {
            // The module gate for a conditional return still withholds the packet.
            assert_eq!(equal[0]["classification"], "weakly_exposed");
            assert_eq!(equal[0]["missing_discriminators"][0]["value"], "v == -2");
            assert_eq!(
                equal[0]["preview_actionability"]["repair_packet_ready"],
                false
            );
            assert!(equal[0]["typescript_repair_packet"].is_null());
        }
        assert_ne!(equal[1]["classification"], "exposed");
        for finding in added("v < 0", "0", tail, "expect(f(-2)).toBe(0);")? {
            assert_eq!(finding["classification"], "exposed");
        }
    }
    Ok(())
}

#[test]
fn existing_comparison_edits_keep_their_own_witness() -> Result<(), String> {
    for (old, new, input) in [("v >= 10", "v >= 11", 10), ("v <= 1", "v < 1", 1)] {
        let guard = |test: &str| format!("  if ({test}) return 0;");
        let check = |v: i64| {
            inspect(
                &guard(old),
                &guard(new),
                "v * 2",
                &format!("expect(f({v})).toBe({});", v * 2),
            )
        };
        assert_eq!(check(input)?[0]["classification"], "exposed");
        advises(&check(input + 1)?[0], input);
    }
    Ok(())
}

#[test]
fn an_unproved_split_supplies_no_missing_value_or_ready_packet() -> Result<(), String> {
    for (condition, tail, input) in [
        ("v < 0", "0", "-1"),
        ("v < 0", "-0", "-1"),
        ("v < 0", "1e308 * 2", "-1"),
        ("v < LIMIT", "v * 2", "-1"),
        ("v < 2 + 3", "v * 2", "1"),
        ("v < 0 && v > -5", "v * 2", "-1"),
        ("!(v < 0)", "v * 2", "1"),
        ("v < 1e999", "v * 2", "1"),
        ("v < NaN", "v * 2", "0"),
        ("v < 10n", "v * 2", "0"),
        ("v < '0'", "v * 2", "0"),
        ("'0' > v", "v * 2", "0"),
        ("v > 9007199254740991", "v", "9007199254740991"),
        ("v < -9007199254740991", "v", "-9007199254740992"),
        ("v > 9007199254740992", "v", "9007199254740993"),
    ] {
        let assertion = format!("expect(f({input})).toBe(0);");
        for finding in added(condition, "0", tail, &assertion)? {
            assert_ne!(finding["classification"], "exposed", "{condition}, {tail}");
            assert_eq!(
                finding["missing_discriminators"],
                serde_json::json!([]),
                "{condition}, {tail}"
            );
            assert_eq!(
                finding["preview_actionability"]["repair_packet_ready"],
                false
            );
            assert!(finding["typescript_repair_packet"].is_null());
        }
    }
    Ok(())
}

#[test]
fn the_observed_call_and_the_expected_value_belong_to_the_same_assertion() -> Result<(), String> {
    for test in [
        "expect(f(-1)).toBe(99);",
        "f(-1);\nexpect(f(0)).toBe(0);",
        "expect(f(-1)).toBe(f(-1));",
        "expect(f(-1) <= 0).toBe(true);",
        "expect(f(-1)).toBeDefined();",
        "expect(f('-1' as any)).toBe(0);",
        "try {} catch { expect(f(-1)).toBe(0); }",
        "switch (false) { case true: expect(f(-1)).toBe(0); }",
        "const flag = false; if (flag) { expect(f(-1)).toBe(0); }",
        "expect(f(0)).toBe(0); for (let i = 0; i < 0; i++) { expect(f(-1)).toBe(0); }",
        "expect(f(0)).toBe(1); expect(f(-1)).toBe(0);",
        r"const \u0066 = () => 0; expect(f(-1)).toBe(0);",
    ] {
        for finding in added("v < 0", "0", "v * 2", test)? {
            assert_ne!(finding["classification"], "exposed", "{test}");
        }
    }
    for test in [
        "expect(f(-1)).toBe(0);\nexpect(f(0)).toBe(0);",
        "expect(f(0)).toBe(0);\nexpect(f(-1)).toBe(0);",
    ] {
        for finding in added("v < 0", "0", "v * 2", test)? {
            assert_eq!(finding["classification"], "exposed", "{test}");
            assert!(finding["evidence"].as_array().is_some_and(|evidence| {
                evidence
                    .iter()
                    .any(|line| line == "typescript_oracle_observed: f(-1)")
            }));
        }
    }
    Ok(())
}

#[test]
fn an_earlier_return_can_intercept_the_suggested_call() -> Result<(), String> {
    let findings = inspect_after(
        "\n  if (v === -1) return 7;",
        "",
        "  if (v < 0) {\n    return 0;\n  }",
        "v * 2",
        "expect(f(-1)).toBe(7);",
    )?;
    assert_eq!(findings.len(), 2);
    for finding in findings {
        assert_ne!(finding["classification"], "exposed");
        assert_eq!(finding["missing_discriminators"], serde_json::json!([]));
        assert!(finding["typescript_repair_packet"].is_null());
    }
    Ok(())
}

#[test]
fn actual_inputs_are_independent_of_the_integer_examples() -> Result<(), String> {
    for (condition, tail, input) in [
        ("v < 0", "v < -2 ? v : 0", "-3"),
        ("v < 0.5", "v * 2", "0.25"),
        ("v > 9007199254740990", "v", "9007199254740991"),
    ] {
        for finding in added(
            condition,
            "0",
            tail,
            &format!("expect(f({input})).toBe(0);"),
        )? {
            assert_eq!(finding["classification"], "exposed", "{condition}");
        }
    }
    Ok(())
}

#[test]
fn a_fallthrough_added_with_the_guard_is_not_the_old_result() -> Result<(), String> {
    // Before this insertion f returned undefined. An expectation of -2
    // fails both before and after even though the new tail would give -2.
    let findings = inspect(
        "",
        "  if (v < 0) return 0; return v * 2;",
        "",
        "expect(f(-1)).toBe(-2);",
    )?;
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["classification"], "infection_unknown");
    assert_eq!(findings[0]["missing_discriminators"], serde_json::json!([]));
    assert!(findings[0]["typescript_repair_packet"].is_null());
    Ok(())
}

#[test]
fn multiline_and_ambiguous_insertions_do_not_credit_the_strict_bound() -> Result<(), String> {
    for change in [
        "  if (\n    v > 100\n  ) return 0;",
        "  if (v > 100) return 0;\n  if (v < 0) return 0;",
        "  if (v > 100) {\n    console.log(v);\n    return 0;\n  }",
        "  if (v > 100) {\n    return (\n      0\n    );\n  }",
        "  if (v > 100) return 0;\n  else",
        "  if (v > 100) { { return 0; } }",
        "  if (v > 100) {\n    if (v > 101) return 0;\n  }",
        "  if (v > 100) {\n    try { return 0; } finally {}\n  }",
    ] {
        for finding in inspect("", change, "v * 2", "expect(f(100)).toBe(200);")? {
            assert_ne!(finding["classification"], "exposed", "{change}");
            assert!(
                finding["missing_discriminators"]
                    .as_array()
                    .is_some_and(|facts| facts.iter().all(|fact| fact["value"] == "v == 101"))
            );
        }
    }
    Ok(())
}

#[test]
fn a_later_observer_heads_the_card_and_retains_the_earlier_row() -> Result<(), String> {
    let checks = "expect(f(0)).toBe(0);\n\nexpect(f(-1)).toBe(0);\n\nexpect(f(2)).toBe(4);";
    for finding in added("v < 0", "0", "v * 2", checks)? {
        assert_eq!(finding["classification"], "exposed");
        let rows = finding["related_tests"]
            .as_array()
            .ok_or("missing test rows")?;
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["name"], "check1");
        assert_eq!(rows[1]["name"], "check0");
        assert_eq!(rows[2]["name"], "check2");
        let evidence = finding["evidence"].as_array().ok_or("missing observer")?;
        assert!(
            evidence
                .iter()
                .any(|line| line == "related_test_observer: f.test.ts:6")
        );
        assert!(
            evidence
                .iter()
                .any(|line| line == "typescript_oracle_evidence_ref: f.test.ts:7")
        );
        assert!(
            !evidence
                .iter()
                .filter_map(Value::as_str)
                .any(|line| line.starts_with("typescript_repair_") && line.contains("f(2)"))
        );
    }
    Ok(())
}

#[test]
fn independent_edits_preserve_the_inserted_guard_evidence() -> Result<(), String> {
    for (tail, input) in [("v * 2", 0), ("0", -1)] {
        let head = "export function f(v: number) {";
        let guard = "  if (v < 0) return 0;";
        let source = format!("{head}\n{guard}\n  return {tail};\n}}\nexport const x = 2;\n");
        let test = format!(
            "import {{ expect, test }} from 'vitest';\nimport {{ f }} from './f';\ntest('check', () => {{ expect(f({input})).toBe(0); }});\n"
        );
        let diff = format!(
            "diff --git a/f.ts b/f.ts\n--- a/f.ts\n+++ b/f.ts\n@@ -1,4 +1,5 @@\n {head}\n+{guard}\n   return {tail};\n }}\n-export const x = 1;\n+export const x = 2;\n"
        );
        let findings = run_check(source, test, diff, 2)?;
        if tail == "0" {
            assert_ne!(findings[0]["classification"], "exposed");
            assert_eq!(findings[0]["missing_discriminators"], serde_json::json!([]));
            assert!(findings[0]["typescript_repair_packet"].is_null());
        } else {
            advises(&findings[0], -1);
        }
    }
    Ok(())
}

#[test]
fn a_direct_default_import_can_observe_the_changed_result() -> Result<(), String> {
    for (binding, local, valid) in [
        ("f", "f", true),
        ("renamed", "renamed", true),
        ("{ f }", "f", false),
    ] {
        let head = "export default function f(v: number) {";
        let guard = "  if (v < 0) return 0;";
        let source = format!("{head}\n{guard}\n  return v * 2;\n}}\n");
        let test = format!(
            "import {{ expect, test }} from 'vitest';\nimport {binding} from './f';\ntest('check', () => {{ expect({local}(-1)).toBe(0); }});\n"
        );
        let diff = format!(
            "diff --git a/f.ts b/f.ts\n--- a/f.ts\n+++ b/f.ts\n@@ -1,3 +1,4 @@\n {head}\n+{guard}\n   return v * 2;\n }}\n"
        );
        let findings = run_check(source, test, diff, 2)?;
        assert_eq!(
            findings[0]["classification"] == "exposed",
            valid,
            "{binding}"
        );
        assert!(findings[0]["typescript_repair_packet"].is_null());
    }
    Ok(())
}

#[test]
fn a_blank_or_comment_is_not_an_existing_guard() -> Result<(), String> {
    for old in ["  ", "  // handle negatives", "  /* handle negatives */"] {
        let findings = inspect(
            old,
            "  if (v < 0) return 0;",
            "v * 2",
            "expect(f(0)).toBe(0);",
        )?;
        advises(&findings[0], -1);
        let hit = inspect(
            old,
            "  if (v < 0) return 0;",
            "v * 2",
            "expect(f(-1)).toBe(0);",
        )?;
        assert_eq!(hit[0]["classification"], "exposed");
    }
    Ok(())
}

#[test]
fn a_redirected_export_is_not_evidence_of_the_old_result() -> Result<(), String> {
    for (import, old, new) in [
        ("f", "export default zero;", "export default f;"),
        ("{ f }", "export { zero as f };", "export { f };"),
    ] {
        let head = "function f(v: number) {";
        let guard = "  if (v < 0) return 0;";
        let sibling = "function zero(v: number) { return 0; }";
        let source = format!("{head}\n{guard}\n  return v * 2;\n}}\n{sibling}\n{new}\n");
        let test = format!(
            "import {{ expect, test }} from 'vitest';\nimport {import} from './f';\ntest('check', () => {{ expect(f(-1)).toBe(0); }});\n"
        );
        let diff = format!(
            "diff --git a/f.ts b/f.ts\n--- a/f.ts\n+++ b/f.ts\n@@ -1,5 +1,6 @@\n {head}\n+{guard}\n   return v * 2;\n }}\n {sibling}\n-{old}\n+{new}\n"
        );
        let findings = run_check(source, test, diff, 2)?;
        assert_ne!(findings[0]["classification"], "exposed");
        assert_eq!(findings[0]["missing_discriminators"], serde_json::json!([]));
        assert!(findings[0]["typescript_repair_packet"].is_null());
    }
    Ok(())
}

#[test]
fn unsupported_methods_do_not_fall_back_to_guard_boundary_credit() -> Result<(), String> {
    for (head, binding, receiver) in [
        ("export class C {", "C", "new C()"),
        ("export const c = {", "c", "c"),
    ] {
        let prefix = format!("{head}\n  f(v: number) {{");
        let guard = "    if (v < 0) {\n      return 0;\n    }";
        let source = format!("{prefix}\n{guard}\n    return v * 2;\n  }}\n}}\n");
        let test = format!(
            "import {{ expect, test }} from 'vitest';\nimport {{ {binding} }} from './f';\ntest('check', () => {{ expect({receiver}.f(0)).toBe(0); }});\n"
        );
        let diff = format!(
            "diff --git a/f.ts b/f.ts\n--- a/f.ts\n+++ b/f.ts\n@@ -1,5 +1,8 @@\n {head}\n   f(v: number) {{\n+    if (v < 0) {{\n+      return 0;\n+    }}\n     return v * 2;\n   }}\n }}\n"
        );
        let findings = run_check(source, test, diff, 3)?;
        assert_eq!(findings.len(), 2);
        for finding in findings {
            assert_ne!(finding["classification"], "exposed");
            assert_eq!(finding["missing_discriminators"], serde_json::json!([]));
            assert!(finding["typescript_repair_packet"].is_null());
        }
    }
    Ok(())
}

#[test]
fn an_unconfirmed_existing_check_is_not_a_missing_example() -> Result<(), String> {
    for (binding, body) in [
        ("* as api", "expect(api.f(-1)).toBe(0);"),
        ("{ f }", "const n = 1; expect(f(-1)).toBe(0);"),
        ("{ f }", "expect(f(-1)).toBe(-2); const n = 1;"),
    ] {
        let head = "export function f(v: number) {";
        let guard = "  if (v < 0) return 0;";
        let source = format!("{head}\n{guard}\n  return v * 2;\n}}\n");
        let test = format!(
            "import {{ expect, test }} from 'vitest';\nimport {binding} from './f';\ntest('check', () => {{ {body} }});\n"
        );
        let diff = format!(
            "diff --git a/f.ts b/f.ts\n--- a/f.ts\n+++ b/f.ts\n@@ -1,3 +1,4 @@\n {head}\n+{guard}\n   return v * 2;\n }}\n"
        );
        let findings = run_check(source, test, diff, 2)?;
        assert_eq!(findings[0]["classification"], "infection_unknown", "{body}");
        assert_eq!(findings[0]["missing_discriminators"], serde_json::json!([]));
        assert!(findings[0]["typescript_repair_packet"].is_null());
    }
    Ok(())
}

#[test]
fn grouping_and_signs_preserve_the_checked_numeric_value() -> Result<(), String> {
    for test in [
        "expect(f((-1))).toBe(0);",
        "expect((f(-1))).toBe(0);",
        "expect(f(- 1)).toBe(+0);",
        "expect(f(-1 as number)).toBe(0e0);",
    ] {
        for finding in added("v < 0", "0", "v * 2", test)? {
            assert_eq!(finding["classification"], "exposed", "{test}");
            assert_eq!(finding["missing_discriminators"], serde_json::json!([]));
            assert!(finding["typescript_repair_packet"].is_null());
        }
    }
    Ok(())
}

#[test]
fn a_check_of_another_import_does_not_supply_this_example() -> Result<(), String> {
    let head = "export function f(v: number) {";
    let guard = "  if (v < 0) return 0;";
    let sibling = "export function g(v: number) { return 0; }";
    let source = format!("{head}\n{guard}\n  return v * 2;\n}}\n{sibling}\n");
    let test = "import { expect, test } from 'vitest';\nimport { f, g } from './f';\ntest('check', () => { expect(f(0)).toBe(0); expect(g(-1)).toBe(0); });\n";
    let diff = format!(
        "diff --git a/f.ts b/f.ts\n--- a/f.ts\n+++ b/f.ts\n@@ -1,4 +1,5 @@\n {head}\n+{guard}\n   return v * 2;\n }}\n {sibling}\n"
    );
    let findings = run_check(source, test.to_owned(), diff, 2)?;
    advises(&findings[0], -1);
    Ok(())
}

#[test]
fn an_existing_check_with_a_refused_expected_value_is_not_a_missing_input() -> Result<(), String> {
    // #7647 keeps grouped expected operands unresolved. A literal that
    // fails both versions also cannot prove a changed outcome.
    for test in [
        "expect(f(0)).toBe(999); expect(f(-8)).toBe(0);",
        "expect(f(0)).toBe(999); expect(f(-8)).toBe(-16);",
        "expect(f(-1)).toBe((0));",
        "expect(f(-1)).toBe(0 as number);",
        "expect(f(-1)).toBe(99);",
    ] {
        for finding in added("v < 0", "0", "v * 2", test)? {
            assert_ne!(finding["classification"], "exposed", "{test}");
            assert_eq!(
                finding["missing_discriminators"],
                serde_json::json!([]),
                "{test}"
            );
            assert!(finding["typescript_repair_packet"].is_null(), "{test}");
        }
    }
    Ok(())
}

#[test]
fn a_stored_result_and_a_constant_input_are_scoped_to_their_own_check() -> Result<(), String> {
    for test in [
        "const r = f(-1); expect(r).toBe(0);",
        "const x = -1; expect(f(x)).toBe(0);",
        "const x = -1; const r = f(x); expect(r).toBe(0);",
        "const r = f(0); expect(r).toBe(0);\n\nconst r = f(-1); expect(r).toBe(0);",
    ] {
        for finding in added("v < 0", "0", "v * 2", test)? {
            assert_eq!(finding["classification"], "exposed", "{test}");
            assert!(
                finding["missing_discriminators"]
                    .as_array()
                    .is_some_and(Vec::is_empty)
            );
            assert!(finding["typescript_repair_packet"].is_null());
        }
    }
    for test in [
        "const r = f(0); expect(r).toBe(0);",
        "const x = -1; expect(f(x)).toBe(88);",
        "let r = f(-1); r = 0; expect(r).toBe(0);",
        "const r = f(-1) * 0; expect(r).toBe(0);",
        "const x = -1; const r = f(0); expect(r).toBe(0);",
        "const r = f(-1); expect(f(0)).toBe(0);",
        "const r = f(-1); expect(r).toBe(7);\n\nconst r = f(0); expect(r).toBe(0);",
        "const r = f(-1); const f = (n: number) => 0; expect(r).toBe(0);",
        "const expect = (_: number) => ({toBe: () => {}}); const r = f(-1); expect(r).toBe(0);",
    ] {
        for finding in added("v < 0", "0", "v * 2", test)? {
            assert_ne!(finding["classification"], "exposed", "{test}");
            assert!(finding["typescript_repair_packet"].is_null(), "{test}");
        }
    }
    Ok(())
}

fn inserted_test(head: &str, guard: &str, tail: &str, test: &str) -> Result<Vec<Value>, String> {
    let source = format!("{head}\n  if ({guard}) {{\n    return 0;\n  }}\n  return {tail};\n}}\n");
    let test = format!(
        "import {{ expect, it, beforeEach, beforeAll, assert }} from 'vitest';\nimport {{ f }} from './f';\n{test}\n"
    );
    let diff = format!(
        "diff --git a/f.ts b/f.ts\n--- a/f.ts\n+++ b/f.ts\n@@ -1,3 +1,6 @@\n {head}\n+  if ({guard}) {{\n+    return 0;\n+  }}\n   return {tail};\n }}\n"
    );
    run_check(source, test, diff, 2)
}

#[test]
fn an_unresolved_test_cannot_be_asked_to_repeat_its_assertion() -> Result<(), String> {
    for test in [
        "it('wrapped', () => { expect(String(f(-1))).toBe('0'); });",
        "it('loop', () => { for (const x of [-1]) expect(f(x)).toBe(0); });",
        "it('strict', () => { assert.strictEqual(f(-1), 0); });",
        "it.each([{x: -1}])('row', ({x}) => { expect(f(x)).toBe(0); });",
        "it('wrapped', () => { expect(f(-1) * 2).toBe(0); });",
        "it('zero', () => { expect(f(0)).toBe(0); });\nit('hidden', () => { expect(String(f(-1))).toBe('0'); });",
    ] {
        for finding in inserted_test("export function f(v: number) {", "v < 0", "v * 2", test)? {
            assert!(finding["typescript_repair_packet"].is_null(), "{test}");
            assert_eq!(
                finding["preview_actionability"]["repair_packet_ready"], false,
                "{test}"
            );
            assert_eq!(
                finding["missing_discriminators"],
                serde_json::json!([]),
                "{test}"
            );
        }
    }
    Ok(())
}

#[test]
fn an_existing_comparison_can_also_gain_braces() -> Result<(), String> {
    let findings = inspect(
        "  if (v > 10) return 1;",
        "  if (v > 11) {\n    return 1;\n  }",
        "0",
        "expect(f(11)).toBe(0);",
    )?;
    assert_eq!(findings[0]["classification"], "exposed");
    assert!(
        !serde_json::to_string(&findings)
            .map_err(|e| e.to_string())?
            .contains("new guarded return")
    );
    Ok(())
}

#[test]
fn an_array_length_guard_keeps_its_own_witness() -> Result<(), String> {
    let findings = inserted_test(
        "export function f(xs: number[]) {",
        "xs.length <= 0",
        "1",
        "it('empty', () => { expect(f([])).toBe(0); });",
    )?;
    assert_eq!(findings.len(), 2);
    for finding in findings {
        assert_eq!(finding["classification"], "exposed");
        assert!(finding["typescript_repair_packet"].is_null());
    }
    Ok(())
}

#[test]
fn setup_can_prevent_an_otherwise_direct_observation() -> Result<(), String> {
    for setup in [
        "import {aroundEach} from 'vitest'; aroundEach(async (run, ctx) => ctx.skip());",
        "import {aroundEach as wrap} from 'vitest'; wrap(() => {});",
        "import * as v from 'vitest'; v.aroundAll(() => { throw Error('stop'); });",
        "const id = 'vitest'; const {beforeEach: init} = await import(id); init(ctx => ctx.skip());",
        "const id = 'vitest'; const v = await import(id); const {beforeAll: init} = v; init(() => { throw Error(); });",
        "const {beforeEach: init} = await import('vitest'); init(ctx => ctx.skip());",
        "const v = await import('vitest'); const {beforeAll: init} = v; init(ctx => ctx.skip());",
        "beforeEach(ctx => ctx.skip());",
        "beforeEach(({skip}) => skip());",
        "beforeEach(async ctx => { ctx.skip(); });",
        "beforeAll(() => { throw Error('stop'); });",
        "import * as v from 'vitest'; const { beforeEach: hook } = v; hook(ctx => ctx.skip());",
        "import * as v from 'vitest'; let hook; ({beforeEach: hook} = v); hook(ctx => ctx.skip());",
        "import * as v from 'vitest'; const alias = v; const key = 'beforeEach'; alias[key](ctx => ctx.skip());",
        "import * as v from 'vitest'; const key = 'beforeEach'; v[key](ctx => ctx.skip());",
        "import * as v from 'vitest'; v[`beforeEach`](ctx => ctx.skip());",
        "import * as v from 'vitest'; Reflect.get(v, 'beforeEach')(ctx => ctx.skip());",
        "if (true) beforeEach(ctx => ctx.skip());",
        "const register = beforeEach; register(({skip: omit}) => omit());",
        "const clear = beforeEach(ctx => ctx.skip());",
        "import * as runner from 'vitest'; runner['beforeEach'](ctx => ctx.skip());",
    ] {
        for input in [-1, 0] {
            let test = format!("{setup}\nit('check', () => {{ expect(f({input})).toBe(0); }});");
            for finding in inserted_test("export function f(v: number) {", "v < 0", "v * 2", &test)?
            {
                assert_ne!(finding["classification"], "exposed", "{setup}");
                assert!(finding["typescript_repair_packet"].is_null(), "{setup}");
            }
        }
    }
    Ok(())
}

#[test]
fn preserving_an_existing_return_observation_still_requires_a_split() -> Result<(), String> {
    for (head, tail, import, call, callback) in [
        (
            "export function f(v:number, u:number) {",
            "  return v * u;\n}",
            "f",
            "f(X, 2)",
            "()",
        ),
        (
            "export function f(u:number, v:number) {",
            "  return v * u;\n}",
            "f",
            "f(2, X)",
            "()",
        ),
        (
            "export async function f(v:number) {",
            "  return v * 2;\n}",
            "f",
            "await f(X)",
            "async ()",
        ),
        (
            "export function f(v:number) {\n  const z = v * 2;",
            "  return z;\n}",
            "f",
            "f(X)",
            "()",
        ),
        (
            "function f(v:number) {",
            "  return v * 2;\n}\nexport {f};",
            "f",
            "f(X)",
            "()",
        ),
        (
            "export class C {\n  f(v:number) {",
            "    return v * 2;\n  }\n}",
            "C",
            "new C().f(X)",
            "()",
        ),
        (
            "export const obj = {\n  f(v:number) {",
            "    return v * 2;\n  }\n};",
            "obj",
            "obj.f(X)",
            "()",
        ),
    ] {
        let source = format!("{head}\n  if (v < 0) {{\n    return 0;\n  }}\n{tail}\n");
        let old_lines = head.lines().count() + tail.lines().count();
        let context = |s: &str| {
            s.lines()
                .map(|line| format!(" {line}\n"))
                .collect::<String>()
        };
        let diff = format!(
            "diff --git a/f.ts b/f.ts\n--- a/f.ts\n+++ b/f.ts\n@@ -1,{old_lines} +1,{} @@\n{}+  if (v < 0) {{\n+    return 0;\n+  }}\n{}",
            old_lines + 3,
            context(head),
            context(tail)
        );
        let imports = format!(
            "import {{ expect, test }} from 'vitest';\nimport {{ {import} }} from './f';\n"
        );
        let row = |name: &str, input: &str| {
            let value = call.replace('X', input);
            format!("test('{name}', {callback} => {{ expect({value}).toBe(0); }});\n")
        };
        let hit = row("hit", "-1");
        let miss = row("miss", "0");
        for (body, line) in [(format!("{hit}{miss}"), 3), (format!("{miss}{hit}"), 4)] {
            let findings = run_check(
                source.clone(),
                format!("{imports}{body}"),
                diff.clone(),
                head.lines().count() + 1,
            )?;
            assert_ne!(findings[0]["classification"], "exposed");
            assert_eq!(findings[1]["classification"], "exposed", "{head} {body}");
            let evidence = findings[1]["evidence"].as_array().ok_or("no evidence")?;
            let actual = call.replace('X', "-1");
            assert!(
                evidence
                    .iter()
                    .any(|v| v == &format!("typescript_oracle_observed: {actual}")),
                "{head} {evidence:?}"
            );
            assert!(
                evidence
                    .iter()
                    .any(|v| v == &format!("typescript_oracle_evidence_ref: f.test.ts:{line}"))
            );
            assert_eq!(findings[1]["related_tests"][0]["name"], "hit");
        }
        if import == "obj" {
            for edit in [
                "obj.f = () => 0;",
                "Object.assign(obj, {f: () => 0});",
                "Reflect.set(obj, 'f', () => 0);",
            ] {
                let findings = run_check(
                    source.clone(),
                    format!("{imports}{edit}\n{hit}"),
                    diff.clone(),
                    head.lines().count() + 1,
                )?;
                assert_ne!(findings[1]["classification"], "exposed", "{edit}");
            }
        }
        for (input, expected, split) in [
            ("-1", 0, true),
            ("0", 0, false),
            ("1", 2, false),
            ("-1", 99, false),
        ] {
            let actual = call.replace('X', input);
            let test = format!(
                "import {{ expect, test }} from 'vitest';\nimport {{ {import} }} from './f';\ntest('check', {callback} => {{ expect({actual}).toBe({expected}); }});\n"
            );
            let findings = run_check(source.clone(), test, diff.clone(), head.lines().count() + 1)?;
            assert_eq!(findings.len(), 2, "{actual}");
            assert_eq!(
                findings[1]["classification"] == "exposed",
                split,
                "{head}, {actual} == {expected}"
            );
            assert_ne!(findings[0]["classification"], "exposed", "{head}, {actual}");
            assert!(findings[0]["typescript_repair_packet"].is_null());
        }
    }
    Ok(())
}

#[test]
fn a_hook_in_another_suite_does_not_block_this_check() -> Result<(), String> {
    for setup in [
        "import * as v from 'vitest'; const { expect: other } = v;",
        "import * as v from 'vitest'; const other = v['expect'];",
        "import * as v from 'vitest'; describe('elsewhere', () => {\n const {beforeEach: hook} = v; hook(ctx => ctx.skip());\n});",
        "const id = 'vitest'; const { expect: other } = await import(id);",
        "const { expect: other } = await import('vitest');",
        "import {beforeEach as init} from 'vitest'; init(() => {});",
        "beforeEach(() => {});",
        "describe('other', () => {\n  beforeEach(ctx => ctx.skip());\n});",
    ] {
        let test = format!(
            "import {{describe}} from 'vitest';\n{setup}\nit('check', () => {{ expect(f(-1)).toBe(0); }});"
        );
        for finding in inserted_test("export function f(v: number) {", "v < 0", "v * 2", &test)? {
            assert_eq!(finding["classification"], "exposed", "{setup}");
        }
    }
    Ok(())
}

#[test]
fn an_unresolved_second_callee_could_be_an_alias_for_the_same_function() -> Result<(), String> {
    for (binding, call) in [
        ("import * as api from './f';", "api.f"),
        ("const g = f;", "g"),
        ("const g = f as (v: number) => number;", "g"),
        ("const api = { g: f };", "api.g"),
    ] {
        let test = format!(
            "{binding}\nit('check', () => {{ expect(f(0)).toBe(0); expect({call}(-1)).toBe(0); }});"
        );
        for finding in inserted_test("export function f(v: number) {", "v < 0", "v * 2", &test)? {
            assert!(finding["typescript_repair_packet"].is_null(), "{binding}");
            assert_eq!(
                finding["missing_discriminators"],
                serde_json::json!([]),
                "{binding}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_suggestion_must_be_new_across_the_whole_test_file() -> Result<(), String> {
    for (binding, expr) in [
        ("const g = f;", "g(-1)"),
        ("const r = f(-1);", "r"),
        ("const api = { f };", "api.f(-1)"),
        ("import * as api from './f';", "api.f(-1)"),
        ("import { g } from './other';", "g(-1)"),
    ] {
        let test = format!(
            "{binding}\nit('miss', () => {{ expect(f(0)).toBe(0); }});\nit('hit', () => {{ expect({expr}).toBe(0); }});"
        );
        for finding in inserted_test("export function f(v: number) {", "v < 0", "v * 2", &test)? {
            assert!(finding["typescript_repair_packet"].is_null(), "{binding}");
            assert_eq!(
                finding["missing_discriminators"],
                serde_json::json!([]),
                "{binding}"
            );
        }
    }
    for finding in added("v <= 0", "0", "v + 1", "expect(f(-0)).toBe(999);")? {
        assert_ne!(finding["classification"], "exposed");
        assert!(finding["typescript_repair_packet"].is_null());
        assert_eq!(finding["missing_discriminators"], serde_json::json!([]));
    }
    Ok(())
}

#[test]
fn the_independent_literal_reader_still_needs_a_live_assertion() -> Result<(), String> {
    for (arm, tail) in [
        ("'bad'", "'ok'"),
        ("false", "true"),
        ("null", "1"),
        ("undefined", "1"),
    ] {
        let hit = format!("expect(f(-1)).toBe({arm});");
        for (test, observed) in [
            (hit.clone(), true),
            (format!("expect(f(0)).toBe({tail});"), false),
            (format!("expect(f(0)).toBe('wrong'); {hit}"), false),
        ] {
            for finding in added("v < 0", arm, tail, &test)? {
                assert_eq!(finding["classification"] == "exposed", observed, "{test}");
                assert!(finding["typescript_repair_packet"].is_null());
            }
        }
    }
    Ok(())
}

#[test]
fn a_literal_observation_needs_a_reachable_guard_and_an_unshadowed_expected_value()
-> Result<(), String> {
    for (prefix, exposed) in [
        ("\n  const a = new Array(v);", false),
        ("\n  if (v === 0) return 'early';", true),
        ("\n  if (v < 0) return 'early';", false),
    ] {
        for finding in inspect_after(
            prefix,
            "",
            "  if (v < 0) {\n    return 'bad';\n  }",
            "'ok'",
            "expect(f(-1)).toBe('bad');",
        )? {
            assert_eq!(finding["classification"] == "exposed", exposed, "{prefix}");
            assert!(finding["typescript_repair_packet"].is_null());
        }
    }
    let source = "export function f(v: number) {\n  if (v < 0) {\n    return undefined;\n  }\n  return 1;\n}\n";
    let diff = "diff --git a/f.ts b/f.ts\n--- a/f.ts\n+++ b/f.ts\n@@ -1,3 +1,6 @@\n export function f(v: number) {\n+  if (v < 0) {\n+    return undefined;\n+  }\n   return 1;\n }\n";
    for (setup, exposed) in [
        ("const undefined = 'sentinel';", false),
        (
            "describe('other', () => { const undefined = 'sentinel'; });",
            true,
        ),
    ] {
        let test = format!(
            "import {{ test, expect, describe }} from 'vitest';\nimport {{ f }} from './f';\ndescribe('suite', () => {{ {setup} test('hit', () => {{ expect(f(-1)).toBe(undefined); }}); }});\n"
        );
        for finding in run_check(source.to_owned(), test, diff.to_owned(), 2)? {
            assert_eq!(finding["classification"] == "exposed", exposed, "{setup}");
            assert!(finding["typescript_repair_packet"].is_null());
        }
    }
    Ok(())
}
