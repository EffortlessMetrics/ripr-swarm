//! RIPR-SPEC-0243 / #18059: an exact assertion credits a side-effect edit only
//! when the asserted expression reads state the changed statement writes.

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

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// A one-line replacement diff: `old_line` (1-based line `at` of `old`) became
/// `new_line` in the committed `new` text.
fn diff(old: &str, new: &str) -> Result<String, String> {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    assert_eq!(old_lines.len(), new_lines.len(), "one replaced line");
    let at = old_lines
        .iter()
        .zip(&new_lines)
        .position(|(a, b)| a != b)
        .ok_or("the seeded change must differ")?;
    let mut out = format!(
        "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,{n} +1,{n} @@\n",
        n = old_lines.len()
    );
    for (index, line) in old_lines.iter().enumerate() {
        if index == at {
            out.push_str(&format!("-{line}\n+{}\n", new_lines[index]));
        } else {
            out.push_str(&format!(" {line}\n"));
        }
    }
    Ok(out)
}

fn finding(old: &str, new: &str, test_body: &str) -> Result<Value, String> {
    finding_with(old, new, test_body, &[])
}

/// [`finding`] with `extra` (path, contents) files beside the owner and test.
fn finding_with(
    old: &str,
    new: &str,
    test_body: &str,
    extra: &[(&str, &str)],
) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-effect-target-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
    )?;
    write_file(root, "src/m.ts", new)?;
    write_file(
        root,
        "test/m.test.ts",
        &format!("import {{ expect, test }} from 'vitest';\n{test_body}\n"),
    )?;
    for (path, contents) in extra {
        write_file(root, path, contents)?;
    }
    write_file(root, "change.diff", &diff(old, new)?)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!("ripr check exited {}", output.status));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))?;
    assert_eq!(findings.len(), 1, "one changed statement: {report}");
    let finding = findings.first().ok_or("missing finding")?.clone();
    // Fixture construction: the changed statement is a side effect that the
    // one test reaches by a direct owner call with an exact assertion.
    assert_eq!(finding["probe"]["family"], "side_effect", "{finding}");
    assert_eq!(
        finding["related_tests"][0]["relation_reason"], "direct_owner_call",
        "{finding}"
    );
    assert_eq!(
        finding["related_tests"][0]["oracle_strength"], "strong",
        "{finding}"
    );
    Ok(finding)
}

fn class(old: &str, new: &str, test_body: &str) -> Result<String, String> {
    let finding = finding(old, new, test_body)?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing class: {finding}"))
}

const LOG_TEST: &str = "import { log, process } from '../src/m';\ntest('p', () => {\n  process(2);\n  expect(log).toEqual(['start']);\n});";

fn owner(effect: &str, helper: &str) -> String {
    format!(
        "export const log: string[] = [];\nexport function process(n: number): number {{\n  log.push('start');\n  {effect}\n  return n * 2;\n}}\n{helper}\n"
    )
}

#[test]
fn a_call_that_never_writes_the_asserted_state_is_not_observed() -> Result<(), String> {
    let helper = "function audit(msg: string): void {\n  void msg;\n}";
    let old = owner("audit('processed ' + n);", helper);
    let new = owner(";", helper);
    assert_eq!(class(&old, &new, LOG_TEST)?, "weakly_exposed");
    Ok(())
}

#[test]
fn a_nested_helper_that_never_writes_the_asserted_state_is_not_observed() -> Result<(), String> {
    let helper = "function audit(msg: string): void {\n  format(msg);\n}\nfunction format(msg: string): string {\n  return msg + '!';\n}";
    let old = owner("audit('processed ' + n);", helper);
    let new = owner(";", helper);
    assert_eq!(class(&old, &new, LOG_TEST)?, "weakly_exposed");
    Ok(())
}

#[test]
fn the_statement_that_writes_the_asserted_state_is_still_observed() -> Result<(), String> {
    let helper = "function audit(msg: string): void {\n  void msg;\n}";
    let old = owner("audit('processed ' + n);", helper);
    let new = old.replace("log.push('start');", "log.push('begin');");
    assert_eq!(class(&old, &new, LOG_TEST)?, "exposed");
    Ok(())
}

