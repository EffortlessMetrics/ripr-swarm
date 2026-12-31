//! A literal compared with the promise an `async` owner returns (#21887).
//!
//! `expect(load(50)).toBe("ok")` fails whatever `load` resolves to, so it is
//! no exact-value check, and a repair packet must not suggest it. Every case
//! runs `ripr check`, the production path, beside a twin that differs only in
//! the `await` or in the owner's `async`.

#![cfg(feature = "lang-typescript")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// One project: the runner it declares, the owner's opening text with its
/// closing text, and the test file.
struct Case<'a> {
    file: &'a str,
    runner: &'a str,
    open: &'a str,
    close: &'a str,
    test: &'a str,
    /// The guard before and after the change, and the statement it guards.
    guard: (&'a str, &'a str),
    action: &'a str,
}

const GUARD: (&str, &str) = ("n > 50", "n >= 50");
const ACTION: &str = "return \"big\";";

/// `ripr check` output for `case`.
fn check(case: &Case<'_>, format: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let workspace = Workspace(std::env::temp_dir().join(format!(
        "ripr-unawaited-async-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let root = &workspace.0;
    let (file, open, close) = (case.file, case.open, case.close);
    let ((old, new), action) = (case.guard, case.action);
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        &format!(
            "{{\"name\":\"demo\",\"scripts\":{{\"test\":\"{0}\"}},\"devDependencies\":{{\"{0}\":\"*\"}}}}\n",
            case.runner
        ),
    )?;
    write_file(
        root,
        file,
        &format!("{open}\n  if ({new}) {{\n    {action}\n  }}\n  return \"ok\";\n{close}\n"),
    )?;
    let extension = file.rsplit('.').next().unwrap_or("ts");
    write_file(root, &format!("tests/lib.test.{extension}"), case.test)?;
    // The guard follows `open`, which may hold more than the owner's first line.
    let last = open.lines().last().unwrap_or(open);
    let start = open.lines().count();
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -{start},3 +{start},3 @@\n {last}\n-  if ({old}) {{\n+  if ({new}) {{\n     {action}\n"
        ),
    )?;
    run_check(root, format)
}

/// `ripr check` output for `change.diff` in the project at `root`.
fn run_check(root: &Path, format: &str) -> Result<String, String> {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", format, "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout).map_err(|error| error.to_string())
}

/// The class, whether the packet is complete, and the packet's shape.
fn reading(case: &Case<'_>) -> Result<(String, bool, Option<String>), String> {
    first_finding(&check(case, "json")?)
}

/// [`reading`] of a report that is already rendered as JSON.
fn first_finding(report: &str) -> Result<(String, bool, Option<String>), String> {
    let report: serde_json::Value =
        serde_json::from_str(report).map_err(|error| error.to_string())?;
    let finding = &report["findings"][0];
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("no finding in {report}"))?;
    let ready = finding["preview_actionability"]["repair_packet_ready"] == true;
    let shape = finding["preview_actionability"]["repair_route"]
        .as_str()
        .and_then(|route| route.split("shaped like `").nth(1))
        .and_then(|rest| rest.rsplit_once('`'))
        .map(|(shape, _)| shape.to_string());
    Ok((class.to_string(), ready, shape))
}

const ASYNC: &str = "export async function load(n: number): Promise<string> {";
const SYNC: &str = "export function load(n: number): string {";

fn vitest(body: &str) -> String {
    format!(
        "import {{ expect, test }} from 'vitest';\nimport {{ load }} from '../src/lib';\ntest('case', async () => {{\n  {body}\n}});\n"
    )
}

fn vitest_case<'a>(open: &'a str, test: &'a str) -> Case<'a> {
    Case {
        file: "src/lib.ts",
        runner: "vitest",
        open,
        close: "}",
        test,
        guard: GUARD,
        action: ACTION,
    }
}

