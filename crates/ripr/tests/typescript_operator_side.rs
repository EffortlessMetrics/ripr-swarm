//! RIPR-SPEC-0027 / #22276: an edit of only the comparison operator is tested
//! beside the compared value when both versions agree at the value itself.
//! Reaching a changed constant or spelling a changed return is not enough
//! when the assertion fails on both versions (#22431).
//! Every case runs `ripr check`, the production path.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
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

type Answer = fn(i64) -> bool;

const OPERATORS: [(&str, Answer); 6] = [
    ("===", |x| x == 10),
    ("!==", |x| x != 10),
    ("<", |x| x < 10),
    ("<=", |x| x <= 10),
    (">", |x| x > 10),
    (">=", |x| x >= 10),
];

/// The one finding for `x <old> 10` becoming `x <new> 10`, where `before` runs
/// ahead of the comparison and the only test calls `f(<input>)`.
fn finding(before: &str, [old, new]: [&str; 2], input: i64, answer: i64) -> Result<Value, String> {
    let source = |operator: &str| {
        format!(
            "export function f(x: number): number {{\n  {before}\n  if (x {operator} 10) {{\n    return 1;\n  }}\n  return 2;\n}}\n"
        )
    };
    check(&source(old), &source(new), &format!("f({input})"), answer)
}

/// The one finding for a change of line 3 of `src/f.ts`, whose only test
/// expects `call` to return `answer`.
fn check(old: &str, new: &str, call: &str, answer: i64) -> Result<Value, String> {
    check_test(old, new, &format!("expect({call}).toBe({answer});"))
}

/// As [`check`], for a test with the statement `body`.
fn check_test(old: &str, new: &str, body: &str) -> Result<Value, String> {
    check_tests(old, new, &[body])
}

fn check_tests(old: &str, new: &str, bodies: &[&str]) -> Result<Value, String> {
    let line = |source: &str| source.lines().nth(2).unwrap_or_default().to_string();
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-operator-side-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        "{\"scripts\":{\"test\":\"vitest run\"},\"devDependencies\":{\"vitest\":\"*\"}}\n",
    )?;
    write_file(root, "src/f.ts", new)?;
    let tests: String = bodies
        .iter()
        .enumerate()
        .map(|(i, body)| format!("it('answers {i}', async () => {{\n  {body}\n}});\n"))
        .collect();
    write_file(
        root,
        "tests/f.test.ts",
        &format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ f, f as judged }} from '../src/f';\nimport * as module from '../src/f';\n\n{tests}"
        ),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/f.ts b/src/f.ts\n--- a/src/f.ts\n+++ b/src/f.ts\n@@ -3 +3 @@\n-{}\n+{}\n",
            line(old),
            line(new)
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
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
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("check output is not JSON ({error})"))?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => Ok(finding.clone()),
        _ => Err(format!("expected one finding: {report}")),
    }
}

#[test]
fn a_test_is_credited_only_where_the_two_operators_differ() -> Result<(), String> {
    for (old, was) in OPERATORS {
        for (new, is) in OPERATORS {
            // Where they differ at 10, 10 is the input to name, as before.
            if old == new || was(10) != is(10) {
                continue;
            }
            for input in [5, 9, 10, 11, 15] {
                let answer = if is(input) { 1 } else { 2 };
                let finding = finding("", [old, new], input, answer)?;
                let case = format!("{old} to {new} at {input}: {finding}");
                if was(input) != is(input) {
                    assert_eq!(finding["classification"], "exposed", "{case}");
                    continue;
                }
                assert_eq!(finding["classification"], "weakly_exposed", "{case}");
                let asked = if was(11) != is(11) { 11 } else { 9 };
                assert_eq!(
                    finding["typescript_repair_packet"]["assertion_shape"],
                    format!("expect(f({asked})).toBe(expected)"),
                    "{case}"
                );
            }
        }
    }
    Ok(())
}

