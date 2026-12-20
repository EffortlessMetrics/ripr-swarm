//! RIPR-SPEC-0243 / #18782: a spy on one method credits a side-effect edit
//! only when the changed statement may call that method.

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

/// A diff that replaces the one line of `old` that differs in `new`.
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

/// The class of the side-effect finding when `statement` in the owner is
/// deleted and the test body is `test_lines` after the owner import.
fn class(
    prelude: &str,
    statement: &str,
    helper: &str,
    test_lines: &[&str],
) -> Result<String, String> {
    let old = format!(
        "{prelude}export function process(n: number): number {{\n  {statement}\n  return n * 2;\n}}\n{helper}"
    );
    class_in(&old, statement, test_lines)
}

/// As [`class`], for a whole owner file `old` that holds `statement` on a
/// line of its own.
fn class_in(old: &str, statement: &str, test_lines: &[&str]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let new = old.replacen(&format!("  {statement}\n"), "  ;\n", 1);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-spy-method-{}-{}",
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
    write_file(root, "src/m.ts", &new)?;
    write_file(
        root,
        "test/m.test.ts",
        &format!(
            "import {{ expect, test, vi }} from 'vitest';\nimport {{ process }} from '../src/m';\ntest('p', () => {{\n  {}\n}});\n",
            test_lines.join("\n  ")
        ),
    )?;
    write_file(root, "change.diff", &diff(old, &new)?)?;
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
    let finding = findings
        .iter()
        .find(|finding| finding["probe"]["family"] == "side_effect")
        .ok_or_else(|| format!("missing side-effect finding: {report}"))?;
    // Fixture construction: the deleted statement is a side effect that the
    // one test reaches by a direct owner call with an exact assertion.
    assert_eq!(
        finding["related_tests"][0]["relation_reason"], "direct_owner_call",
        "{finding}"
    );
    assert_eq!(
        finding["related_tests"][0]["oracle_strength"], "strong",
        "{finding}"
    );
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing class: {finding}"))
}

const WARN_SPY: &str = "const warn = vi.spyOn(console, 'warn');";
const WARN_COUNT: &str = "expect(warn.mock.calls.length).toBe(0);";
const LOG_HELPER: &str = "function note(m: string): void {\n  console.log(m);\n}\n";
const WARN_HELPER: &str = "function note(m: string): void {\n  console.warn(m);\n}\n";

#[test]
fn a_spy_on_another_console_method_does_not_observe_the_deleted_call() -> Result<(), String> {
    for (spy, assertion) in [
        (WARN_SPY, WARN_COUNT),
        (WARN_SPY, "expect(warn.mock.calls).toEqual([]);"),
        (WARN_SPY, "expect(warn.mock.calls[0]).toEqual(['x']);"),
        (
            "const warn = vi.spyOn(console, \"warn\").mockImplementation(() => {});",
            WARN_COUNT,
        ),
        ("const warn = jest.spyOn(console, 'warn');", WARN_COUNT),
    ] {
        assert_eq!(
            class(
                "",
                "console.log('x');",
                "",
                &[spy, "process(2);", assertion]
            )?,
            "weakly_exposed",
            "{spy} {assertion}"
        );
    }
    Ok(())
}

#[test]
fn a_spy_on_the_deleted_call_method_still_observes_it() -> Result<(), String> {
    for (statement, spy, assertion) in [
        (
            "console.log('x');",
            "const log = vi.spyOn(console, 'log');",
            "expect(log.mock.calls.length).toBe(1);",
        ),
        (
            "console.warn('x');",
            WARN_SPY,
            "expect(warn.mock.calls.length).toBe(1);",
        ),
    ] {
        assert_eq!(
            class("", statement, "", &[spy, "process(2);", assertion])?,
            "exposed",
            "{statement}"
        );
    }
    Ok(())
}

