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
}

/// `ripr check` output for `case`, whose owner's `n > 50` became `n >= 50`.
fn check(case: &Case<'_>, format: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let workspace = Workspace(std::env::temp_dir().join(format!(
        "ripr-unawaited-async-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let root = &workspace.0;
    let (file, open, close) = (case.file, case.open, case.close);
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
        &format!(
            "{open}\n  if (n >= 50) {{\n    return \"big\";\n  }}\n  return \"ok\";\n{close}\n"
        ),
    )?;
    let extension = file.rsplit('.').next().unwrap_or("ts");
    write_file(root, &format!("tests/lib.test.{extension}"), case.test)?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -1,3 +1,3 @@\n {open}\n-  if (n > 50) {{\n+  if (n >= 50) {{\n     return \"big\";\n"
        ),
    )?;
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
    let report: serde_json::Value =
        serde_json::from_str(&check(case, "json")?).map_err(|error| error.to_string())?;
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
    for (label, file, runner, open, close, pending, awaited) in &rows {
        for (test, expected) in [(pending, "weakly_exposed"), (awaited, "exposed")] {
            let (class, ready, shape) = reading(&Case {
                file,
                runner,
                open,
                close,
                test,
            })?;
            assert_eq!(class, expected, "{label}: {test}");
            assert!(
                !ready
                    || shape
                        .as_deref()
                        .is_some_and(|shape| shape.contains("await load(50)")),
                "{label}: a complete packet awaits the call, got {shape:?}"
            );
        }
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
    Ok(())
}