#[test]
fn a_literal_compared_with_the_promise_is_a_gap_and_the_awaited_check_is_not() -> Result<(), String>
{
    let bare = vitest("expect(load(50)).toBe('ok');");
    let (class, ready, shape) = reading(&vitest_case(ASYNC, &bare))?;
    assert_eq!(class, "weakly_exposed");
    assert!(ready, "the awaited shape completes the packet");
    assert_eq!(
        shape.as_deref(),
        Some("expect(await load(50)).toBe(expected)")
    );
    for (open, body) in [
        (SYNC, "expect(load(50)).toBe('ok');"),
        (ASYNC, "expect(await load(50)).toBe('ok');"),
        (ASYNC, "await expect(load(50)).resolves.toBe('ok');"),
        (
            ASYNC,
            "await load(50).then((v) => { expect(v).toBe('ok'); });",
        ),
    ] {
        let test = vitest(body);
        let (class, _, _) = reading(&vitest_case(open, &test))?;
        assert_eq!(class, "exposed", "{open} {body}");
    }
    Ok(())
}

#[test]
fn the_suggested_shape_awaits_an_async_owner_on_every_check_surface() -> Result<(), String> {
    // The issue's own starting point: a correct test off the boundary.
    let test = vitest("await expect(load(49)).resolves.toBe('ok');");
    for (open, wanted, refused) in [
        (
            ASYNC,
            "expect(await load(50)).toBe(expected)",
            "expect(load(50)).toBe(expected)",
        ),
        (
            SYNC,
            "expect(load(50)).toBe(expected)",
            "expect(await load(50))",
        ),
    ] {
        for format in ["human", "human-full", "json", "github", "sarif"] {
            let text = check(&vitest_case(open, &test), format)?;
            assert!(!text.contains(refused), "{format}: {text}");
            assert!(
                !text.contains("typescript_repair_call_result"),
                "{format} prints the producer's internal fact"
            );
            if matches!(format, "human" | "human-full" | "json") {
                assert!(text.contains(wanted), "{format}: {text}");
            }
        }
    }
    Ok(())
}

#[test]
fn other_assertion_libraries_and_owner_forms_read_the_same() -> Result<(), String> {
    let commonjs = |body: &str| {
        format!(
            "const {{ load }} = require('../src/lib');\ntest('case', async () => {{\n  {body}\n}});\n"
        )
    };
    let store = |body: &str| {
        format!(
            "import {{ expect, test }} from 'vitest';\nimport {{ Store }} from '../src/lib';\ntest('case', async () => {{\n  const store = new Store();\n  {body}\n}});\n"
        )
    };
    let ava = |body: &str| {
        format!(
            "import test from 'ava';\nimport {{ load }} from '../src/lib';\ntest('case', async (t) => {{\n  {body}\n}});\n"
        )
    };
    let chai = |body: &str| {
        format!(
            "import {{ expect }} from 'chai';\nimport {{ load }} from '../src/lib';\nit('case', async () => {{\n  {body}\n}});\n"
        )
    };
    let node = |body: &str| {
        format!(
            "import {{ expect, test }} from 'vitest';\nimport assert from 'node:assert/strict';\nimport {{ load }} from '../src/lib';\ntest('case', async () => {{\n  {body}\n}});\n"
        )
    };
    let method = "export class Store { async load(n: number) {";
    let rows = [
        (
            "ava",
            "src/lib.ts",
            "ava",
            ASYNC,
            "}",
            ava("t.is(load(50), 'ok');"),
            ava("t.is(await load(50), 'ok');"),
        ),
        (
            "chai",
            "src/lib.ts",
            "mocha",
            ASYNC,
            "}",
            chai("expect(load(50)).to.equal('ok');"),
            chai("expect(await load(50)).to.equal('ok');"),
        ),
        (
            "node",
            "src/lib.ts",
            "vitest",
            ASYNC,
            "}",
            node("assert.strictEqual(load(50), 'ok');"),
            node("assert.strictEqual(await load(50), 'ok');"),
        ),
        (
            "node ===",
            "src/lib.ts",
            "vitest",
            ASYNC,
            "}",
            node("assert(load(50) === 'ok');"),
            node("assert(await load(50) === 'ok');"),
        ),
        (
            "method",
            "src/lib.ts",
            "vitest",
            method,
            "} }",
            store("expect(store.load(50)).toBe('ok');"),
            store("expect(await store.load(50)).toBe('ok');"),
        ),
        (
            "shorthand",
            "src/lib.js",
            "jest",
            "module.exports = { async load(n) {",
            "} };",
            commonjs("expect(load(50)).toBe('ok');"),
            commonjs("expect(await load(50)).toBe('ok');"),
        ),
    ];
    // The awaited shape each complete packet must show. A method call and a
    // `require` binding have no established callable, so they get no packet.
    let shapes = [
        Some("t.is(await load(50), expected)"),
        Some("expect(await load(50)).to.equal(expected)"),
        Some("assert.strictEqual(await load(50), expected)"),
        Some("assert.strictEqual(await load(50), expected)"),
        None,
        None,
    ];
    for ((label, file, runner, open, close, pending, awaited), wanted) in rows.iter().zip(shapes) {
        for (test, expected) in [(pending, "weakly_exposed"), (awaited, "exposed")] {
            let (class, ready, shape) = reading(&Case {
                file,
                runner,
                open,
                close,
                test,
                guard: GUARD,
                action: ACTION,
            })?;
            assert_eq!(class, expected, "{label}: {test}");
            if test == pending {
                assert_eq!(
                    (ready, shape.as_deref().filter(|_| ready)),
                    (wanted.is_some(), wanted),
                    "{label}"
                );
            }
        }
    }
    Ok(())
}