/// The function's own code can take the input away before the comparison, or
/// give both answers the same result.
#[test]
fn an_input_that_changes_no_result_earns_nothing_and_is_not_offered() -> Result<(), String> {
    for before in [
        "x = x - 10;",
        "x -= 10;",
        "(x as any) = 0;",
        "x! -= 10;",
        "arguments[0] = 0;",
        "if (x > 10) return 2;",
        "if (x !== 10) return 2;",
        "const t = x > 10; if (t) return 2;",
        "switch (x) { case 11: return 2; }",
        "while (x > 10) x--;",
    ] {
        let finding = finding(before, ["===", ">="], 11, 2)?;
        assert_eq!(
            finding["classification"], "weakly_exposed",
            "{before}: {finding}"
        );
        assert_ne!(
            finding["preview_actionability"]["repair_packet_ready"], true,
            "{before}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn an_input_that_passes_an_earlier_guard_is_credited() -> Result<(), String> {
    // 11 is taken away; 9 still tells `<` from `>`.
    let before = "if (x > 10) return 2;";
    let finding = finding(before, ["<", ">"], 9, 2)?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    Ok(())
}

#[test]
fn a_call_with_several_arguments_is_judged_as_written() -> Result<(), String> {
    let source = |operator: &str| {
        format!(
            "export function f(x: number, limit: number, on = true): number {{\n  // The bound.\n  if (on && x {operator} limit) {{\n    return 1;\n  }}\n  return 2;\n}}\n"
        )
    };
    for (call, answer, class) in [
        ("f(6, 5)", 1, "exposed"),
        ("f(5, 5)", 1, "weakly_exposed"),
        ("f(4, 5)", 2, "weakly_exposed"),
        ("f(6, 5, false)", 2, "weakly_exposed"),
    ] {
        let finding = check(&source("==="), &source(">="), call, answer)?;
        assert_eq!(finding["classification"], class, "{call}: {finding}");
    }
    let source = |operator: &str| {
        format!(
            "export function f(x: number, on: boolean): number {{\n  // The bound.\n  if (x {operator} 10) {{\n    return on ? 1 : 2;\n  }}\n  return 2;\n}}\n"
        )
    };
    // 11 changes the result beside `true` and changes nothing beside `false`.
    for (call, shape) in [
        (
            "f(3, true)",
            Value::from("expect(f(11, true)).toBe(expected)"),
        ),
        ("f(3, false)", Value::Null),
        // The same function under another name, and in a namespace.
        (
            "judged(3, true)",
            Value::from("expect(judged(11, true)).toBe(expected)"),
        ),
        (
            "module.f(3, true)",
            Value::from("expect(module.f(11, true)).toBe(expected)"),
        ),
    ] {
        let finding = check(&source("==="), &source(">="), call, 2)?;
        assert_eq!(finding["classification"], "weakly_exposed", "{call}");
        assert_eq!(
            finding["typescript_repair_packet"]["assertion_shape"], shape,
            "{call}: {finding}"
        );
    }
    // Another clause keeps the module from pinning the input, so the repair
    // stays open and does not repeat the tested call.
    let source = |operator: &str| {
        format!(
            "export function f(x: number, on: boolean): number {{\n  // The bound.\n  if (on && x {operator} 10) {{\n    return 1;\n  }}\n  return 2;\n}}\n"
        )
    };
    let finding = check(&source("==="), &source(">="), "f(3, true)", 2)?;
    assert_ne!(
        finding["preview_actionability"]["repair_packet_ready"], true,
        "{finding}"
    );
    Ok(())
}

#[test]
fn an_assertion_that_fails_on_both_versions_earns_nothing() -> Result<(), String> {
    let source = |operator: &str| {
        format!(
            "export function f(x: number): string {{\n  // The bound.\n  if (x {operator} 10) {{\n    return 'yes';\n  }}\n  return 'no';\n}}\n"
        )
    };
    for (body, class) in [
        ("expect(f(11)).toBe('yes');", "exposed"),
        ("expect(f(11)).toBe('no');", "exposed"),
        ("expect(f(11)).toBe('wrong');", "weakly_exposed"),
        ("expect(f(11)).toBe(null);", "weakly_exposed"),
        (
            "const read = f(11); expect(read).toBe('wrong');",
            "weakly_exposed",
        ),
        (
            "await expect(f(11)).resolves.toBe('yes');",
            "weakly_exposed",
        ),
        (
            "await expect(Promise.resolve(f(11))).resolves.toBe('yes');",
            "exposed",
        ),
    ] {
        let finding = check_test(&source("==="), &source(">="), body)?;
        assert_eq!(finding["classification"], class, "{body}: {finding}");
    }
    Ok(())
}

fn guarded(condition: &str, yes: &str, no: &str) -> String {
    format!(
        "export function f(x: number) {{\n  // The bound.\n  if ({condition}) {{ return '{yes}'; }}\n  return '{no}';\n}}\n"
    )
}

#[test]
fn a_changed_constant_needs_an_assertion_that_distinguishes_the_returns() -> Result<(), String> {
    let old = guarded("x === 10", "y", "n");
    let new = guarded("x === 11", "y", "n");
    for (body, class) in [
        ("expect(f(11)).toBe('zz');", "weakly_exposed"),
        ("expect(judged(10)).toEqual('zz');", "weakly_exposed"),
        (
            "const result = f(11); expect(result).toStrictEqual('zz');",
            "weakly_exposed",
        ),
        ("expect(f(11)).toBe('y');", "exposed"),
        ("expect(f(11)).toBe('n');", "exposed"),
        ("expect(f(10)).toBe('n');", "exposed"),
    ] {
        let finding = check_test(&old, &new, body)?;
        assert_eq!(finding["probe"]["line"], 3, "{body}");
        assert_eq!(finding["oracle_kind"], "exact_value", "{body}");
        assert_eq!(finding["classification"], class, "{body}: {finding}");
    }
    Ok(())
}

#[test]
fn a_plain_return_cannot_satisfy_a_promise_check_at_a_changed_constant() -> Result<(), String> {
    let old = guarded("x === 10", "y", "n");
    let new = guarded("x === 11", "y", "n");
    for (body, class) in [
        ("await expect(f(11)).resolves.toBe('n');", "weakly_exposed"),
        (
            "await expect(f(11) /* Promise */).resolves.toBe('y');",
            "weakly_exposed",
        ),
        (
            "await expect(Promise.resolve(f(11))).resolves.toBe('y');",
            "exposed",
        ),
        (
            "await expect(Promise.resolve(f(11))).resolves.toBe('zz');",
            "weakly_exposed",
        ),
        (
            "await expect(await Promise.resolve(f(11))).resolves.toBe('y');",
            "weakly_exposed",
        ),
        (
            "await expect(Promise.resolve(await f(11))).resolves.toBe('y');",
            "exposed",
        ),
    ] {
        let finding = check_test(&old, &new, body)?;
        assert_eq!(finding["classification"], class, "{body}: {finding}");
    }
    Ok(())
}

#[test]
fn a_wrapped_return_must_be_unwrapped_for_an_exact_literal() -> Result<(), String> {
    let old = guarded("x === 10", "y", "n");
    let new = guarded("x === 11", "y", "n");
    let raw = "expect(Promise.resolve(f(11))).toBe('y');";
    let valid = "expect(await Promise.resolve(f(11))).toBe('y');";
    for (body, class) in [
        (raw, "weakly_exposed"),
        (
            "expect(Promise.resolve(await f(11))).toEqual('n');",
            "weakly_exposed",
        ),
        (valid, "exposed"),
        (
            "expect(await Promise.resolve(f(11))).toBe('tagy');",
            "weakly_exposed",
        ),
        (
            "const Promise = { resolve: (x: string) => 'tag' + x }; expect(await Promise.resolve(f(11))).toBe('tagy');",
            "exposed",
        ),
        (
            "const Promise = { resolve: (v: string) => v }; expect(Promise.resolve(f(11))).toBe('y');",
            "exposed",
        ),
        (
            "const { Promise } = { Promise: { resolve: (v: string) => v } }; expect(Promise.resolve(f(11))).toBe('n');",
            "exposed",
        ),
    ] {
        let finding = check_test(&old, &new, body)?;
        assert_eq!(finding["classification"], class, "{body}: {finding}");
    }
    let finding = check_tests(&old, &new, &[raw, valid])?;
    assert_eq!(finding["classification"], "exposed");
    assert_eq!(finding["related_tests"][0]["name"], "answers 1");
    Ok(())
}

#[test]
fn a_rejected_wrapper_cannot_supply_a_fulfilled_value() -> Result<(), String> {
    let old = guarded("x === 10", "y", "n");
    let new = guarded("x === 11", "y", "n");
    for (body, class) in [
        (
            "await expect(Promise.reject(f(11))).resolves.toBe('y');",
            "weakly_exposed",
        ),
        (
            "expect(await Promise.reject(f(11))).toBe('y');",
            "weakly_exposed",
        ),
        (
            "const Promise = { reject: async (v) => v }; await expect(Promise.reject(f(11))).resolves.toBe('y');",
            "exposed",
        ),
    ] {
        let finding = check_test(&old, &new, body)?;
        assert_eq!(finding["classification"], class, "{body}: {finding}");
    }
    Ok(())
}

#[test]
fn a_replaced_promise_method_can_return_a_plain_value() -> Result<(), String> {
    let old = guarded("x === 10", "y", "n");
    let new = guarded("x === 11", "y", "n");
    for method in ["resolve", "reject"] {
        let body = format!(
            "const saved = Promise.{method}; try {{ Promise.{method} = (v) => v; expect(Promise.{method}(f(11))).toBe('y'); }} finally {{ Promise.{method} = saved; }}"
        );
        let finding = check_test(&old, &new, &body)?;
        assert_eq!(finding["classification"], "exposed", "{body}: {finding}");
    }
    for other in [
        "/* Promise.resolve = (v) => v */",
        "const s = 'Promise.resolve = (v) => v';",
        "const other = {}; other.resolve = (v) => v;",
        "const saved = Promise.reject; Promise.reject = (v) => v; Promise.reject = saved;",
    ] {
        let body = format!("{other} expect(Promise.resolve(f(11))).toBe('y');");
        let finding = check_test(&old, &new, &body)?;
        assert_eq!(
            finding["classification"], "weakly_exposed",
            "{body}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn a_callable_then_can_give_a_promise_assertion_its_expected_value() -> Result<(), String> {
    let source = |value| {
        format!(
            "export function f(x: number) {{\n  // The bound.\n  if (x === {value}) {{ return {{ then: (done: any) => done('y') }}; }}\n  return {{ then: (done: any) => done('n') }};\n}}\n"
        )
    };
    // Awaiting a thenable observes what it supplies. Without settlement
    // the assertion compares an object to a string and always fails.
    for (body, class) in [
        ("await expect(f(11)).resolves.toBe('y');", "exposed"),
        ("expect(await f(11)).toBe('y');", "exposed"),
        ("const v = await f(11); expect(v).toBe('y');", "exposed"),
        (
            "await expect(await f(11)).resolves.toBe('y');",
            "weakly_exposed",
        ),
        (
            "const v = await f(11); await expect(v).resolves.toBe('y');",
            "weakly_exposed",
        ),
        (
            "await expect(await Promise.resolve(f(11))).resolves.toBe('y');",
            "weakly_exposed",
        ),
        (
            "await expect(Promise.resolve(await f(11))).resolves.toBe('y');",
            "exposed",
        ),
        ("expect(f(11)).toBe('y');", "weakly_exposed"),
        ("const v = f(11); expect(v).toBe('y');", "weakly_exposed"),
    ] {
        let finding = check_test(&source(10), &source(11), body)?;
        assert_eq!(finding["classification"], class, "{body}: {finding}");
    }
    let raw = "expect(f(11)).toBe('y');";
    let settled = "expect(await f(11)).toBe('y');";
    for (bodies, name) in [([raw, settled], "answers 1"), ([settled, raw], "answers 0")] {
        let finding = check_tests(&source(10), &source(11), &bodies)?;
        assert_eq!(finding["classification"], "exposed");
        assert_eq!(finding["related_tests"][0]["name"], name);
    }
    Ok(())
}

#[test]
fn a_direct_check_can_distinguish_a_thenable_from_its_settled_value() -> Result<(), String> {
    let source = |value| {
        format!(
            "export function f(x: number) {{\n  // The bound.\n  if (x * 2 === {value}) {{ return 'y'; }}\n  return {{ then: (done: any) => done('y') }};\n}}\n"
        )
    };
    // At 11, only the new return is the string. Awaiting the old object
    // also gives 'y', so the raw result cannot prove an awaited check.
    let direct = "expect(f(11)).toBe('y');";
    let settled = "expect(await f(11)).toBe('y');";
    for (body, class) in [
        (direct, "exposed"),
        ("const v = f(11); expect(v).toBe('y');", "exposed"),
        (settled, "weakly_exposed"),
    ] {
        let finding = check_test(&source(20), &source(22), body)?;
        assert_eq!(finding["classification"], class, "{body}: {finding}");
    }
    for (bodies, name) in [
        ([settled, direct], "answers 1"),
        ([direct, settled], "answers 0"),
    ] {
        let finding = check_tests(&source(20), &source(22), &bodies)?;
        assert_eq!(finding["related_tests"][0]["name"], name);
    }
    Ok(())
}

#[test]
fn an_immediately_supplied_literal_can_decide_an_awaited_check() -> Result<(), String> {
    let source = |value, other: &str| {
        format!(
            "export function f(x: number) {{\n  // The bound.\n  if (x * 2 === {value}) {{ return 'y'; }}\n  return {{ then: (done: any) => done('{other}') }};\n}}\n"
        )
    };
    let awaited = "expect(await f(11)).toBe('y');";
    for (text, class) in [("n", "exposed"), ("y", "weakly_exposed")] {
        let finding = check_test(&source(20, text), &source(22, text), awaited)?;
        assert_eq!(finding["classification"], class, "{text}: {finding}");
    }
    let called = |value, yes: &str, no: &str| {
        format!(
            "export function f(x: number) {{\n  // The bound.\n  if (x === {value}) {{ return {yes}; }}\n  return {no};\n}}\n"
        )
    };
    let supplied = "{ then: (done: any) => done('y') }";
    let other = "{ then: (done: any) => done('n') }";
    let resolves = "await expect(f(11)).resolves.toBe('y');";
    let wrong = "await expect(f(11)).resolves.toBe('zz');";
    for (yes, no, body, class) in [
        (supplied, other, wrong, "weakly_exposed"),
        (
            supplied,
            other,
            "expect(await f(11)).toBe('zz');",
            "weakly_exposed",
        ),
        (supplied, supplied, resolves, "weakly_exposed"),
        ("'y'", other, resolves, "weakly_exposed"),
        (supplied, "'y'", resolves, "exposed"),
        (supplied, "'y'", awaited, "weakly_exposed"),
        // A computed argument to done is outside this literal reading.
        (
            "{ then: (done: any) => done(String.fromCharCode(121)) }",
            other,
            resolves,
            "exposed",
        ),
    ] {
        let finding = check_test(&called(10, yes, no), &called(11, yes, no), body)?;
        assert_eq!(finding["classification"], class, "{body}: {finding}");
    }
    Ok(())
}

#[test]
fn a_constant_edit_with_the_same_return_on_both_sides_earns_nothing() -> Result<(), String> {
    let old = guarded("x === 10", "y", "y");
    let new = guarded("x === 11", "y", "y");
    for body in ["expect(f(11)).toBe('y');", "expect(f(11)).toBe('zz');"] {
        let finding = check_test(&old, &new, body)?;
        assert_eq!(
            finding["classification"], "weakly_exposed",
            "{body}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn a_reversed_comparison_keeps_its_boundary_test() -> Result<(), String> {
    let old = guarded("x >= 11", "y", "n");
    let new = guarded("11 <= x", "y", "n");
    // Reversing the comparison keeps the same boundary. The assertion
    // passes on both versions, and would fail if the equality were lost.
    for (body, class) in [
        ("expect(f(11)).toBe('y');", "exposed"),
        ("expect(f(11)).toBe('zz');", "weakly_exposed"),
        ("await expect(f(11)).resolves.toBe('y');", "weakly_exposed"),
    ] {
        let finding = check_test(&old, &new, body)?;
        assert_eq!(finding["classification"], class, "{body}: {finding}");
    }
    Ok(())
}

#[test]
fn a_changed_return_must_be_possible_on_this_call() -> Result<(), String> {
    // At 25 the old function takes the fallback, so it never returns 'old'.
    let old = guarded("x * 2 > 50", "old", "fallback");
    let new = guarded("x * 2 >= 50", "new", "fallback");
    for (body, class) in [
        ("expect(f(25)).toBe('old');", "weakly_exposed"),
        (
            "await expect(f(25)).resolves.toBe('new');",
            "weakly_exposed",
        ),
        ("expect(f(24)).toBe('new');", "weakly_exposed"),
        ("expect(f(25)).toBe('new');", "exposed"),
        ("expect(f(26)).toBe('old');", "exposed"),
    ] {
        let finding = check_test(&old, &new, body)?;
        assert_eq!(finding["classification"], class, "{body}: {finding}");
    }
    // One unusable promise check must not hide a separate test of the same
    // arguments and expected text.
    let plain = "expect(f(25)).toBe('new');";
    let promise = "await expect(f(25)).resolves.toBe('new');";
    for (bodies, observer, line) in [
        ([promise, plain], "answers 1", 9),
        ([plain, promise], "answers 0", 6),
    ] {
        let finding = check_tests(&old, &new, &bodies)?;
        assert_eq!(finding["classification"], "exposed", "{finding}");
        assert_eq!(finding["related_tests"][0]["name"], observer);
        let evidence = format!("typescript_oracle_evidence_ref: tests/f.test.ts:{line}");
        assert!(
            finding["evidence"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|row| row == &evidence)),
            "{finding}"
        );
    }
    Ok(())
}