#[test]
fn a_helper_that_writes_the_asserted_state_is_still_observed() -> Result<(), String> {
    // Control: `record` pushes onto `log`, directly or one call down.
    for helper in [
        "function record(msg: string): void {\n  log.push(msg);\n}",
        "function record(msg: string): void {\n  push(msg);\n}\nfunction push(msg: string): void {\n  log.push(msg);\n}",
    ] {
        let old = format!(
            "export const log: string[] = [];\nexport function process(n: number): number {{\n  record('processed ' + n);\n  return n * 2;\n}}\n{helper}\n"
        );
        let new = old.replace("record('processed ' + n);", ";");
        let test = LOG_TEST.replace("['start']", "['processed 2']");
        assert_eq!(class(&old, &new, &test)?, "exposed", "{helper}");
    }
    Ok(())
}

#[test]
fn an_unresolvable_callee_keeps_the_side_channel_reading() -> Result<(), String> {
    // The callee is not defined in the owner's file, so static reading cannot
    // rule out that it writes the asserted state.
    let old = "import { audit } from './audit';\nexport function process(n: number): number {\n  audit('processed ' + n);\n  return n * 2;\n}\n";
    let new = old.replace("audit('processed ' + n);", ";");
    assert_eq!(class(old, &new, LOG_TEST)?, "exposed");
    Ok(())
}

#[test]
fn a_computed_callee_keeps_the_side_channel_reading() -> Result<(), String> {
    // `handlers[key]()` can run any callback the test passed in, so static
    // reading cannot rule out that it writes the asserted state.
    let old = "export function process(handlers: Record<string, () => void>, key: string): void {\n  handlers[key]();\n}\n";
    let new = "export function process(handlers: Record<string, () => void>, key: string): void {\n  handlers.fallback();\n}\n";
    let test = "import { process } from '../src/m';\ntest('p', () => {\n  let called = false;\n  process({ run: () => { called = true; } }, 'run');\n  expect(called).toBe(true);\n});";
    assert_eq!(class(old, new, test)?, "exposed");
    Ok(())
}

fn helper_case(helper: &str) -> Result<String, String> {
    let old = owner("audit('processed ' + n);", helper);
    let new = owner(";", helper);
    class(&old, &new, LOG_TEST)
}

#[test]
fn an_unresolvable_method_inside_a_helper_does_not_reach_the_asserted_state() -> Result<(), String>
{
    // `forEach` on a literal and `trim` are methods whose receivers and
    // arguments do not name `log` and that no test code can replace.
    for helper in [
        "function audit(msg: string): void {\n  [msg].forEach((x) => void x);\n}",
        "function audit(msg: string): void {\n  msg.trim();\n}",
    ] {
        assert_eq!(helper_case(helper)?, "weakly_exposed", "{helper}");
    }
    Ok(())
}

#[test]
fn a_property_or_string_named_like_the_asserted_state_is_not_the_state() -> Result<(), String> {
    // `console.log(msg)` and a string mentioning `log` are not the module `log`.
    let helper = "function audit(msg: string): void {\n  void msg;\n}";
    let old = owner("audit('log ' + n);", helper);
    let new = owner(";", helper);
    assert_eq!(class(&old, &new, LOG_TEST)?, "weakly_exposed");
    // `other.log.push(..)` writes a property of another object.
    let helper = "const other = { log: [] as string[] };";
    let old = owner("other.log.push('x' + n);", helper);
    let new = owner(";", helper);
    assert_eq!(class(&old, &new, LOG_TEST)?, "weakly_exposed");
    Ok(())
}

#[test]
fn a_method_on_an_instance_that_writes_other_state_is_not_observed() -> Result<(), String> {
    let old = "export class P {\n  log: string[] = [];\n  other: string[] = [];\n  record(v: string) { this.other.push(v); }\n  process(n: number): number {\n    this.log.push('start');\n    this.record('x');\n    return n * 2;\n  }\n}\n";
    let new = old.replace("    this.record('x');\n", "    ;\n");
    let test = "import { P } from '../src/m';\ntest('p', () => {\n  const p = new P();\n  p.process(2);\n  expect(p.log).toEqual(['start']);\n});";
    assert_eq!(class(old, &new, test)?, "weakly_exposed");
    // Control: the same method writing `this.log` is observed.
    let old = old.replace("this.other.push(v)", "this.log.push(v)");
    let new = old.replace("    this.record('x');\n", "    ;\n");
    let test = test.replace("['start']", "['start', 'x']");
    assert_eq!(class(&old, &new, &test)?, "exposed");
    Ok(())
}

