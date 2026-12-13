//! An added input-conditional alternative (#17417).
//!
//! `["./", "../"].some((p) => s.startsWith(p))` gaining a `".../"` element,
//! or `s.replace(/&/g, "&amp;")` gaining `.replace(/~/g, "&#126;")`, changes
//! the result only for an input the added alternative matches. An exact
//! assertion on any other input passes on both versions, so the finding reads
//! `exposed` only when a related call shows an activating input. Every case
//! runs `ripr check`, the production path, and every credited case has a
//! withheld twin that differs only in the tested inputs.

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

/// The classification of the owner's finding and its whole JSON text.
struct OwnerFinding {
    class: String,
    text: String,
}

/// Writes `owner` (the new side) as `src/lib.ts` and `test` as
/// `tests/lib.test.ts`, plus a diff that changes line `line` from `old` to
/// its current text, runs the check, and returns the finding for `name`.
fn owner_finding(
    label: &str,
    owner: &str,
    (line, old): (usize, &str),
    name: &str,
    test: &str,
) -> Result<OwnerFinding, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-added-alternative-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/lib.ts", owner)?;
    write_file(root, "tests/lib.test.ts", test)?;
    let lines: Vec<&str> = owner.lines().collect();
    let new = lines
        .get(line - 1)
        .ok_or_else(|| format!("{label}: owner file has no line {line}"))?;
    if *new == old {
        return Err(format!("{label}: line {line} is unchanged"));
    }
    let mut body = String::new();
    for (index, text) in lines.iter().enumerate() {
        if index + 1 == line {
            body.push_str(&format!("-{old}\n+{new}\n"));
        } else {
            body.push_str(&format!(" {text}\n"));
        }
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
    if !output.status.success() {
        return Err(format!(
            "{label}: ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "{label}: check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{label}: no findings array"))?;
    let finding = findings
        .iter()
        .find(|finding| {
            finding["probe"]["owner"]
                .as_str()
                .is_some_and(|owner| owner.ends_with(&format!("::{name}")))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `{name}` in {findings:?}"))?;
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("{label}: finding has no classification"))?
        .to_string();
    Ok(OwnerFinding {
        class,
        text: finding.to_string(),
    })
}

/// A Vitest file importing `name` with one test whose body is `body`, plus
/// `before` at the top level.
fn test_file(name: &str, before: &str, body: &str) -> String {
    format!(
        "import {{ expect, test }} from 'vitest';\nimport {{ {name} }} from '../src/lib';\n{before}test('case', () => {{\n{body}}});\n"
    )
}

/// Checks `(label, top-level text, test body, expected class)` rows and
/// reports each miss. A withheld row names the added alternative and is not
/// repair-packet ready; a credited row does not name it.
fn assert_rows(
    name: &str,
    owner: &str,
    old: (usize, &str),
    limitation: &str,
    rows: &[(&str, &str, &str, &str)],
) -> Result<(), String> {
    let mut misses = Vec::new();
    for (label, before, body, expected) in rows {
        let found = owner_finding(label, owner, old, name, &test_file(name, before, body))?;
        if found.class != *expected {
            misses.push(format!("{label}: expected {expected}, got {}", found.class));
        }
        let withheld = *expected == "weakly_exposed";
        if found.text.contains(limitation) != withheld {
            misses.push(format!(
                "{label}: the added-alternative limitation is on the wrong side"
            ));
        }
        if withheld && found.text.contains("\"repair_packet_ready\":true") {
            misses.push(format!(
                "{label}: a withheld finding is repair-packet ready"
            ));
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}

const IS_RELATIVE: &str = "export function isRelative(input: string) {\n  return [\"./\", \"../\", \".../\"].some((p) => input.startsWith(p));\n}\n";
const IS_RELATIVE_OLD: (usize, &str) = (
    2,
    "  return [\"./\", \"../\"].some((p) => input.startsWith(p));",
);

#[test]
fn an_added_search_element_keeps_credit_only_with_an_activating_input() -> Result<(), String> {
    assert_rows(
        "isRelative",
        IS_RELATIVE,
        IS_RELATIVE_OLD,
        "to the array that `.some(...)` searches, which changes the result only for an input holding `.../`",
        &[
            (
                "issue",
                "",
                "  expect(isRelative('./a')).toBe(true);\n  expect(isRelative('a')).toBe(false);\n",
                "weakly_exposed",
            ),
            (
                "activating-literal",
                "",
                "  expect(isRelative('./a')).toBe(true);\n  expect(isRelative('.../x')).toBe(true);\n",
                "exposed",
            ),
        ],
    )
}

#[test]
fn a_table_row_holding_the_added_text_keeps_credit() -> Result<(), String> {
    let table = |rows: &str| format!("const rows = [\n{rows}];\n");
    assert_rows(
        "isRelative",
        IS_RELATIVE,
        IS_RELATIVE_OLD,
        "to the array that `.some(...)` searches, which changes the result only for an input holding `.../`",
        &[
            (
                "table-without",
                &table("  { input: '/', out: false },\n  { input: '../t', out: true },\n"),
                "  for (const t of rows) {\n    expect(isRelative(t.input)).toBe(t.out);\n  }\n",
                "weakly_exposed",
            ),
            (
                "table-with",
                &table("  { input: '/', out: false },\n  { input: '.../t', out: true },\n"),
                "  for (const t of rows) {\n    expect(isRelative(t.input)).toBe(t.out);\n  }\n",
                "exposed",
            ),
        ],
    )
}

#[test]
fn an_appended_replace_keeps_credit_only_with_an_activating_input() -> Result<(), String> {
    assert_rows(
        "escapeText",
        "export function escapeText(s: string): string {\n  return s.replace(/&/g, \"&amp;\").replace(/~/g, \"&#126;\");\n}\n",
        (2, "  return s.replace(/&/g, \"&amp;\");"),
        "changes the result only for an input holding `~`",
        &[
            (
                "issue",
                "",
                "  expect(escapeText('a&b')).toBe('a&amp;b');\n",
                "weakly_exposed",
            ),
            (
                "activating-literal",
                "",
                "  expect(escapeText('a~b')).toBe('a&#126;b');\n",
                "exposed",
            ),
        ],
    )
}