/// A promise held in a local is awaited in the shape, however the test
/// reaches the owner, and a local that already awaited is left alone.
#[test]
fn a_promise_held_in_a_local_is_awaited_in_the_shape() -> Result<(), String> {
    let namespace = "import { expect, test } from 'vitest';\nimport * as lib from '../src/lib';\ntest('case', async () => {\n  const p = lib.load(50);\n  expect(p).toBe('ok');\n});\n";
    let method = "import { expect, test } from 'vitest';\nimport { Store } from '../src/lib';\ntest('case', async () => {\n  const store = new Store();\n  const p = store.load(50);\n  expect(p).toBe('ok');\n});\n";
    let named = vitest("const p = load(50); expect(p).toBe('ok');");
    let store = "export class Store { async load(n: number) {";
    for (label, open, close, test, wanted) in [
        ("named", ASYNC, "}", named.as_str(), "expect(await p)"),
        ("namespace", ASYNC, "}", namespace, "expect(await p)"),
        ("method", store, "} }", method, "expect(await p)"),
    ] {
        let (class, ready, shape) = reading(&Case {
            open,
            close,
            ..vitest_case(open, test)
        })?;
        assert_eq!((class.as_str(), ready), ("weakly_exposed", true), "{label}");
        let wanted = format!("{wanted}.toBe(expected)");
        assert_eq!(shape.as_deref(), Some(wanted.as_str()), "{label}");
    }
    // Off the boundary, awaiting the same promise once more shows nothing (#22152).
    let through_resolves = vitest("const p = load(49); await expect(p).resolves.toBe('ok');");
    let (class, ready, shape) = reading(&vitest_case(ASYNC, &through_resolves))?;
    assert_eq!(
        (class.as_str(), ready),
        ("weakly_exposed", false),
        "{shape:?}"
    );
    Ok(())
}

/// A local that holds an awaited value is compared as written, however the
/// test spells the binding. One that may still hold the promise is not used.
#[test]
fn only_a_local_that_awaited_the_owner_is_compared_as_written() -> Result<(), String> {
    for bind in [
        "const p = await load(N);",
        "const p = (await load(N));",
        "const p = /* now */ await load(N);",
    ] {
        // At the boundary the local itself is compared. Off it, `expect(p)` is
        // the check that the test already makes, so the call is made anew (#22152).
        for (input, check, wanted) in [
            (
                "50",
                "expect(p).toContain('b');",
                "expect(p).toEqual(expected)",
            ),
            (
                "49",
                "expect(p).toBe('ok');",
                "expect(await load(50)).toBe(expected)",
            ),
        ] {
            let body = format!("{} {check}", bind.replace('N', input));
            let (_, complete, shape) = reading(&vitest_case(ASYNC, &vitest(&body)))?;
            assert_eq!((complete, shape.as_deref()), (true, Some(wanted)), "{body}");
        }
    }
    for body in [
        // The call behind the local is not read, and `expect(p)` is a repeat.
        "let p; p = await load(49); expect(p).toBe('ok');",
        "const p: string = await load(49); expect(p).toBe('ok');",
        "const n = 49, p = await load(n); expect(p).toBe('ok');",
        "const [p] = [await load(49)]; expect(p).toBe('ok');",
        "const q = await load(49); const p = q; expect(p).toBe('ok');",
        "const r = await load(49); const p = r.trim(); expect(p).toBe('ok');",
        // What a helper returns is not read, and a list can hold the promise.
        "const f = { run: (n: number) => load(n) }; const p = f.run(49); await expect(p).resolves.toBe('ok');",
        "class F { run(n: number) { return load(n); } } const p = new F().run(49); await expect(p).resolves.toBe('ok');",
        "const c = await Promise.resolve({ get: (n: number) => load(n) }); const p = c.get(49); await expect(p).resolves.toBe('ok');",
        "const p: any[] = []; p.push(load(49)); await expect(p[0]).resolves.toBe('ok');",
        "const q = load(49); const p = q; await expect(p).resolves.toBe('ok');",
        "let p; p = load(49); await expect(p).resolves.toBe('ok');",
        "const f = async () => await load(49); const p = f(); await expect(p).resolves.toBe('ok');",
    ] {
        let test = vitest(body);
        let (_, complete, shape) = reading(&vitest_case(ASYNC, &test))?;
        assert!(!complete, "{body}: {shape:?}");
    }
    Ok(())
}

