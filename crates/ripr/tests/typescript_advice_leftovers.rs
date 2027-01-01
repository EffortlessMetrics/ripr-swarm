//! #20706: advice about a test that is skipped, and about a cleanup call that
//! the only assertion does not observe. #21212: added lines that do nothing by
//! themselves. Every row is driven through the built binary.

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
/// `src/owner.ts`, with `files` as the rest of the project.
fn report(files: &[(&str, &str)], source: &str, from: &str, to: &str) -> Result<Value, String> {
    let at = source
        .lines()
        .position(|line| line.contains(from))
        .ok_or_else(|| format!("`{from}` is not in the owner"))?;
    let old_line = source.lines().nth(at).ok_or("missing old line")?;
    let new_line = old_line.replacen(from, to, 1);
    let line = at + 1;
    let report = check(
        files,
        "src/owner.ts",
        &source.replacen(old_line, &new_line, 1),
        &format!("@@ -{line} +{line} @@\n-{old_line}\n+{new_line}\n"),
    )?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([_]) => Ok(report),
        _ => Err(format!("expected one finding: {report}")),
    }
}

/// The JSON report for `owner`, which reads `source` after `hunk`.
fn check(files: &[(&str, &str)], owner: &str, source: &str, hunk: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-advice-leftovers-{}-{}",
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
        r#"{"type":"module","devDependencies":{"vitest":"*","react":"*"}}"#,
    )?;
    for (path, contents) in files {
        write_file(root, path, contents)?;
    }
    write_file(root, owner, source)?;
    write_file(
        root,
        "change.diff",
        &format!("diff --git a/{owner} b/{owner}\n--- a/{owner}\n+++ b/{owner}\n{hunk}"),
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

const ADD: &str = "export function add(n: number) {
  return n + 1
}
";

const HEAD: &str = "import { describe, expect, it, xit } from 'vitest'
import { add } from '../src/owner'

";

/// The missing evidence and the next step of the finding.
fn advice(report: &Value) -> String {
    let finding = &report["findings"][0];
    format!(
        "{} {}",
        finding["missing"], finding["recommended_next_step"]
    )
}

fn added(test: &str) -> Result<Value, String> {
    let test = format!("{HEAD}{test}");
    report(&[("test/owner.test.ts", &test)], ADD, "n + 1", "n + 2")
}

#[test]
fn a_call_in_a_skipped_test_is_named() -> Result<(), String> {
    for (case, test, line) in [
        (
            "it.skip",
            "it.skip('adds', () => {\n  expect(add(1)).toBe(2)\n})\n",
            5,
        ),
        (
            "xit",
            "xit('adds', () => {\n  expect(add(1)).toBe(2)\n})\n",
            5,
        ),
        (
            "describe.skip",
            "describe.skip('add', () => {\n  it('adds', () => {\n    expect(add(1)).toBe(2)\n  })\n})\n",
            6,
        ),
        (
            "it.skip.each",
            "it.skip.each([1])('adds', (n) => {\n  expect(add(n)).toBe(2)\n})\n",
            5,
        ),
    ] {
        let report = added(test)?;
        assert_eq!(
            report["findings"][0]["classification"], "no_static_path",
            "{case}: {report}"
        );
        let advice = advice(&report);
        assert!(
            advice.contains(&format!(
                "`test/owner.test.ts:{line}` calls `add`, but in a skipped test"
            )),
            "{case}: {advice}"
        );
        assert!(advice.contains("Enable that test"), "{case}: {advice}");
        assert!(
            !advice.contains("no statically linked test calls"),
            "{case}: {advice}"
        );
    }
    Ok(())
}

#[test]
fn a_file_without_a_skipped_call_keeps_the_usual_advice() -> Result<(), String> {
    for (case, test) in [
        (
            "the skipped test calls something else",
            "it.skip('adds', () => {\n  expect(1).toBe(1)\n})\n",
        ),
        (
            "another function of the same name",
            "it.skip('adds', () => {\n  const other = { add: (n: number) => n }\n  expect(other.add(1)).toBe(1)\n})\n",
        ),
        (
            "a string",
            "it.skip('adds', () => {\n  expect('add(1)').toBe('add(1)')\n})\n",
        ),
    ] {
        let report = added(test)?;
        let advice = advice(&report);
        assert!(!advice.contains("skipped test"), "{case}: {advice}");
        assert!(
            advice.contains("no statically linked test calls"),
            "{case}: {advice}"
        );
    }
    Ok(())
}

#[test]
fn a_test_that_runs_is_judged_as_before() -> Result<(), String> {
    let report = added(
        "it('adds', () => {\n  expect(add(1)).toBe(2)\n})\nit.skip('adds more', () => {\n  expect(add(2)).toBe(3)\n})\n",
    )?;
    assert_eq!(
        report["findings"][0]["classification"], "exposed",
        "{report}"
    );
    assert!(!advice(&report).contains("skipped"), "{report}");
    Ok(())
}

const INTERVAL: &str = "import { useEffect } from 'react'

export function useInterval(callback: () => void, delay: number) {
  useEffect(() => {
    const id = setInterval(() => callback(), delay)
    return () => {
      clearInterval(id)
    }
  }, [delay])
}
";

const INTERVAL_TEST: &str = "import { renderHook } from '@testing-library/react'
import { expect, it, vi } from 'vitest'
import { useInterval } from '../src/owner'

it('fires', () => {
  vi.useFakeTimers()
  const callback = vi.fn()
  renderHook(() => useInterval(callback, 100))
  vi.advanceTimersByTime(100)
  expect(callback).toHaveBeenCalledTimes(1)
})
";

