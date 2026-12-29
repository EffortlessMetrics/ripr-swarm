//! Advice for the observable outcome of an error path (#21337, #22005,
//! RIPR-SPEC-0243). A handler can turn a throw into a returned value.

#![cfg(feature = "lang-typescript")]

use ripr::app::{CheckOutput, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, ExposureClass, Mode, OutputFormat};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const SOURCE: &str = "export function load(read: () => string): Promise<string> {\n  try {\n    return Promise.resolve(read())\n  } catch (error) {\n    return Promise.reject(error)\n  }\n}\n";

/// The class and next step of the changed `Promise.reject(error)` line when
/// the only test file is `imports` plus one test with `body`.
fn next_step(imports: &str, body: &str) -> Result<(ExposureClass, String), String> {
    advice(
        SOURCE,
        "load",
        "    return Promise.resolve('')",
        "    return Promise.reject(error)",
        imports,
        body,
        None,
    )
    .map(|(family, class, step)| {
        assert_eq!(family, ripr::domain::ProbeFamily::ErrorPath);
        (class, step)
    })
}

fn advice(
    source: &str,
    export_name: &str,
    before: &str,
    after: &str,
    imports: &str,
    body: &str,
    expected_family: Option<ripr::domain::ProbeFamily>,
) -> Result<(ripr::domain::ProbeFamily, ExposureClass, String), String> {
    let line = source
        .lines()
        .position(|text| text == after)
        .ok_or("missing changed line")?
        + 1;
    let diff = format!(
        "diff --git a/src/load.ts b/src/load.ts\n--- a/src/load.ts\n+++ b/src/load.ts\n@@ -{line},1 +{line},1 @@\n-{before}\n+{after}\n"
    );
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-ts-error-path-advice-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(repo.root.join(directory))
            .map_err(|error| format!("create {directory} failed: {error}"))?;
    }
    let test = load_test_file_contents(imports, export_name, body);
    for (path, text) in [
        ("package.json", "{\"name\":\"w\"}\n"),
        ("src/load.ts", source),
        ("tests/load.test.ts", test.as_str()),
        ("diff.patch", diff.as_str()),
    ] {
        std::fs::write(repo.root.join(path), text)
            .map_err(|error| format!("write {path} failed: {error}"))?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript];
    let output = check_workspace_with_config(
        CheckInput {
            root: repo.root.clone(),
            base: None,
            diff_file: Some(repo.root.join("diff.patch")),
            mode: Mode::Draft,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    match output.findings.as_slice() {
        [finding] => {
            let family = finding.probe.family.clone();
            let is_return_probe = expected_family == Some(ripr::domain::ProbeFamily::ReturnValue);
            if let Some(expected) = expected_family {
                assert_eq!(family, expected);
            }
            assert_eq!(finding.probe.location.line, line);
            if !is_return_probe {
                assert!(finding.activation.missing_discriminators.is_empty());
            }
            Ok((
                family,
                finding.class.clone(),
                finding.recommended_next_step.clone().unwrap_or_default(),
            ))
        }
        findings => Err(format!("expected one finding, got {}", findings.len())),
    }
}

const VITEST: &str = "import { expect, test } from 'vitest'";
const JEST: &str = "import { expect, test } from '@jest/globals'";
const NODE_ASSERT: &str = "import test from 'node:test'\nimport assert from 'node:assert'";
const AVA: &str = "import test from 'ava'";

const LITERAL_REJECT_SOURCE: &str =
    "export function load(): Promise<string> {\n  return Promise.reject('boom')\n}\n";

/// Single source for the related `tests/load.test.ts` file every fixture uses.
fn load_test_file_contents(imports: &str, export_name: &str, body: &str) -> String {
    if imports.contains("'ava'") {
        format!(
            "{imports}\nimport {{ {export_name} }} from '../src/load'\n\ntest('load', async t => {{\n  {body}\n}});\n"
        )
    } else {
        format!(
            "{imports}\nimport {{ {export_name} }} from '../src/load'\n\ntest('load', async () => {{\n  {body}\n}});\n"
        )
    }
}

const AVA_STUB: &str = r"export default async function avaTest(_title, fn) {
  const t = {
    true(value) {
      if (!value) {
        throw new Error('t.true expected a truthy value');
      }
    },
  };
  await fn(t);
}
";

