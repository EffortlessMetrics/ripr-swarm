//! RIPR-SPEC-0243 / #18313: the node:test loop-count and counted
//! call-removal witnesses read the owner inside a real module, not only a file
//! that is exactly the owner. Comments, imports and inert declarations keep
//! the credit; a sibling that can rebind, mutate or reach the owner or the
//! sink keeps the conservative verdict. Every case runs the built binary.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const RETRY: &str = "export async function withRetry<T>(fn: () => Promise<T>, attempts: number): Promise<T> {\n  let lastError: unknown;\n  for (let i = 0; i < attempts; i++) {\n    try {\n      return await fn();\n    } catch (error) {\n      lastError = error;\n    }\n  }\n  throw lastError;\n}\n";
const RETRY_TEST: &str = "import { describe, it, mock } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { withRetry } from \"../src/retry\";\n\ndescribe(\"withRetry\", () => {\n  it(\"gives up with the last error\", async () => {\n    const fn = mock.fn(async () => {\n      throw new Error(\"down\");\n    });\n    await assert.rejects(withRetry(fn, 2), /down/);\n    assert.equal(fn.mock.callCount(), 2);\n  });\n});\n";
const AUDIT: &str = "export const sink = {\n  write(line: string): void {\n    void line;\n  },\n};\n\nexport function record(event: string): string {\n  const line = `event:${event}`;\n  sink.write(line);\n  return line;\n}\n";
const AUDIT_TEST: &str = "import { mock, test } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { record, sink } from \"../src/audit\";\n\ntest(\"record writes once through the sink\", () => {\n  const write = mock.method(sink, \"write\", () => undefined);\n  record(\"login\");\n  assert.equal(write.mock.callCount(), 1);\n});\n";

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

/// Which file, which owner line changes and how, and the sources around it.
struct Case {
    file: &'static str,
    owner: &'static str,
    test: (&'static str, &'static str),
    edit: (&'static str, &'static str),
}

const RETRY_CASE: Case = Case {
    file: "src/retry.ts",
    owner: RETRY,
    test: ("test/retry.test.ts", RETRY_TEST),
    edit: ("i < attempts; i++", "i < attempts - 1; i++"),
};
const AUDIT_CASE: Case = Case {
    file: "src/audit.ts",
    owner: AUDIT,
    test: ("test/audit.test.ts", AUDIT_TEST),
    edit: ("  sink.write(line);", "  void line;"),
};

/// The classification of the one finding for `case` with `before`/`after`
/// text around the owner. The diff is a whole-module hunk so line numbers
/// follow the siblings.
fn classify(case: &Case, before: &str, after: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-module-siblings-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "package.json", "{\"type\":\"module\"}\n")?;
    let old_module = format!("{before}{}{after}", case.owner);
    let new_module = old_module.replace(case.edit.0, case.edit.1);
    write_file(root, case.file, &new_module)?;
    write_file(root, case.test.0, case.test.1)?;
    let old_lines: Vec<&str> = old_module.lines().collect();
    let new_lines: Vec<&str> = new_module.lines().collect();
    let mut hunk = String::new();
    for (old, new) in old_lines.iter().zip(&new_lines) {
        if old == new {
            hunk.push_str(&format!(" {old}\n"));
        } else {
            hunk.push_str(&format!("-{old}\n+{new}\n"));
        }
    }
    let count = old_lines.len();
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{f} b/{f}\n--- a/{f}\n+++ b/{f}\n@@ -1,{count} +1,{count} @@\n{hunk}",
            f = case.file
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("ripr check output is not JSON: {error}"))?;
    let findings = report["findings"].as_array().ok_or("no findings array")?;
    if findings.len() != 1 {
        return Err(format!("expected one finding, got {}", findings.len()));
    }
    findings[0]["classification"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "finding has no classification".to_owned())
}

fn assert_class(
    case: &Case,
    label: &str,
    before: &str,
    after: &str,
    expected: &str,
) -> Result<(), String> {
    let class = classify(case, before, after).map_err(|error| format!("{label}: {error}"))?;
    assert_eq!(class, expected, "{label}");
    Ok(())
}

/// Siblings that cannot reach the owner, the sink or the module bindings.
const INERT: [(&str, &str, &str); 8] = [
    (
        "inert-initializers",
        "const T = { a: 1, f: () => 2, l: [1, 'x'] };\nlet n = -1;\n",
        "\nclass Plain { x = 1; m(): number { return this.x; } }\n",
    ),
    ("comment", "// c\n", ""),
    ("doc-block", "/** doc\n * more */\n", ""),
    ("import", "import { x } from './flaky';\n", ""),
    (
        "helper-after",
        "",
        "\nfunction zz(): number { return 7; }\n",
    ),
    (
        "exported-declarations",
        "export const K = 3;\n",
        "\nexport interface Q { a: number }\nexport type R = string;\n",
    ),
    ("crlf-comment", "// c\r\n", ""),
    (
        "initialized-names-and-primitive-coercions",
        "import { x } from './flaky';\nconst a = 1;\nconst b = { a, x, t: `v${1}`, k: typeof x, [`k${2}`]: -1n, n: +'3' };\n",
        "",
    ),
];

