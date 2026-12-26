//! A literal default the change adds to a call, recorded by a mock (#21212).
//!
//! `devtools.setPosition(position || 'bottom')` replaced a call behind an `if`.
//! `expect(setPositionMock).toHaveBeenCalledWith('bottom')` passes only when
//! that line ran without a position, so it catches a mistake there. The mock is
//! not handed to the function: the test file replaces the class, or spies on its
//! prototype. Every case runs `ripr check`, the production path.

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

const DEVTOOLS: &str = "export const FALLBACK = 'bottom';
export class Devtools {
  setPosition(_at: string) {}
  setSize(_at: string) {}
}
";
const GUARDED: &str = "if (position) { devtools.setPosition(position); }";
const DEFAULTED: &str = "devtools.setPosition(position || 'bottom');";
/// The test file replaces the class; its method is the mock.
const REPLACED: &str = "const setPositionMock = vi.fn();\n\
vi.mock('../src/devtools', () => ({ Devtools: vi.fn(function (this: any) { this.setPosition = setPositionMock; }) }));";

const OPEN: &str = "export function open(position?: string) {";
const PANEL: &str = "export function Panel(props: { position?: string; client?: string }) {
  const { position } = props;";

/// [`is_credited_in`] for the function `OPEN`.
fn is_credited(old: &str, then: &str, setup: &str, body: &str) -> Result<bool, String> {
    is_credited_in(OPEN, old, then, setup, body)
}

/// Whether some finding on the changed line reads `exposed`, after `old`
/// became `DEFAULTED` in front of `then` in the function that begins with
/// `head`, beside a test file that runs `setup` at its top and `body` in its
/// test.
fn is_credited_in(
    head: &str,
    old: &str,
    then: &str,
    setup: &str,
    body: &str,
) -> Result<bool, String> {
    let name = head
        .split_once("function ")
        .and_then(|(_, rest)| rest.split_once('('))
        .map(|(name, _)| name)
        .ok_or("the head names no function")?;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-new-default-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/devtools.ts", DEVTOOLS)?;
    write_file(
        root,
        "src/open.tsx",
        &format!(
            "import {{ Devtools, FALLBACK }} from './devtools';\n\n{head}\n  const devtools = new Devtools();\n  {DEFAULTED}\n  {then}\n}}\n"
        ),
    )?;
    write_file(
        root,
        "test/open.test.tsx",
        &format!(
            "import {{ beforeEach, expect, test, vi }} from 'vitest';\nimport {{ render }} from '@testing-library/react';\nimport {{ Devtools, FALLBACK }} from '../src/devtools';\nimport {{ {name} }} from '../src/open';\n\n{setup}\n\ntest('places it', () => {{\n  {body}\n}});\n"
        ),
    )?;
    // One import, one empty line, `head`, and the line that makes `devtools`.
    let line = head.lines().count() + 4;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/open.tsx b/src/open.tsx\n--- a/src/open.tsx\n+++ b/src/open.tsx\n@@ -{line},1 +{line},1 @@\n-  {old}\n+  {DEFAULTED}\n"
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
            "ripr check failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("parse ripr check JSON: {error}"))?;
    let findings = report["findings"].as_array().ok_or("no findings")?;
    if findings.is_empty() {
        return Err(format!("no finding for `{body}`"));
    }
    Ok(findings
        .iter()
        .any(|finding| finding["classification"] == "exposed"))
}

