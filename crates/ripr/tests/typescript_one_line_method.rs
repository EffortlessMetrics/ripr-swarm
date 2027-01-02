//! RIPR-SPEC-0027 / #21726: a method written on one line is read like the same
//! method over several lines, and so is a one-line guard (#23388). Every case
//! runs `ripr check`, the production path.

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

/// The one finding for `from` becoming `to` in `module`, tested by `test`.
fn finding_of(module: &str, (from, to): (&str, &str), test: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-one-line-method-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let at = module
        .lines()
        .position(|line| line.contains(from))
        .ok_or("the module lacks the edited text")?;
    let old = module.lines().nth(at).ok_or("no edited line")?;
    let new = old.replacen(from, to, 1);
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/m.ts", &module.replacen(old, &new, 1))?;
    write_file(
        root,
        "src/m.test.ts",
        &format!("import {{ expect, it, vi }} from \"vitest\";\n{test}\n"),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -{at} +{at} @@\n-{old}\n+{new}\n",
            at = at + 1,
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
        Some([finding]) if finding["probe"]["line"] == at + 1 => Ok(finding.clone()),
        _ => Err(format!("expected one finding on line {}: {report}", at + 1)),
    }
}

/// The class for `<=` becoming `<` in `module`.
fn class_of(module: &str, test: &str) -> Result<String, String> {
    class_of_edit(module, ("<=", "<"), test)
}

fn class_of_edit(module: &str, edit: (&str, &str), test: &str) -> Result<String, String> {
    let finding = finding_of(module, edit, test)?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class: {finding}"))
}

/// `min` is the boundary: only a call with equal arguments tells
/// `value <= min` from `value < min`.
fn module(method: &str) -> String {
    format!("export class N {{\n{method}\n}}\n")
}

fn call(receiver: &str, arguments: &str, expected: &str) -> String {
    format!(
        "import {{ N }} from \"./m\";\nit(\"reads\", () => {{ expect({receiver}.ok({arguments})).toBe({expected}); }});"
    )
}

/// #23388: a guard with its body on the same line reads like the guard over
/// three lines, for a live check and for one no version passes.
#[test]
fn a_guard_on_one_line_reads_like_the_same_guard_over_several_lines() -> Result<(), String> {
    let several = "if (n > 50) {\n    return n - 5;\n  }\n  return n;";
    let one = [
        "if (n > 50) { return n - 5; }\n  return n;",
        "if (n > 50) {return n - 5} // the discount\n  return n;",
        "if (n > 50) { return n - 5; } else { return n; }",
        "if (n > 50) { n -= 5; }\n  return n;",
    ];
    for guard in one.into_iter().chain([several]) {
        let module = format!("export function total(n: number): number {{\n  {guard}\n}}\n");
        for (check, class) in [
            ("expect(total(50)).toBe(45);", "exposed"),
            ("expect(total(50)).toBe(47);", "weakly_exposed"),
            ("expect(total(60)).toBe(55);", "weakly_exposed"),
        ] {
            let test =
                format!("import {{ total }} from \"./m\";\nit(\"reads\", () => {{ {check} }});");
            let found = class_of_edit(&module, ("n > 50", "n >= 50"), &test)?;
            assert_eq!(found, class, "{guard}\n{check}");
        }
    }
    Ok(())
}

/// A one-line guard whose body only calls returns the same on both sides, so
/// a check of the result earns nothing (#23407).
#[test]
fn a_one_line_guard_that_only_calls_stays_withheld() -> Result<(), String> {
    let module = "function log(n: number): void {}\n\nexport function total(n: number): number {\n  if (n > 50) { log(n); }\n  return n;\n}\n";
    let test =
        "import { total } from \"./m\";\nit(\"reads\", () => { expect(total(50)).toBe(50); });";
    let found = class_of_edit(module, ("n > 50", "n >= 50"), test)?;
    assert_eq!(found, "weakly_exposed");
    Ok(())
}