/// The issue's own owner: the boundary call rejects, so no value comparison
/// can pass and the packet is not complete. The mirrored edit, where the
/// boundary call returns, keeps its packet.
#[test]
fn a_boundary_that_may_reject_gets_no_complete_packet() -> Result<(), String> {
    let test = vitest("await expect(load(49)).resolves.toBe('ok');");
    let one_throw = "throw new RangeError('big');";
    let below = "// one\n\n";
    let on_line_three = format!("{below}{ASYNC}");
    let with = |statement: &str| format!("{ASYNC}\n  {statement}");
    let named = with("const rejected = 'throwaway';");
    let reject = "return Promise.reject(new RangeError('big'));";
    let up = ("n > 50", "n >= 50");
    let down = ("n >= 50", "n > 50");
    for (open, (old, new), action, ready) in [
        (ASYNC, up, one_throw, false),
        (ASYNC, down, one_throw, true),
        (on_line_three.as_str(), up, one_throw, false),
        (on_line_three.as_str(), down, one_throw, true),
        // A second throw, or a throw in the `else` branch, leaves the
        // boundary call undecided.
        (
            ASYNC,
            down,
            "if (n > 90) { throw n; } throw new Error('big');",
            false,
        ),
        (
            ASYNC,
            down,
            "return 'big'; } else { throw new Error('small');",
            false,
        ),
        (ASYNC, up, reject, false),
        // A name or a string that spells the words does not reject.
        (named.as_str(), up, ACTION, true),
    ] {
        let case = Case {
            guard: (old, new),
            action,
            ..vitest_case(open, &test)
        };
        let (_, complete, shape) = reading(&case)?;
        assert_eq!(complete, ready, "{open} {old} -> {new} {action}: {shape:?}");
        assert_eq!(
            check(&case, "human")?.contains("`load` may reject at this boundary"),
            !ready,
            "{open} {old} -> {new} {action}"
        );
        // Every surface asks for the rejection check, not for an exact value.
        assert_eq!(
            check(&case, "json")?.contains("await expect(load(..)).rejects.toThrow(..)"),
            !ready,
            "{open} {old} -> {new} {action}"
        );
        if ready {
            assert_eq!(
                shape.as_deref(),
                Some("expect(await load(50)).toBe(expected)")
            );
        } else {
            assert_eq!(shape, None, "{open} {old} -> {new} {action}");
        }
    }
    // A check before the changed line does not decide this boundary.
    let validated = with("if (n < 0) { throw new RangeError('low'); }");
    assert!(!check(&vitest_case(&validated, &test), "human")?.contains("may reject"));
    // It may stop a new input though, so none is derived for the packet, and
    // the check that the test already makes is not repeated (#22152).
    for body in [
        "const p = await load(49); expect(p).toBe('ok');",
        "expect(await load(49)).toBe('ok');",
    ] {
        let (_, complete, shape) = reading(&vitest_case(&validated, &vitest(body)))?;
        assert!(!complete, "{body}: {shape:?}");
    }
    Ok(())
}

