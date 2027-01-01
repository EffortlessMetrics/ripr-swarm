//! Effect test adapters must execute a program before its assertions count.
#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    let path = root.join(path);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(path, text).map_err(|error| error.to_string())
}

impl Workspace {
    fn new(test: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-effect-registration-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let workspace = Self(root);
        write(
            &workspace.0,
            "ripr.toml",
            "[languages]\nenabled = ['typescript']\n",
        )?;
        write(
            &workspace.0,
            "package.json",
            r#"{"type":"module","devDependencies":{"@effect/vitest":"4.2.1","effect":"4.2.1","vitest":"5.1.2"}}"#,
        )?;
        write(
            &workspace.0,
            "src/value.ts",
            "export function value(n: number): number {\n  return n + 2;\n}\n",
        )?;
        write(
            &workspace.0,
            "test/value.test.ts",
            &format!("import {{ value }} from '../src/value';\n{test}\n"),
        )?;
        write(
            &workspace.0,
            "change.diff",
            "diff --git a/src/value.ts b/src/value.ts\n--- a/src/value.ts\n+++ b/src/value.ts\n@@ -1,3 +1,3 @@\n export function value(n: number): number {\n-  return n + 1;\n+  return n + 2;\n }\n",
        )?;
        Ok(workspace)
    }

    fn render(&self, format: &str) -> Result<String, String> {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--quiet", "--format", format, "--root"])
            .arg(&self.0)
            .arg("--diff")
            .arg(self.0.join("change.diff"))
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "ripr failed: {}\n{}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        String::from_utf8(output.stdout).map_err(|error| error.to_string())
    }

    fn finding(&self) -> Result<Value, String> {
        let report: Value =
            serde_json::from_str(&self.render("json")?).map_err(|error| error.to_string())?;
        let findings = report["findings"]
            .as_array()
            .ok_or_else(|| format!("missing findings: {report}"))?;
        assert_eq!(findings.len(), 1, "one changed owner: {report}");
        findings
            .first()
            .cloned()
            .ok_or_else(|| "missing finding".to_string())
    }
}

fn related(test: &str) -> Result<Vec<Value>, String> {
    let workspace = Workspace::new(test)?;
    let finding = workspace.finding()?;
    finding["related_tests"]
        .as_array()
        .cloned()
        .ok_or_else(|| format!("missing rows: {finding}"))
}

fn effect_workspace(test: &str) -> Result<Workspace, String> {
    let workspace = Workspace::new(test)?;
    write(
        &workspace.0,
        "src/value.ts",
        "import { Effect } from 'effect';\nexport function value() {\n  return Effect.succeed(42);\n}\n",
    )?;
    write(
        &workspace.0,
        "change.diff",
        "diff --git a/src/value.ts b/src/value.ts\n--- a/src/value.ts\n+++ b/src/value.ts\n@@ -1,4 +1,4 @@\n import { Effect } from 'effect';\n export function value() {\n-  return Effect.succeed(41);\n+  return Effect.succeed(42);\n }\n",
    )?;
    Ok(workspace)
}

fn assert_unresolved_oracle(row: &Value, finding: &Value) {
    // The shared related-test contract uses Unknown when no assertion is
    // selected. An unmodeled callback is not proof of assertion absence.
    assert_eq!(row["oracle_kind"], "unknown", "{finding}");
    assert_eq!(row["oracle_strength"], "unknown", "{finding}");
    assert_eq!(row["oracle"], "", "{finding}");
}

#[test]
fn enhanced_registration_identity_does_not_lend_execution_or_assertions() -> Result<(), String> {
    for (imports, registration) in [
        ("import { it } from '@effect/vitest';", "it.effect"),
        (
            "import { it as check } from '@effect/vitest';",
            "check.live",
        ),
        (
            "import * as tests from '@effect/vitest';",
            "tests.it.effect",
        ),
        ("import { effect as check } from '@effect/vitest';", "check"),
        ("import { it } from '@effect/vitest';", "it.scoped"),
        (
            "import { it } from '@effect/vitest';",
            "it.effect.each([1])",
        ),
    ] {
        let workspace = Workspace::new(&format!(
            "{imports}\nimport {{ expect }} from 'vitest';\nimport {{ Effect }} from 'effect';\n{registration}('retained', () => {{ expect(value(1)).toBe(3); return Effect.gen(function* () {{ expect(value(1)).toBe(3); }}); }});"
        ))?;
        let finding = workspace.finding()?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
        let rows = finding["related_tests"].as_array().ok_or("missing tests")?;
        assert_eq!(rows.len(), 1, "{registration}: {finding}");
        assert_eq!(rows[0]["name"], "retained", "{finding}");
        assert_unresolved_oracle(&rows[0], &finding);
        assert!(
            finding["assertion_texts"]
                .as_object()
                .is_some_and(|v| v.is_empty()),
            "{finding}"
        );
        assert!(
            finding["typescript_preview_card"]["static_limits"]
                .as_array()
                .is_some_and(|v| v
                    .iter()
                    .any(|v| v == "typescript_effect_execution_unresolved")),
            "{finding}"
        );
    }
    Ok(())
}

