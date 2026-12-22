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
    // Row labels may hold characters Windows refuses in a file name (`<` in
    // `class-a<b`, os error 123), so the directory uses a portable spelling.
    let portable: String = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-added-alternative-{portable}-{}-{}",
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

/// #17589 review matrix: each row changes line 2 of `f` from `old` to `new`
/// and asserts `f(input)` exactly. `exposed` rows are inputs that reach the
/// added alternative (node: the old and new results differ); `weakly_exposed`
/// rows are inputs that do not (the results are equal), so the assertion
/// passes on both versions and must not read as noticed.
#[test]
fn widened_activating_inputs_match_the_review_matrix() -> Result<(), String> {
    let rows: &[(&str, &str, &str, &str, &str)] = &[
        // Value search through a case change: `B` activates `"b"`.
        (
            "lower-B",
            r#"["a"].includes(s.toLowerCase())"#,
            r#"["a", "b"].includes(s.toLowerCase())"#,
            "'B'",
            "exposed",
        ),
        (
            "lower-a",
            r#"["a"].includes(s.toLowerCase())"#,
            r#"["a", "b"].includes(s.toLowerCase())"#,
            "'a'",
            "weakly_exposed",
        ),
        (
            "lower-zzz",
            r#"["a"].includes(s.toLowerCase())"#,
            r#"["a", "b"].includes(s.toLowerCase())"#,
            "'zzz'",
            "weakly_exposed",
        ),
        (
            "index-lower-a",
            r#"["a"].indexOf(s.toLowerCase())"#,
            r#"["a", "b"].indexOf(s.toLowerCase())"#,
            "'a'",
            "weakly_exposed",
        ),
        (
            "trim-a",
            r#"["a"].includes(s.trim())"#,
            r#"["a", "b"].includes(s.trim())"#,
            "'a'",
            "weakly_exposed",
        ),
        (
            "string-a",
            r#"["a"].includes(String(s))"#,
            r#"["a", "b"].includes(String(s))"#,
            "'a'",
            "weakly_exposed",
        ),
        (
            "from-index-a",
            r#"["a"].includes(s, 0)"#,
            r#"["a", "b"].includes(s, 0)"#,
            "'a'",
            "weakly_exposed",
        ),
        (
            "ternary-a",
            r#"["a"].includes(s.length > 0 ? s : s)"#,
            r#"["a", "b"].includes(s.length > 0 ? s : s)"#,
            "'a'",
            "weakly_exposed",
        ),
        // Replace chains whose earlier step can write the needle.
        (
            "amp-a&b",
            r#"s.replace(/&/g, "&amp;")"#,
            r#"s.replace(/&/g, "&amp;").replace(/;/g, "")"#,
            "'a&b'",
            "exposed",
        ),
        (
            "amp-plain",
            r#"s.replace(/&/g, "&amp;")"#,
            r#"s.replace(/&/g, "&amp;").replace(/;/g, "")"#,
            "'plain'",
            "weakly_exposed",
        ),
        (
            "join-a-b",
            r#"s.replace(/-/g, "")"#,
            r#"s.replace(/-/g, "").replace(/ab/g, "X")"#,
            "'a-b'",
            // #19614: the empty replacement deletes `-`, so an input carrying
            // `a-b` contains the appended needle `ab` after that step and the
            // widened set credits it.
            "exposed",
        ),
        (
            "join-a-xb",
            r#"s.replace(/-/g, "")"#,
            r#"s.replace(/-/g, "").replace(/ab/g, "X")"#,
            "'a-xb'",
            // The deletion joins `a` to `xb`, never to `b`, so no credit.
            "weakly_exposed",
        ),
        (
            "join-nonempty-replacement",
            r#"s.replace(/-/g, "_")"#,
            r#"s.replace(/-/g, "_").replace(/ab/g, "X")"#,
            "'a-b'",
            // A non-empty replacement keeps a character between `a` and `b`.
            "weakly_exposed",
        ),
        (
            "join-zzz",
            r#"s.replace(/-/g, "")"#,
            r#"s.replace(/-/g, "").replace(/ab/g, "X")"#,
            "'zzz'",
            "weakly_exposed",
        ),
        (
            "upper-a",
            r#"s.toUpperCase()"#,
            r#"s.toUpperCase().replace(/A/g, "x")"#,
            "'a'",
            "exposed",
        ),
        (
            "upper-zzz",
            r#"s.toUpperCase()"#,
            r#"s.toUpperCase().replace(/A/g, "x")"#,
            "'zzz'",
            "weakly_exposed",
        ),
        (
            "all-a",
            r#"s.replaceAll("a", "~")"#,
            r#"s.replaceAll("a", "~").replace(/~/g, "-")"#,
            "'a'",
            "exposed",
        ), // Gains the second review kept (the test notices the mutant).
        (
            "class-a<b",
            r#"s.replace(/[&<]/g, "&amp;")"#,
            r#"s.replace(/[&<]/g, "&amp;").replace(/;/g, "")"#,
            "'a<b'",
            "exposed",
        ),
        (
            "i-flag-x&y",
            r#"s.replace(/&/g, "A")"#,
            r#"s.replace(/&/g, "A").replace(/a/gi, "")"#,
            "'x&y'",
            "exposed",
        ),
        // Second-review survivors: the widening must not credit these.
        (
            "fn-a",
            r#"s.replace(/a/g, (m) => m.toUpperCase())"#,
            r#"s.replace(/a/g, (m) => m.toUpperCase()).replace(/;/g, "")"#,
            "'a'",
            "weakly_exposed",
        ),
        (
            "dollar-a",
            r#"s.replace(/(a)/g, "$1")"#,
            r#"s.replace(/(a)/g, "$1").replace(/;/g, "")"#,
            "'a'",
            "weakly_exposed",
        ),
        (
            "join-x-y",
            r#"s.replace(/-/g, "")"#,
            r#"s.replace(/-/g, "").replace(/ab/g, "X")"#,
            "'x-y'",
            "weakly_exposed",
        ),
        (
            "case-x",
            r#"s.replace(/x/g, "A")"#,
            r#"s.replace(/x/g, "A").replace(/a/g, "")"#,
            "'x'",
            "weakly_exposed",
        ),
        (
            "lower-A-a",
            r#"s.toLowerCase()"#,
            r#"s.toLowerCase().replace(/A/g, "x")"#,
            "'a'",
            "weakly_exposed",
        ),
        (
            "lowered-B-b",
            r#"["A"].includes(s.toLowerCase())"#,
            r#"["A", "B"].includes(s.toLowerCase())"#,
            "'b'",
            "weakly_exposed",
        ),
        (
            "digits-ab",
            r#"s.replace(/\d+/g, ";")"#,
            r#"s.replace(/\d+/g, ";").replace(/;/g, "")"#,
            "'ab'",
            "weakly_exposed",
        ),
        (
            "concat-a",
            r#"(s + "x")"#,
            r#"(s + "x").replace(/;/g, "")"#,
            "'a'",
            "weakly_exposed",
        ),
        // Repaired under-credit (#19614): a constant arrow replacement, a
        // `name + "text"` base and a `\d+` pattern are read exactly.
        (
            "under-fn-a",
            r#"s.replace(/a/g, () => ";")"#,
            r#"s.replace(/a/g, () => ";").replace(/;/g, "")"#,
            "'a'",
            "exposed",
        ),
        (
            "under-concat-a",
            r#"(s + ";")"#,
            r#"(s + ";").replace(/;/g, "")"#,
            "'a'",
            "exposed",
        ),
        (
            "under-digits-a1",
            r#"s.replace(/\d+/g, ";")"#,
            r#"s.replace(/\d+/g, ";").replace(/;/g, "")"#,
            "'a1'",
            "exposed",
        ),
        (
            "fn-dollar-a",
            r#"s.replace(/a/g, () => "$&")"#,
            r#"s.replace(/a/g, () => "$&").replace(/\$/g, "")"#,
            "'a'",
            "exposed",
        ),
        (
            "concat-prefix-a",
            r#"(";" + s)"#,
            r#"(";" + s).replace(/;/g, "")"#,
            "'a'",
            "exposed",
        ),
        (
            "digits-appended-a1",
            r#"s.trim()"#,
            r#"s.trim().replace(/\d+/g, "")"#,
            "'a1'",
            "exposed",
        ),
        (
            "plus-class-ax",
            r#"s.replace(/[xy]+/g, ";")"#,
            r#"s.replace(/[xy]+/g, ";").replace(/;/g, "")"#,
            "'ax'",
            "exposed",
        ),
        // Their survivors: an input the earlier step does not write the
        // needle for, and a pattern the input does not hold.
        (
            "fn-const-b",
            r#"s.replace(/a/g, () => ";")"#,
            r#"s.replace(/a/g, () => ";").replace(/;/g, "")"#,
            "'b'",
            "weakly_exposed",
        ),
        (
            "concat-join-zzz",
            r#"(s + "b")"#,
            r#"(s + "b").replace(/ab/g, "X")"#,
            "'zzz'",
            "weakly_exposed",
        ),
        (
            "digits-appended-abc",
            r#"s.trim()"#,
            r#"s.trim().replace(/\d+/g, "")"#,
            "'abc'",
            "weakly_exposed",
        ),
        (
            "plus-class-ab",
            r#"s.replace(/[xy]+/g, ";")"#,
            r#"s.replace(/[xy]+/g, ";").replace(/;/g, "")"#,
            "'ab'",
            "weakly_exposed",
        ),
        // #20047: `s + "b"` completes `ab` for an input ending in `a`.
        (
            "concat-join-a",
            r#"(s + "b")"#,
            r#"(s + "b").replace(/ab/g, "X")"#,
            "'a'",
            "exposed",
        ),
        // The join completes `ab` only after a lowercase `a` at the very end.
        (
            "concat-join-A",
            r#"(s + "b")"#,
            r#"(s + "b").replace(/ab/g, "X")"#,
            "'A'",
            "weakly_exposed",
        ),
        // A case change sees the whole join: `ΑΣ` lowercases to `ας` alone
        // but to `ασb` before the `b`, so `ςb` never forms (#20047 review).
        (
            "concat-join-final-sigma",
            r#"(s + "b").toLowerCase()"#,
            r#"(s + "b").toLowerCase().replace(/ςb/g, "X")"#,
            "'ΑΣ'",
            "weakly_exposed",
        ),
        // Through a lowercase step an uppercase head still completes `ab`.
        (
            "concat-join-lower-A",
            r#"(s + "B").toLowerCase()"#,
            r#"(s + "B").toLowerCase().replace(/ab/g, "X")"#,
            "'A'",
            "exposed",
        ),
        (
            "concat-join-a-dash",
            r#"(s + "b")"#,
            r#"(s + "b").replace(/ab/g, "X")"#,
            "'a-'",
            "weakly_exposed",
        ),
        (
            "under-dollar-a",
            r#"s.replace(/(a)/g, "$1;")"#,
            r#"s.replace(/(a)/g, "$1;").replace(/;/g, "")"#,
            "'a'",
            "exposed",
        ),
        // Devin review survivors: a later step removes the written needle, a sticky
        // pattern, and a folded value search matched by substring.
        (
            "removed-mid-x",
            r#"s.replace(/x/g, ";").replaceAll(";", "")"#,
            r#"s.replace(/x/g, ";").replaceAll(";", "").replace(/;/g, "-")"#,
            "'x'",
            "weakly_exposed",
        ),
        (
            "trim-space-x",
            r#"s.replace(/x/g, " ").trim()"#,
            r#"s.replace(/x/g, " ").trim().replace(/ /g, "")"#,
            "'x'",
            "weakly_exposed",
        ),
        (
            "sticky-ax",
            r#"s.replace(/x/y, ";")"#,
            r#"s.replace(/x/y, ";").replace(/;/g, "")"#,
            "'ax'",
            "weakly_exposed",
        ),
        (
            "sticky-appended-ax",
            r#"s.replace(/x/g, ";")"#,
            r#"s.replace(/x/g, ";").replace(/;/y, "")"#,
            "'ax'",
            "weakly_exposed",
        ),
        (
            "lower-BETA",
            r#"["a"].includes(s.toLowerCase())"#,
            r#"["a", "b"].includes(s.toLowerCase())"#,
            "'BETA'",
            "weakly_exposed",
        ),
        // Known under-credit from the same repairs.
        (
            "under-sticky-x",
            r#"s.replace(/x/y, ";")"#,
            r#"s.replace(/x/y, ";").replace(/;/g, "")"#,
            "'x'",
            "exposed",
        ),
        (
            "under-negative-from-index-B",
            r#"["b"].includes(s.toLowerCase(), -1)"#,
            r#"["b", "B"].includes(s.toLowerCase(), -1)"#,
            "'B'",
            "exposed",
        ),
        (
            "negative-from-index-a-stays-withheld",
            r#"["a", "b"].includes(s.toLowerCase(), -1)"#,
            r#"["a", "b", "B"].includes(s.toLowerCase(), -1)"#,
            "'a'",
            "weakly_exposed",
        ),
        (
            "lastIndexOf-negative-stays-withheld",
            r#"["b"].lastIndexOf(s.toLowerCase(), -1)"#,
            r#"["b", "B"].lastIndexOf(s.toLowerCase(), -1)"#,
            "'B'",
            "weakly_exposed",
        ),
        (
            "upper-from-index-b-exposed",
            r#"["B"].includes(s.toUpperCase(), -1)"#,
            r#"["B", "b"].includes(s.toUpperCase(), -1)"#,
            "'b'",
            "exposed",
        ),
        (
            "upper-from-index-B-stays-withheld",
            r#"["b"].includes(s.toUpperCase(), -1)"#,
            r#"["b", "B"].includes(s.toUpperCase(), -1)"#,
            "'B'",
            "weakly_exposed",
        ),
        // #20052: KELVIN SIGN lowercases to `k`, but `toUpperCase` keeps
        // it, so the folded result never holds `K`.
        (
            "upper-kelvin-stays-withheld",
            r#"s.toUpperCase()"#,
            r#"s.toUpperCase().replace(/K/g, "X")"#,
            "'\u{212A}'",
            "weakly_exposed",
        ),
        (
            "upper-search-kelvin-stays-withheld",
            r#"["A"].includes(s.toUpperCase())"#,
            r#"["A", "K"].includes(s.toUpperCase())"#,
            "'\u{212A}'",
            "weakly_exposed",
        ),
        (
            "upper-ascii-k-exposed",
            r#"s.toUpperCase()"#,
            r#"s.toUpperCase().replace(/K/g, "X")"#,
            "'k'",
            "exposed",
        ),
        (
            "sticky-after-earlier-replace-stays-withheld",
            r#"s.replace(/x/g, ";")"#,
            r#"s.replace(/x/g, ";").replace(/;/y, "")"#,
            "'x'",
            "weakly_exposed",
        ),
        (
            "sticky-case-mismatch-stays-withheld",
            r#"s.replace(/x/iy, ";")"#,
            r#"s.replace(/x/iy, ";").replace(/;/g, "")"#,
            "'X'",
            "weakly_exposed",
        ),
    ];
    let mut misses = Vec::new();
    for (label, old, new, input, expected) in rows {
        let owner = format!("export function f(s: string) {{\n  return {new};\n}}\n");
        let old_line = format!("  return {old};");
        let test = test_file("f", "", &format!("  expect(f({input})).toBe('?');\n"));
        let found = owner_finding(label, &owner, (2, &old_line), "f", &test)?;
        if found.class != *expected {
            misses.push(format!("{label}: expected {expected}, got {}", found.class));
        }
        if *expected == "weakly_exposed" && found.text.contains("\"repair_packet_ready\":true") {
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

/// #17589 review: the widened reading holds only for the argument bound to
/// the chain's base parameter. In `f(s, t)` an `&` or a `B` in `t` never
/// reaches `s`, so it activates nothing; the same text in `s` does.
#[test]
fn widened_needles_bind_to_the_chain_base_parameter() -> Result<(), String> {
    let rows: &[(&str, &str, &str, &str, &str)] = &[
        (
            "second-a&b",
            r#"s.replace(/&/g, ";")"#,
            r#"s.replace(/&/g, ";").replace(/;/g, "")"#,
            r#""plain", "a&b""#,
            "weakly_exposed",
        ),
        (
            "first-a&b",
            r#"s.replace(/&/g, ";")"#,
            r#"s.replace(/&/g, ";").replace(/;/g, "")"#,
            r#""a&b", "plain""#,
            "exposed",
        ),
        (
            "second-B",
            r#"["a"].includes(s.toLowerCase())"#,
            r#"["a", "b"].includes(s.toLowerCase())"#,
            r#""zzz", "B""#,
            "weakly_exposed",
        ),
        (
            "first-B",
            r#"["a"].includes(s.toLowerCase())"#,
            r#"["a", "b"].includes(s.toLowerCase())"#,
            r#""B", "zzz""#,
            "exposed",
        ),
    ];
    let mut misses = Vec::new();
    for (label, old, new, arguments, expected) in rows {
        let owner = format!("export function f(s: string, t: string) {{\n  return {new};\n}}\n");
        let old_line = format!("  return {old};");
        let test = test_file("f", "", &format!("  expect(f({arguments})).toBe('?');\n"));
        let found = owner_finding(label, &owner, (2, &old_line), "f", &test)?;
        if found.class != *expected {
            misses.push(format!("{label}: expected {expected}, got {}", found.class));
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}