/// The spy counts the callback, not the cleanup.
#[test]
fn a_cleanup_call_that_no_assertion_names_is_reported_as_such() -> Result<(), String> {
    let report = report(
        &[("test/owner.test.ts", INTERVAL_TEST)],
        INTERVAL,
        "clearInterval(id)",
        "clearInterval(undefined)",
    )?;
    let finding = &report["findings"][0];
    assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
    let advice = advice(&report);
    assert!(
        advice.contains("does not name the changed `clearInterval(...)` call"),
        "{advice}"
    );
    assert!(!advice.contains("bounded mock payload"), "{advice}");
    Ok(())
}

/// A spy on the cleanup function keeps the usual text.
#[test]
fn a_test_that_names_the_cleanup_call_keeps_the_usual_text() -> Result<(), String> {
    let test = INTERVAL_TEST
        .replace(
            "  const callback = vi.fn()\n",
            "  const callback = vi.fn()\n  const stop = vi.spyOn(globalThis, 'clearInterval')\n",
        )
        .replace(
            "  expect(callback).toHaveBeenCalledTimes(1)\n",
            "  expect(stop).toHaveBeenCalledTimes(0)\n",
        );
    let report = report(
        &[("test/owner.test.ts", &test)],
        INTERVAL,
        "clearInterval(id)",
        "clearInterval(undefined)",
    )?;
    let advice = advice(&report);
    assert!(!advice.contains("does not name the changed"), "{advice}");
    Ok(())
}

/// The lines of `src/owner.tsx` that have a finding after `added` goes in at
/// the start of a component's body, on line 4.
fn lines(added: &str) -> Result<Vec<u64>, String> {
    let source = format!(
        "import {{ View, Text, Button }} from './ui'\n\nexport function Panel({{ host, retry }}: Props) {{\n{added}  return null\n}}\n"
    );
    let hunk = format!(
        "@@ -3,0 +4,{} @@\n{}",
        added.lines().count(),
        added
            .lines()
            .map(|line| format!("+{line}\n"))
            .collect::<String>()
    );
    let report = check(&[], "src/owner.tsx", &source, &hunk)?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("no findings: {report}"))?;
    let mut lines: Vec<u64> = findings
        .iter()
        .filter_map(|finding| finding["probe"]["line"].as_u64())
        .collect();
    lines.sort_unstable();
    Ok(lines)
}

/// Only the element's first line and the lines with a value or a handler.
#[test]
fn a_new_element_is_reported_once_with_its_dynamic_lines() -> Result<(), String> {
    let new = r#"  if (host) {
    return (
      <View className="wide">
        <Text className="title">
          Can't reach
          {host}
        </Text>
        <Button
          variant="accent"
          onPress={retry}
        >
          Try again
        </Button>
      </View>
    )
  }
"#;
    // `if (host) {`, `<View`, `{host}` and `onPress`.
    assert_eq!(lines(new)?, [4, 6, 9, 13]);
    Ok(())
}

#[test]
fn a_type_on_its_own_line_is_not_reported() -> Result<(), String> {
    let new = r#"  const seen = new Map<
    string,
    { name: string }
  >()
  const kind =
    host.kind
  use(seen, kind)
"#;
    // The declaration, `host.kind` and the call.
    assert_eq!(lines(new)?, [4, 9, 10]);
    Ok(())
}

/// Every line of the signature keeps its finding, the closing `): number {`
/// too. Only the brackets on lines 5 and 8 have none. The rule for wrapped
/// signatures (#21315) reads the same lines, so this holds with or without it.
#[test]
fn a_new_signature_with_a_wrapped_default_value_keeps_its_lines() -> Result<(), String> {
    let source = "export function f(\n  a: number,\n  b = [\n    1,\n  ],\n): number {\n  return a + b[0];\n}\n";
    let hunk = format!(
        "@@ -0,0 +1,{} @@\n{}",
        source.lines().count(),
        source
            .lines()
            .map(|line| format!("+{line}\n"))
            .collect::<String>()
    );
    let report = check(&[], "src/owner.ts", source, &hunk)?;
    let lines: std::collections::BTreeSet<u64> = report["findings"]
        .as_array()
        .ok_or_else(|| format!("no findings: {report}"))?
        .iter()
        .filter_map(|finding| finding["probe"]["line"].as_u64())
        .collect();
    assert_eq!(lines.into_iter().collect::<Vec<_>>(), [1, 2, 3, 4, 6, 7]);
    Ok(())
}

/// `sent.push(items[0]);` only moved into the new `} else {`, so the line that
/// opens the block is the change and keeps its finding.
#[test]
fn a_new_else_around_old_code_keeps_its_finding() -> Result<(), String> {
    let source = "export function send(items: string[], ready: boolean): string[] {
  const sent: string[] = [];
  if (ready) {
    sent.push('ready');
  } else {
    sent.push(items[0]);
  }
  return sent;
}
";
    let hunk = "@@ -5,2 +5,3 @@
+  } else {
+    sent.push(items[0]);
   }
-  sent.push(items[0]);
";
    let report = check(&[], "src/owner.ts", source, hunk)?;
    let lines: Vec<u64> = report["findings"]
        .as_array()
        .ok_or_else(|| format!("no findings: {report}"))?
        .iter()
        .filter_map(|finding| finding["probe"]["line"].as_u64())
        .collect();
    assert!(lines.contains(&5), "{lines:?}");
    Ok(())
}