#[test]
fn active_property_and_expected_failure_tests_keep_identity_without_credit() -> Result<(), String> {
    for registration in [
        "it.effect.fails('retained', () => Effect.sync(() => expect(value(1)).toBe(3)));",
        "it.effect.prop('retained', [Schema.Literal(1)], ([n]) => Effect.sync(() => expect(value(n)).toBe(3)));",
    ] {
        let workspace = Workspace::new(&format!(
            "import {{ it }} from '@effect/vitest';\nimport {{ expect }} from 'vitest';\nimport {{ Effect, Schema }} from 'effect';\n{registration}"
        ))?;
        let finding = workspace.finding()?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
        let rows = finding["related_tests"].as_array().ok_or("missing tests")?;
        assert_eq!(rows.len(), 1, "{finding}");
        assert_eq!(rows[0]["name"], "retained", "{finding}");
        assert_unresolved_oracle(&rows[0], &finding);
    }
    Ok(())
}

#[test]
fn inactive_and_shadowed_enhanced_callbacks_supply_no_oracle() -> Result<(), String> {
    for registration in [
        "it.effect.skip('inactive', () => Effect.gen(function* () { expect(value(1)).toBe(3); }));",
        "it.effect.todo('inactive', () => Effect.gen(function* () { expect(value(1)).toBe(3); }));",
        "it.effect.skipIf(true)('inactive', () => Effect.gen(function* () { expect(value(1)).toBe(3); }));",
        "it.effect.runIf(false)('inactive', () => Effect.gen(function* () { expect(value(1)).toBe(3); }));",
        "it.effect = helper; it.effect('replaced', () => Effect.gen(function* () { expect(value(1)).toBe(3); }));",
        "describe('shadowed', () => { const it = helper; it.effect('shadowed', () => Effect.gen(function* () { expect(value(1)).toBe(3); })); });",
    ] {
        let rows = related(&format!(
            "import {{ it }} from '@effect/vitest';\nimport {{ expect, describe }} from 'vitest';\nimport {{ Effect }} from 'effect';\n{registration}"
        ))?;
        assert!(rows.is_empty(), "{registration}: {rows:?}");
    }
    Ok(())
}

#[test]
fn an_independent_ordinary_witness_survives_unresolved_enhanced_tests() -> Result<(), String> {
    let workspace = Workspace::new(
        "import { it as enhanced } from '@effect/vitest';\nimport { it, expect } from 'vitest';\nimport { Effect } from 'effect';\nenhanced.effect('discarded', () => Effect.succeed(value(1)));\nenhanced.effect.fails('inverted', () => Effect.sync(() => expect(value(1)).toBe(3)));\nit('exact', () => expect(value(1)).toBe(3));",
    )?;
    let finding = workspace.finding()?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    let rows = finding["related_tests"].as_array().ok_or("missing tests")?;
    assert_eq!(rows.len(), 3, "{finding}");
    for row in rows {
        if row["name"] == "exact" {
            assert_eq!(row["oracle_strength"], "strong", "{finding}");
        } else {
            assert_unresolved_oracle(row, &finding);
        }
    }
    assert_eq!(
        finding["typescript_preview_card"]["related_test"]["name"], "exact",
        "{finding}"
    );
    Ok(())
}