#[test]
fn a_same_named_function_is_not_the_called_method() -> Result<(), String> {
    // `new Other().audit(..)` runs the class method, not the top-level
    // `audit` that writes `log`. Two declarations share the name and the
    // reading does not scope methods to classes, so the call stays
    // unresolved and keeps main's reading rather than guess.
    let old = "export const log: string[] = [];\nfunction audit(m: string): void {\n  log.push(m);\n}\nclass Other {\n  audit(m: string): void {\n    void m;\n  }\n}\nexport function process(n: number): number {\n  log.push('start');\n  new Other().audit('x' + n);\n  return n * 2;\n}\n";
    let new = old.replace("  new Other().audit('x' + n);\n", "  ;\n");
    assert_eq!(class(old, &new, LOG_TEST)?, "exposed");
    Ok(())
}

#[test]
fn a_helper_handed_the_asserted_state_is_still_observed() -> Result<(), String> {
    let old = "export const log: string[] = [];\nfunction add(arr: string[], v: string): void {\n  arr.push(v);\n}\nexport function process(n: number): number {\n  log.push('start');\n  add(log, 'x');\n  return n * 2;\n}\n";
    let new = old.replace("  add(log, 'x');\n", "  ;\n");
    let test = LOG_TEST.replace("['start']", "['start', 'x']");
    assert_eq!(class(old, &new, &test)?, "exposed");
    Ok(())
}

#[test]
fn a_parameter_type_literal_does_not_hide_the_helper_body() -> Result<(), String> {
    let old = "export const log: string[] = [];\nfunction note(opts: { v: string }): void {\n  log.push(opts.v);\n}\nexport function process(n: number): number {\n  log.push('start');\n  note({ v: 'x' });\n  return n * 2;\n}\n";
    let new = old.replace("  note({ v: 'x' });\n", "  ;\n");
    let test = LOG_TEST.replace("['start']", "['start', 'x']");
    assert_eq!(class(old, &new, &test)?, "exposed");
    Ok(())
}

#[test]
fn a_call_statement_is_not_a_declaration_of_its_callee() -> Result<(), String> {
    // `audit(..)` on a line of its own is a call, not a declaration whose
    // "body" is the next block.
    let old = "export const log: string[] = [];\nexport function process(n: number): number {\n  log.push('start');\n  audit('a' + n)\n  if (n) {\n    log.push('x');\n  }\n  return n * 2;\n}\nfunction audit(msg: string): void {\n  void msg;\n}\n";
    let new = old.replace("  audit('a' + n)\n", "  ;\n");
    assert_eq!(class(old, &new, LOG_TEST)?, "weakly_exposed");
    Ok(())
}

#[test]
fn an_inherited_or_ambiguous_method_keeps_the_side_channel_reading() -> Result<(), String> {
    // #18323 review: `this.record` resolves to no body in this file when it
    // is inherited from an imported base class, and to two bodies when two
    // classes declare it. Neither rules out a write to `this.log`.
    let test = "import { P } from '../src/m';\ntest('p', () => {\n  const p = new P();\n  p.process(2);\n  expect(p.log).toEqual(['x']);\n});";
    let inherited = "import { Base } from './base';\nexport class P extends Base {\n  process(n: number): number {\n    this.record('x');\n    return n * 2;\n  }\n}\n";
    let ambiguous = "export class Q {\n  record(v: string) { void v; }\n}\nexport class P {\n  log: string[] = [];\n  record(v: string) { this.log.push(v); }\n  process(n: number): number {\n    this.record('x');\n    return n * 2;\n  }\n}\n";
    for old in [inherited, ambiguous] {
        let new = old.replace("    this.record('x');\n", "    ;\n");
        assert_eq!(class(old, &new, test)?, "exposed", "{old}");
    }
    Ok(())
}

