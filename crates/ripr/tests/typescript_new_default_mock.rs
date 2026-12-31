//! A literal default the change adds to a call, recorded by a mock (#21212).
//!
//! `devtools.setPosition(position || 'bottom')` replaced a call behind an `if`.
//! `expect(setPositionMock).toHaveBeenCalledWith('bottom')` passes only when
//! that line ran without a position, so it catches a mistake there. The mock is
//! not handed to the function: the test file replaces the class, or spies on its
//! prototype. Every case runs `ripr check`, the production path.
//!
//! The rows are in `data/typescript_new_default_mock.json`. A refused row is a
//! test that passes before and after the change in Vitest, or that may.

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

const ROWS: &str = include_str!("data/typescript_new_default_mock.json");
const PACKAGE: &str = "{\"name\": \"app\", \"dependencies\": {\"react\": \"^19\"}, \"devDependencies\": {\"vitest\": \"^3\", \"@testing-library/react\": \"^16\"}}";
const DEVTOOLS: &str = "export const FALLBACK = 'bottom';
export class Devtools {
  setPosition(_at: string) {}
  setSize(_at: string) {}
}
";
const IMPORTS: &str = "import { Devtools, FALLBACK } from './devtools';";
const OPEN: &str = "export function open(position?: string) {";
const GUARDED: &str = "if (position) { devtools.setPosition(position); }";
const DEFAULTED: &str = "devtools.setPosition(position || 'bottom');";
const CHECK: &str = "expect(setPositionMock).toHaveBeenCalledWith('bottom');";
/// The test file replaces the class; its method is the mock.
const REPLACED: &str = "const setPositionMock = vi.fn();\n\
vi.mock('../src/devtools', () => ({ Devtools: vi.fn(function (this: any) { this.setPosition = setPositionMock; }) }));";
/// Same as [`REPLACED`], but the mock is created in `vi.hoisted` (#22225).
const HOISTED_REPLACED: &str = "const { setPositionMock } = vi.hoisted(() => ({ setPositionMock: vi.fn() }));\n\
vi.mock('../src/devtools', () => ({ Devtools: vi.fn(function (this: any) { this.setPosition = setPositionMock; }) }));";
const HOISTED_DIRECT: &str = "const setPositionMock = vi.hoisted(() => vi.fn());\n\
vi.mock('../src/devtools', () => ({ Devtools: vi.fn(function (this: any) { this.setPosition = setPositionMock; }) }));";

/// The diff of `file` from `old` to `new`, as one hunk.
fn diff(file: &str, old: &str, new: &str) -> String {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let same = |pairs: &mut dyn Iterator<Item = (&&str, &&str)>| {
        pairs.take_while(|(old, new)| old == new).count()
    };
    let head = same(&mut old.iter().zip(&new));
    let tail = same(&mut old[head..].iter().rev().zip(new[head..].iter().rev()));
    let (old, new) = (&old[head..old.len() - tail], &new[head..new.len() - tail]);
    let start = |lines: &[&str]| if lines.is_empty() { head } else { head + 1 };
    let marked = |mark: char, lines: &[&str]| -> String {
        lines.iter().map(|line| format!("{mark}{line}\n")).collect()
    };
    format!(
        "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -{},{} +{},{} @@\n{}{}",
        start(old),
        old.len(),
        start(new),
        new.len(),
        marked('-', old),
        marked('+', new),
    )
}

