//! RIPR-SPEC-0243 / #20706: advice for hooks and composables is true and can be
//! followed. Every row is driven through the built binary.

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
/// `src/hook.ts`, with `files` as the rest of the project.
fn report(files: &[(&str, &str)], source: &str, from: &str, to: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let at = source
        .lines()
        .position(|line| line.contains(from))
        .ok_or_else(|| format!("`{from}` is not in the owner"))?;
    let old_line = source.lines().nth(at).ok_or("missing old line")?;
    let new_line = old_line.replacen(from, to, 1);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-followable-advice-{}-{}",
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
    write_file(
        root,
        "src/hook.ts",
        &source.replacen(old_line, &new_line, 1),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/hook.ts b/src/hook.ts\n--- a/src/hook.ts\n+++ b/src/hook.ts\n@@ -{line} +{line} @@\n-{old_line}\n+{new_line}\n",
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

/// The finding's missing evidence and next step for one edited hook file.
fn advice(source: &str, test: &str, from: &str, to: &str) -> Result<String, String> {
    let report = report(&[("test/hook.test.ts", test)], source, from, to)?;
    let finding = &report["findings"][0];
    assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
    Ok(format!(
        "{} {}",
        finding["missing"], finding["recommended_next_step"]
    ))
}

const LABEL: &str = "import { useState } from 'react'

export function useLabel(name: string, options: { upper?: boolean } = {}): string {
  const { upper = true } = options
  const [value] = useState(name)
  return upper ? value.toUpperCase() : value
}
";

const HEAD: &str = "import { act, renderHook } from '@testing-library/react'
import { expect, it } from 'vitest'
";

#[test]
fn a_hook_call_that_omits_the_field_is_not_reported_as_absent() -> Result<(), String> {
    // ripr may match the assertion to the first call. It does not match it to
    // the second, so the advice names the call.
    for (callback, named) in [("useLabel('a')", false), ("{ return useLabel('a') }", true)] {
        let test = format!(
            "{HEAD}import {{ useLabel }} from '../src/hook'

it('uppercases by default', () => {{
  const {{ result }} = renderHook(() => {callback})
  expect(result.current).toBe('A')
}})
"
        );
        let text = advice(LABEL, &test, "upper = true", "upper = false")?;
        assert!(
            !text.contains("no related test calls") && !text.contains("Add a call that omits"),
            "{callback}: {text}"
        );
        assert!(
            !named || text.contains("A related test calls `useLabel` without `upper`"),
            "{callback}: {text}"
        );
    }
    Ok(())
}

/// The advice for the changed `upper` default when the test calls the hook as
/// `call`, with `before` as the line above.
fn label_advice(source: &str, before: &str, call: &str) -> Result<String, String> {
    let test = format!(
        "{HEAD}import {{ useLabel }} from '../src/hook'

it('uppercases', () => {{
  {before}
  const {{ result }} = renderHook(() => {{ return {call} }})
  expect(result.current).toBe('A')
}})
"
    );
    advice(source, &test, "upper = true", "upper = false")
}

#[test]
fn an_options_object_without_the_field_omits_it() -> Result<(), String> {
    let source = LABEL.replace("{ upper?: boolean }", "{ upper?: boolean; trim?: boolean }");
    for call in [
        "useLabel('a', { trim: true })",
        "useLabel('a', { upper: undefined })",
        "useLabel('a', undefined)",
    ] {
        let text = label_advice(&source, "", call)?;
        assert!(
            text.contains("A related test calls `useLabel` without `upper`"),
            "{call}: {text}"
        );
    }
    Ok(())
}

/// Nothing here shows a call that lets the changed default apply.
#[test]
fn a_call_that_may_supply_the_field_does_not_omit_it() -> Result<(), String> {
    let supplied = LABEL.replace("= {}): string", "= { upper: true }): string");
    let all = "useLabel('a', { upper: true })";
    for (case, source, before, call) in [
        (
            "the parameter default",
            supplied.as_str(),
            "",
            "useLabel('a')",
        ),
        ("a spread", LABEL, "", "useLabel('a', { ...options })"),
        ("a variable", LABEL, "", "useLabel('a', options)"),
        ("a comment", LABEL, "// useLabel('a') uses the default", all),
        ("a string", LABEL, "const text = \"useLabel('a')\"", all),
    ] {
        let text = label_advice(source, before, call)?;
        assert!(!text.contains("without `upper`"), "{case}: {text}");
    }
    Ok(())
}

#[test]
fn a_field_every_call_supplies_is_still_asked_for() -> Result<(), String> {
    let test = format!(
        "{HEAD}import {{ useLabel }} from '../src/hook'

it('uppercases', () => {{
  const {{ result }} = renderHook(() => useLabel('a', {{ upper: true }}))
  expect(result.current).toBe('A')
}})
"
    );
    let text = advice(LABEL, &test, "upper = true", "upper = false")?;
    assert!(text.contains("Add a call that omits `upper`"), "{text}");
    Ok(())
}

#[test]
fn a_use_callback_body_is_not_said_to_be_run_by_use_callback() -> Result<(), String> {
    let source = "import { useCallback, useState } from 'react'

export function useCounter(start: number) {
  const [count, setCount] = useState(start)
  const increment = useCallback(() => {
    setCount(value => value + 1)
  }, [])
  return { count, increment }
}
";
    let test = format!(
        "{HEAD}import {{ useCounter }} from '../src/hook'

it('increments', () => {{
  const {{ result }} = renderHook(() => useCounter(1))
  act(() => result.current.increment())
  expect(result.current.count).toBe(2)
}})
"
    );
    let text = advice(source, &test, "value + 1", "value + 2")?;
    assert!(!text.contains("in which `useCallback` runs it"), "{text}");
    Ok(())
}

#[test]
fn a_function_value_is_never_quoted_as_an_expected_value() -> Result<(), String> {
    let source = "import { ref } from './ref'

export function useHoverable() {
  const hovering = ref(false)
  const onEnter = () => (hovering.value = true)
  return { hovering, onEnter }
}
";
    let test = "import { expect, it } from 'vitest'
import { useHoverable } from '../src/hook'

it('returns a handler', () => {
  const { hovering, onEnter } = useHoverable()
  onEnter()
  expect(hovering.value).toBe(true)
})
";
    let report = report(
        &[
            ("test/hook.test.ts", test),
            (
                "src/ref.ts",
                "export const ref = <T>(value: T) => ({ value })\n",
            ),
        ],
        source,
        "hovering.value = true",
        "hovering.value = false",
    )?;
    assert!(
        !report["findings"][0].to_string().contains("onEnter == "),
        "{report}"
    );
    Ok(())
}