#[test]
fn a_spy_call_record_keeps_the_side_channel_reading() -> Result<(), String> {
    // #18323 review: a spy's recorded calls are written by the call it wraps
    // (`console.log`), which no name path of `spy` follows.
    let old =
        "export function process(n: number): number {\n  console.log('x');\n  return n * 2;\n}\n";
    let new = old.replace("  console.log('x');\n", "  ;\n");
    for observed in ["spy.mock.calls.length", "spy.mock.calls[0].length"] {
        let test = format!(
            "import {{ vi }} from 'vitest';\nimport {{ process }} from '../src/m';\ntest('p', () => {{\n  const spy = vi.spyOn(console, 'log');\n  process(2);\n  expect({observed}).toBe(1);\n}});"
        );
        assert_eq!(class(old, &new, &test)?, "exposed", "{test}");
    }
    Ok(())
}

#[test]
fn an_arrow_helper_above_the_last_line_is_read_from_its_own_initializer() -> Result<(), String> {
    // #18766 review: the initializer offset of `const audit = (..) => {..}`
    // was taken from the end of the file, so an arrow helper on any line but
    // the last was read from the wrong text.
    for (helper_body, expected) in [
        ("log.push(msg);", "exposed"),
        ("void msg;", "weakly_exposed"),
    ] {
        let helper = format!(
            "const audit = (msg: string): void => {{\n  {helper_body}\n}};\nexport const tail = 1;"
        );
        let old = owner("audit('processed ' + n);", &helper);
        let new = owner(";", &helper);
        let test = if expected == "exposed" {
            LOG_TEST.replace("['start']", "['start', 'processed 2']")
        } else {
            LOG_TEST.to_string()
        };
        assert_eq!(class(&old, &new, &test)?, expected, "{helper}");
    }
    Ok(())
}

#[test]
fn a_method_the_test_file_replaces_keeps_the_side_channel_reading() -> Result<(), String> {
    // #18766 queue look-ahead (cli_smoke typescript_effect_aliases) and
    // ninth review: the test file replaces `console.log` with code that
    // writes the asserted `log`, so deleting `console.log('x')` is observed
    // even though `console` is a builtin. Each spelling below makes the real
    // vitest test fail on the deletion.
    let old = "export const log: string[] = [];\nexport function process(n: number): number {\n  console.log('x');\n  return n * 2;\n}\n";
    let new = old.replace("  console.log('x');\n", "  ;\n");
    let file = |before: &str, setup: &str| {
        format!(
            "import {{ beforeEach, vi }} from 'vitest';\nimport {{ log, process }} from '../src/m';\n{before}\ntest('p', () => {{\n  {setup}\n  process(2);\n  expect(log).toEqual(['x']);\n}});"
        )
    };
    let push = "(v: string) => { log.push(v); }";
    for (before, setup) in [
        ("", format!("console.log = {push};")),
        ("", format!("console['log'] = {push};")),
        ("", format!("globalThis.console.log = {push};")),
        (
            "",
            format!("vi.spyOn(console, 'log').mockImplementation({push});"),
        ),
        (
            "",
            format!("vi.spyOn(console, \"log\").mockImplementation({push});"),
        ),
        ("", format!("vi.stubGlobal('console', {{ log: {push} }});")),
        ("", format!("Object.assign(console, {{ log: {push} }});")),
        (
            "",
            format!("Object.defineProperty(console, 'log', {{ value: {push} }});"),
        ),
        (
            &format!("beforeEach(() => {{ console.log = {push}; }});") as &str,
            String::new(),
        ),
        (
            &format!("function capture() {{ console.log = {push}; }}"),
            "capture();".to_string(),
        ),
        (&format!("console.log = {push};"), String::new()),
    ] {
        let test = file(before, &setup);
        assert_eq!(class(old, &new, &test)?, "exposed", "{test}");
    }
    Ok(())
}