#[test]
fn an_async_iterator_gets_no_complete_packet() -> Result<(), String> {
    let test = vitest("expect(load(50)).toBe('ok');");
    let (class, ready, _) = reading(&vitest_case(
        "export async function* load(n: number) {",
        &test,
    ))?;
    assert_eq!((class.as_str(), ready), ("weakly_exposed", false));
    let text = check(
        &vitest_case("export async function* load(n: number) {", &test),
        "json",
    )?;
    assert!(text.contains("compares the async iterator that `load` returns"));
    assert!(!text.contains("`await` the call before comparing"));
    // `.rejects` needs a promise, so no text asks for it here.
    let throwing = Case {
        action: "throw new RangeError('big');",
        ..vitest_case("export async function* load(n: number) {", &test)
    };
    assert!(!check(&throwing, "json")?.contains(".rejects"));
    Ok(())
}

/// `toBe` fails for every object, awaited or not, so a test that compares
/// structures keeps its own check.
#[test]
fn a_structural_check_stays_structural_in_the_shape() -> Result<(), String> {
    for (body, wanted) in [
        (
            "expect(load(50)).toEqual({ id: 1 });",
            "expect(await load(50)).toEqual(expected)",
        ),
        (
            "expect(load(50)).toStrictEqual([1]);",
            "expect(await load(50)).toStrictEqual(expected)",
        ),
        (
            "const p = load(50); expect(p).toEqual({ id: 1 });",
            "expect(await p).toEqual(expected)",
        ),
        (
            "expect(load(50)).toMatchObject({ id: 1 });",
            "expect(await load(50)).toEqual(expected)",
        ),
        (
            "await expect(load(49)).resolves.toHaveProperty('id', 1);",
            "expect(await load(50)).toEqual(expected)",
        ),
        (
            "await expect(load(49)).resolves.toEqual({ id: 1 });",
            "expect(await load(50)).toEqual(expected)",
        ),
    ] {
        let test = vitest(body);
        let (class, ready, shape) = reading(&vitest_case(ASYNC, &test))?;
        assert_eq!((class.as_str(), ready), ("weakly_exposed", true), "{body}");
        assert_eq!(shape.as_deref(), Some(wanted), "{body}");
    }
    Ok(())
}

/// A synchronous owner gets a structural check too when its test reads the
/// result as a structure (#20864).
#[test]
fn a_synchronous_structure_is_compared_as_one() -> Result<(), String> {
    for (body, wanted) in [
        (
            "expect(load(60)).toEqual({ id: 1 });",
            "expect(load(50)).toEqual(expected)",
        ),
        (
            "expect(load(60)).toMatchObject({ id: 1 });",
            "expect(load(50)).toEqual(expected)",
        ),
        (
            "expect(load(60)).toHaveLength(2);",
            "expect(load(50)).toEqual(expected)",
        ),
        (
            "expect(load(60)).toEqual('big');",
            "expect(load(50)).toBe(expected)",
        ),
    ] {
        let test = vitest(body);
        let (class, ready, shape) = reading(&vitest_case(SYNC, &test))?;
        assert_eq!((class.as_str(), ready), ("weakly_exposed", true), "{body}");
        assert_eq!(shape.as_deref(), Some(wanted), "{body}");
    }
    Ok(())
}

