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

    fn finding(&self) -> Result<Value, String> {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--quiet", "--format", "json", "--root"])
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
        let report: Value =
            serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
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
fn imported_effect_registrations_execute_returned_generators() -> Result<(), String> {
    for (imports, registration) in [
        (
            "import { it, expect } from '@effect/vitest'; import { Effect } from 'effect';",
            "it.effect",
        ),
        (
            "import { it as check, expect } from '@effect/vitest'; import { Effect } from 'effect';",
            "check.live",
        ),
        (
            "import { effect, expect } from '@effect/vitest'; import { Effect } from 'effect';",
            "effect",
        ),
        (
            "import * as tests from '@effect/vitest'; import { expect } from 'vitest'; import { Effect } from 'effect';",
            "tests.it.effect",
        ),
        (
            "import { it, expect } from '@effect/vitest'; import * as Effect from 'effect/Effect';",
            "it.effect.only",
        ),
    ] {
        let rows = related(&format!(
            "{imports}\n{registration}('executes', () => Effect.gen(function* () {{ expect(value(1)).toBe(3); }}));"
        ))?;
        assert_eq!(rows.len(), 1, "{registration}: {rows:?}");
        assert_eq!(rows[0]["name"], "executes", "{rows:?}");
        assert_eq!(
            rows[0]["oracle_strength"], "strong",
            "{registration}: {rows:?}"
        );
    }
    Ok(())
}

#[test]
fn ordinary_vitest_does_not_execute_a_returned_effect() -> Result<(), String> {
    for registration in ["it", "test"] {
        let rows = related(&format!(
            "import {{ it, test, expect }} from '@effect/vitest';\nimport {{ Effect }} from 'effect';\n{registration}('constructs', () => Effect.gen(function* () {{ expect(value(1)).toBe(3); }}));"
        ))?;
        assert!(
            rows.iter().all(|row| row["oracle_strength"] != "strong"),
            "{registration}: {rows:?}"
        );
    }
    Ok(())
}

#[test]
fn an_awaited_runner_executes_a_generator_inside_an_ordinary_test() -> Result<(), String> {
    let rows = related(
        "import { it, expect } from 'vitest';\nimport { Effect } from 'effect';\nit('runs', async () => { await Effect.runPromise(Effect.gen(function* () { expect(value(1)).toBe(3); })); });",
    )?;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["oracle_strength"], "strong", "{rows:?}");
    Ok(())
}

#[test]
fn unreturned_programs_and_unjoined_async_runners_donate_no_assertion() -> Result<(), String> {
    for body in [
        "Effect.gen(function* () { expect(value(1)).toBe(3); }); return Effect.succeed(0);",
        "Effect.runPromise(Effect.gen(function* () { expect(value(1)).toBe(3); })); return Effect.succeed(0);",
        "return Effect.gen(function* () { return Effect.sync(() => { expect(value(1)).toBe(3); }); });",
        "return Effect.runSyncExit(Effect.gen(function* () { expect(value(1)).toBe(3); }));",
    ] {
        let rows = related(&format!(
            "import {{ it, expect }} from '@effect/vitest';\nimport {{ Effect }} from 'effect';\nit.effect('no execution witness', () => {{ {body} }});"
        ))?;
        assert!(
            rows.iter().all(|row| row["oracle_strength"] != "strong"),
            "{body}: {rows:?}"
        );
    }
    Ok(())
}

#[test]
fn inactive_and_untrusted_registrations_donate_no_assertion() -> Result<(), String> {
    for declaration in [
        "it.effect.skip('inactive', () => Effect.gen(function* () { expect(value(1)).toBe(3); }));",
        "it.effect.fails('inverted', () => Effect.gen(function* () { expect(value(1)).toBe(3); }));",
        "it.effect.concurrent('unsupported', () => Effect.gen(function* () { expect(value(1)).toBe(3); }));",
        "describe('shadowed', () => { const it = helper; it.effect('shadowed', () => Effect.gen(function* () { expect(value(1)).toBe(3); })); });",
        "it.effect = helper; it.effect('replaced', () => Effect.gen(function* () { expect(value(1)).toBe(3); }));",
    ] {
        let rows = related(&format!(
            "import {{ it, describe, expect }} from '@effect/vitest';\nimport {{ Effect }} from 'effect';\n{declaration}"
        ))?;
        assert!(
            rows.iter().all(|row| row["oracle_strength"] != "strong"),
            "{declaration}: {rows:?}"
        );
    }
    Ok(())
}