const LOAD_JS: &str = r"export function load(read) {
  try {
    return Promise.resolve(read());
  } catch (error) {
    return Promise.reject(error);
  }
}
";

const LITERAL_REJECT_JS: &str = r"export function load() {
  return Promise.reject('boom');
}
";

fn ava_test_registration_binds_context(test_file: &str) -> Result<(), String> {
    if test_file.contains("test('load', async t =>")
        || test_file.contains("test('load', async (t) =>")
    {
        Ok(())
    } else {
        Err(format!(
            "AVA harness must register `test('load', async t => ...)` so the body can use `t`:\n{test_file}"
        ))
    }
}

fn run_generated_ava_test_module_with_load(test_file: &str, load_js: &str) -> Result<(), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-ava-run-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let runnable = test_file
        .replace(
            "import test from 'ava'",
            "import test from './ava_stub.mjs'",
        )
        .replace(
            "import { load } from '../src/load'",
            "import { load } from './load.mjs'",
        );
    for (name, text) in [
        ("ava_stub.mjs", AVA_STUB),
        ("load.mjs", load_js),
        ("test.mjs", runnable.as_str()),
    ] {
        std::fs::write(root.join(name), text).map_err(|error| error.to_string())?;
    }
    let output = Command::new("node")
        .arg(root.join("test.mjs"))
        .output()
        .map_err(|error| {
            format!("node must be available to execute the AVA harness control: {error}")
        })?;
    std::fs::remove_dir_all(&root).ok();
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "AVA harness execution failed ({}):\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

fn run_generated_ava_test_module(test_file: &str) -> Result<(), String> {
    run_generated_ava_test_module_with_load(test_file, LOAD_JS)
}

fn assert_error_path_advice_not_exact_value_equality(text: &str, context: &str) {
    const ESCALATE: &str = "use `toBe` / `toEqual` / `toStrictEqual` to escalate";
    const ADD_VALUE: &str = "exact-value assertion (`toBe` / `toEqual` / `toStrictEqual`)";
    assert!(!text.contains(ESCALATE), "{context}: {text}");
    assert!(!text.contains(ADD_VALUE), "{context}: {text}");
}

