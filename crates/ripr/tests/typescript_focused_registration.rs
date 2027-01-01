//! #17986: a focused registration (`it.only`, `describe.only`) keeps the
//! runner from running the file's other tests, so they earn no credit.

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

const OWNER: &str = "export function price(q: number): number {\n  return q * 4;\n}\n";

const DIFF: &str = "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,3 +1,3 @@\n export function price(q: number): number {\n-  return q * 3;\n+  return q * 4;\n }\n";

const VITEST: &str = "import { describe, it, test, expect } from \"vitest\";\n";
const NODE_TEST: &str = "import { it } from \"node:test\";\nimport assert from \"node:assert\";\n";

/// What `ripr check` reads for the changed return under one test file.
struct Reading {
    class: String,
    names_focus: bool,
}

fn read(header: &str, tests: &str) -> Result<Reading, String> {
    read_naming(header, tests, "focused `.only` registration")
}

fn read_naming(header: &str, tests: &str, focus: &str) -> Result<Reading, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-ts-focused-{}-{}",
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
        r#"{"name":"probe","type":"module","devDependencies":{"vitest":"^3.2.4"},"scripts":{"test":"vitest run"}}"#,
    )?;
    write_file(root, "src/m.ts", OWNER)?;
    write_file(
        root,
        "test/m.test.ts",
        &format!("{header}import {{ price }} from \"../src/m\";\n\n{tests}\n"),
    )?;
    write_file(root, "change.diff", DIFF)?;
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
            "ripr check exited {}:\nstdout:\n{}\nstderr:\n{}",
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
    assert_eq!(findings.len(), 1, "one changed line: {report}");
    let finding = findings.first().ok_or("missing finding")?;
    // Fixture construction: the changed statement is the return on line 2.
    assert_eq!(finding["probe"]["file"], "src/m.ts", "{finding}");
    assert_eq!(finding["probe"]["line"], 2, "{finding}");
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("missing class: {finding}"))?;
    Ok(Reading {
        class: class.to_string(),
        names_focus: finding.to_string().contains(focus),
    })
}

const PIN: &str = "expect(price(2)).toBe(6);";

#[test]
fn a_test_beside_a_focused_registration_earns_no_credit() -> Result<(), String> {
    for tests in [
        format!(
            "it(\"pins\", () => {{ {PIN} }});\nit.only(\"other\", () => {{ expect(1).toBe(1); }});"
        ),
        format!(
            "it.only(\"other\", () => {{ expect(1).toBe(1); }});\nit(\"pins\", () => {{ {PIN} }});"
        ),
        format!(
            "test(\"pins\", () => {{ {PIN} }});\ndescribe.only(\"s\", () => {{ it(\"other\", () => {{ expect(1).toBe(1); }}); }});"
        ),
        format!(
            "describe(\"a\", () => {{ it(\"pins\", () => {{ {PIN} }}); }});\ndescribe(\"b\", () => {{ it.only(\"other\", () => {{ expect(1).toBe(1); }}); }});"
        ),
        format!(
            "it(\"pins\", () => {{ {PIN} }});\nit.only.each([1])(\"other %i\", (n) => {{ expect(n).toBe(1); }});"
        ),
    ] {
        let reading = read(VITEST, &tests)?;
        assert_eq!(reading.class, "static_unknown", "{tests}");
        assert!(reading.names_focus, "{tests}");
    }
    Ok(())
}

#[test]
fn a_focused_test_and_a_test_in_a_focused_suite_keep_their_credit() -> Result<(), String> {
    for tests in [
        format!("it(\"pins\", () => {{ {PIN} }});\nit(\"other\", () => {{ expect(1).toBe(1); }});"),
        format!(
            "it.only(\"pins\", () => {{ {PIN} }});\nit(\"other\", () => {{ expect(1).toBe(1); }});"
        ),
        format!(
            "describe.only(\"s\", () => {{ it(\"pins\", () => {{ {PIN} }}); }});\nit(\"other\", () => {{ expect(1).toBe(1); }});"
        ),
        // A property named `only` on another object is not a focus.
        format!(
            "const flags = {{ only: (n: number) => n }};\nflags.only(1);\nit(\"pins\", () => {{ {PIN} }});"
        ),
    ] {
        let reading = read(VITEST, &tests)?;
        assert_eq!(reading.class, "exposed", "{tests}");
        assert!(!reading.names_focus, "{tests}");
    }
    Ok(())
}

#[test]
fn node_test_only_needs_a_flag_so_the_file_keeps_its_reading() -> Result<(), String> {
    let tests = "it(\"pins\", () => { assert.strictEqual(price(2), 6); });\nit.only(\"other\", () => { assert.ok(true); });";
    let reading = read(NODE_TEST, tests)?;
    assert_eq!(reading.class, "exposed", "{tests}");
    assert!(!reading.names_focus, "{tests}");
    Ok(())
}

#[test]
fn a_test_beside_fit_fdescribe_or_the_only_option_earns_no_credit() -> Result<(), String> {
    let pins = format!("it(\"pins\", () => {{ {PIN} }});");
    for (header, focus, named) in [
        (
            "",
            "fit(\"other\", () => { expect(1).toBe(1); });",
            "focused `fit` or `fdescribe` registration",
        ),
        (
            "",
            "fdescribe(\"s\", () => { it(\"other\", () => { expect(1).toBe(1); }); });",
            "focused `fit` or `fdescribe` registration",
        ),
        (
            "",
            "fit.each([1])(\"other %i\", (n) => { expect(n).toBe(1); });",
            "focused `fit` or `fdescribe` registration",
        ),
        (
            VITEST,
            "it(\"other\", { only: true }, () => { expect(1).toBe(1); });",
            "focused `only: true` registration",
        ),
        (
            VITEST,
            "describe(\"s\", { only: true }, () => { it(\"other\", () => { expect(1).toBe(1); }); });",
            "focused `only: true` registration",
        ),
    ] {
        let tests = format!("{pins}\n{focus}");
        let reading = read_naming(header, &tests, named)?;
        assert_eq!(reading.class, "static_unknown", "{tests}");
        assert!(reading.names_focus, "{tests}");
    }
    Ok(())
}

#[test]
fn a_call_that_only_looks_like_a_focus_keeps_the_reading() -> Result<(), String> {
    for (header, other) in [
        // The file's own function.
        (
            "",
            "function fit(name: string, run: () => void) { run(); }\nfit(\"model\", () => {});",
        ),
        (
            "",
            "import { fit } from \"./curve\";\nfit(\"model\", () => {});",
        ),
        // One argument registers nothing.
        ("", "const later = () => fit(1);"),
        (VITEST, "it(\"other\", { only: false }, () => {});"),
        // Jest takes no options object.
        ("", "it(\"other\", { only: true }, () => {});"),
    ] {
        let tests = format!("it(\"pins\", () => {{ {PIN} }});\n{other}");
        let reading = read(header, &tests)?;
        assert_eq!(reading.class, "exposed", "{tests}");
    }
    // The focused test itself keeps its credit.
    let tests = format!(
        "it(\"pins\", {{ only: true }}, () => {{ {PIN} }});\nit(\"other\", () => {{ expect(1).toBe(1); }});"
    );
    assert_eq!(read(VITEST, &tests)?.class, "exposed", "{tests}");
    Ok(())
}