#[test]
fn active_unmodeled_effect_registrations_remain_named_unknown() -> Result<(), String> {
    for (imports, declaration) in [
        (
            "import { it, expect } from '@effect/vitest';",
            "it.effect.fails('unmodeled', () => { expect(value(1)).toBe(3); return Effect.succeed(0); });",
        ),
        (
            "import { it, expect } from '@effect/vitest';",
            "it.effect.prop('unmodeled', [Schema.Literal(1)], ([n]) => Effect.map(Effect.succeed(value(n)), result => { expect(result).toBe(3); return true; }));",
        ),
        (
            "import { effect as check, expect } from '@effect/vitest';",
            "check.fails('unmodeled', () => Effect.gen(function* () { expect(value(1)).toBe(3); }));",
        ),
        (
            "import { it as check, expect } from '@effect/vitest';",
            "check.live.prop('unmodeled', [Schema.Literal(1)], ([n]) => Effect.map(Effect.succeed(value(n)), result => { expect(result).toBe(3); return true; }));",
        ),
        (
            "import * as tests from '@effect/vitest'; import { expect } from 'vitest';",
            "tests.it.effect.prop('unmodeled', [Schema.Literal(1)], ([n]) => Effect.map(Effect.succeed(value(n)), result => { expect(result).toBe(3); return true; }));",
        ),
    ] {
        let workspace = Workspace::new(&format!(
            "{imports}\nimport {{ Effect, Schema }} from 'effect';\n{declaration}"
        ))?;
        // The stored extraction must retain the same real registration on a
        // warm run; it must never restore the old empty test set.
        for run in ["cold", "warm"] {
            let finding = workspace.finding()?;
            assert_eq!(
                finding["classification"], "static_unknown",
                "{declaration} / {run}: {finding}"
            );
            assert!(
                finding["evidence"].as_array().is_some_and(|lines| lines
                    .iter()
                    .any(|line| line.as_str() == Some("typescript_effect_execution: unresolved"))),
                "{declaration} / {run}: {finding}"
            );
            let rows = finding["related_tests"]
                .as_array()
                .ok_or("missing related tests")?;
            assert_eq!(rows.len(), 1, "{declaration} / {run}: {finding}");
            assert_eq!(rows[0]["name"], "unmodeled", "{finding}");
            assert_unresolved_oracle(&rows[0], &finding);
            assert!(
                finding["assertion_texts"]
                    .as_object()
                    .is_some_and(|texts| texts.is_empty()),
                "unmodeled callback assertions must not be admitted: {finding}"
            );
        }
    }
    Ok(())
}