#[test]
fn a_one_line_method_reads_like_the_same_method_over_several_lines() -> Result<(), String> {
    for (receiver, method) in [
        (
            "new N()",
            "  ok(value: number, min: number) {\n    return value <= min;\n  }",
        ),
        (
            "new N()",
            "  ok(value: number, min: number) { return value <= min; }",
        ),
        (
            "new N()",
            "  ok(value: number, min: number): boolean { return value <= min }",
        ),
        (
            "new N()",
            "  public ok(value: number, min: number): boolean { return value <= min; }",
        ),
        (
            "N",
            "  static ok(value: number, min: number): boolean { return value <= min; }",
        ),
    ] {
        let source = module(method);
        let at_boundary = class_of(&source, &call(receiver, "5, 5", "true"))?;
        assert_eq!(at_boundary, "exposed", "{method}");
        let far = class_of(&source, &call(receiver, "2, 5", "true"))?;
        assert_eq!(far, "weakly_exposed", "{method}");
    }
    for (method, boundary_args, far_args) in [
        ("  ok(n: number) { return n <= -1; }", "-1", "0"),
        (
            "  ok(n: number, max: number) { return (n <= max); }",
            "5, 5",
            "2, 5",
        ),
        (
            "  ok(a: number, b: number) { return a <= b; };",
            "5, 5",
            "2, 5",
        ),
        (
            "  ok(a: number, b: number) { return a <= b; } // boundary",
            "5, 5",
            "2, 5",
        ),
        (
            "  ok(a: number, b: number): { ok: boolean } { return a <= b; }",
            "5, 5",
            "2, 5",
        ),
        (
            "  ok<T = (x: number) => void>(a: number, b: number) { return a <= b; }",
            "5, 5",
            "2, 5",
        ),
        (
            "  @audited ok(a: number, b: number) { return a <= b; }",
            "5, 5",
            "2, 5",
        ),
        (
            "  ok(a: number, b: number) { return a<=b; }",
            "5, 5",
            "2, 5",
        ),
        (
            "  @audit.log() ok(a: number, b: number) { return a <= b; }",
            "5, 5",
            "2, 5",
        ),
        (
            "  ok(a: number, b: number): ReturnType<() => boolean> { return a <= b; }",
            "5, 5",
            "2, 5",
        ),
        (
            "  ok(a: number, b: number): (x: number) => boolean { return a <= b; }",
            "5, 5",
            "2, 5",
        ),
    ] {
        let source = module(method);
        let at_boundary = class_of(&source, &call("new N()", boundary_args, "true"))?;
        assert_eq!(at_boundary, "exposed", "{method}");
        let far = class_of(&source, &call("new N()", far_args, "true"))?;
        assert_eq!(far, "weakly_exposed", "{method}");
    }
    Ok(())
}

/// `method` with `from` edited to `to`, tested by `body`.
fn edited(method: &str, from: &str, to: &str, body: &str) -> Result<String, String> {
    class_of_edit(
        &format!("export class N {{\n  n = 0;\n  log: unknown[] = [];\n{method}\n}}\n"),
        (from, to),
        &format!("import {{ N }} from \"./m\";\nit(\"reads\", () => {{ {body} }});"),
    )
}

#[test]
fn another_one_line_body_keeps_its_parsed_shape() -> Result<(), String> {
    // The tests see each of these edits.
    for (method, from, to, body) in [
        (
            "  ok(a: number) { try { return a + 1 } catch { return 0 } }",
            "a + 1",
            "a + 2",
            "expect(new N().ok(3)).toBe(4);",
        ),
        (
            "  ok(a: number) { return(a + 1); }",
            "a + 1",
            "a + 2",
            "expect(new N().ok(3)).toBe(4);",
        ),
        (
            "  ok(a: number) { return a + 1; }",
            "a + 1",
            "a + 2",
            "expect(new N().ok(3)).toBe(4);",
        ),
    ] {
        assert_eq!(edited(method, from, to, body)?, "exposed", "{method}");
    }
    // The tests pass on both versions of these.
    for (method, from, to, body) in [
        (
            "  add(a: number) { do { this.n++ } while (this.n < a) }",
            "< a",
            "<= a",
            "const o = new N(); o.add(0); expect(o.n).toBe(1);",
        ),
        (
            "  add(a: number) { a >= 3 && this.log.push(a); }",
            ">= 3",
            "> 3",
            "const o = new N(); o.add(9); expect(o.log).toEqual([9]);",
        ),
        (
            "  ok(a: number) { if (a >= 3) { return 3; } return a; }",
            ">= 3",
            "> 3",
            "expect(new N().ok(3)).toBe(3);",
        ),
        (
            "  ok(a: number) { return a >= 3 ? 1 : 0; }",
            ": 0",
            ": 2",
            "expect(new N().ok(3)).toBe(1);",
        ),
        (
            "  ok(a: number) { return Math.abs(a) <= 9; }",
            "<= 9",
            "< 9",
            "expect(new N().ok(1)).toBe(true);",
        ),
    ] {
        assert_eq!(
            edited(method, from, to, body)?,
            "weakly_exposed",
            "{method}"
        );
    }
    Ok(())
}