#[test]
fn layer_test_identity_keeps_unknown_setup_and_human_guidance_honest() -> Result<(), String> {
    for provider in ["Layer.empty", "Layer.fail('setup')", "Layer.die('setup')"] {
        let workspace = effect_workspace(&format!(
            "import {{ it }} from '@effect/vitest';\nimport {{ expect }} from 'vitest';\nimport {{ Effect, Layer }} from 'effect';\nit.layer({provider})('suite', (it) => {{ it.effect('value', () => Effect.gen(function* () {{ expect(yield* value()).toBe(41); }})); }});"
        ))?;
        let finding = workspace.finding()?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
        let rows = finding["related_tests"].as_array().ok_or("missing tests")?;
        assert_eq!(rows.len(), 1, "{finding}");
        assert_eq!(rows[0]["name"], "suite value", "{finding}");
        assert_unresolved_oracle(&rows[0], &finding);
        let human = workspace.render("human-full")?;
        for required in [
            "static_unknown",
            "typescript_effect_execution_unresolved",
            "no test repair is inferred from unresolved execution evidence",
        ] {
            assert!(
                human.contains(required),
                "{provider}: missing {required}: {human}"
            );
        }
        assert!(!human.contains("assert_eq!"), "{provider}: {human}");
    }
    Ok(())
}

#[test]
fn registration_limits_read_current_profile_and_resolution_metadata() -> Result<(), String> {
    let workspace = effect_workspace(
        "import { it } from '@effect/vitest';\nimport { expect } from 'vitest';\nimport { Effect } from 'effect';\nit.effect('retained', () => Effect.gen(function* () { expect(yield* value()).toBe(41); }));",
    )?;
    for (version, adapter, config, reason) in [
        (
            "3.0.0",
            "0.30.1",
            "export default {};",
            "effect_version_unresolved",
        ),
        (
            "4.2.1",
            "4.1.0",
            "export default {};",
            "effect_test_adapter_version_unresolved",
        ),
        (
            "4.2.1",
            "4.2.1",
            "export default { resolve: { alias: { effect: './fake.ts' } } };",
            "effect_import_remapped",
        ),
        (
            "4.2.1",
            "4.2.1",
            "export default { resolve: { alias: lookup() } };",
            "effect_resolution_config_unresolved",
        ),
        (
            "4.2.1",
            "4.2.1",
            "export default {};",
            "effect_test_registration_unresolved",
        ),
    ] {
        write(&workspace.0, "package.json", &serde_json::json!({"type":"module","dependencies":{"effect":version},"devDependencies":{"@effect/vitest":adapter,"vitest":"5.1.2"}}).to_string())?;
        write(&workspace.0, "vitest.config.ts", config)?;
        let finding = workspace.finding()?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
        let expected = format!("typescript_effect: {reason}");
        assert!(
            finding["evidence"]
                .as_array()
                .is_some_and(|lines| lines.iter().any(|line| line.as_str() == Some(&expected))),
            "{finding}"
        );
    }
    Ok(())
}

/// `@effect/vitest` runs under Vitest, so a file the Vitest config leaves out
/// (#17986) does not run even when it never names `vitest` itself: here `it`
/// and `expect` are Vitest's globals.
#[test]
fn adapter_file_left_out_by_the_vitest_config_earns_no_credit() -> Result<(), String> {
    let workspace = Workspace::new(
        "import { layer } from '@effect/vitest';\nit('exact', () => { expect(value(1)).toBe(3); });",
    )?;
    write(
        &workspace.0,
        "package.json",
        r#"{"type":"module","scripts":{"test":"vitest run"},"devDependencies":{"@effect/vitest":"4.2.1","effect":"4.2.1","vitest":"5.1.2"}}"#,
    )?;
    for (exclude, expected) in [("other/**", "exposed"), ("test/**", "static_unknown")] {
        write(
            &workspace.0,
            "vitest.config.ts",
            &format!("export default {{ test: {{ globals: true, exclude: ['{exclude}'] }} }};\n"),
        )?;
        let finding = workspace.finding()?;
        assert_eq!(finding["classification"], expected, "{exclude}: {finding}");
    }
    Ok(())
}

/// The adapter's own `it` and `expect` are Vitest's, so a plain test keeps its
/// credit in a file that also registers Effect tests.
#[test]
fn a_plain_test_from_the_adapter_keeps_credit_beside_an_effect_test() -> Result<(), String> {
    let workspace = Workspace::new(
        "import { it, expect } from '@effect/vitest';\nimport { Effect } from 'effect';\nit.effect('program', () => Effect.sync(() => expect(value(1)).toBe(3)));\nit('exact', () => expect(value(1)).toBe(3));",
    )?;
    let finding = workspace.finding()?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    assert_eq!(
        finding["typescript_preview_card"]["related_test"]["name"], "exact",
        "{finding}"
    );
    Ok(())
}