#[test]
fn inactive_effect_registrations_do_not_become_unresolved_test_rows() -> Result<(), String> {
    for callee in [
        "it.effect.skip",
        "it.effect.todo",
        "it.effect.skipIf(true)",
        "it.effect.runIf(false)",
    ] {
        let workspace = Workspace::new(&format!(
            "import {{ it, expect }} from '@effect/vitest';\nimport {{ Effect }} from 'effect';\n{callee}('inactive', () => Effect.gen(function* () {{ expect(value(1)).toBe(3); }}));"
        ))?;
        let finding = workspace.finding()?;
        assert_eq!(
            finding["classification"], "no_static_path",
            "{callee}: {finding}"
        );
        assert!(
            finding["related_tests"]
                .as_array()
                .is_some_and(|rows| rows.is_empty()),
            "{callee}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn unmodeled_effect_registrations_keep_import_identity_fences() -> Result<(), String> {
    for declaration in [
        "it.effect.prop = helper; it.effect.prop('replaced', [Schema.Literal(1)], ([n]) => Effect.succeed(value(n)));",
        "it.effect.fails = helper; it.effect.fails('replaced', () => Effect.succeed(value(1)));",
        "describe('shadowed', () => { const it = helper; it.effect.prop('shadowed', [Schema.Literal(1)], ([n]) => Effect.succeed(value(n))); });",
        "describe('shadowed', () => { const it = helper; it.effect.fails('shadowed', () => Effect.succeed(value(1))); });",
    ] {
        let rows = related(&format!(
            "import {{ it, describe }} from '@effect/vitest';\nimport {{ Effect, Schema }} from 'effect';\n{declaration}"
        ))?;
        assert!(rows.is_empty(), "{declaration}: {rows:?}");
    }
    Ok(())
}

#[test]
fn unresolved_effect_registration_keeps_a_separate_exact_test_witness() -> Result<(), String> {
    let workspace = Workspace::new(
        "import { it, expect } from '@effect/vitest';\nimport { Effect, Schema } from 'effect';\nit.effect.prop('unmodeled', [Schema.Literal(1)], ([n]) => Effect.map(Effect.succeed(value(n)), result => { expect(result).toBe(3); return true; }));\nit('exact', () => { expect(value(1)).toBe(3); });",
    )?;
    write(
        &workspace.0,
        "src/value.ts",
        "export function value(_n: number): number {\n  return 3;\n}\n",
    )?;
    write(
        &workspace.0,
        "change.diff",
        "diff --git a/src/value.ts b/src/value.ts\n--- a/src/value.ts\n+++ b/src/value.ts\n@@ -1,3 +1,3 @@\n export function value(_n: number): number {\n-  return 2;\n+  return 3;\n }\n",
    )?;
    let finding = workspace.finding()?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    let rows = finding["related_tests"]
        .as_array()
        .ok_or("missing related tests")?;
    let unknown = rows
        .iter()
        .find(|row| row["name"] == "unmodeled")
        .ok_or("missing unmodeled registration")?;
    assert_unresolved_oracle(unknown, &finding);
    assert!(
        rows.iter()
            .any(|row| row["name"] == "exact" && row["oracle_strength"] == "strong"),
        "{finding}"
    );
    Ok(())
}

#[test]
fn imported_layer_callback_supplies_its_enhanced_tester() -> Result<(), String> {
    for (layer_import, provider) in [
        ("import { Layer } from 'effect';", "Layer.empty"),
        ("import { Layer as L } from 'effect';", "L.empty"),
        ("import * as Layer from 'effect/Layer';", "Layer.empty"),
        ("import * as Library from 'effect';", "Library.Layer.empty"),
    ] {
        let rows = related(&format!(
            "import {{ it, expect }} from '@effect/vitest';\nimport {{ Effect }} from 'effect';\n{layer_import}\nit.layer({provider})('service', (it) => {{ it.effect('value', () => Effect.gen(function* () {{ expect(value(1)).toBe(3); }})); }});"
        ))?;
        assert_eq!(rows.len(), 1, "{provider}: {rows:?}");
        assert_eq!(rows[0]["name"], "service value", "{rows:?}");
        assert_eq!(rows[0]["oracle_strength"], "strong", "{rows:?}");
    }
    Ok(())
}

#[test]
fn unproved_layer_setup_retains_test_identity_without_execution_credit() -> Result<(), String> {
    for provider in ["Layer.fail('setup')", "Layer.die('setup')", "provider"] {
        let workspace = effect_workspace(&format!(
            "import {{ it, expect }} from '@effect/vitest';\nimport {{ Effect, Layer }} from 'effect';\nconst provider = Layer.empty;\nit.layer({provider})('suite', (it) => {{ it.effect('value', () => Effect.gen(function* () {{ expect(yield* value()).toBe(41); }})); }});"
        ))?;
        for run in ["cold", "warm"] {
            let finding = workspace.finding()?;
            assert_eq!(
                finding["classification"], "static_unknown",
                "{provider} / {run}: {finding}"
            );
            assert!(
                finding["evidence"].as_array().is_some_and(|lines| lines
                    .iter()
                    .any(|line| line.as_str() == Some("typescript_effect_execution: unresolved"))),
                "{provider} / {run}: {finding}"
            );
            let rows = finding["related_tests"]
                .as_array()
                .ok_or("missing layer test rows")?;
            assert_eq!(rows.len(), 1, "{provider} / {run}: {finding}");
            assert_eq!(rows[0]["name"], "suite value", "{finding}");
            assert_unresolved_oracle(&rows[0], &finding);
            assert!(
                finding["assertion_texts"]
                    .as_object()
                    .is_some_and(|texts| texts.is_empty()),
                "unproved layer must not donate assertions: {finding}"
            );
        }
    }
    let workspace = effect_workspace(
        "import { it, expect } from '@effect/vitest';\nimport { Effect, Layer } from 'effect';\nit.layer(Layer.empty)('suite', (it) => { it.effect('value', () => Effect.gen(function* () { expect(yield* value()).toBe(41); })); });",
    )?;
    let finding = workspace.finding()?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    Ok(())
}

#[test]
fn layer_liveness_survives_nesting_and_restores_the_outer_scope() -> Result<(), String> {
    let workspace = effect_workspace(
        "import { it, expect } from '@effect/vitest';\nimport { Effect, Layer } from 'effect';\nit.layer(Layer.fail('setup'))('outer', (it) => { it.layer(Layer.empty)('inner', (it) => { it.effect('value', () => Effect.gen(function* () { expect(yield* value()).toBe(41); })); }); });\nit.effect('outside', () => Effect.gen(function* () { expect(yield* value()).toBe(41); }));",
    )?;
    let finding = workspace.finding()?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    let rows = finding["related_tests"]
        .as_array()
        .ok_or("missing nested layer rows")?;
    let inner = rows
        .iter()
        .find(|row| row["name"] == "outer inner value")
        .ok_or("missing inner layer registration")?;
    assert_unresolved_oracle(inner, &finding);
    let outside = rows
        .iter()
        .find(|row| row["name"] == "outside")
        .ok_or("missing outside registration")?;
    assert_eq!(outside["oracle_strength"], "strong", "{finding}");
    Ok(())
}

#[test]
fn shadowed_or_replaced_empty_layer_values_cannot_establish_setup() -> Result<(), String> {
    for declaration in [
        "describe('shadowed', () => { const Layer = { empty: ActualLayer.fail('setup') }; it.layer(Layer.empty)('suite', (it) => { it.effect('value', () => Effect.gen(function* () { expect(yield* value()).toBe(41); })); }); });",
        "(Layer as any).empty = ActualLayer.fail('setup'); it.layer(Layer.empty)('suite', (it) => { it.effect('value', () => Effect.gen(function* () { expect(yield* value()).toBe(41); })); });",
    ] {
        let workspace = effect_workspace(&format!(
            "import {{ it, describe, expect }} from '@effect/vitest';\nimport {{ Effect, Layer, Layer as ActualLayer }} from 'effect';\n{declaration}"
        ))?;
        let finding = workspace.finding()?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
        let rows = finding["related_tests"]
            .as_array()
            .ok_or("missing layer test rows")?;
        assert_eq!(rows.len(), 1, "retain the registration: {finding}");
        assert_unresolved_oracle(&rows[0], &finding);
    }
    Ok(())
}

#[test]
fn pipe_preserves_assertions_and_map_does_not_execute_a_returned_effect() -> Result<(), String> {
    for program in [
        "Effect.gen(function* () { expect(value(1)).toBe(3); }).pipe(Effect.as(0))",
        "Effect.succeed(0).pipe(Effect.tap(() => Effect.sync(() => { expect(value(1)).toBe(3); })))",
        "Effect.succeed(0).pipe(Effect.flatMap(() => Effect.sync(() => { expect(value(1)).toBe(3); })))",
        "pipe(Effect.succeed(0), Effect.tap(() => Effect.sync(() => { expect(value(1)).toBe(3); })))",
    ] {
        let rows = related(&format!(
            "import {{ it, expect }} from '@effect/vitest';\nimport {{ Effect, pipe }} from 'effect';\nit.effect('pipe', () => {program});"
        ))?;
        assert_eq!(rows.len(), 1, "{program}: {rows:?}");
        assert_eq!(rows[0]["oracle_strength"], "strong", "{program}: {rows:?}");
    }
    for program in [
        "Effect.succeed(0).pipe(Effect.map(() => Effect.sync(() => { expect(value(1)).toBe(3); })))",
        "Effect.gen(function* () { expect(value(1)).toBe(3); }).pipe(Effect.exit)",
        "Effect.gen(function* () { expect(value(1)).toBe(3); }).pipe(Effect.catchAllCause(() => Effect.succeed(0)))",
    ] {
        let rows = related(&format!(
            "import {{ it, expect }} from '@effect/vitest';\nimport {{ Effect }} from 'effect';\nit.effect('not a failure oracle', () => {program});"
        ))?;
        assert!(
            rows.iter().all(|row| row["oracle_strength"] != "strong"),
            "{program}: {rows:?}"
        );
    }
    Ok(())
}

#[test]
fn literal_effect_tables_register_but_empty_and_dynamic_tables_withhold_credit()
-> Result<(), String> {
    for factory in [
        "each([1, 2])",
        "each([[1], [2]])",
        "skipIf(false)",
        "runIf(true)",
    ] {
        let rows = related(&format!(
            "import {{ it, expect }} from '@effect/vitest';\nimport {{ Effect }} from 'effect';\nit.effect.{factory}('case', () => Effect.gen(function* () {{ expect(value(1)).toBe(3); }}));"
        ))?;
        assert_eq!(rows.len(), 1, "{factory}: {rows:?}");
        assert_eq!(rows[0]["oracle_strength"], "strong", "{factory}: {rows:?}");
    }
    for factory in [
        "each([])",
        "each(cases)",
        "each([...cases])",
        "skipIf(true)",
        "runIf(false)",
        "runIf(enabled)",
    ] {
        let rows = related(&format!(
            "import {{ it, expect }} from '@effect/vitest';\nimport {{ Effect }} from 'effect';\nit.effect.{factory}('case', () => Effect.gen(function* () {{ expect(value(1)).toBe(3); }}));"
        ))?;
        assert!(
            rows.iter().all(|row| row["oracle_strength"] != "strong"),
            "{factory}: {rows:?}"
        );
    }
    Ok(())
}

#[test]
fn replaced_or_shadowed_effect_api_never_supplies_assertion_execution() -> Result<(), String> {
    for setup in [
        "Effect.gen = helper;",
        "replace(Effect);",
        "const alias = Effect; alias.gen = helper;",
        "eval('Effect.gen = helper');",
    ] {
        let rows = related(&format!(
            "import {{ it, expect }} from '@effect/vitest';\nimport {{ Effect }} from 'effect';\n{setup}\nit.effect('unstable api', () => Effect.gen(function* () {{ expect(value(1)).toBe(3); }}));"
        ))?;
        assert!(
            rows.iter().all(|row| row["oracle_strength"] != "strong"),
            "{setup}: {rows:?}"
        );
    }
    let rows = related(
        "import { it, expect } from '@effect/vitest';\nimport { Effect } from 'effect';\nit.effect('shadowed api', (Effect) => Effect.gen(function* () { expect(value(1)).toBe(3); }));",
    )?;
    assert!(
        rows.iter().all(|row| row["oracle_strength"] != "strong"),
        "{rows:?}"
    );
    Ok(())
}

#[test]
fn a_reassigned_named_effect_api_withholds_execution() -> Result<(), String> {
    let rows = related(
        "import { it, expect } from '@effect/vitest';\nimport { gen } from 'effect/Effect';\ngen = helper;\nit.effect('reassigned api', () => gen(function* () { expect(value(1)).toBe(3); }));",
    )?;
    assert!(
        rows.iter().all(|row| row["oracle_strength"] != "strong"),
        "{rows:?}"
    );
    Ok(())
}

#[test]
fn effect_case_context_skip_is_the_second_parameter() -> Result<(), String> {
    let rows = related(
        "import { it, expect } from '@effect/vitest';\nimport { Effect } from 'effect';\nit.effect.each([1])('skipped case', (row, ctx) => { ctx.skip(); return Effect.gen(function* () { expect(value(row)).toBe(3); }); });",
    )?;
    assert!(
        rows.iter().all(|row| row["oracle_strength"] != "strong"),
        "{rows:?}"
    );
    Ok(())
}

#[test]
fn a_layer_callback_does_not_supply_live_test_methods() -> Result<(), String> {
    let rows = related(
        "import { it, expect } from '@effect/vitest';\nimport { Effect, Layer } from 'effect';\nit.layer(Layer.empty)('suite', (it) => { it.live('unavailable', () => Effect.gen(function* () { expect(value(1)).toBe(3); })); });",
    )?;
    assert!(
        rows.iter().all(|row| row["oracle_strength"] != "strong"),
        "{rows:?}"
    );
    Ok(())
}

#[test]
fn returned_local_programs_must_be_initialized_before_use() -> Result<(), String> {
    let prefix = "import { it, expect } from '@effect/vitest';\nimport { Effect } from 'effect';\n";
    let rows = related(&format!(
        "{prefix}it.effect('bound', () => {{ const program = Effect.gen(function* () {{ expect(value(1)).toBe(3); }}); return program; }});"
    ))?;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["oracle_strength"], "strong", "{rows:?}");
    let rows = related(&format!(
        "{prefix}it.effect('dead binding', () => {{ return program; const program = Effect.gen(function* () {{ expect(value(1)).toBe(3); }}); }});"
    ))?;
    assert!(
        rows.iter().all(|row| row["oracle_strength"] != "strong"),
        "{rows:?}"
    );
    Ok(())
}

#[test]
fn ordinary_runners_require_qualified_libraries_without_requiring_the_adapter() -> Result<(), String>
{
    for factory in ["fn", "fnUntraced"] {
        let workspace = Workspace::new(
            "import { it, expect } from 'vitest';\nimport { Effect } from 'effect';\nit('factory result', () => expect(Effect.runSync(value())).toBe(41));",
        )?;
        write(
            &workspace.0,
            "src/value.ts",
            &format!(
                "import {{ Effect }} from 'effect';\nexport const value = Effect.{factory}(function* () {{ return 42; }});\n"
            ),
        )?;
        write(
            &workspace.0,
            "change.diff",
            &format!(
                "diff --git a/src/value.ts b/src/value.ts\n--- a/src/value.ts\n+++ b/src/value.ts\n@@ -1,2 +1,2 @@\n import {{ Effect }} from 'effect';\n-export const value = Effect.{factory}(function* () {{ return 41; }});\n+export const value = Effect.{factory}(function* () {{ return 42; }});\n"
            ),
        )?;
        for (version, expected) in [
            ("3.0.0", "static_unknown"),
            ("3.11.0", "static_unknown"),
            ("3.22.3", "static_unknown"),
            ("4.2.0", "static_unknown"),
            ("3.22.4", "exposed"),
            ("3.22.6", "exposed"),
            ("4.2.1", "exposed"),
        ] {
            write(
                &workspace.0,
                "package.json",
                &serde_json::json!({
                    "type": "module",
                    "dependencies": { "effect": version },
                    "devDependencies": { "vitest": "3.2.4" }
                })
                .to_string(),
            )?;
            let finding = workspace.finding()?;
            assert_eq!(
                finding["classification"], expected,
                "{factory}/{version}: {finding}"
            );
            if expected == "static_unknown" {
                assert!(
                    finding["evidence"]
                        .as_array()
                        .is_some_and(|lines| lines.iter().any(|line| line.as_str()
                            == Some("typescript_effect: effect_version_unresolved"))),
                    "{factory}/{version}: {finding}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn typed_error_wrappers_preserve_assertion_defects_but_exit_captures_them() -> Result<(), String> {
    for (effect, adapter, vitest, wrapper) in [
        ("3.22.6", "0.30.1", "3.2.4", "either"),
        ("4.2.1", "4.2.1", "5.1.2", "result"),
    ] {
        let generator = "Effect.gen(function* () { expect(yield* value()).toBe(41); })";
        for program in [
            format!("Effect.{wrapper}({generator})"),
            format!("{generator}.pipe(Effect.{wrapper})"),
            format!("capture({generator})"),
        ] {
            for captured in [false, true] {
                let returned = if captured {
                    format!("Effect.exit({program})")
                } else {
                    program.clone()
                };
                let workspace = effect_workspace(&format!(
                    "import {{ it, expect }} from '@effect/vitest';\nimport {{ Effect }} from 'effect';\nimport {{ {wrapper} as capture }} from 'effect/Effect';\nit.effect('typed wrapper', () => {returned});"
                ))?;
                write(
                    &workspace.0,
                    "package.json",
                    &serde_json::json!({
                        "type": "module",
                        "dependencies": { "effect": effect },
                        "devDependencies": { "@effect/vitest": adapter, "vitest": vitest }
                    })
                    .to_string(),
                )?;
                let finding = workspace.finding()?;
                if captured {
                    assert_ne!(
                        finding["classification"], "exposed",
                        "{effect}/{returned}: {finding}"
                    );
                    assert!(
                        finding["assertion_texts"]
                            .as_object()
                            .is_some_and(|texts| texts.is_empty()),
                        "captured defect must not donate an assertion: {finding}"
                    );
                } else {
                    assert_eq!(
                        finding["classification"], "exposed",
                        "{effect}/{returned}: {finding}"
                    );
                    assert!(
                        finding["related_tests"].as_array().is_some_and(|rows| {
                            rows.len() == 1 && rows[0]["oracle_strength"] == "strong"
                        }),
                        "typed-error wrapper must preserve the assertion: {finding}"
                    );
                }
            }
        }
    }
    Ok(())
}
