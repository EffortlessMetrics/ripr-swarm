//! RIPR-SPEC-0243 / #20695, #20696, #20697: an exact assertion beside a change it
//! cannot see. Every row is driven through the built binary.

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

/// The JSON report for a one-line edit (`from` to `to`) of the owner file
/// `src/label.ts`, with `files` as the rest of the project.
fn report(files: &[(&str, &str)], source: &str, from: &str, to: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let at = source
        .lines()
        .position(|line| line.contains(from))
        .ok_or_else(|| format!("`{from}` is not in the owner"))?;
    let old_line = source.lines().nth(at).ok_or("missing old line")?;
    let new_line = old_line.replacen(from, to, 1);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-unseen-weak-{}-{}",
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
    for (path, contents) in files {
        write_file(root, path, contents)?;
    }
    write_file(
        root,
        "src/label.ts",
        &source.replacen(old_line, &new_line, 1),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/label.ts b/src/label.ts\n--- a/src/label.ts\n+++ b/src/label.ts\n@@ -{line} +{line} @@\n-{old_line}\n+{new_line}\n",
            line = at + 1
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
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([_]) => Ok(report),
        _ => Err(format!("expected one finding: {report}")),
    }
}

const LABEL: &str = "export function label(n: number): string {
  if (n > 0) {
    return 'pos:' + n
  }
  return 'zero'
}
";

const BANNER: &str = "export function banner(name: string, version?: string): string {
  return `${name}${version ? ` v${version}` : ''}`
}
";

/// The class of `from` changed to `to` when the tests hold `statements`, one
/// test for each.
fn class_of(source: &str, from: &str, to: &str, statements: &[&str]) -> Result<Value, String> {
    let owner = if source == LABEL { "label" } else { "banner" };
    let mut test = format!(
        "import {{ expect, it }} from 'vitest'\nimport {{ {owner} }} from '../src/label'\n"
    );
    for (at, statement) in statements.iter().enumerate() {
        test.push_str(&format!("\nit('case {at}', () => {{\n  {statement}\n}})\n"));
    }
    let report = report(&[("test/label.test.ts", &test)], source, from, to)?;
    Ok(report["findings"][0].clone())
}

fn assert_exposed(
    expected: bool,
    source: &str,
    (from, to): (&str, &str),
    cases: &[&[&str]],
) -> Result<(), String> {
    for case in cases {
        let finding = class_of(source, from, to, case)?;
        let class = finding["classification"].as_str().unwrap_or_default();
        assert!(!class.is_empty(), "{case:?}: no finding");
        assert_eq!(class == "exposed", expected, "{case:?}: {finding}");
    }
    Ok(())
}

const ZERO: (&str, &str) = ("'zero'", "'none'");
const ARM: (&str, &str) = ("` v$", "` version $");

/// #20696: the exact assertion reads another branch, and the one that reaches
/// the changed line passes for both texts.
#[test]
fn a_loose_assertion_on_the_changed_branch_earns_no_exact_credit() -> Result<(), String> {
    let exact = "expect(label(5)).toBe('pos:5')";
    assert_exposed(
        false,
        LABEL,
        ZERO,
        &[
            &[exact, "expect(label(0)).toBeTruthy()"],
            &[exact, "expect(label(0)).not.toBeFalsy()"],
            &[exact, "expect(label(0)).toBeDefined()"],
            &[exact, "expect(label(0)).not.toBeNull()"],
            &[exact, "expect(() => label(0)).not.toThrow()"],
            &[exact, "expect(typeof label(0)).toBe('string')"],
            &[
                "expect(label(5)).toMatchInlineSnapshot(`\"pos:5\"`)",
                "expect(label(0)).toBeTruthy()",
            ],
        ],
    )
}

/// #20695: `'zero'.length` and `'none'.length` are the same snapshot.
#[test]
fn an_inline_snapshot_of_an_equal_length_earns_no_exact_credit() -> Result<(), String> {
    let snapshot = "expect(label(0).length).toMatchInlineSnapshot(`4`)";
    assert_exposed(
        false,
        LABEL,
        ZERO,
        &[&[snapshot], &[snapshot, "expect(label(0)).toBeTruthy()"]],
    )
}

/// #20697: no test passes a version, so no test runs the changed text.
#[test]
fn an_arm_no_test_enters_earns_no_exact_credit() -> Result<(), String> {
    let exact = "expect(banner('app')).toBe('app')";
    assert_exposed(
        false,
        BANNER,
        ARM,
        &[
            &[exact],
            &["expect(banner('app')).toMatchInlineSnapshot(`\"app\"`)"],
            &["expect(banner('app', undefined)).toBe('app')"],
            &[exact, "expect(banner('app', '1')).toBeTruthy()"],
        ],
    )?;
    let finding = class_of(BANNER, ARM.0, ARM.1, &[exact])?;
    assert!(
        finding["missing"].to_string().contains("banner("),
        "the finding names a call that tells the versions apart: {finding}"
    );
    Ok(())
}

#[test]
fn an_assertion_that_tells_the_versions_apart_keeps_its_credit() -> Result<(), String> {
    let exact = "expect(label(5)).toBe('pos:5')";
    assert_exposed(
        true,
        LABEL,
        ZERO,
        &[
            &[exact, "expect(label(0)).toBe('zero')"],
            &["expect(label(0)).toMatchInlineSnapshot(`\"zero\"`)"],
        ],
    )?;
    // An empty text is falsy and has another length.
    assert_exposed(
        true,
        LABEL,
        ("'zero'", "''"),
        &[
            &[exact, "expect(label(0)).toBeTruthy()"],
            &["expect(label(0).length).toMatchInlineSnapshot(`4`)"],
        ],
    )?;
    assert_exposed(
        true,
        BANNER,
        ARM,
        &[&["expect(banner('app', '1')).toBe('app v1')"]],
    )
}