#[test]
fn a_test_local_that_may_hold_the_state_keeps_the_side_channel_reading() -> Result<(), String> {
    // #18766 queue look-ahead (typescript_effect_owner_result_alias): a local
    // copied from other state, built from a call, or written after its
    // declaration may hold exactly what the changed statement writes.
    let old = "export const log: string[] = [];\nexport function process(n: number): string[] {\n  log.push('x');\n  return log;\n}\n";
    let new = old.replace("  log.push('x');\n", "  ;\n");
    for body in [
        "  process(2);\n  const seen = log;\n  expect(seen).toEqual(['x']);",
        "  const r = process(2);\n  expect(r[0]).toBe('x');",
        "  const out: string[] = [];\n  process(2);\n  out.push(log[0]);\n  expect(out).toEqual(['x']);",
        "  let captured = '';\n  process(2);\n  captured = log[0];\n  expect(captured).toBe('x');",
    ] {
        let test =
            format!("import {{ log, process }} from '../src/m';\ntest('p', () => {{\n{body}\n}});");
        assert_eq!(class(old, &new, &test)?, "exposed", "{body}");
    }
    // Control: a literal local nothing else touches cannot see the deletion.
    let test = "import { process } from '../src/m';\ntest('p', () => {\n  const seen = 0;\n  process(2);\n  expect(seen).toBe(0);\n});";
    assert_eq!(class(old, &new, test)?, "weakly_exposed");
    Ok(())
}

#[test]
fn a_global_receiver_keeps_the_side_channel_reading() -> Result<(), String> {
    // Ninth review on #18766: a global the owner file does not declare can be
    // replaced by any file the runner loads (a helper module, a setup file),
    // not only by the test file. Each of these vitest tests fails on the
    // deletion of `console.log('x')`, so main's `exposed` reading stands.
    let old = "export const log: string[] = [];\nexport function process(n: number): number {\n  console.log('x');\n  return n * 2;\n}\n";
    let new = old.replace("  console.log('x');\n", "  ;\n");
    let helper = "import { log } from '../src/m';\nexport function capture(): void {\n  console.log = (v: string) => { log.push(v); };\n}\n";
    let test = "import { log, process } from '../src/m';\nimport { capture } from './helpers';\ntest('p', () => {\n  capture();\n  process(2);\n  expect(log).toEqual(['x']);\n});";
    let finding = finding_with(old, &new, test, &[("test/helpers.ts", helper)])?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    let setup = "import { log } from '../src/m';\nconsole.log = (v: string) => { log.push(v); };\n";
    let config = "import { defineConfig } from 'vitest/config';\nexport default defineConfig({ test: { setupFiles: ['./test/setup.ts'] } });\n";
    let test = "import { log, process } from '../src/m';\ntest('p', () => {\n  process(2);\n  expect(log).toEqual(['x']);\n});";
    let finding = finding_with(
        old,
        &new,
        test,
        &[("test/setup.ts", setup), ("vitest.config.ts", config)],
    )?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    // A helper that only logs through `console` keeps the reading too: the
    // global may be replaced where this file cannot see.
    for helper in [
        "function audit(msg: string): void {\n  console.info(msg);\n}",
        "function audit(msg: string): void {\n  console.log(msg);\n}",
    ] {
        assert_eq!(helper_case(helper)?, "exposed", "{helper}");
    }
    // Control: a receiver the owner file declares is still resolved.
    let helper = "const sink = { write(m: string) { void m; } };\nfunction audit(msg: string): void {\n  sink.write(msg);\n}";
    assert_eq!(helper_case(helper)?, "weakly_exposed", "{helper}");
    Ok(())
}