/// Writes `src/value.ts` as `new` and a one-line diff from `old` on `line`.
fn change_value(workspace: &Workspace, new: &str, line: usize, old: &str) -> Result<(), String> {
    write(&workspace.0, "src/value.ts", new)?;
    let mut body = String::new();
    for (index, text) in new.lines().enumerate() {
        if index + 1 == line {
            body.push_str(&format!("-{old}\n+{text}\n"));
        } else {
            body.push_str(&format!(" {text}\n"));
        }
    }
    let count = new.lines().count();
    write(
        &workspace.0,
        "change.diff",
        &format!(
            "diff --git a/src/value.ts b/src/value.ts\n--- a/src/value.ts\n+++ b/src/value.ts\n@@ -1,{count} +1,{count} @@\n{body}"
        ),
    )
}

fn names_effect_execution(finding: &Value) -> bool {
    finding
        .to_string()
        .contains("typescript_effect_execution_unresolved")
}

const ENHANCED_AND_PLAIN: &str = "import { it as enhanced } from '@effect/vitest';\nimport { it, expect } from 'vitest';\nimport { Effect } from 'effect';\n";

#[test]
fn another_static_limit_is_kept_beside_an_enhanced_test() -> Result<(), String> {
    let workspace = Workspace::new(
        "import { it } from '@effect/vitest';\nimport { Effect } from 'effect';\nit.effect('program', () => Effect.succeed(value('a', 1)));",
    )?;
    change_value(
        &workspace,
        "const table: Record<string, (n: number) => number> = { a: (n) => n };\nexport function value(key: string, n: number): number {\n  return table[key](n + 1);\n}\n",
        3,
        "  return table[key](n);",
    )?;
    let finding = workspace.finding()?;
    assert_eq!(
        finding["static_limit_kind"], "dynamic_dispatch",
        "{finding}"
    );
    assert!(!names_effect_execution(&finding), "{finding}");
    Ok(())
}

/// The default-parameter witness credits the ordinary test after the ladder, so
/// the Effect reading has to come after it.
#[test]
fn a_late_ordinary_witness_survives_an_enhanced_test() -> Result<(), String> {
    for enhanced in [
        "",
        "enhanced.effect('program', () => Effect.succeed(value(2)));\n",
    ] {
        let workspace = Workspace::new(&format!(
            "{ENHANCED_AND_PLAIN}{enhanced}it('omits', () => expect(value(2)).toBe(8));"
        ))?;
        change_value(
            &workspace,
            "export function value(x: number, n: number = 4): number {\n  return x * n;\n}\n",
            1,
            "export function value(x: number, n: number = 3): number {",
        )?;
        let finding = workspace.finding()?;
        assert_eq!(
            finding["classification"], "exposed",
            "{enhanced}: {finding}"
        );
        assert!(!names_effect_execution(&finding), "{finding}");
    }
    Ok(())
}

/// An enhanced test that reaches a private owner only through its exported
/// caller is not a trusted owner call, so it says nothing about that owner.
#[test]
fn an_enhanced_test_of_a_caller_is_not_read_as_a_test_of_the_owner() -> Result<(), String> {
    let workspace = Workspace::new(
        "import { it } from '@effect/vitest';\nimport { Effect } from 'effect';\nit.effect('program', () => Effect.succeed(value(1)));",
    )?;
    change_value(
        &workspace,
        "function helper(n: number): number {\n  return n + 2;\n}\nexport function value(n: number): number {\n  return helper(n);\n}\n",
        2,
        "  return n + 1;",
    )?;
    let finding = workspace.finding()?;
    assert_eq!(
        finding["related_tests"][0]["relation_reason"], "helper_owner_call",
        "{finding}"
    );
    assert!(!names_effect_execution(&finding), "{finding}");
    Ok(())
}

/// RIPR-SPEC-0243: a trusted enhanced test turns a weaker ordinary reading into
/// `static_unknown`.
#[test]
fn a_weak_ordinary_witness_reads_unknown_beside_an_enhanced_test() -> Result<(), String> {
    for (enhanced, expected) in [
        ("", "weakly_exposed"),
        (
            "enhanced.effect('program', () => Effect.succeed(value(1)));\n",
            "static_unknown",
        ),
    ] {
        let workspace = Workspace::new(&format!(
            "{ENHANCED_AND_PLAIN}{enhanced}it('weak', () => expect(value(1)).toBeDefined());"
        ))?;
        let finding = workspace.finding()?;
        assert_eq!(finding["classification"], expected, "{enhanced}: {finding}");
    }
    Ok(())
}
