//! A module-level constant read through a template interpolation or `+`
//! concatenation (#12950).
//!
//! `const GREETING = 'hello'` -> `'hi'` is not callable, so a test reaches it
//! only through an exported function that reads it. A `${GREETING}` or
//! `GREETING + x` mention builds a new string without rebinding the value, so
//! the module-entry edge applies and the finding reads at most
//! `weakly_exposed`, never `no_static_path` and never `exposed` from reach
//! alone. Every case runs `ripr check`, the production path.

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

/// Classification of the finding for the changed first line of `src/lib.ts`
/// (`old_first` -> the first line of `lib`), under one test body.
fn classification(
    label: &str,
    old_first: &str,
    lib: &str,
    assertion: &str,
) -> Result<String, String> {
    classification_importing(label, old_first, lib, "greet", assertion)
}

/// As [`classification`], with the names the test file imports from the module.
fn classification_importing(
    label: &str,
    old_first: &str,
    lib: &str,
    imports: &str,
    assertion: &str,
) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-string-read-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/lib.ts", lib)?;
    write_file(
        root,
        "tests/lib.test.ts",
        &format!(
            "import {{ expect, test }} from 'vitest';\nimport {{ {imports} }} from '../src/lib';\ntest('case', () => {{\n  {assertion}\n}});\n"
        ),
    )?;
    let lines: Vec<&str> = lib.lines().collect();
    let mut body = format!(
        "-{old_first}\n+{}\n",
        lines.first().copied().unwrap_or_default()
    );
    for text in lines.iter().skip(1) {
        body.push_str(&format!(" {text}\n"));
    }
    let count = lines.len();
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -1,{count} +1,{count} @@\n{body}"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{label}: run ripr: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "{label}: check output is not JSON: {error}; stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{label}: no findings array"))?;
    let [finding] = findings.as_slice() else {
        return Err(format!("{label}: expected one finding, got {findings:?}"));
    };
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("{label}: finding has no classification"))
}

const WEAK: &str = "expect(greet('bob')).toContain('bob');";

fn template(declaration: &str) -> String {
    format!(
        "{declaration}\n\nexport function greet(name: string): string {{\n  return `${{GREETING}}, ${{name}}`;\n}}\n"
    )
}

#[test]
fn a_template_interpolated_exported_constant_reads_weak_not_no_path() -> Result<(), String> {
    let lib = template("export const GREETING = 'hi';");
    let class = classification("template", "export const GREETING = 'hello';", &lib, WEAK)?;
    assert_eq!(class, "weakly_exposed");
    Ok(())
}

#[test]
fn a_private_constant_read_through_a_template_reads_weak() -> Result<(), String> {
    let lib = template("const GREETING = 'hi';");
    let class = classification("private", "const GREETING = 'hello';", &lib, WEAK)?;
    assert_eq!(class, "weakly_exposed");
    Ok(())
}

#[test]
fn a_plus_concatenated_constant_reads_weak_not_no_path() -> Result<(), String> {
    let lib = "export const GREETING = 'hi';\n\nexport function greet(name: string): string {\n  return GREETING + ', ' + name;\n}\n";
    let class = classification("concat", "export const GREETING = 'hello';", lib, WEAK)?;
    assert_eq!(class, "weakly_exposed");
    let lib = "export const GREETING = 'hi';\n\nexport function greet(name: string): string {\n  return name + ': ' + GREETING;\n}\n";
    let class = classification(
        "concat-right",
        "export const GREETING = 'hello';",
        lib,
        WEAK,
    )?;
    assert_eq!(class, "weakly_exposed");
    Ok(())
}

#[test]
fn a_full_value_assertion_is_never_worse_than_the_weak_one_and_not_unreached() -> Result<(), String>
{
    let lib = template("export const GREETING = 'hi';");
    for (label, assertion) in [
        ("old-pin", "expect(greet('bob')).toBe('hello, bob');"),
        ("new-pin", "expect(greet('bob')).toBe('hi, bob');"),
    ] {
        let class = classification(label, "export const GREETING = 'hello';", &lib, assertion)?;
        // RIPR-SPEC-0027 (#20531): the template is evaluated with both values
        // of the constant, and each pin holds for exactly one of them.
        assert_eq!(class, "exposed", "{label}");
    }
    // Anti-promotion: a body the reader cannot evaluate leaves reach alone,
    // which is capped below `exposed` even under an exact assertion.
    let unread = "export const GREETING = 'hi';\nexport function greet(name: string): string {\n  const text = `${GREETING}, ${name}`;\n  return text;\n}\n";
    let class = classification(
        "unread-body",
        "export const GREETING = 'hello';",
        unread,
        "expect(greet('bob')).toBe('hi, bob');",
    )?;
    assert_eq!(class, "static_unknown");
    Ok(())
}