#[test]
fn a_method_or_constructor_declared_in_the_owner_file_is_read() -> Result<(), String> {
    // #18766 Graphite review: a method on a receiver the owner file declares,
    // and a constructor the statement runs, can write module state.
    for helper in [
        "const logger = { info(m: string) { log.push(m); } };\nfunction audit(msg: string): void {\n  logger.info(msg);\n}",
        "class Recorder {\n  constructor(m: string) {\n    log.push(m);\n  }\n}\nfunction audit(msg: string): void {\n  new Recorder(msg);\n}",
    ] {
        let old = owner("audit('processed ' + n);", helper);
        let new = owner(";", helper);
        let test = LOG_TEST.replace("['start']", "['start', 'processed 2']");
        assert_eq!(class(&old, &new, &test)?, "exposed", "{helper}");
    }
    let old = "export class P {\n  log: string[] = [];\n  logger = { info: (v: string) => { this.log.push(v); } };\n  process(n: number): number {\n    this.log.push('start');\n    this.logger.info('x');\n    return n * 2;\n  }\n}\n";
    let new = old.replace("    this.logger.info('x');\n", "    ;\n");
    let test = "import { P } from '../src/m';\ntest('p', () => {\n  const p = new P();\n  p.process(2);\n  expect(p.log).toEqual(['start', 'x']);\n});";
    assert_eq!(class(old, &new, test)?, "exposed");
    // Control: a declared method that writes other state is still resolved.
    let helper = "const logger = { info(m: string) { void m; } };\nfunction audit(msg: string): void {\n  logger.info(msg);\n}";
    assert_eq!(helper_case(helper)?, "weakly_exposed", "{helper}");
    Ok(())
}

#[test]
fn an_exported_receiver_keeps_the_side_channel_reading() -> Result<(), String> {
    // Ninth review on #18766: the test can replace a method on a receiver the
    // owner module exports, so only module-private receivers are resolved.
    let old = "export const log: string[] = [];\nexport const sink = { write(m: string) { void m; } };\nexport function process(n: number): number {\n  sink.write('x');\n  return n * 2;\n}\n";
    let new = old.replace("  sink.write('x');\n", "  ;\n");
    for setup in [
        "sink.write = (v: string) => { log.push(v); };",
        "vi.spyOn(sink, 'write').mockImplementation((v: string) => { log.push(v); });",
    ] {
        let test = format!(
            "import {{ vi }} from 'vitest';\nimport {{ log, process, sink }} from '../src/m';\ntest('p', () => {{\n  {setup}\n  process(2);\n  expect(log).toEqual(['x']);\n}});"
        );
        assert_eq!(class(old, &new, &test)?, "exposed", "{setup}");
    }
    // `export { sink }` exports it too.
    let old = old.replace("export const sink", "const sink") + "export { sink };\n";
    let new = old.replace("  sink.write('x');\n", "  ;\n");
    let test = "import { log, process } from '../src/m';\ntest('p', () => {\n  process(2);\n  expect(log).toEqual([]);\n});";
    assert_eq!(class(&old, &new, test)?, "exposed");
    Ok(())
}

#[test]
fn a_private_receiver_the_file_hands_out_keeps_the_side_channel_reading() -> Result<(), String> {
    // Ninth review on #18766, round 4: the receiver binding is private, but
    // the owner file exports a way to replace its method. Each vitest test
    // passes on the old source and fails once `sink.write('x')` is deleted,
    // so main's `exposed` reading stands.
    let body =
        "export function process(n: number): number {\n  sink.write('x');\n  return n * 2;\n}\n";
    let cases = [
        (
            "export class Sink {\n  write(m: string) { void m; }\n}\nconst sink = new Sink();\n",
            "import { log, process, Sink } from '../src/m';",
            "Sink.prototype.write = (v: string) => { log.push(v); };",
        ),
        (
            "const sink = { write(m: string) { void m; } };\nexport function wire(f: (m: string) => void): void {\n  sink.write = f;\n}\n",
            "import { log, process, wire } from '../src/m';",
            "wire((v: string) => { log.push(v); });",
        ),
        (
            "const sink = { write(m: string) { void m; } };\nexport function get() {\n  return sink;\n}\n",
            "import { log, process, get } from '../src/m';",
            "get().write = (v: string) => { log.push(v); };",
        ),
        (
            "class Sink {\n  write(m: string) { void m; }\n}\nconst sink = new Sink();\nexport function make() {\n  return new Sink();\n}\n",
            "import { log, process, make } from '../src/m';",
            "Object.getPrototypeOf(make()).write = (v: string) => { log.push(v); };",
        ),
        (
            "const sink = {\n  write(m: string) { void m; },\n  set(f: (m: string) => void) { this.write = f; },\n};\nexport function wire(f: (m: string) => void): void {\n  sink.set(f);\n}\n",
            "import { log, process, wire } from '../src/m';",
            "wire((v: string) => { log.push(v); });",
        ),
    ];
    for (declarations, import, setup) in cases {
        let old = format!("export const log: string[] = [];\n{declarations}{body}");
        let new = old.replace("  sink.write('x');\n", "  ;\n");
        let test = format!(
            "{import}\ntest('p', () => {{\n  {setup}\n  process(2);\n  expect(log).toEqual(['x']);\n}});"
        );
        assert_eq!(class(&old, &new, &test)?, "exposed", "{declarations}");
    }
    // Controls: a sealed private receiver (an object literal or an instance
    // of a private class that nothing else names) is still resolved.
    for declarations in [
        "const sink = { write(m: string) { void m; } };\n",
        "class Sink {\n  write(m: string) { void m; }\n}\nconst sink = new Sink();\n",
    ] {
        let old = format!("export const log: string[] = [];\n{declarations}{body}");
        let new = old.replace("  sink.write('x');\n", "  ;\n");
        let test = "import { log, process } from '../src/m';\ntest('p', () => {\n  process(2);\n  expect(log).toEqual([]);\n});";
        assert_eq!(class(&old, &new, test)?, "weakly_exposed", "{declarations}");
    }
    Ok(())
}

