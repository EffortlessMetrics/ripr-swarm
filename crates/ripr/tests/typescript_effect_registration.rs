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
        "import { it } from '@effect/vitest';\nit.effect('retained', () => value());",
    )?;
    for (version, adapter, config, reason) in [
        (
            "3.0.0",
            "0.30.1",
            "export default {};",
            "effect_test_adapter_version_unresolved",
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
    write(&workspace.0, "vitest.config.ts", "export default {};")?;
    let finding = workspace.finding()?;
    assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
    assert!(
        finding
            .to_string()
            .contains("effect_executed_value_unobserved"),
        "{finding}"
    );
    Ok(())
}

fn source_workspace(before: &str, after: &str, test: &str) -> Result<Workspace, String> {
    assert_ne!(before, after, "a real seeded edit is required");
    let before_lines: Vec<_> = before.lines().collect();
    let after_lines: Vec<_> = after.lines().collect();
    assert_eq!(before_lines.len(), after_lines.len(), "one-for-one edit");
    let workspace = Workspace::new(&format!(
        "import {{ it, expect }} from 'vitest';\nimport {{ Effect }} from 'effect';\n{test}"
    ))?;
    write(&workspace.0, "src/value.ts", after)?;
    let mut diff = format!(
        "diff --git a/src/value.ts b/src/value.ts\n--- a/src/value.ts\n+++ b/src/value.ts\n@@ -1,{} +1,{} @@\n",
        before_lines.len(),
        after_lines.len()
    );
    for (old, new) in before_lines.iter().zip(&after_lines) {
        if old == new {
            diff.push_str(&format!(" {old}\n"));
        } else {
            diff.push_str(&format!("-{old}\n+{new}\n"));
        }
    }
    write(&workspace.0, "change.diff", &diff)?;
    Ok(workspace)
}

fn predicate_workspace(test: &str) -> Result<Workspace, String> {
    let before = "import { Effect } from 'effect';\nexport function value(n: number) {\n  return Effect.sync(() => n >= 10 ? 'eligible' : 'blocked');\n}\n";
    source_workspace(before, &before.replace(">=", ">"), test)
}

#[test]
fn explicit_runners_observe_the_boundary_without_an_effect_test_adapter() -> Result<(), String> {
    for version in ["3.22.4", "4.2.1"] {
        for test in [
            "it('value', () => expect(Effect.runSync(value(10))).toBe('eligible'));",
            "it('value', async () => { const result = await Effect.runPromise(value(10)); expect(result).toBe('eligible'); });",
        ] {
            let workspace = predicate_workspace(test)?;
            write(&workspace.0, "package.json", &serde_json::json!({"type":"module","dependencies":{"effect":version},"devDependencies":{"vitest":"5.1.2"}}).to_string())?;
            let finding = workspace.finding()?;
            assert_eq!(finding["classification"], "exposed", "{version}: {finding}");
            assert!(
                finding
                    .to_string()
                    .contains("effect_executed_value_observed"),
                "{finding}"
            );
            assert_eq!(
                finding["related_tests"][0]["oracle_strength"], "strong",
                "{finding}"
            );
            assert_eq!(
                finding["typescript_preview_card"]["related_test"]["name"], "value",
                "{finding}"
            );
        }
    }
    for version in ["3.22.3", "4.2.0"] {
        let workspace = predicate_workspace(
            "it('value', () => expect(Effect.runSync(value(10))).toBe('eligible'));",
        )?;
        write(&workspace.0, "package.json", &serde_json::json!({"type":"module","dependencies":{"effect":version},"devDependencies":{"vitest":"5.1.2"}}).to_string())?;
        let finding = workspace.finding()?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
        assert!(
            finding.to_string().contains("effect_version_unresolved"),
            "{finding}"
        );
    }
    Ok(())
}

#[test]
fn returning_or_inspecting_a_program_does_not_execute_its_payload() -> Result<(), String> {
    for test in [
        "it('value', () => value(10));",
        "it('value', () => { expect(value(10)).toBeDefined(); });",
        "it('value', () => Effect.gen(function* () { expect(yield* value(10)).toBe('eligible'); }));",
    ] {
        let finding = predicate_workspace(test)?.finding()?;
        assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
        assert!(
            finding.to_string().contains("effect_program_not_executed"),
            "{finding}"
        );
    }
    Ok(())
}

#[test]
fn exact_oracles_keep_invocation_payload_and_whole_test_outcome_together() -> Result<(), String> {
    for (body, infection) in [
        ("expect(Effect.runSync(value(9))).toBe('blocked');", "no"),
        (
            "Effect.runSync(value(10)); expect(Effect.runSync(value(9))).toBe('blocked');",
            "yes",
        ),
        (
            "expect(Effect.runSync(value(9))).toBe('blocked'); Effect.runSync(value(10));",
            "yes",
        ),
    ] {
        let finding =
            predicate_workspace(&format!("it('value', () => {{ {body} }});"))?.finding()?;
        assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
        assert!(
            finding.to_string().contains(&format!(
                "typescript_infection: {infection} (effect_program)"
            )),
            "{finding}"
        );
    }
    for body in [
        "const result = Effect.runSync(value(10)); expect(result).toBe('neither'); expect(result).toBe('eligible');",
        "expect(Effect.runSync(value(10))).toBe('eligible'); expect(Effect.runSync(value(11))).toBe('blocked');",
    ] {
        let finding =
            predicate_workspace(&format!("it('value', () => {{ {body} }});"))?.finding()?;
        assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
        assert!(
            finding
                .to_string()
                .contains("effect_test_outcome_unchanged"),
            "{finding}"
        );
    }
    let control = predicate_workspace("it('value', () => { Effect.runSync(value(10)); expect(Effect.runSync(value(9))).toBe('blocked'); expect(Effect.runSync(value(10))).toBe('eligible'); });")?.finding()?;
    assert_eq!(control["classification"], "exposed", "{control}");
    Ok(())
}

#[test]
fn shadowed_effect_apis_and_unknown_inputs_withhold_runner_credit() -> Result<(), String> {
    for test in [
        "it('value', function Effect() { expect(Effect.runSync(value(10))).toBe('eligible'); });",
        "it('value', () => { Effect.runSync = replacement; expect(Effect.runSync(value(10))).toBe('eligible'); });",
        "it('value', () => expect(Effect.runSync(value(readInput()))).toBe('eligible'));",
    ] {
        let finding = predicate_workspace(test)?.finding()?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
    }
    let before = "import { Effect } from 'effect';\nexport const value = function Effect() { return Effect.succeed(41); };\n";
    let finding = source_workspace(
        before,
        &before.replace("41", "42"),
        "it('value', () => expect(Effect.runSync(value())).toBe(41));",
    )?
    .finding()?;
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    assert!(
        finding
            .to_string()
            .contains("effect_api_identity_unresolved"),
        "{finding}"
    );
    Ok(())
}

#[test]
fn existing_owner_insertions_cannot_invent_a_before_program() -> Result<(), String> {
    let workspace =
        predicate_workspace("it('value', () => expect(Effect.runSync(value())).toBe(1));")?;
    write(
        &workspace.0,
        "src/value.ts",
        "import { Effect } from 'effect';\nexport function value() {\n  return Effect.succeed(\n    1\n    + 0\n  );\n}\n",
    )?;
    write(
        &workspace.0,
        "change.diff",
        "diff --git a/src/value.ts b/src/value.ts\n--- a/src/value.ts\n+++ b/src/value.ts\n@@ -1,6 +1,7 @@\n import { Effect } from 'effect';\n export function value() {\n   return Effect.succeed(\n     1\n+    + 0\n   );\n }\n",
    )?;
    let finding = workspace.finding()?;
    assert_eq!(finding["probe"]["line"], 5, "{finding}");
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    assert!(
        finding
            .to_string()
            .contains("effect_before_program_unresolved"),
        "{finding}"
    );
    Ok(())
}