#[test]
fn a_helper_or_a_call_that_can_throw_keeps_the_reading() -> Result<(), String> {
    let test = [WARN_SPY, "process(2);", WARN_COUNT];
    // A helper may throw on the test's input, which the test would notice.
    assert_eq!(class("", "note('x');", LOG_HELPER, &test)?, "exposed");
    // So may a global conversion, or an argument that is more than a
    // literal or a plain name.
    for statement in [
        "BigInt(n);",
        "String(n);",
        "console.log(n.length);",
        "console.log(n + 1);",
        "console.log(...n);",
        "console.log(-n);",
        "console.log(n);",
        "console.log('%j', 1);",
        "console.log('x')",
    ] {
        assert_eq!(class("", statement, "", &test)?, "exposed", "{statement}");
    }
    assert_eq!(
        class("", "console.log('x', 1, true);", "", &test)?,
        "weakly_exposed"
    );
    // A line or a test file past the size the rule reads.
    let long = format!("console.log('{}');", "x".repeat(240));
    assert_eq!(class("", &long, "", &test)?, "exposed");
    let filler = format!("// {}", "y".repeat(70_000));
    let big = [WARN_SPY, "process(2);", WARN_COUNT, filler.as_str()];
    assert_eq!(class("", "console.log('x');", "", &big)?, "exposed");
    // An owner file where a line is not a whole statement: deleting the
    // call could hand the next statement to the `if` above it, or join two
    // lines a missing semicolon kept apart.
    for (before, after) in [
        ("if (n > 5)\n  ", "console.warn('y');\n  "),
        (
            "const k = n\n  ",
            "[n].forEach(() => console.warn('y'));\n  ",
        ),
    ] {
        let old = format!(
            "export function process(n: number): number {{\n  {before}console.log('x');\n  {after}return n * 2;\n}}\n"
        );
        assert_eq!(
            class_in(&old, "console.log('x');", &test)?,
            "exposed",
            "{before}"
        );
    }
    // A named arrow or function expression is still an owner the rule reads.
    let arrow = "export const twice = (n: number): number => n * 2;\n";
    assert_eq!(
        class(arrow, "console.log('x');", "", &test)?,
        "weakly_exposed"
    );
    // Code the text mask would take for a regex or a comment: the text
    // checks read only a mask the parser agrees with.
    for line in [
        "const o = {} / (console.log = console.warn) / 1;",
        "if (n > 0) ';//' ; console.log = console.warn;",
    ] {
        let old = format!(
            "export function process(n: number): number {{\n  {line}\n  console.log('x');\n  return n * 2;\n}}\n"
        );
        assert_eq!(
            class_in(&old, "console.log('x');", &test)?,
            "exposed",
            "{line}"
        );
    }
    // A recursive owner can sit one call away from a stack overflow, and
    // the logged call is that call. Owner functions call no local function.
    for body in [
        "if (n > 0) {\n    process(n - 1);\n  }\n  ",
        "helper();\n  ",
    ] {
        let old = format!(
            "export function process(n: number): number {{\n  {body}console.log('x');\n  return n * 2;\n}}\nfunction helper(): void {{}}\n"
        );
        assert_eq!(
            class_in(&old, "console.log('x');", &test)?,
            "exposed",
            "{body}"
        );
    }
    // An async owner can absorb a stack overflow and report its depth.
    let old = "export async function process(n: number): Promise<number> {\n  console.log('x');\n  return n * 2;\n}\n";
    assert_eq!(class_in(old, "console.log('x');", &test)?, "exposed");
    // An owner file that reaches the console another way, patches the
    // output stream, or reads its own text.
    let pad = format!("export const pad = '{}';\n", "x".repeat(70_000));
    for prelude in [
        "const g: any = globalThis;\n",
        "const key = 'con' + 'sole';\nconst table: any = {};\ntable[key] = 1;\n",
        "process.stdout.write('');\n",
        "export const size = (): number => String(process).length;\n",
        "export const text = (): string => process.toString();\n",
        "import os from 'node:os';\n",
        // A function whose text is readable through a holder or an inner
        // name, a template that could hold the call as text, a handler.
        "const fns = [function () {}];\n",
        "export const again = function inner(): number { return String(inner).length; };\n",
        "export const banner = `x`;\n",
        "export function guard(): number {\n  try {\n    return 1;\n  } catch (e) {\n    return 2;\n  }\n}\n",
        "export class Holder {}\n",
        // Past the size the rule reads.
        pad.as_str(),
        "export function many(): number {\n  let t = 0;\n  for (let i = 0; i < 3; i++) {\n    t = t + i;\n  }\n  return t;\n}\n",
        "export function until(): number {\n  let t = 0;\n  while (t < 3) {\n    t = t + 1;\n  }\n  return t;\n}\n",
    ] {
        assert_eq!(
            class(prelude, "console.log('x');", "", &test)?,
            "exposed",
            "{prelude}"
        );
    }
    // An owner file that reads a call stack can print a shifted line number.
    let reads_stack = "function where(): string {\n  return String(new Error().stack);\n}\n";
    assert_eq!(
        class("", "console.log('x');", reads_stack, &test)?,
        "exposed"
    );
    // The spy's order against other spies moves when a sibling call goes.
    for read in [
        "expect(warn.mock.invocationCallOrder[0]).toBe(2);",
        "expect(warn.firstCall.callId).toBe(1);",
    ] {
        let ordered = [WARN_SPY, "process(2);", read];
        assert_eq!(
            class("", "console.log('x');", "", &ordered)?,
            "exposed",
            "{read}"
        );
    }
    assert_eq!(class("", "note('x');", WARN_HELPER, &test)?, "exposed");
    let nested = "function note(m: string): void {\n  emit(m);\n}\nfunction emit(m: string): void {\n  console.warn(m);\n}\n";
    assert_eq!(class("", "note('x');", nested, &test)?, "exposed");
    Ok(())
}