/// Siblings that can rebind, mutate or reach a guarded name, or run at load.
const HOSTILE: [(&str, &str, &str); 20] = [
    (
        "decorated-export-class",
        "",
        "\n@dec\nexport class A {}\nfunction dec(): void {}\n",
    ),
    (
        "const-initializer-patches-assert",
        "import assert from 'node:assert/strict';\nconst p = ((assert as any).equal = () => {});\n",
        "",
    ),
    ("static-block", "", "\nclass A { static { void 1; } }\n"),
    ("side-effect-import", "import './setup';\n", ""),
    ("load-statement", "", "\nconsole.log('x');\n"),
    ("reexport", "", "\nexport { x } from './flaky';\n"),
    ("export-all", "", "\nexport * from './flaky';\n"),
    ("default-export", "", "\nexport default 1;\n"),
    ("eval", "", "\nfunction zz(s: string) { return eval(s); }\n"),
    (
        "exports-escape",
        "",
        "\nfunction zz() { (exports as any)['x'] = 1; }\n",
    ),
    ("namespace-import", "import * as self from './x';\n", ""),
    (
        "unicode-escape",
        "",
        "\nfunction zz() { \\u0073ink = 1; }\n",
    ),
    ("enum", "", "\nenum E { A }\n"),
    // Load-time coercion or a throw before the test calls the owner
    // (#18313 review).
    (
        "template-interpolation-runs-to-string",
        "const metadata = { toString() { throw new Error('unavailable'); } };\nconst label = `${metadata}`;\n",
        "",
    ),
    (
        "unary-plus-runs-value-of",
        "const o = { valueOf() { throw new Error('x'); } };\nconst n = +(o as any);\n",
        "",
    ),
    (
        "computed-key-runs-to-string",
        "const o = { toString() { throw new Error('x'); } };\nconst t = { [o as any]: 1 };\n",
        "",
    ),
    ("unary-plus-bigint-throws", "const n = +1n;\n", ""),
    ("temporal-dead-zone", "const a = b;\nconst b = 1;\n", ""),
    ("undeclared-global", "const a = missingGlobal;\n", ""),
    (
        "extends-non-constructor",
        "",
        "\nconst base = 1;\nclass A extends (base as any) {}\n",
    ),
];

#[test]
fn loop_count_witness_reads_the_owner_among_inert_siblings() -> Result<(), String> {
    assert_class(&RETRY_CASE, "plain", "", "", "exposed")?;
    for (label, before, after) in INERT {
        assert_class(&RETRY_CASE, label, before, after, "exposed")?;
    }
    Ok(())
}

#[test]
fn loop_count_witness_refuses_siblings_that_can_reach_the_owner() -> Result<(), String> {
    let mut cases = HOSTILE.to_vec();
    cases.push(("redeclares-owner", "", "\nexport function withRetry() {}\n"));
    cases.push((
        "reassigns-owner",
        "",
        "\nfunction zz() { withRetry = (null as any); }\n",
    ));
    cases.push(("names-owner-in-string", "", "\nconst s = 'withRetry';\n"));
    cases.push((
        "overload-signature",
        "",
        "\nexport function withRetry(a: number): void;\n",
    ));
    cases.push(("same-name-local", "", "\nfunction withRetry(): void {}\n"));
    cases.push(("default-exports-owner", "", "\nexport default withRetry;\n"));
    cases.push((
        "sibling-calls-owner",
        "",
        "\nfunction zz() { return withRetry(async () => 1, 1); }\n",
    ));
    cases.push((
        "import-shadows-owner",
        "import { withRetry } from './other';\n",
        "",
    ));
    for (label, before, after) in cases {
        assert_class(&RETRY_CASE, label, before, after, "static_unknown")?;
    }
    Ok(())
}

#[test]
fn call_removal_witness_reads_the_owner_among_inert_siblings() -> Result<(), String> {
    assert_class(&AUDIT_CASE, "plain", "", "", "exposed")?;
    for (label, before, after) in INERT {
        assert_class(&AUDIT_CASE, label, before, after, "exposed")?;
    }
    Ok(())
}

#[test]
fn call_removal_witness_refuses_siblings_that_can_reach_the_owner_or_sink() -> Result<(), String> {
    let mut cases = HOSTILE.to_vec();
    cases.push((
        "mutates-sink",
        "",
        "\nfunction zz() { sink.write = (() => {}) as any; }\n",
    ));
    cases.push((
        "reassigns-owner",
        "",
        "\nfunction zz() { record = (null as any); }\n",
    ));
    cases.push(("aliases-sink", "", "\nconst s2 = sink;\n"));
    cases.push(("same-name-local", "", "\nfunction record(): void {}\n"));
    cases.push(("default-exports-owner", "", "\nexport default record;\n"));
    cases.push((
        "sibling-calls-owner",
        "",
        "\nfunction zz() { record('x'); }\n",
    ));
    cases.push((
        "import-shadows-sink",
        "import { sink } from './other';\n",
        "",
    ));
    cases.push(("export-list", "", "\nexport { sink as s3 };\n"));
    cases.push(("let-sink", "", "\nexport let sink = 1;\n"));
    for (label, before, after) in cases {
        assert_class(&AUDIT_CASE, label, before, after, "weakly_exposed")?;
    }
    Ok(())
}