fn check_error_path_repo(
    source: &str,
    export_name: &str,
    before: &str,
    after: &str,
    imports: &str,
    body: &str,
) -> Result<(TempRepo, CheckOutput, serde_json::Value), String> {
    let line = source
        .lines()
        .position(|text| text == after)
        .ok_or("missing changed line")?
        + 1;
    let diff = format!(
        "diff --git a/src/load.ts b/src/load.ts\n--- a/src/load.ts\n+++ b/src/load.ts\n@@ -{line},1 +{line},1 @@\n-{before}\n+{after}\n"
    );
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-ts-error-path-full-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(repo.root.join(directory))
            .map_err(|error| format!("create {directory} failed: {error}"))?;
    }
    let test = load_test_file_contents(imports, export_name, body);
    for (path, text) in [
        ("package.json", "{\"name\":\"w\"}\n"),
        ("src/load.ts", source),
        ("tests/load.test.ts", test.as_str()),
        ("diff.patch", diff.as_str()),
    ] {
        std::fs::write(repo.root.join(path), text)
            .map_err(|error| format!("write {path} failed: {error}"))?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript];
    let output = check_workspace_with_config(
        CheckInput {
            root: repo.root.clone(),
            base: None,
            diff_file: Some(repo.root.join("diff.patch")),
            mode: Mode::Draft,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json_text =
        render_check(&output, &OutputFormat::Json).map_err(|error| error.to_string())?;
    let parsed: serde_json::Value =
        serde_json::from_str(&json_text).map_err(|error| error.to_string())?;
    let finding = parsed["findings"].get(0).cloned().ok_or_else(|| {
        format!(
            "expected one finding, got {}",
            parsed["findings"].as_array().map_or(0, Vec::len)
        )
    })?;
    Ok((repo, output, finding))
}

#[test]
fn a_changed_rejection_with_no_error_assertion_asks_for_one() -> Result<(), String> {
    let (class, step) = next_step(VITEST, "expect(await load(() => 'a')).toBeTruthy()")?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    assert!(step.contains("asserts the exact error"), "{step}");
    assert!(step.contains("`rejects`"), "{step}");
    assert!(!step.contains("toEqual"), "{step}");
    Ok(())
}

#[test]
fn a_related_error_assertion_is_checked_before_another_test_is_asked_for() -> Result<(), String> {
    let boom = "() => { throw new Error('boom') }";
    for (imports, body, form) in [
        (
            VITEST,
            format!("await expect(load({boom})).rejects.toThrow()"),
            "toThrow('<message>')",
        ),
        (
            NODE_ASSERT,
            format!("await assert.rejects(load({boom}))"),
            "assert.rejects",
        ),
    ] {
        let (class, step) = next_step(imports, &body)?;
        // The advice changes, the class does not.
        assert_eq!(class, ExposureClass::WeaklyExposed, "{body}");
        assert!(
            step.contains("check by hand whether that test already notices this change"),
            "{body}: {step}"
        );
        assert!(step.contains(form), "{body}: {step}");
        assert!(!step.contains("toEqual"), "{body}: {step}");
    }
    Ok(())
}

#[test]
fn changed_rejection_without_error_assertions_name_jest_node_and_ava() -> Result<(), String> {
    let ok_reader = "() => 'ok'";
    for (imports, body, form) in [
        (
            JEST,
            format!("expect(await load({ok_reader})).toBeTruthy()"),
            "`rejects`",
        ),
        (
            NODE_ASSERT,
            format!("assert.ok(await load({ok_reader}))"),
            "assert.rejects",
        ),
        (
            AVA,
            format!("t.true((await load({ok_reader})) !== '')"),
            "t.throwsAsync",
        ),
    ] {
        let (class, step) = next_step(imports, &body)?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{imports}");
        assert!(step.contains("asserts the exact error"), "{step}");
        assert!(step.contains(form), "{imports}: {step}");
        assert!(
            !step.contains("toBe / toEqual") && !step.contains("toStrictEqual"),
            "{step}"
        );
    }
    Ok(())
}

#[test]
fn ava_harness_generated_test_binds_t_and_executes() -> Result<(), String> {
    let body = "t.true((await load(() => 'ok')) !== '')";
    let test_file = load_test_file_contents(AVA, "load", body);
    ava_test_registration_binds_context(&test_file)?;
    run_generated_ava_test_module(&test_file)?;
    let unbound = test_file.replace("async t =>", "async () =>");
    if run_generated_ava_test_module(&unbound).is_ok() {
        return Err("AVA body uses `t`; `async () =>` must not execute successfully".to_string());
    }
    Ok(())
}

#[test]
fn error_path_full_report_surfaces_agree_on_error_not_equality() -> Result<(), String> {
    let ok_reader = "() => 'ok'";
    for (label, imports, body) in [
        (
            "vitest",
            VITEST,
            format!("expect(await load({ok_reader})).toBeTruthy()"),
        ),
        (
            "ava",
            AVA,
            format!("t.true((await load({ok_reader})) !== '')"),
        ),
    ] {
        let (_repo, output, finding) = check_error_path_repo(
            SOURCE,
            "load",
            "    return Promise.resolve('')",
            "    return Promise.reject(error)",
            imports,
            &body,
        )?;
        assert_eq!(finding["classification"], "weakly_exposed", "{label}");
        for field in ["recommended_next_step", "suggested_next_action"] {
            let text = finding[field].as_str().unwrap_or_default();
            assert_error_path_advice_not_exact_value_equality(text, &format!("{label}:{field}"));
            assert!(
                text.contains("asserts the exact error"),
                "{label}:{field}: {text}"
            );
        }
        let discriminate = finding["ripr"]["discriminate"]["summary"]
            .as_str()
            .unwrap_or_default();
        assert_error_path_advice_not_exact_value_equality(
            discriminate,
            &format!("{label}:discriminate"),
        );
        assert!(
            discriminate.contains("error path"),
            "{label}: {discriminate}"
        );
        let human =
            render_check(&output, &OutputFormat::HumanFull).map_err(|error| error.to_string())?;
        assert_error_path_advice_not_exact_value_equality(&human, &format!("{label}:human"));
        assert!(
            human.contains("asserts the exact error"),
            "{label}: {human}"
        );
        if label == "ava" {
            let test_file = load_test_file_contents(imports, "load", &body);
            ava_test_registration_binds_context(&test_file)?;
            run_generated_ava_test_module(&test_file)?;
        }
    }
    Ok(())
}

#[test]
fn a_changed_literal_rejection_avoids_exact_value_equality_advice() -> Result<(), String> {
    for (imports, body, hint) in [
        (
            VITEST,
            "expect(await load().catch((error) => error)).toBeTruthy()",
            "`rejects`",
        ),
        (
            AVA,
            "t.true(Boolean(await load().catch((error) => error)))",
            "t.throwsAsync",
        ),
    ] {
        let (_repo, _, finding) = check_error_path_repo(
            LITERAL_REJECT_SOURCE,
            "load",
            "  return Promise.reject('old')",
            "  return Promise.reject('boom')",
            imports,
            body,
        )?;
        assert_eq!(finding["classification"], "weakly_exposed", "{imports}");
        let step = finding["recommended_next_step"]
            .as_str()
            .unwrap_or_default();
        assert_error_path_advice_not_exact_value_equality(step, imports);
        assert!(step.contains(hint), "{step}");
        let discriminate = finding["ripr"]["discriminate"]["summary"]
            .as_str()
            .unwrap_or_default();
        assert_error_path_advice_not_exact_value_equality(discriminate, imports);
    }
    Ok(())
}

#[test]
fn literal_rejection_smoke_fixture_runs_with_catch_before_assertion() -> Result<(), String> {
    let body = "t.true(Boolean(await load().catch((error) => error)))";
    let test_file = load_test_file_contents(AVA, "load", body);
    run_generated_ava_test_module_with_load(&test_file, LITERAL_REJECT_JS)?;
    Ok(())
}

#[test]
fn handled_error_path_summaries_describe_what_the_caller_observes() -> Result<(), String> {
    let caught = "return (e as Error).message";
    let source = format!(
        r#"function mk(message: string) {{ return new Error(message) }}
export function load(x: number) {{
  try {{
    if (x < 0) {{
      throw mk('new')
    }}
    return "ok"
  }} catch (e) {{ {caught} }}
}}
"#
    );
    let (_repo, output, finding) = check_error_path_repo(
        &source,
        "load",
        "      throw mk('old')",
        "      throw mk('new')",
        VITEST,
        "expect(await load(-1)).toBeTruthy()",
    )?;
    assert_eq!(finding["classification"], "weakly_exposed");
    let step = finding["recommended_next_step"]
        .as_str()
        .unwrap_or_default();
    assert!(step.contains("return value"), "{step}");
    let discriminate = finding["ripr"]["discriminate"]["summary"]
        .as_str()
        .unwrap_or_default();
    assert!(discriminate.contains("caller"), "{discriminate}");
    assert!(
        !discriminate.contains("thrown or rejected error with"),
        "{discriminate}"
    );
    let missing = output.findings[0]
        .missing
        .iter()
        .map(|entry| entry.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        missing.contains("caller") || missing.contains("return value"),
        "{missing}"
    );
    assert!(
        !missing.contains("throw/reject check rather than"),
        "{missing}"
    );
    Ok(())
}

#[test]
fn a_return_value_change_still_asks_for_an_exact_value_assertion() -> Result<(), String> {
    let source = "export function load(x: number): number {\n  return x + 2\n}\n";
    let (_, class, step) = advice(
        source,
        "load",
        "  return x + 1",
        "  return x + 2",
        VITEST,
        "expect(load(1)).toBeTruthy()",
        Some(ripr::domain::ProbeFamily::ReturnValue),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    assert!(
        step.contains("toBe / toEqual") || step.contains("exact-value assertion"),
        "{step}"
    );
    Ok(())
}

#[test]
fn a_handler_can_change_what_reaches_the_caller() -> Result<(), String> {
    let caught = "return (e as Error).message";
    for (edit, handler, local) in [
        ("throw mk('new')", caught, true),
        ("return await Promise.reject(mk('new'))", caught, true),
        ("return Promise.reject(mk('new'))", caught, false),
        ("throw mk('new')", "throw e", false),
    ] {
        let modifier = if edit.starts_with("return") {
            "async "
        } else {
            ""
        };
        let after = format!("      {edit}");
        let source = format!(
            r#"function mk(message: string) {{ return new Error(message) }}
export {modifier}function load(x: number) {{
  try {{
    if (x < 0) {{
{after}
    }}
    return "ok"
  }} catch (e) {{ {handler} }}
}}
"#
        );
        let (_, class, step) = advice(
            &source,
            "load",
            &after.replace("new", "old"),
            &after,
            VITEST,
            if local {
                "expect(await load(-1)).toBeTruthy()"
            } else {
                "try { await load(-1) } catch (e) { expect(e).toBeTruthy() }"
            },
            None,
        )?;
        assert_eq!(class, ExposureClass::WeaklyExposed);
        assert_eq!(step.contains("return value"), local, "{edit}: {step}");
        assert_eq!(
            step.contains("asserts the exact error"),
            !local,
            "{edit}: {step}"
        );
        assert!(!local || !step.contains("toThrow"), "{step}");
        assert!(step.contains("fails on the old version"), "{step}");
    }
    Ok(())
}

#[test]
fn check_the_error_property_that_changed() -> Result<(), String> {
    for (old, new, property) in [
        ("'bad input here'", "'bad input'", "full message"),
        ("'bad', 400", "'bad', 422", "code"),
        (
            "'bad', 400, TypeError",
            "'bad', 400, RangeError",
            "constructor",
        ),
    ] {
        let source = format!(
            r#"function mk(message: string, code = 400, kind = Error) {{
  return Object.assign(new kind(message), {{ code }})
}}
export function load(x: number) {{
  if (x < 0) {{
    throw mk({new})
  }}
  return "ok"
}}
"#
        );
        for body in [
            "try { await load(-1) } catch (e) { expect(e).toBeTruthy() }",
            "expect(() => load(-1)).toThrow()",
        ] {
            let (_, class, step) = advice(
                &source,
                "load",
                &format!("    throw mk({old})"),
                &format!("    throw mk({new})"),
                VITEST,
                body,
                None,
            )?;
            assert_eq!(class, ExposureClass::WeaklyExposed);
            assert!(
                step.contains(property) && step.contains("fails on the old version"),
                "{step}"
            );
            assert!(step.contains("substring"), "{step}");
        }
    }
    Ok(())
}