#[test]
fn a_direct_assertion_on_the_constant_is_graded_as_before() -> Result<(), String> {
    // `expect(GREETING).toBe('hi')` asserts the constant itself; the new read
    // edge must not change its grading. Baseline established with the main
    // binary on the same shape: `weakly_exposed`, with or without the weak
    // reader call alongside.
    let lib = template("export const GREETING = 'hi';");
    let old = "export const GREETING = 'hello';";
    let class = classification_importing(
        "direct",
        old,
        &lib,
        "GREETING",
        "expect(GREETING).toBe('hi');",
    )?;
    assert_eq!(class, "weakly_exposed", "direct only");
    let class = classification_importing(
        "direct-plus-weak",
        old,
        &lib,
        "GREETING, greet",
        "expect(GREETING).toBe('hi');\n  expect(greet('bob')).toContain('bob');",
    )?;
    assert_eq!(class, "weakly_exposed", "direct plus weak reader");
    Ok(())
}

#[test]
fn a_numeric_constant_added_in_a_function_reads_weak_never_exposed() -> Result<(), String> {
    let lib = "export const FLAT = 499;\n\nexport function price(s: number): number {\n  return s + FLAT;\n}\n";
    let class = classification_importing(
        "numeric",
        "export const FLAT = 500;",
        lib,
        "price",
        "expect(price(1)).toBeGreaterThan(0);",
    )?;
    assert_ne!(class, "exposed");
    assert_eq!(class, "weakly_exposed");
    Ok(())
}

#[test]
fn a_constant_read_only_by_an_uncalled_private_function_stays_unreached() -> Result<(), String> {
    let lib = "export const GREETING = 'hi';\n\nfunction hidden(name: string): string {\n  return `${GREETING}, ${name}`;\n}\n\nexport function greet(name: string): string {\n  return name;\n}\n";
    let class = classification("uncalled", "export const GREETING = 'hello';", lib, WEAK)?;
    assert_eq!(class, "no_static_path");
    Ok(())
}

/// The tag receives the pieces, so the value is not followed as a string read
/// and never credits. The called reader still references it, so since #18675 it
/// relates as a closure entry and the finding reads `static_unknown`.
#[test]
fn a_tagged_template_is_not_a_read() -> Result<(), String> {
    let lib = "export const GREETING = 'hi';\ndeclare function tag(s: TemplateStringsArray, ...v: unknown[]): string;\n\nexport function greet(name: string): string {\n  return tag`${GREETING}, ${name}`;\n}\n";
    let class = classification("tagged", "export const GREETING = 'hello';", lib, WEAK)?;
    assert_eq!(class, "static_unknown");
    Ok(())
}

/// An importer can mutate an exported object, and an exported `let` is a live
/// binding, so the value at the read is not statically known: it is never
/// followed as a string read and never credits.
/// Since #18431 a called exported reader of an exported value relates as a
/// closure entry, so the finding reads `static_unknown`: the reach is real
/// but the value at the read is not statically known.
#[test]
fn an_exported_value_another_module_could_mutate_is_not_followed() -> Result<(), String> {
    for (label, declaration, old) in [
        (
            "object",
            "export const GREETING = { text: 'hi' };",
            "export const GREETING = { text: 'hello' };",
        ),
        (
            "let",
            "export let GREETING = 'hi';",
            "export let GREETING = 'hello';",
        ),
    ] {
        let lib = template(declaration);
        let class = classification(label, old, &lib, WEAK)?;
        assert_eq!(class, "static_unknown", "{label}");
    }
    Ok(())
}

#[test]
fn a_compound_assignment_or_update_is_not_a_read() -> Result<(), String> {
    let lib = "const GREETING = 'hi';\n\nexport function greet(name: string): string {\n  GREETING += name;\n  return name;\n}\n";
    let class = classification("compound", "const GREETING = 'hello';", lib, WEAK)?;
    // No credit, but the test runs `greet`, whose code names it (#21293).
    assert_eq!(class, "static_unknown");
    Ok(())
}