/// Whether the changed call of `row` reads `exposed`.
fn is_credited(row: &Value) -> Result<bool, String> {
    let text = |key: &str, default: &str| {
        row[key]
            .as_str()
            .unwrap_or(default)
            .replace("$HOISTED_DIRECT", HOISTED_DIRECT)
            .replace("$HOISTED_REPLACED", HOISTED_REPLACED)
            .replace("$REPLACED", REPLACED)
            .replace("$CHECK", CHECK)
    };
    let head = text("head", OPEN);
    let name = head
        .rsplit_once("export function ")
        .and_then(|(_, rest)| rest.split_once('('))
        .map(|(name, _)| name)
        .ok_or("the head names no function")?;
    // The instance is made on the line under the head, in front of a callback
    // that the head opens.
    let owner = |imports: &str, head: &str, call: &str| {
        let made = head.split_inclusive('\n').partition::<String, _>(|line| {
            !line.contains("addEventListener")
                && !line.starts_with("  useEffect")
                && !line.starts_with("  useLayoutEffect")
        });
        let (head, callback) = (made.0.trim_end(), made.1);
        format!(
            "{imports}\n\n{head}\n  {}\n{callback}\n  {call}\n  {}\n}}\n",
            text("made", "const devtools = new Devtools();"),
            text("then", "")
        )
    };
    let imports = text("imports", IMPORTS);
    let defaulted = text("new", DEFAULTED);
    let new = owner(&imports, &head, &defaulted);
    let old = owner(
        &text("old_imports", &imports),
        &text("old_head", &head),
        &text("old", GUARDED),
    );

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
    write_file(root, "package.json", PACKAGE)?;
    write_file(root, "src/devtools.ts", DEVTOOLS)?;
    write_file(root, "src/open.tsx", &new)?;
    let (setup, body) = (text("setup", ""), text("body", ""));
    write_file(
        root,
        "test/open.test.tsx",
        &format!(
            "import {{ beforeAll, beforeEach, describe, expect, test, vi }} from 'vitest';\nimport {{ render }} from '@testing-library/react';\nimport {{ Devtools, FALLBACK }} from '../src/devtools';\nimport {{ {name} }} from '../src/open';\n\n{setup}\n\ntest('places it', () => {{\n  {body}\n}});\n"
        ),
    )?;
    for (path, contents) in row["files"].as_object().into_iter().flatten() {
        write_file(root, path, contents.as_str().ok_or("a file is no text")?)?;
    }
    let mut change = diff("src/open.tsx", &old, &new);
    if let Some(old_class) = row["old_class"].as_str() {
        change.push_str(&diff("src/devtools.ts", old_class, DEVTOOLS));
    }
    write_file(root, "change.diff", &change)?;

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
    let line = new
        .lines()
        .position(|line| line.trim() == defaulted)
        .ok_or("no changed line")?
        + 1;
    let findings: Vec<&Value> = report["findings"]
        .as_array()
        .ok_or("no findings")?
        .iter()
        .filter(|finding| finding["probe"]["line"] == line)
        .collect();
    if findings.is_empty() {
        return Err(format!("no finding on line {line}: {report}"));
    }
    Ok(findings
        .iter()
        .any(|finding| finding["classification"] == "exposed"))
}

/// Runs the rows of one group.
fn check(group: &str) -> Result<(), String> {
    let rows: Vec<Value> =
        serde_json::from_str(ROWS).map_err(|error| format!("parse the rows: {error}"))?;
    let rows: Vec<&Value> = rows.iter().filter(|row| row["group"] == group).collect();
    if rows.is_empty() {
        return Err(format!("no row in group `{group}`"));
    }
    let mut wrong = Vec::new();
    for row in rows {
        let credited = is_credited(row).map_err(|error| format!("{}: {error}", row["label"]))?;
        if row["credited"] != credited {
            wrong.push(format!("{}: credited is {credited}", row["label"]));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

#[test]
fn a_recorded_new_default_is_credited_only_when_the_line_is_its_one_source() -> Result<(), String> {
    check("source")
}

#[test]
fn a_new_default_is_credited_only_when_the_old_code_had_none() -> Result<(), String> {
    check("old")
}

#[test]
fn a_new_default_is_credited_only_when_the_test_leaves_the_value_out() -> Result<(), String> {
    check("value")
}

#[test]
fn a_new_default_is_credited_only_when_earlier_tests_left_no_call() -> Result<(), String> {
    check("clear")
}

#[test]
fn a_new_default_is_credited_only_when_no_other_code_can_call_the_mock() -> Result<(), String> {
    check("other code")
}