#[test]
fn a_line_inside_a_longer_statement_keeps_the_side_channel_reading() -> Result<(), String> {
    // A changed call argument on its own line is written by the call around
    // it (`log.push(` on the line above), which a one-line reading does not
    // see, so main's reading stands (queue clash with #18612's query rows).
    let old = "export const log: string[] = [];\nexport function process(n: number): number {\n  log.push(\n    n > 1 ? 'big' : 'small',\n  );\n  return n * 2;\n}\n";
    let new = old.replace("n > 1 ? 'big' : 'small',", "true ? 'big' : 'small',");
    // `process(0)` takes the `'small'` arm, so the collapsed `true` changes
    // what is pushed and the exact assertion notices.
    let test = "import { log, process } from '../src/m';\ntest('p', () => {\n  process(0);\n  expect(log).toEqual(['small']);\n});";
    assert_eq!(class(old, &new, test)?, "exposed");
    Ok(())
}

#[test]
fn a_renamed_import_keeps_the_side_channel_reading() -> Result<(), String> {
    // #18766 Graphite review: an aliased or namespace import names the
    // owner's state differently, so the `record(..)` call, whose body writes `log[0]`, cannot be
    // matched by the test's name for it. Main's reading stands.
    let old = "export const log: string[] = [];\nfunction record(v: string): void {\n  log[0] = v;\n}\nexport function bump(n: number): number {\n  record('x');\n  return n;\n}\n";
    let new = old.replace("  record('x');\n", "  ;\n");
    for (import, read) in [
        ("import { bump, log as seen } from '../src/m';", "seen"),
        (
            "import { bump } from '../src/m';\nimport * as m from '../src/m';",
            "m.log",
        ),
    ] {
        let test = format!(
            "{import}\ntest('p', () => {{\n  bump(1);\n  expect({read}).toEqual(['x']);\n}});"
        );
        assert_eq!(class(old, &new, &test)?, "exposed", "{import}");
    }
    Ok(())
}

#[test]
fn a_test_built_instance_written_under_another_name_is_still_observed() -> Result<(), String> {
    // #18766 Graphite review: owner code reaches a test-built instance
    // through its own name (`store.items` in the called method), not the
    // test's `s`. The control
    // that still withdraws (a method writing another member) is
    // `a_method_on_an_instance_that_writes_other_state_is_not_observed`.
    let old = "export class Store {\n  items: string[] = [];\n  put(v: string): void {\n    const store = this;\n    store.items = [v];\n  }\n  add(v: string): string {\n    this.put(v);\n    return v;\n  }\n}\n";
    let new = old.replace("    this.put(v);\n", "    ;\n");
    let test = "import { Store } from '../src/m';\ntest('p', () => {\n  const s = new Store();\n  s.add('x');\n  expect(s.items).toEqual(['x']);\n});";
    assert_eq!(class(old, &new, test)?, "exposed");
    Ok(())
}