#[test]
fn a_recorded_new_default_is_credited_only_when_the_line_is_its_one_source() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (label, credited, old, then, setup, body) in [
        (
            "file mock",
            true,
            GUARDED,
            "",
            REPLACED,
            "open();\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "spy",
            true,
            GUARDED,
            "",
            "",
            "const placed = vi.spyOn(Devtools.prototype, 'setPosition');\n  open();\n  expect(placed).toHaveBeenCalledWith('bottom');",
        ),
        (
            "test names it",
            false,
            GUARDED,
            "",
            REPLACED,
            "open('bottom');\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "other value",
            false,
            GUARDED,
            "",
            REPLACED,
            "open('top');\n  expect(setPositionMock).toHaveBeenCalledWith('top');",
        ),
        (
            "other method",
            false,
            GUARDED,
            "",
            "const setPositionMock = vi.fn();\nvi.mock('../src/devtools', () => ({ Devtools: vi.fn(function (this: any) { this.setSize = setPositionMock; }) }));",
            "open();\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "two methods",
            false,
            GUARDED,
            "",
            "const setPositionMock = vi.fn();\nvi.mock('../src/devtools', () => ({ Devtools: vi.fn(function (this: any) { this.setPosition = setPositionMock; this.setSize = setPositionMock; }) }));",
            "open();\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "second source",
            false,
            GUARDED,
            "devtools.setSize('bottom');",
            REPLACED,
            "open();\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "second call",
            false,
            GUARDED,
            "devtools.setPosition(FALLBACK);",
            REPLACED,
            "open();\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "old default",
            false,
            "devtools.setPosition(position || FALLBACK);",
            "",
            REPLACED,
            "open();\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "old literal",
            false,
            "devtools.setPosition(position ?? 'bottom');",
            "",
            REPLACED,
            "open();\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "negated",
            false,
            GUARDED,
            "",
            REPLACED,
            "open('top');\n  expect(setPositionMock).not.toHaveBeenCalledWith('bottom');",
        ),
        (
            "mock called by test",
            false,
            GUARDED,
            "",
            REPLACED,
            "open('top');\n  setPositionMock(PLACE);\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
    ] {
        if is_credited(old, then, setup, body)? != credited {
            wrong.push(format!("{label}: expected credit {credited}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

/// Each refused test passes before and after the change: the old call already
/// recorded `'bottom'`, which reached it as the argument.
#[test]
fn a_new_default_is_credited_only_when_the_test_leaves_the_value_out() -> Result<(), String> {
    const CHECK: &str = "expect(setPositionMock).toHaveBeenCalledWith('bottom');";
    let clearing = format!("{REPLACED}\nbeforeEach(() => {{ vi.clearAllMocks(); }});");
    let earlier = "test('earlier', () => { open(FALLBACK); });";
    let mut wrong = Vec::new();
    for (label, credited, head, setup, body) in [
        ("undefined", true, OPEN, REPLACED, "open(undefined);"),
        ("empty", true, OPEN, REPLACED, "open('');"),
        (
            "taken away later",
            true,
            OPEN,
            REPLACED,
            "open('top');\n  setPositionMock.mockClear();\n  open();",
        ),
        (
            "no attribute",
            true,
            PANEL,
            REPLACED,
            "render(<Panel client=\"a\" />);",
        ),
        (
            "attribute taken away later",
            true,
            PANEL,
            REPLACED,
            "const { rerender } = render(<Panel position=\"top\" />);\n  rerender(<Panel client={FALLBACK} />);",
        ),
        (
            "object",
            true,
            PANEL,
            REPLACED,
            "Panel({ client: FALLBACK });",
        ),
        ("constant", false, OPEN, REPLACED, "open(FALLBACK);"),
        ("member", false, OPEN, REPLACED, "open(props.position);"),
        ("spread", false, OPEN, REPLACED, "open(...args);"),
        ("template", false, OPEN, REPLACED, "open(`${side}tom`);"),
        (
            "constant beside a call without it",
            false,
            OPEN,
            REPLACED,
            "open();\n  open(FALLBACK);",
        ),
        (
            "handed on",
            false,
            OPEN,
            REPLACED,
            "open();\n  [FALLBACK].forEach(open);",
        ),
        (
            "attribute from a constant",
            false,
            PANEL,
            REPLACED,
            "render(<Panel position={FALLBACK} />);",
        ),
        (
            "attributes from an object",
            false,
            PANEL,
            REPLACED,
            "render(<Panel {...props} />);",
        ),
        (
            "object from a constant",
            false,
            PANEL,
            REPLACED,
            "Panel({ position: FALLBACK });",
        ),
        (
            "object with a spread",
            false,
            PANEL,
            REPLACED,
            "Panel({ ...props });",
        ),
        (
            "written above",
            false,
            "export function open(position?: string) {\n  if (!position) position = FALLBACK;",
            REPLACED,
            "open();",
        ),
        (
            "parameter default",
            false,
            "export function open(position: string = FALLBACK) {",
            REPLACED,
            "open();",
        ),
        (
            "member default",
            false,
            "export function open({ position = FALLBACK }: { position?: string }) {",
            REPLACED,
            "open({});",
        ),
        (
            "member written above",
            false,
            "export function open(props: { position?: string }) {\n  props.position ??= FALLBACK;\n  const { position } = props;",
            REPLACED,
            "open({});",
        ),
        (
            "from elsewhere",
            false,
            "export function open(at?: string) {\n  const position = at ?? FALLBACK;",
            REPLACED,
            "open();",
        ),
        (
            "an earlier test, cleared",
            true,
            OPEN,
            &format!("{clearing}\n{earlier}"),
            "open();",
        ),
        (
            "an earlier test, not cleared",
            false,
            OPEN,
            &format!("{REPLACED}\n{earlier}"),
            "open();",
        ),
        (
            "a hook",
            false,
            OPEN,
            &format!("{REPLACED}\nbeforeEach(() => {{ open(FALLBACK); }});"),
            "open();",
        ),
    ] {
        if is_credited_in(head, GUARDED, "", setup, &format!("{body}\n  {CHECK}"))? != credited {
            wrong.push(format!("{label}: expected credit {credited}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}
