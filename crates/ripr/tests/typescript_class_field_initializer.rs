//! RIPR-SPEC-0243 / #20705: a changed class field value has no owner, so the run
//! is incomplete and names the field instead of reading complete with nothing to
//! check. Every row is driven through the built binary.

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
/// `src/history.ts`, with `files` as the rest of the project.
fn report(files: &[(&str, &str)], source: &str, from: &str, to: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let at = source
        .lines()
        .position(|line| line.contains(from))
        .ok_or_else(|| format!("`{from}` is not in the owner"))?;
    let old_line = source.lines().nth(at).ok_or("missing old line")?;
    let new_line = old_line.replacen(from, to, 1);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-class-field-{}-{}",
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
        "src/history.ts",
        &source.replacen(old_line, &new_line, 1),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/history.ts b/src/history.ts\n--- a/src/history.ts\n+++ b/src/history.ts\n@@ -{line} +{line} @@\n-{old_line}\n+{new_line}\n",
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
    serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
}

const HISTORY: &str = "export class History {
  readonly limit = 1 > 2 ? 10 : 20 // entries
  static readonly step: number = 5
  options = {
    depth: 3,
  }
  label!: string

  size() {
    return 1
  }
}
";

const TEST: &str = "import { expect, test } from 'vitest'
import { History } from '../src/history'

test('defaults', () => {
  const history = new History()
  expect(history.limit).toBe(20)
  expect(history.size()).toBe(1)
})
";

fn edited(from: &str, to: &str) -> Result<Value, String> {
    report(&[("test/history.test.ts", TEST)], HISTORY, from, to)
}

#[test]
fn a_changed_field_value_makes_the_run_incomplete() -> Result<(), String> {
    for (from, to, line) in [
        ("1 > 2", "1 >= 2", 2),
        ("= 5", "= 6", 3),
        ("depth: 3", "depth: 4", 5),
        // The type changes, and so does the value.
        ("step: number = 5", "step: bigint = 5n", 3),
        ("static readonly step", "readonly step", 3),
    ] {
        let report = edited(from, to)?;
        let outcome = &report["analysis_outcome"];
        assert_eq!(outcome["analysis_complete"], false, "{from}: {outcome}");
        let limitations = outcome["outcome"]["limitations"].to_string();
        assert!(
            limitations.contains(&format!("class field initializer at src/history.ts:{line}")),
            "{from}: {outcome}"
        );
        // Running ripr again reads the same field the same way.
        assert_eq!(
            outcome["outcome"]["limitations"][0]["recovery"]["kind"], "verify_separately",
            "{from}: {outcome}"
        );
        assert_eq!(report["findings"], serde_json::json!([]), "{report}");
    }
    Ok(())
}

#[test]
fn an_edit_that_changes_no_field_value_keeps_the_run_complete() -> Result<(), String> {
    for (from, to) in [
        ("// entries", "// items"),
        ("label!: string", "label!: number"),
        ("step: number = 5", "step: number | string = 5"),
        ("static readonly step", "static step"),
        ("options = {", "options: { depth: number } = {"),
        (
            "readonly limit = 1 > 2 ? 10 : 20",
            "limit = (1 > 2 ? 10 : 20) as number",
        ),
    ] {
        let report = edited(from, to)?;
        assert_eq!(
            report["analysis_outcome"]["analysis_complete"], true,
            "{from}: {report}"
        );
    }
    Ok(())
}

#[test]
fn a_method_beside_a_field_keeps_its_finding_on_a_complete_run() -> Result<(), String> {
    let report = edited("return 1", "return 2")?;
    assert_eq!(
        report["findings"][0]["classification"], "exposed",
        "{report}"
    );
    assert_eq!(
        report["analysis_outcome"]["analysis_complete"], true,
        "{report}"
    );
    Ok(())
}