#[test]
fn a_callee_that_does_not_resolve_keeps_the_side_channel_reading() -> Result<(), String> {
    let test = [WARN_SPY, "process(2);", WARN_COUNT];
    // An imported callee may call anything.
    assert_eq!(
        class("import { note } from './note';\n", "note('x');", "", &test)?,
        "exposed"
    );
    // A helper that calls an imported function may reach the method through it.
    let through_import = "function note(m: string): void {\n  report(m);\n}\n";
    assert_eq!(
        class(
            "import { report } from './report';\n",
            "note('x');",
            through_import,
            &test
        )?,
        "exposed"
    );
    // A computed member call may be any method.
    assert_eq!(
        class("const level = 'warn';\n", "console[level]('x');", "", &test)?,
        "exposed"
    );
    // A method on another object may call into `console`.
    assert_eq!(
        class(
            "import { logger } from './logger';\n",
            "logger.info('x');",
            "",
            &test
        )?,
        "exposed"
    );
    // `console.trace` and `console.assert` write through other console methods.
    assert_eq!(class("", "console.trace('x');", "", &test)?, "exposed");
    assert_eq!(
        class("", "console.assert(n > 5, 'x');", "", &test)?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_file_that_rebinds_console_keeps_the_side_channel_reading() -> Result<(), String> {
    let test = [WARN_SPY, "process(2);", WARN_COUNT];
    // The file hands `console` to other code, which may rewire its methods.
    assert_eq!(
        class(
            "import { patch } from './patch';\npatch(console);\n",
            "console.log('x');",
            "",
            &test
        )?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_spy_on_another_object_keeps_its_reading_for_that_objects_methods() -> Result<(), String> {
    // `api.send` may call `api.recv`; nothing here reads `api`'s source.
    let test = [
        "const recv = vi.spyOn(api, 'recv');",
        "process(2);",
        "expect(recv.mock.calls.length).toBe(0);",
    ];
    let test_file_import = "import { api } from './api';\n";
    assert_eq!(
        class(test_file_import, "api.send('x');", "", &test)?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_spy_whose_target_is_not_one_literal_method_keeps_its_reading() -> Result<(), String> {
    for spy in [
        // A computed method name.
        "const name = 'warn'; const warn = vi.spyOn(console, name as 'warn');",
        // A reassigned local.
        "let warn = vi.spyOn(console, 'warn'); warn = other;",
        // A spy wrapped by another call.
        "const warn = wrap(vi.spyOn(console, 'warn'));",
        // A bare mock function, which any code handed it may call.
        "const warn = vi.fn();",
    ] {
        assert_eq!(
            class(
                "",
                "console.log('x');",
                "",
                &[spy, "process(2);", WARN_COUNT]
            )?,
            "exposed",
            "{spy}"
        );
    }
    Ok(())
}

#[test]
fn a_statement_that_can_change_later_calls_keeps_the_side_channel_reading() -> Result<(), String> {
    // Review of #18782: the deleted statement never calls `console.warn`, but
    // it decides whether a later statement does.
    let test = [WARN_SPY, "process(2);", WARN_COUNT];
    for (statement, rest) in [
        // The helper throws, so the later call never runs.
        (
            "guard(n);",
            "  console.warn('x');\n  return n * 2;\n}\nfunction guard(m: number): void {\n  if (m > 1) throw m;\n}\n",
        ),
        // The helper writes state a later guard reads.
        (
            "bump(n);",
            "  if (state.v > 1) console.warn('x');\n  return n * 2;\n}\nconst state = { v: 0 };\nfunction bump(m: number): void {\n  state.v += m;\n}\n",
        ),
        (
            "enable();",
            "  if (flag) console.warn('x');\n  return n * 2;\n}\nlet flag = false;\nfunction enable(): void {\n  flag = true;\n}\n",
        ),
    ] {
        let old = format!("export function process(n: number): number {{\n  {statement}\n{rest}");
        assert_eq!(class_in(&old, statement, &test)?, "exposed", "{statement}");
    }
    Ok(())
}

#[test]
fn a_call_the_scanner_cannot_name_keeps_the_side_channel_reading() -> Result<(), String> {
    let test = [WARN_SPY, "process(2);", WARN_COUNT];
    // A generic or non-null callee inside the arguments.
    let wrap = "function wrap<T>(m: T): T {\n  console.warn('s');\n  return m;\n}\n";
    assert_eq!(
        class("", "console.log(wrap<string>('x'));", wrap, &test)?,
        "exposed"
    );
    assert_eq!(
        class("", "console.log(wrap!('x'));", wrap, &test)?,
        "exposed"
    );
    // A tagged template.
    let tag = "function tag(parts: TemplateStringsArray): string {\n  console.warn('s');\n  return parts[0];\n}\n";
    assert_eq!(class("", "console.log(tag`x`);", tag, &test)?, "exposed");
    Ok(())
}

#[test]
fn a_shadowed_helper_name_keeps_the_side_channel_reading() -> Result<(), String> {
    let test = [WARN_SPY, "process(2);", WARN_COUNT];
    // A local `note` shadows the module function that only logs.
    let old = "export function process(n: number): number {\n  const note = pick(n);\n  note('x');\n  return n * 2;\n}\nfunction note(m: string): void {\n  console.log(m);\n}\nfunction pick(m: number): (s: string) => void {\n  return (s) => console.warn(s + m);\n}\n";
    assert_eq!(class_in(old, "note('x');", &test)?, "exposed");
    // A parameter `note` shadows it.
    let old = "function note(m: string): void {\n  console.log(m);\n}\nexport function process(n: number, note: (m: string) => void = (m) => console.warn(m)): number {\n  note('x');\n  return n * 2;\n}\n";
    assert_eq!(class_in(old, "note('x');", &test)?, "exposed");
    Ok(())
}

#[test]
fn an_assertion_over_two_spies_keeps_the_side_channel_reading() -> Result<(), String> {
    // The sum also reads a second spy, whose record the deleted call may move.
    let test = [
        WARN_SPY,
        "const out = vi.spyOn(stream, 'write');",
        "process(2);",
        "expect(warn.mock.calls.length + out.mock.calls.length).toBe(1);",
    ];
    assert_eq!(class("", "console.log('x');", "", &test)?, "exposed");
    Ok(())
}

#[test]
fn rewiring_a_console_method_keeps_the_side_channel_reading() -> Result<(), String> {
    // The test forwards `console.log` to `console.warn`.
    let test = [
        WARN_SPY,
        "vi.spyOn(console, 'log').mockImplementation((m) => console.warn(m));",
        "process(2);",
        "expect(warn.mock.calls.length).toBe(1);",
    ];
    assert_eq!(class("", "console.log('x');", "", &test)?, "exposed");
    // The owner's file does the same.
    let test = [
        WARN_SPY,
        "process(2);",
        "expect(warn.mock.calls.length).toBe(1);",
    ];
    assert_eq!(
        class(
            "console.log = (...a: unknown[]) => console.warn(...a);\n",
            "console.log('x');",
            "",
            &test
        )?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_helper_the_body_scan_cannot_fully_read_keeps_the_side_channel_reading() -> Result<(), String> {
    // Second review of #18782.
    let test = [WARN_SPY, "process(2);", WARN_COUNT];
    for (statement, helper) in [
        // A parameter default calls the spied method.
        (
            "note();",
            "function note(m: string = String(console.warn('d'))): void {\n  console.log(m);\n}\n",
        ),
        (
            "note();",
            "function note(m = other()): void {\n  console.log(m);\n}\nfunction other(): number {\n  console.warn('d');\n  return 1;\n}\n",
        ),
        // A callee the scanner cannot name: a tab before `(`, a non-ASCII name.
        (
            "console.log(side\t());",
            "function side(): number {\n  console.warn('a');\n  return 1;\n}\n",
        ),
        (
            "console.log(\u{f1}());",
            "function \u{f1}(): number {\n  console.warn('a');\n  return 1;\n}\n",
        ),
    ] {
        assert_eq!(
            class("", statement, helper, &test)?,
            "exposed",
            "{statement} {helper}"
        );
    }
    // A shift assignment and a `for..of` head write state a later guard reads.
    for body in ["flag <<= 1;", "for (flag of [3]) {}"] {
        let old = format!(
            "let flag = 1;\nexport function process(n: number): number {{\n  note();\n  if (flag > 1) console.warn('w');\n  return n * 2;\n}}\nfunction note(): void {{\n  {body}\n}}\n"
        );
        assert_eq!(class_in(&old, "note();", &test)?, "exposed", "{body}");
    }
    // A second `note` declared mid-line inside the owner shadows the
    // top-level one that only logs.
    let old = "export function process(n: number): number {\n  function z(): void {} function note(m: string): void { console.warn(m); }\n  note('x');\n  return n * 2;\n}\nfunction note(m: string): void {\n  console.log(m);\n}\n";
    assert_eq!(class_in(old, "note('x');", &test)?, "exposed");
    // A helper that calls itself.
    let recursive = "function note(m: string): void {\n  if (m.length > 3) note(m.slice(1));\n}\n";
    assert_eq!(class("", "note('x');", recursive, &test)?, "exposed");
    Ok(())
}

#[test]
fn a_test_file_that_can_forward_to_the_spied_method_keeps_the_reading() -> Result<(), String> {
    // The lines after `});` close the test and open a hook in the same file.
    let with_hook = |hook: &'static str| {
        [
            WARN_SPY,
            "process(2);",
            "expect(warn.mock.calls.length).toBe(1);",
            "});",
            // Bound here so each row below is refused for its own reason.
            "function fwd() {} function forward() {} function keep(x: unknown) {}",
            "function rewire(x: unknown) {} const target: any = {};",
            "beforeEach(() => {",
            hook,
        ]
    };
    for hook in [
        "console.log = (...a: unknown[]) => console.warn(...a);",
        "vi.spyOn(console, 'log').mockImplementation((...a) => console.warn(...a));",
        "Object.defineProperty(console, 'log', { value: console.warn });",
        "globalThis.console.log = console.warn;",
        "rewire(console);",
        // A sibling spy that is bound or wrapped can be given a forwarding
        // implementation later.
        "const log = vi.spyOn(console, 'log'); log.mockImplementation((...a) => console.warn(...a));",
        "keep(vi.spyOn(console, 'log'));",
        "vi.spyOn(console, 'log')?.mockImplementation(forward);",
        // Routes the mention scan cannot follow.
        "eval(\"console.log = console.warn\");",
        "(globalThis as any)['con' + 'sole'].log = fwd;",
        "Reflect.set(target, 'log', fwd);",
        "function spyOn(o: any, k: string) { o[k] = o.warn; }",
        // The receiver reached under another spelling.
        "cons\\u006fle.log = fwd;",
        "import cc from 'node:console'; cc.log = fwd;",
        "(() => {}).constructor('return this')().log = fwd;",
        "stdout.write = fwd;",
        // Names the file does not bind, and keys known only at run time,
        // can reach the receiver through the global object.
        "gg.log = fwd;",
        "{ const gg = 1; } gg.log = fwd;",
        "Object.keys(target);",
        // Framework members that hand back handles, and a framework
        // object stored under another name.
        "vi.useFakeTimers();",
        "keep(sinon.getFakes());",
        "const v = vi; keep(v);",
        // The imported owner read as a value: its source text is visible.
        // A runner callback that takes the runner's context.
        "}); afterEach((context) => { keep(context);",
        "}); test.each([1])('row', (n) => { keep(n);",
        // Hidden from the text mask as a regex body.
        "const q = {} / (keep(1)) / 1;",
        // A handler or a two-callback `then` absorbs what the owner throws.
        "try { fwd(); } catch { keep(1); }",
        // Functions that call each other in a cycle, a call through a
        // parameter, and a function held by an object.
        "}); function down(): void { up(); } function up(): void { down(); } afterEach(() => {",
        "}); function apply(f: any): void { f(); } afterEach(() => {",
        "const holder = { go: () => 1 }; keep(holder);",
        // A callback a library runs from deep inside its own recursion.
        "JSON.stringify(target, () => { keep(1); return 1; });",
        "const again = vi.fn(() => { keep(1); }); keep(again);",
        // A loop sets the run time and a runner argument can be its limit.
        "for (let i = 0; i < 9; i++) { keep(i); }",
        "while (target.length > 9) { keep(1); }",
        "for (const item of [1, 2]) { keep(item); }",
        "}, 400); afterEach(() => {",
        "}); test('limited', { timeout: 400 }, () => {",
        "keep(String(process));",
        "const again = process; keep(again);",
        // A name the scan would take for bound while it reads a global.
        "function gg(): any; gg.log = fwd;",
        "const pick = (p: any = gg) => { var gg: any; return p; }; pick().log = fwd;",
        "const pick = (p = () => gg) => { let gg = 1; return p; }; keep(pick);",
        "target['lo' + 'g'] = fwd;",
        "const { ['log']: picked } = target;",
        "import('node:vm').then(keep);",
        "// console.log = console.warn",
    ] {
        assert_eq!(
            class("", "console.log('x');", "", &with_hook(hook))?,
            "exposed",
            "{hook}"
        );
    }
    // The assertion's own spy handed to other code can be called from
    // anywhere.
    for use_of_spy in [
        "sink = warn;",
        "keep(warn);",
        "const again = warn;",
        "warn.mockRestore();",
    ] {
        let lines = [
            WARN_SPY,
            use_of_spy,
            "process(2);",
            "expect(warn.mock.calls.length).toBe(1);",
        ];
        assert_eq!(
            class("", "console.log('x');", "", &lines)?,
            "exposed",
            "{use_of_spy}"
        );
    }
    // A hook that only silences or restores a sibling forwards nothing.
    for hook in [
        "vi.spyOn(console, 'log').mockImplementation(() => {});",
        "vi.spyOn(console, 'error');",
        "vi.spyOn(console, 'log').mockRestore();",
        "vi.spyOn(console, 'log').mockReturnValue(undefined);",
        "keep(target.log); fwd();",
        "vi.restoreAllMocks(); keep(process(1));",
        "const twice = (n = 2, label = 'x') => n * 2; keep(twice());",
        "const first = [1, 2][0]; keep(first);",
    ] {
        assert_eq!(
            class("", "console.log('x');", "", &with_hook(hook))?,
            "weakly_exposed",
            "{hook}"
        );
    }
    Ok(())
}