/// One changed field line inside a multi-line `return {` is structural beside
/// `toBeInstanceOf` (#22301).
#[test]
fn multiline_returned_object_field_beside_instance_check() -> Result<(), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let workspace = Workspace(std::env::temp_dir().join(format!(
        "ripr-multiline-return-field-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let root = &workspace.0;
    let open = "export function mk(n: number) {";
    let old = "  return {\n    a: n,\n    b: n + 1,\n  };";
    let new = "  return {\n    a: n,\n    b: n + 2,\n  };";
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        "{\"name\":\"demo\",\"scripts\":{\"test\":\"vitest\"},\"devDependencies\":{\"vitest\":\"*\"}}\n",
    )?;
    write_file(root, "src/lib.ts", &format!("{open}\n{new}\n}}\n"))?;
    write_file(
        root,
        "tests/lib.test.ts",
        "import { expect, test } from 'vitest';\nimport { mk } from '../src/lib';\ntest('case', () => {\n  expect(mk(1)).toBeInstanceOf(Object);\n});\n",
    )?;
    let owner_old = format!("{open}\n{old}\n}}\n");
    let owner_new = format!("{open}\n{new}\n}}\n");
    let old_lines: Vec<&str> = owner_old.lines().collect();
    let new_lines: Vec<&str> = owner_new.lines().collect();
    let count = old_lines.len();
    let mut diff = format!(
        "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -1,{count} +1,{count} @@\n"
    );
    for (old_line, new_line) in old_lines.iter().zip(&new_lines) {
        if old_line == new_line {
            diff.push_str(&format!(" {old_line}\n"));
        } else {
            diff.push_str(&format!("-{old_line}\n+{new_line}\n"));
        }
    }
    write_file(root, "change.diff", &diff)?;
    let (class, ready, shape) = first_finding(&run_check(root, "json")?)?;
    assert_eq!((class.as_str(), ready), ("weakly_exposed", true));
    assert_eq!(shape.as_deref(), Some("expect(mk(1)).toEqual(expected)"));
    Ok(())
}

/// A changed `return` that builds an array or object gets a structural check
/// whatever the test compares; one that builds a number keeps `toBe` (#20864).
#[test]
fn a_changed_return_that_builds_a_structure_is_compared_as_one() -> Result<(), String> {
    for (old, new, body, wanted) in [
        (
            "[n, n + 1]",
            "[n, n + 2]",
            "expect(load(1)).toBeInstanceOf(Array);",
            "expect(load(1)).toEqual(expected)",
        ),
        (
            "{ id: n + 1 }",
            "{ id: n + 2 }",
            "expect(load(1)).toBeInstanceOf(Object);",
            "expect(load(1)).toEqual(expected)",
        ),
        (
            "[n, n + 1]",
            "[n, n + 2]",
            "const made = load(1); expect(made).toBeInstanceOf(Array);",
            "expect(made).toEqual(expected)",
        ),
        (
            "n + 1",
            "n + 2",
            "const made = load(1); expect(made).toBeGreaterThan(0);",
            "expect(made).toBe(expected)",
        ),
        (
            "n + 1",
            "n + 2",
            "expect(load(1)).toBeGreaterThan(0);",
            "expect(load(1)).toBe(expected)",
        ),
        (
            "{ a: n, b: n + 1 }",
            "{ a: n, b: n + 2 }",
            "expect(load(1)).toBeInstanceOf(Object);",
            "expect(load(1)).toEqual(expected)",
        ),
        (
            "new Map([[n, n + 1]])",
            "new Map([[n, n + 2]])",
            "expect(load(1)).toBeInstanceOf(Map);",
            "expect(load(1)).toEqual(expected)",
        ),
        (
            "Array.of(n, n + 1)",
            "Array.of(n, n + 2)",
            "expect(load(1)).toBeInstanceOf(Array);",
            "expect(load(1)).toEqual(expected)",
        ),
        (
            "Object.assign({}, { a: n + 1 })",
            "Object.assign({}, { a: n + 2 })",
            "expect(load(1)).toBeInstanceOf(Object);",
            "expect(load(1)).toEqual(expected)",
        ),
    ] {
        let workspace = Workspace(std::env::temp_dir().join(format!(
            "ripr-built-return-{}-{}",
            std::process::id(),
            old.len()
        )));
        let root = &workspace.0;
        let open = "export function load(n: number) {";
        write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
        write_file(
            root,
            "package.json",
            "{\"name\":\"demo\",\"scripts\":{\"test\":\"vitest\"},\"devDependencies\":{\"vitest\":\"*\"}}\n",
        )?;
        write_file(
            root,
            "src/lib.ts",
            &format!("{open}\n  return {new};\n}}\n"),
        )?;
        write_file(root, "tests/lib.test.ts", &vitest(body))?;
        write_file(
            root,
            "change.diff",
            &format!(
                "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -1,3 +1,3 @@\n {open}\n-  return {old};\n+  return {new};\n }}\n"
            ),
        )?;
        let (class, ready, shape) = first_finding(&run_check(root, "json")?)?;
        assert_eq!((class.as_str(), ready), ("weakly_exposed", true), "{body}");
        assert_eq!(shape.as_deref(), Some(wanted), "{body}");
    }
    Ok(())
}
