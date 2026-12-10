//! Effect execution controls that challenge callback and assertion liveness.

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

fn write(root: &Path, name: &str, contents: &str) -> Result<(), String> {
    let path = root.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

fn analyze(owner: &str, test: &str) -> Result<Value, String> {
    analyze_with_imports("import { Effect } from 'effect';", owner, test)
}

fn analyze_with_imports(owner_imports: &str, owner: &str, test: &str) -> Result<Value, String> {
    let before = format!("{owner_imports}\nexport function price() {{\n  {owner}\n}}\n");
    let after = before.replace("41", "42");
    analyze_source(&before, &after, test)
}

fn analyze_source(before: &str, after: &str, test: &str) -> Result<Value, String> {
    assert_ne!(before, after, "a real seeded edit is required");
    let before_lines: Vec<&str> = before.lines().collect();
    let after_lines: Vec<&str> = after.lines().collect();
    assert_eq!(
        before_lines.len(),
        after_lines.len(),
        "one-for-one line edit"
    );
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-effect-execution-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write(
        root,
        "package.json",
        r#"{"type":"module","dependencies":{"effect":"4.2.1"},"devDependencies":{"@effect/vitest":"4.2.1","vitest":"5.1.2"}}"#,
    )?;
    write(root, "src/price.ts", after)?;
    write(
        root,
        "test/price.test.ts",
        &format!(
            "import {{ it, expect }} from '@effect/vitest';\nimport {{ Effect, pipe }} from 'effect';\nimport {{ price }} from '../src/price';\n{test}\n"
        ),
    )?;
    let mut diff = format!(
        "diff --git a/src/price.ts b/src/price.ts\n--- a/src/price.ts\n+++ b/src/price.ts\n@@ -1,{} +1,{} @@\n",
        before_lines.len(),
        after_lines.len()
    );
    for (before, after) in before_lines.iter().zip(&after_lines) {
        if before == after {
            diff.push_str(&format!(" {before}\n"));
        } else {
            diff.push_str(&format!("-{before}\n+{after}\n"));
        }
    }
    write(root, "change.diff", &diff)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr exited {}\nstdout: {}\nstderr: {}",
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
    assert_eq!(findings.len(), 1, "one changed return: {report}");
    findings
        .first()
        .cloned()
        .ok_or_else(|| format!("missing finding: {report}"))
}

fn assert_not_exposed(finding: &Value) {
    assert_ne!(finding["classification"], "exposed", "{finding}");
}

fn analyze_predicate(test: &str) -> Result<Value, String> {
    let before = "import { Effect } from 'effect';\nexport const price = (value: number) => Effect.sync(() => value >= 10 ? 'eligible' : 'blocked');\n";
    analyze_source(before, &before.replace(">=", ">"), test)
}

#[test]
fn literal_owner_arguments_reveal_the_predicate_boundary() -> Result<(), String> {
    for test in [
        "it('price', () => { expect(Effect.runSync(price(10))).toBe('eligible'); });",
        "it('price', async () => { const value = await Effect.runPromise(price(10)); expect(value).toBe('eligible'); });",
        "it.effect('price', () => Effect.gen(function* () { const value = yield* price(10); expect(value).toBe('eligible'); }));",
        "it.effect('price', () => Effect.flatMap(price(10), value => Effect.sync(() => expect(value).toBe('eligible'))));",
    ] {
        let finding = analyze_predicate(test)?;
        assert_eq!(finding["classification"], "exposed", "{finding}");
    }
    Ok(())
}

#[test]
fn unchanged_inputs_and_wrong_expected_values_do_not_reveal_the_predicate() -> Result<(), String> {
    for test in [
        "it('price', () => { expect(Effect.runSync(price(9))).toBe('blocked'); });",
        "it.effect('price', () => Effect.gen(function* () { const value = yield* price(9); expect(value).toBe('blocked'); }));",
        "it('price', () => { expect(Effect.runSync(price(10))).toBe('neither-output'); });",
    ] {
        let finding = analyze_predicate(test)?;
        assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
    }
    Ok(())
}

#[test]
fn concrete_arguments_keep_their_own_call_and_parameter_positions() -> Result<(), String> {
    for test in [
        "it('price', () => { const input = 10; expect(Effect.runSync(price(input))).toBe('eligible'); });",
        "it('price', () => { const run = (input: number) => Effect.runSync(price(input)); expect(run(10)).toBe('eligible'); });",
    ] {
        let finding = analyze_predicate(test)?;
        assert_eq!(finding["classification"], "exposed", "{finding}");
    }
    let before = "import { Effect } from 'effect';\nexport const price = (z: number, a: number) => Effect.sync(() => z - a >= 10 ? 'eligible' : 'blocked');\n";
    let finding = analyze_source(
        before,
        &before.replace(">=", ">"),
        "it('price', () => { expect(Effect.runSync(price(11, 1))).toBe('eligible'); });",
    )?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    Ok(())
}

#[test]
fn one_call_cannot_donate_its_boundary_input_to_another_call() -> Result<(), String> {
    for test in [
        "it('price', () => { Effect.runSync(price(10)); expect(Effect.runSync(price(9))).toBe('blocked'); });",
        "it('price', () => { expect(Effect.runSync(price(9))).toBe('blocked'); Effect.runSync(price(10)); });",
        "it('price', () => { const boundary = Effect.runSync(price(10)); const other = Effect.runSync(price(9)); expect(other).toBe('blocked'); });",
    ] {
        let finding = analyze_predicate(test)?;
        assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
    }
    let control = analyze_predicate(
        "it('price', () => { const boundary = Effect.runSync(price(10)); const other = Effect.runSync(price(9)); expect(other).toBe('blocked'); expect(boundary).toBe('eligible'); });",
    )?;
    assert_eq!(control["classification"], "exposed", "{control}");
    Ok(())
}

#[test]
fn dynamic_arguments_and_coercion_remain_explicitly_unresolved() -> Result<(), String> {
    for test in [
        "it('price', () => { expect(Effect.runSync(price(readInput()))).toBe('eligible'); });",
        "it('price', () => { expect(Effect.runSync(price(process.env.INPUT))).toBe('eligible'); });",
        "it('price', () => { expect(Effect.runSync(price('10'))).toBe('eligible'); });",
        "it('price', () => { expect(Effect.runSync(price(...[10]))).toBe('eligible'); });",
        "it('price', () => { let input = 10; mutate(() => { input = 9; }); expect(Effect.runSync(price(input))).toBe('eligible'); });",
    ] {
        let finding = analyze_predicate(test)?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
    }
    Ok(())
}

#[test]
fn parameterized_programs_still_require_execution_and_payload_observation() -> Result<(), String> {
    for test in [
        "it('price', () => { expect(Effect.runSync(Effect.as(price(10), 'stable'))).toBe('stable'); });",
        "it.effect('price', () => Effect.map(Effect.succeed(0), () => price(10)));",
        "it.effect('price', () => Effect.gen(function* () { return price(10); }));",
    ] {
        let finding = analyze_predicate(test)?;
        assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
    }
    let control = analyze_predicate(
        "it.effect('price', () => Effect.gen(function* () { const value = yield* Effect.flatMap(Effect.succeed(0), () => price(10)); expect(value).toBe('eligible'); }));",
    )?;
    assert_eq!(control["classification"], "exposed", "{control}");
    Ok(())
}

#[test]
fn source_factories_bind_the_owner_arguments_before_evaluating_the_payload() -> Result<(), String> {
    for initializer in [
        "(value: number) => Effect.succeed(value >= 10 ? 'eligible' : 'blocked')",
        "(value: number) => Effect.gen(function* () { return value >= 10 ? 'eligible' : 'blocked'; })",
        "(value: number) => Effect.gen(function* () { return yield* Effect.succeed(value >= 10 ? 'eligible' : 'blocked'); })",
        "Effect.fn(function* (value: number) { return value >= 10 ? 'eligible' : 'blocked'; })",
    ] {
        let before =
            format!("import {{ Effect }} from 'effect';\nexport const price = {initializer};\n");
        let finding = analyze_source(
            &before,
            &before.replace(">=", ">"),
            "it('price', () => { expect(Effect.runSync(price(10))).toBe('eligible'); });",
        )?;
        assert_eq!(finding["classification"], "exposed", "{finding}");
    }
    let before = "import { Effect } from 'effect';\nexport const price = (value: number) => Effect.fail(value >= 10 ? 'eligible' : 'blocked');\n";
    let error_channel = analyze_source(
        before,
        &before.replace(">=", ">"),
        "it('price', () => { const result = Effect.runSync(Effect.result(price(10))); expect(result.failure).toBe('eligible'); });",
    )?;
    assert_eq!(
        error_channel["classification"], "exposed",
        "{error_channel}"
    );
    Ok(())
}

#[test]
fn callback_parameters_and_nested_factories_do_not_rebind_owner_inputs() -> Result<(), String> {
    for initializer in [
        "(value: number) => Effect.sync((value: number) => value >= 10 ? 'eligible' : 'blocked')",
        "(value: number) => Effect.sync(function value() { return value >= 10 ? 'eligible' : 'blocked'; })",
        "(value: number) => Effect.fn(function* () { return value >= 10 ? 'eligible' : 'blocked'; })",
        "(value: number = 10) => Effect.sync(() => value >= 10 ? 'eligible' : 'blocked')",
    ] {
        let before =
            format!("import {{ Effect }} from 'effect';\nexport const price = {initializer};\n");
        let finding = analyze_source(
            &before,
            &before.replace(">=", ">"),
            "it('price', () => { expect(Effect.runSync(price(10))).toBe('eligible'); });",
        )?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
    }
    Ok(())
}

#[test]
fn callback_names_and_defaults_cannot_bypass_binding_provenance() -> Result<(), String> {
    for test in [
        "it('price', function Effect() { expect(Effect.runSync(price())).toBe(41); });",
        "it.effect('price', () => Effect.sync((ignored = crash()) => { expect(Effect.runSync(price())).toBe(41); }));",
    ] {
        let finding = analyze("return Effect.succeed(41);", test)?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
    }
    Ok(())
}

#[test]
fn named_owner_functions_cannot_borrow_the_import_their_self_name_shadows() -> Result<(), String> {
    for (imports, self_name, callee) in [
        (
            "import { Effect } from 'effect';",
            "Effect",
            "Effect.succeed",
        ),
        ("import { Effect as E } from 'effect';", "E", "E.succeed"),
        (
            "import * as Library from 'effect';",
            "Library",
            "Library.Effect.succeed",
        ),
        (
            "import { succeed as make } from 'effect/Effect';",
            "make",
            "make",
        ),
    ] {
        let before = format!(
            "{imports}\nexport const price = function {self_name}() {{ return {callee}(41); }};\n"
        );
        let finding = analyze_source(
            &before,
            &before.replace("41", "42"),
            "it('price', () => { expect(Effect.runSync(price())).toBe(41); });",
        )?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
        assert!(
            finding
                .to_string()
                .contains("effect_api_identity_unresolved"),
            "{finding}"
        );
    }
    let valid = "import { Effect } from 'effect';\nexport const price = function computePrice() { return Effect.succeed(41); };\n";
    let control = analyze_source(
        valid,
        &valid.replace("41", "42"),
        "it('price', () => { expect(Effect.runSync(price())).toBe(41); });",
    )?;
    assert_eq!(control["classification"], "exposed", "{control}");
    Ok(())
}

#[test]
fn a_bare_source_generator_yield_does_not_return_its_payload() -> Result<(), String> {
    let finding = analyze(
        "return Effect.gen(function* () { yield* Effect.succeed(41); });",
        "it('price', () => { expect(Effect.runSync(price())).toBe(41); });",
    )?;
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    assert!(
        finding
            .to_string()
            .contains("effect_generator_return_unresolved"),
        "{finding}"
    );
    Ok(())
}

#[test]
fn exit_failure_cause_is_not_the_raw_typed_error_payload() -> Result<(), String> {
    let finding = analyze(
        "return Effect.fail(41);",
        "it('price', () => { expect(Effect.runSyncExit(price()).cause).toBe(41); });",
    )?;
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    assert!(
        finding
            .to_string()
            .contains("effect_cause_payload_unresolved"),
        "{finding}"
    );
    Ok(())
}

#[test]
fn an_exit_tag_assertion_on_a_channel_change_requires_channel_semantics() -> Result<(), String> {
    let before = "import { Effect } from 'effect';\nexport function price() { return Effect.succeed(41); }\n";
    let test = "it('price', () => { expect(Effect.runSyncExit(price())._tag).toBe('Success'); });";
    let channel_change = analyze_source(before, &before.replace("succeed", "fail"), test)?;
    assert_eq!(
        channel_change["classification"], "static_unknown",
        "{channel_change}"
    );
    let payload_only = analyze_source(before, &before.replace("41", "42"), test)?;
    assert_eq!(
        payload_only["classification"], "weakly_exposed",
        "{payload_only}"
    );
    Ok(())
}

#[test]
fn opaque_promise_receivers_retain_the_runner_execution_uncertainty() -> Result<(), String> {
    for test in [
        "it('price', () => Effect.runPromise(price()).then(value => expect(value).toBe(41)));",
        "it('price', () => Effect.runPromise(price())['then'](value => expect(value).toBe(41)));",
        "it('price', async () => { await expect(Effect.runPromise(price())).resolves.toBe(41); });",
        "it('price', () => { return expect(Effect.runPromise(price())).resolves.toBe(41); });",
    ] {
        let finding = analyze("return Effect.succeed(41);", test)?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
        assert!(finding.to_string().contains("effect_opaque_"), "{finding}");
    }
    Ok(())
}

#[test]
fn a_failed_unrelated_literal_assertion_prevents_effect_credit() -> Result<(), String> {
    for test in [
        "it('price', () => { expect(0).toBe(1); expect(Effect.runSync(price())).toBe(41); });",
        "it('price', () => { expect(Effect.runSync(price())).toBe(41); expect(0).toBe(1); });",
        "it.effect('price', () => Effect.gen(function* () { expect(0).toBe(1); const value = yield* price(); expect(value).toBe(41); }));",
        "it.effect('price', () => Effect.gen(function* () { const value = yield* price(); expect(value).toBe(41); expect(0).toBe(1); }));",
    ] {
        let finding = analyze("return Effect.succeed(41);", test)?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
    }
    let control = analyze(
        "return Effect.succeed(41);",
        "it('price', () => { expect(0).toBe(0); expect(Effect.runSync(price())).toBe(41); });",
    )?;
    assert_eq!(control["classification"], "exposed", "{control}");
    Ok(())
}

#[test]
fn two_failing_versions_cannot_donate_a_later_assertion_discriminator() -> Result<(), String> {
    for test in [
        "it('price', () => { expect(Effect.runSync(price(11))).toBe('blocked'); expect(Effect.runSync(price(10))).toBe('eligible'); });",
        "it('price', () => { expect(Effect.runSync(price(10))).toBe('eligible'); expect(Effect.runSync(price(11))).toBe('blocked'); });",
        "it('price', () => { expect(Effect.runSync(price(10))).toBe('blocked'); expect(Effect.runSync(price(11))).toBe('blocked'); });",
    ] {
        assert_not_exposed(&analyze_predicate(test)?);
    }
    let same_execution = analyze(
        "return Effect.succeed(41);",
        "it('price', () => { const value = Effect.runSync(price()); expect(value).toBe(0); expect(value).toBe(41); });",
    )?;
    assert_not_exposed(&same_execution);
    Ok(())
}

#[test]
fn unknown_assertion_outcomes_cannot_establish_completion() -> Result<(), String> {
    for test in [
        "it('price', () => { expect(readInput()).toBe(0); expect(Effect.runSync(price())).toBe(41); });",
        "it('price', () => { expect(Effect.runSync(price())).toBe(41); expect(readInput()).toBe(0); });",
        "it('price', () => { expect(Effect.runSync(price())).toBe(readExpected()); });",
    ] {
        let finding = analyze("return Effect.succeed(41);", test)?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
    }
    Ok(())
}

#[test]
fn literal_comparison_keeps_negative_payloads_and_explicit_void_erasure() -> Result<(), String> {
    let negative = analyze(
        "return Effect.succeed(-41);",
        "it('price', () => { expect(Effect.runSync(price())).toBe(-41); });",
    )?;
    assert_eq!(negative["classification"], "exposed", "{negative}");
    let erased = analyze(
        "return Effect.succeed(41);",
        "it('price', () => { expect(Effect.runSync(Effect.asVoid(price()))).toBeUndefined(); });",
    )?;
    assert_eq!(erased["classification"], "weakly_exposed", "{erased}");
    Ok(())
}

#[test]
fn map_and_generator_returns_do_not_execute_an_assertion_effect() -> Result<(), String> {
    for test in [
        "it.effect('price', () => Effect.map(price(), result => Effect.sync(() => expect(result).toBe(41))));",
        "it.effect('price', () => Effect.gen(function* () { const result = yield* price(); return Effect.sync(() => expect(result).toBe(41)); }));",
    ] {
        assert_not_exposed(&analyze("return Effect.succeed(41);", test)?);
    }
    let control = analyze(
        "return Effect.succeed(41);",
        "it.effect('price', () => Effect.flatMap(price(), result => Effect.sync(() => expect(result).toBe(41))));",
    )?;
    assert_eq!(control["classification"], "exposed", "{control}");
    Ok(())
}

#[test]
fn capturing_an_assertion_defect_does_not_reveal_the_change() -> Result<(), String> {
    for capture in ["Effect.exit", "Effect.runSyncExit"] {
        let test = if capture == "Effect.exit" {
            "it.effect('price', () => Effect.exit(Effect.gen(function* () { const result = yield* price(); expect(result).toBe(41); })));".to_owned()
        } else {
            "it('price', () => { Effect.runSyncExit(Effect.gen(function* () { const result = yield* price(); expect(result).toBe(41); })); });".to_owned()
        };
        assert_not_exposed(&analyze("return Effect.succeed(41);", &test)?);
    }
    let nested_capture = analyze(
        "return Effect.succeed(41);",
        "it.effect('price', () => Effect.exit(Effect.result(Effect.gen(function* () { const value = yield* price(); expect(value).toBe(41); }))));",
    )?;
    assert_not_exposed(&nested_capture);
    let typed_error_only = analyze(
        "return Effect.succeed(41);",
        "it.effect('price', () => Effect.result(Effect.gen(function* () { const value = yield* price(); expect(value).toBe(41); })));",
    )?;
    assert_eq!(
        typed_error_only["classification"], "exposed",
        "{typed_error_only}"
    );
    Ok(())
}

#[test]
fn an_effect_failure_prevents_a_pure_owner_callback_from_running() -> Result<(), String> {
    assert_not_exposed(&analyze(
        "return 41;",
        "it.effect('price', () => Effect.flatMap(Effect.fail('stop'), () => Effect.sync(() => expect(price()).toBe(41))));",
    )?);
    let control = analyze(
        "return 41;",
        "it.effect('price', () => Effect.flatMap(Effect.succeed(0), () => Effect.sync(() => expect(price()).toBe(41))));",
    )?;
    assert_eq!(control["classification"], "exposed", "{control}");
    Ok(())
}

#[test]
fn constructing_a_success_evaluates_its_pure_argument_but_not_its_payload_assertion()
-> Result<(), String> {
    let finding = analyze(
        "return 41;",
        "it('price', () => { const program = Effect.succeed(price()); expect(program).toBeDefined(); });",
    )?;
    assert_not_exposed(&finding);
    assert!(
        finding
            .to_string()
            .contains("effect_executed_value_unobserved"),
        "{finding}"
    );
    Ok(())
}

#[test]
fn an_unchanged_error_field_does_not_observe_a_changed_sibling() -> Result<(), String> {
    assert_not_exposed(&analyze(
        "return Effect.fail({ code: 41, stable: 'constant' });",
        "it('price', () => { const result = Effect.runSync(Effect.result(price())); expect(result.failure.stable).toBe('constant'); });",
    )?);
    Ok(())
}

#[test]
fn imported_pipe_executes_the_same_identity_flow_as_method_pipe() -> Result<(), String> {
    for expression in [
        "price().pipe(Effect.map(value => value))",
        "pipe(price(), Effect.map(value => value))",
    ] {
        let finding = analyze(
            "return Effect.succeed(41);",
            &format!("it('price', () => {{ expect(Effect.runSync({expression})).toBe(41); }});"),
        )?;
        assert_eq!(finding["classification"], "exposed", "{finding}");
    }
    Ok(())
}

#[test]
fn bare_typed_error_pipe_operators_keep_import_and_profile_identity() -> Result<(), String> {
    for (imports, program) in [
        ("", "price().pipe(Effect.result)"),
        ("", "pipe(price(), Effect.result)"),
        (
            "import { result as capture } from 'effect/Effect';",
            "price().pipe(capture)",
        ),
        (
            "import * as Library from 'effect';",
            "price().pipe(Library.Effect.result)",
        ),
    ] {
        let finding = analyze(
            "return Effect.succeed(41);",
            &format!(
                "{imports}\nit('price', () => {{ const result = Effect.runSync({program}); expect(result.success).toBe(41); }});"
            ),
        )?;
        assert_eq!(finding["classification"], "exposed", "{finding}");
    }
    for test in [
        "it('price', () => { const result = Effect.runSync(price().pipe(Effect.either)); expect(result.right).toBe(41); });",
        "import { result as capture } from 'effect/Effect';\nit('price', () => { const capture = (program) => program; const result = Effect.runSync(price().pipe(capture)); expect(result.success).toBe(41); });",
        "Effect.result = (program) => program;\nit('price', () => { const result = Effect.runSync(price().pipe(Effect.result)); expect(result.success).toBe(41); });",
        "it('price', () => { const capture = (program) => Effect.result(program); const result = Effect.runSync(price().pipe(capture)); expect(result.success).toBe(41); });",
    ] {
        let finding = analyze("return Effect.succeed(41);", test)?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
    }
    Ok(())
}

#[test]
fn tapping_an_effectful_assertion_executes_it() -> Result<(), String> {
    let finding = analyze(
        "return Effect.succeed(41);",
        "it.effect('price', () => price().pipe(Effect.tap(result => Effect.sync(() => expect(result).toBe(41)))));",
    )?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    Ok(())
}

#[test]
fn async_callbacks_are_not_synchronously_flattened() -> Result<(), String> {
    for test in [
        "it('price', () => { expect(Effect.runSync(Effect.sync(async () => price()))).toBe(41); });",
        "it('price', () => { const program = Effect.map(Effect.succeed(0), async () => price()); expect(Effect.runSync(program)).toBe(41); });",
        "it.effect('price', async () => Effect.sync(() => expect(price()).toBe(41)));",
    ] {
        assert_not_exposed(&analyze("return 41;", test)?);
    }
    Ok(())
}

#[test]
fn await_rejection_stops_later_assertions() -> Result<(), String> {
    assert_not_exposed(&analyze(
        "return 41;",
        "it('price', async () => { await Effect.runPromise(Effect.fail('stop')); expect(price()).toBe(41); });",
    )?);
    Ok(())
}

#[test]
fn a_known_failure_after_an_assertion_does_not_establish_a_discriminator() -> Result<(), String> {
    assert_not_exposed(&analyze(
        "return Effect.succeed(41);",
        "it.effect('price', () => Effect.gen(function* () { const result = yield* price(); expect(result).toBe(41); yield* Effect.fail('always fails'); }));",
    )?);
    Ok(())
}

#[test]
fn complex_effect_owners_do_not_fall_back_to_eager_value_credit() -> Result<(), String> {
    let finding = analyze(
        "const program = Effect.succeed(41); return program;",
        "it('price', () => { expect(price()).toEqual(41); });",
    )?;
    assert_not_exposed(&finding);
    assert!(
        finding.to_string().contains("effect_owner_flow_unresolved"),
        "{finding}"
    );
    Ok(())
}

#[test]
fn a_real_ordinary_test_keeps_its_witness_beside_a_weak_effect_test() -> Result<(), String> {
    let finding = analyze(
        "return 41;",
        "it('ordinary', () => { expect(price()).toBe(41); });\nit.effect('effect', () => Effect.sync(() => { price(); expect(1).toBe(1); }));",
    )?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    Ok(())
}

#[test]
fn same_line_assertions_keep_their_own_expected_value() -> Result<(), String> {
    for assertions in [
        "expect(41).toBe(41); expect(result).toBe(0);",
        "expect(result).toBe(0); expect(41).toBe(41);",
    ] {
        assert_not_exposed(&analyze(
            "return Effect.succeed(41);",
            &format!(
                "it('price', () => {{ const result = Effect.runSync(price()); {assertions} }});"
            ),
        )?);
    }
    Ok(())
}

#[test]
fn an_unchanged_assertion_cannot_hide_a_real_discriminator() -> Result<(), String> {
    for assertions in [
        "expect(result.code).toBe(41); expect(result.stable).toBe(7);",
        "expect(result.stable).toBe(7); expect(result.code).toBe(41);",
    ] {
        let finding = analyze(
            "return Effect.succeed({ code: 41, stable: 7 });",
            &format!(
                "it('price', () => {{ const result = Effect.runSync(price()); {assertions} }});"
            ),
        )?;
        assert_eq!(finding["classification"], "exposed", "{finding}");
    }
    Ok(())
}

#[test]
fn unsupported_effect_modules_have_named_limits_instead_of_generic_credit() -> Result<(), String> {
    for (imports, owner, reason) in [
        (
            "import { Stream } from 'effect';",
            "return Stream.make(41);",
            "effect_stream_execution_unresolved",
        ),
        (
            "import { Layer, Context } from 'effect';",
            "return Layer.succeed(Context.Service<number>('Price'), 41);",
            "effect_service_selection_unresolved",
        ),
        (
            "import { Schema } from 'effect';",
            "return Schema.Literal(41);",
            "effect_schema_boundary_unresolved",
        ),
        (
            "import { Ref } from 'effect';",
            "return Ref.make(41);",
            "effect_mutable_state_unresolved",
        ),
        (
            "import { Fiber, Effect } from 'effect';",
            "return Fiber.join(Effect.runFork(Effect.succeed(41)));",
            "effect_fiber_completion_unresolved",
        ),
        (
            "import { make as finite } from 'effect/Stream';",
            "return finite(41);",
            "effect_stream_execution_unresolved",
        ),
        (
            "import * as S from 'effect/Schema';",
            "return S.Literal(41);",
            "effect_schema_boundary_unresolved",
        ),
        (
            "import * as Library from 'effect';",
            "return Library.Stream.make(41);",
            "effect_stream_execution_unresolved",
        ),
    ] {
        let finding = analyze_with_imports(
            imports,
            owner,
            "it('price', () => { expect(price()).toBeDefined(); });",
        )?;
        assert_eq!(
            finding["classification"], "static_unknown",
            "{reason}: {finding}"
        );
        assert!(finding.to_string().contains(reason), "{reason}: {finding}");
    }
    Ok(())
}

#[test]
fn indirect_pure_owner_invocations_remain_unresolved() -> Result<(), String> {
    for invocation in [
        "price.call(null)",
        "price.apply(null, [])",
        "price.bind(null)()",
    ] {
        let finding = analyze(
            "return 41;",
            &format!(
                "it.effect('price', () => Effect.sync(() => {{ price(); expect({invocation}).toBe(41); }}));"
            ),
        )?;
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
        assert!(
            finding
                .to_string()
                .contains("effect_owner_invocation_unresolved"),
            "{finding}"
        );
    }
    Ok(())
}

#[test]
fn a_sync_owner_returning_an_async_callback_does_not_return_its_payload() -> Result<(), String> {
    let finding = analyze(
        "return Effect.sync(async () => 41);",
        "it('price', () => { expect(Effect.runSync(price())).toBe(41); });",
    )?;
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    assert!(
        finding
            .to_string()
            .contains("effect_async_callback_unresolved"),
        "{finding}"
    );
    Ok(())
}

#[test]
fn a_live_closure_binding_is_unknown_instead_of_an_assertion_gap() -> Result<(), String> {
    let finding = analyze(
        "return Effect.succeed(41);",
        "it.effect('price', () => Effect.gen(function* () { const check = Effect.sync(() => expect(result).toBe(41)); const result = yield* price(); yield* check; }));",
    )?;
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    assert!(
        finding
            .to_string()
            .contains("effect_observed_value_unresolved"),
        "{finding}"
    );
    Ok(())
}

#[test]
fn callable_effect_imports_are_valid_and_replaced_apis_are_unresolved() -> Result<(), String> {
    let named = analyze(
        "return Effect.succeed(41);",
        "import { runSync as run } from 'effect/Effect';\nit('price', () => { expect(run(price())).toBe(41); });",
    )?;
    assert_eq!(named["classification"], "exposed", "{named}");
    let replaced = analyze(
        "return Effect.succeed(41);",
        "import { vi } from 'vitest';\nit('price', () => { vi.spyOn(Effect, 'runSync').mockReturnValue(41); expect(Effect.runSync(price())).toBe(41); });",
    )?;
    assert_eq!(replaced["classification"], "static_unknown", "{replaced}");
    assert!(
        replaced
            .to_string()
            .contains("effect_api_identity_unresolved"),
        "{replaced}"
    );
    Ok(())
}