#[test]
fn a_rejection_handler_observes_its_receiver_not_its_own_callback() -> Result<(), String> {
    for (start, end, handled) in [
        (
            "return Promise.resolve().then(() => {",
            "}).catch((e: Error) => e.message)",
            true,
        ),
        (
            "return Promise.resolve().then(() => {",
            "}).then(undefined, (e: Error) => e.message)",
            true,
        ),
        (
            "const p = Promise.resolve().then(() => {",
            "})\n  return await p.catch((e: Error) => e.message)",
            true,
        ),
        (
            "const p = Promise.resolve().then(() => {",
            "})\n  return await p.then(v => v).catch((e: Error) => e.message)",
            true,
        ),
        (
            "const p = Promise.resolve().then(() => {",
            "})\n  try { return await p } catch (e) { return (e as Error).message }",
            true,
        ),
        (
            "const p = Promise.resolve().then(() => {",
            "})\n  try { return p } catch (e) { return (e as Error).message }",
            false,
        ),
        (
            "let p: Promise<never>\n  p = Promise.resolve().then(() => {",
            "})\n  return await p.catch((e: Error) => e.message)",
            true,
        ),
        (
            "let p = Promise.resolve().then(() => {",
            "})\n  const initial = p\n  p = Promise.reject(new Error('different'))\n  await p.catch((e: Error) => e.message)\n  return initial",
            false,
        ),
        (
            "const p = Promise.resolve().then(() => {",
            "})\n  { const p = Promise.resolve(1); await p.catch(() => 0) }\n  return p",
            false,
        ),
        (
            "return Promise.resolve().then(() => {",
            "}).then(value => value)",
            false,
        ),
        ("return Promise.reject(1).catch(() => {", "})", false),
    ] {
        let source = format!(
            r#"function mk(message: string) {{ return new Error(message) }}
export async function load() {{
  {start}
    throw mk("new")
  {end}
}}
"#
        );
        let (_, class, step) = advice(
            &source,
            "load",
            r#"    throw mk("old")"#,
            r#"    throw mk("new")"#,
            VITEST,
            if handled {
                "expect(await load()).toBeTruthy()"
            } else {
                "try { await load() } catch (e) { expect(e).toBeTruthy() }"
            },
            None,
        )?;
        assert_eq!(class, ExposureClass::WeaklyExposed);
        assert_eq!(step.contains("return value"), handled, "{source}: {step}");
        assert_eq!(
            step.contains("asserts the exact error"),
            !handled,
            "{source}: {step}"
        );
        assert!(step.contains("fails on the old version"), "{step}");
    }
    Ok(())
}
