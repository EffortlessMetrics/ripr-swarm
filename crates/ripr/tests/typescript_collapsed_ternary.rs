//! A conditional collapsed to one arm (#17759).
//!
//! `proto ? proto + input : input` becoming `input` changes the result only
//! where `proto` is truthy. An exact assertion on a call that never passes
//! `proto` passes on both versions, so the finding reads `exposed` only when
//! a related test's literal call selects the removed arm and the arms differ.
//! Every case runs `ripr check`, the production path, and every credited
//! case has a withheld twin that differs only in the tested arguments.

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
    let diff = format!(
        "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -1,{count} +1,{count} @@\n{body}"
    );
    let report = check_report(label, owner, &diff, test)?;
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

/// Writes `owner` (the new side) as `src/lib.ts`, `test` as
/// `tests/lib.test.ts` and `diff`, runs the check, and returns its report.
fn check_report(label: &str, owner: &str, diff: &str, test: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-collapsed-ternary-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    // A resolvable runner, so a finding that keeps a target shape reaches a
    // complete repair packet and the tests below can see that it does not.
    write_file(
        root,
        "package.json",
        "{\"name\":\"demo\",\"devDependencies\":{\"vitest\":\"^3\"}}\n",
    )?;
    write_file(root, "src/lib.ts", owner)?;
    write_file(root, "tests/lib.test.ts", test)?;
    write_file(root, "change.diff", diff)?;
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
    serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "{label}: check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

/// A Vitest file importing `name` with one test of `expect(call).toBe(v)`.
fn test_file(name: &str, calls: &[(&str, &str)]) -> String {
    let body: String = calls
        .iter()
        .map(|(call, expected)| format!("  expect({call}).toBe({expected});\n"))
        .collect();
    format!(
        "import {{ expect, test }} from 'vitest';\nimport {{ {name} }} from '../src/lib';\ntest('case', () => {{\n{body}}});\n"
    )
}

/// One `(label, (call, expected value) pairs, expected class)` row.
type Row<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);

/// Checks `(label, calls, expected class)` rows and reports each miss. A
/// withheld row carries the collapsed-conditional limitation; a credited row
/// does not.
fn assert_rows(
    name: &str,
    owner: &str,
    old: (usize, &str),
    rows: &[Row<'_>],
) -> Result<(), String> {
    let limitation = "collapses the conditional";
    let mut misses = Vec::new();
    for (label, calls, expected) in rows {
        let found = owner_finding(label, owner, old, name, &test_file(name, calls))?;
        if found.class != *expected {
            misses.push(format!("{label}: expected {expected}, got {}", found.class));
        }
        if found.text.contains(limitation) != (*expected == "weakly_exposed") {
            misses.push(format!(
                "{label}: the collapsed-conditional limitation is on the wrong side"
            ));
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}

const JOIN: &str =
    "export function joinProto(input: string, proto?: string): string {\n  return input;\n}\n";
const JOIN_OLD: &str = "  return proto ? proto + input : input;";

#[test]
fn a_ternary_collapsed_to_its_false_arm_needs_a_call_that_enters_the_removed_arm()
-> Result<(), String> {
    assert_rows(
        "joinProto",
        JOIN,
        (2, JOIN_OLD),
        &[
            // The issue shape: no tested call passes `proto`.
            (
                "never-passes-proto",
                &[
                    ("joinProto(\"//a\")", "\"//a\""),
                    ("joinProto(\"b\")", "\"b\""),
                ],
                "weakly_exposed",
            ),
            // A falsy `proto` selects the kept arm.
            (
                "passes-empty-proto",
                &[("joinProto(\"b\", \"\")", "\"b\"")],
                "weakly_exposed",
            ),
            // Credited twin: a truthy `proto` enters the removed arm.
            (
                "passes-truthy-proto",
                &[
                    ("joinProto(\"b\")", "\"b\""),
                    ("joinProto(\"b\", \"pre-\")", "\"pre-b\""),
                ],
                "exposed",
            ),
        ],
    )
}

#[test]
fn a_ternary_collapsed_to_its_true_arm_needs_a_call_that_enters_the_removed_arm()
-> Result<(), String> {
    let owner = "export function pick(flag: boolean, x: number): number {\n  return x;\n}\n";
    assert_rows(
        "pick",
        owner,
        (2, "  return flag ? x : x + 1;"),
        &[
            ("only-truthy", &[("pick(true, 2)", "2")], "weakly_exposed"),
            (
                "falsy-enters-removed-arm",
                &[("pick(true, 2)", "2"), ("pick(false, 2)", "3")],
                "exposed",
            ),
        ],
    )
}

#[test]
fn a_collapse_inside_a_guard_or_a_larger_expression_is_never_credited() -> Result<(), String> {
    // The call selects the removed arm, but the return sits behind a guard
    // the literal evaluator cannot decide, so credit is withheld.
    assert_rows(
        "joinProto",
        "export function joinProto(input: string, proto?: string): string {\n  if (!input.startsWith(\"//\")) {\n    return input;\n  }\n  return input.slice(2);\n}\n",
        (3, "    return proto ? proto + input : input;"),
        &[(
            "guarded",
            &[("joinProto(\"b\", \"pre-\")", "\"pre-b\"")],
            "weakly_exposed",
        )],
    )?;
    // The conditional is part of the returned expression, not all of it.
    assert_rows(
        "joinProto",
        "export function joinProto(input: string, proto?: string): string {\n  return String(input);\n}\n",
        (2, "  return String(proto ? proto + input : input);"),
        &[(
            "partial",
            &[("joinProto(\"b\", \"pre-\")", "\"pre-b\"")],
            "weakly_exposed",
        )],
    )
}

#[test]
fn a_changed_false_arm_only_is_not_a_collapse() -> Result<(), String> {
    let owner = "export function joinProto(input: string, proto?: string): string {\n  return proto ? proto + input : input + \"\";\n}\n";
    let found = owner_finding(
        "false-arm-only",
        owner,
        (2, JOIN_OLD),
        "joinProto",
        &test_file("joinProto", &[("joinProto(\"b\")", "\"b\"")]),
    )?;
    if found.text.contains("collapses the conditional") {
        return Err("a changed arm was read as a collapse".to_string());
    }
    Ok(())
}

#[test]
fn arms_that_differ_only_by_whitespace_inside_a_string_are_a_collapse() -> Result<(), String> {
    // `"a b"` and `"ab"` are different values; stripping all whitespace once
    // read them as equal arms, so the collapse kept unearned credit.
    let owner = "export function label(wide: boolean): string {\n  return \"ab\";\n}\n";
    assert_rows(
        "label",
        owner,
        (2, "  return wide ? \"a b\" : \"ab\";"),
        &[
            (
                "never-enters-removed-arm",
                &[("label(false)", "\"ab\"")],
                "weakly_exposed",
            ),
            (
                "enters-removed-arm",
                &[("label(false)", "\"ab\""), ("label(true)", "\"a b\"")],
                "exposed",
            ),
        ],
    )
}

#[test]
fn whitespace_inside_nested_templates_and_regex_literals_is_part_of_the_arm() -> Result<(), String>
{
    // A nested template and a regex body keep their whitespace, so arms that
    // differ only there are still a collapse a test must enter.
    assert_rows(
        "label",
        "export function label(wide: boolean): string {\n  return `p ${`xy`}`;\n}\n",
        (2, "  return wide ? `p ${`x y`}` : `p ${`xy`}`;"),
        &[(
            "template-never-enters-removed-arm",
            &[("label(false)", "\"p xy\"")],
            "weakly_exposed",
        )],
    )?;
    assert_rows(
        "matches",
        "export function matches(wide: boolean, s: string): boolean {\n  return /ab/.test(s);\n}\n",
        (2, "  return wide ? /a b/.test(s) : /ab/.test(s);"),
        &[(
            "regex-never-enters-removed-arm",
            &[("matches(false, \"ab\")", "true")],
            "weakly_exposed",
        )],
    )
}

/// #20257: the old conditional's false arm moved into a guard above, so
/// nothing was removed. The credit stays withheld (the tested input returns
/// the same value on both versions), but no finding may say the conditional
/// collapsed or that an arm was removed.
#[test]
fn a_ternary_rewritten_as_a_guard_is_not_reported_as_a_removed_arm() -> Result<(), String> {
    let owner = "export function parseFilename(input: string): string | undefined {\n  const matches = input.match(/\\/([^/]+)$/);\n  if (!matches || matches[1] === \"..\") {\n    return undefined;\n  }\n  return matches[1];\n}\n";
    let diff = "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -1,4 +1,7 @@\n export function parseFilename(input: string): string | undefined {\n   const matches = input.match(/\\/([^/]+)$/);\n-  return matches ? matches[1] : undefined;\n+  if (!matches || matches[1] === \"..\") {\n+    return undefined;\n+  }\n+  return matches[1];\n }\n";
    let test = test_file("parseFilename", &[("parseFilename('/a/b.ts')", "'b.ts'")]);
    let report = check_report("moved-arm", owner, diff, &test)?;
    let text = report.to_string();
    if text.contains("collapses the conditional") || text.contains("-branch arm and drops") {
        return Err(format!("a finding still claims a removed arm: {text}"));
    }
    // The guard's own `return undefined;` line is another finding (#20152);
    // this test reads only the line that held the conditional.
    let finding = report["findings"]
        .as_array()
        .and_then(|findings| {
            findings.iter().find(|finding| {
                finding["probe"]["expression"]
                    .as_str()
                    .is_some_and(|expression| expression.contains("return matches[1]"))
            })
        })
        .ok_or_else(|| format!("no finding for the rewritten return: {text}"))?;
    if finding["classification"] != "weakly_exposed" {
        return Err(format!("the rewritten return is not withheld: {finding}"));
    }
    if !finding
        .to_string()
        .contains("also changes other lines in this file")
    {
        return Err(format!("the multi-line wording is missing: {finding}"));
    }
    Ok(())
}

/// #20257 control: a one-line collapse keeps its specific advice when the
/// only other edit is a one-for-one replacement outside the owner, because
/// the owner's whole change is still that line.
#[test]
fn a_collapse_beside_a_replacement_in_another_function_keeps_its_advice() -> Result<(), String> {
    let owner = "export function other(): number {\n  return 2;\n}\nexport function joinProto(input: string, proto?: string): string {\n  return input;\n}\n";
    let diff = "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -1,6 +1,6 @@\n export function other(): number {\n-  return 1;\n+  return 2;\n }\n export function joinProto(input: string, proto?: string): string {\n-  return proto ? proto + input : input;\n+  return input;\n }\n";
    let test = test_file("joinProto", &[("joinProto('b')", "'b'")]);
    let text = check_report("beside-replacement", owner, diff, &test)?.to_string();
    if !text.contains("collapses the conditional") {
        return Err(format!("the specific advice is gone: {text}"));
    }
    if text.contains("also changes other lines in this file") {
        return Err(format!("the multi-line wording printed: {text}"));
    }
    Ok(())
}

/// Fails when a finding of `report` on `expression` offers a repair packet.
/// The related test's call is the only shape ripr could borrow, and it gives
/// the same value on both versions (#20257).
fn no_repair_packet(label: &str, report: &Value, expression: &str) -> Result<(), String> {
    let finding = report["findings"]
        .as_array()
        .and_then(|findings| {
            findings.iter().find(|finding| {
                finding["probe"]["expression"]
                    .as_str()
                    .is_some_and(|text| text.contains(expression))
            })
        })
        .ok_or_else(|| format!("{label}: no finding for `{expression}`: {report}"))?;
    if finding["classification"] != "weakly_exposed" {
        return Err(format!("{label}: the credit is not withheld: {finding}"));
    }
    if finding["typescript_preview_card"]["repair_packet_ready"] != false
        || finding.to_string().contains("complete_repair_packet")
    {
        return Err(format!("{label}: a repair packet is offered: {finding}"));
    }
    if finding["missing_discriminators"]
        .as_array()
        .is_none_or(|named| !named.is_empty())
    {
        return Err(format!("{label}: a target check is named: {finding}"));
    }
    // The generic step asks for an input that "flips" the line, which may not
    // exist when the arm only moved.
    let step = "Look for an input on which the old and the new code return different results";
    for (field, text) in [
        ("next step", &finding["recommended_next_step"]),
        (
            "card shape",
            &finding["typescript_preview_card"]["suggested_assertion_shape"],
        ),
    ] {
        if !text.as_str().is_some_and(|text| text.starts_with(step)) {
            return Err(format!("{label}: unexpected {field}: {text}"));
        }
    }
    Ok(())
}

/// #20257: the packet used to be complete and to suggest the call the related
/// test already makes, for the moved arm and for the plain one-line collapse.
#[test]
fn a_withheld_collapse_offers_no_repair_packet() -> Result<(), String> {
    let moved = "export function parseFilename(input: string): string | undefined {\n  const matches = input.match(/\\/([^/]+)$/);\n  if (!matches || matches[1] === \"..\") {\n    return undefined;\n  }\n  return matches[1];\n}\n";
    let moved_diff = "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -1,4 +1,7 @@\n export function parseFilename(input: string): string | undefined {\n   const matches = input.match(/\\/([^/]+)$/);\n-  return matches ? matches[1] : undefined;\n+  if (!matches || matches[1] === \"..\") {\n+    return undefined;\n+  }\n+  return matches[1];\n }\n";
    let test = test_file("parseFilename", &[("parseFilename('/a/b.ts')", "'b.ts'")]);
    let report = check_report("moved-packet", moved, moved_diff, &test)?;
    no_repair_packet("moved arm", &report, "return matches[1]")?;

    let line_diff = "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -1,3 +1,3 @@\n export function joinProto(input: string, proto?: string): string {\n-  return proto ? proto + input : input;\n+  return input;\n }\n";
    let test = test_file("joinProto", &[("joinProto('b')", "'b'")]);
    let report = check_report("line-packet", JOIN, line_diff, &test)?;
    no_repair_packet("one-line collapse", &report, "return input")
}

/// #20257: the dropped arm moved into a callee changed in the same diff, so
/// `joinProto('b', 'p')` returns the same value on both versions. The advice
/// speaks about the changed line and says when the asked-for case is no use.
#[test]
fn a_collapse_whose_arm_moved_to_a_callee_does_not_claim_the_arm_is_gone() -> Result<(), String> {
    let owner = "function clean(input: string, proto?: string): string {\n  return proto ? proto + input : input;\n}\nexport function joinProto(input: string, proto?: string): string {\n  input = clean(input, proto);\n  return input;\n}\n";
    let diff = "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -1,7 +1,7 @@\n function clean(input: string, proto?: string): string {\n-  return input;\n+  return proto ? proto + input : input;\n }\n export function joinProto(input: string, proto?: string): string {\n   input = clean(input, proto);\n-  return proto ? proto + input : input;\n+  return input;\n }\n";
    let test = test_file("joinProto", &[("joinProto('b')", "'b'")]);
    let text = check_report("arm-in-callee", owner, diff, &test)?.to_string();
    if !text.contains("collapses the conditional") || !text.contains("another change in this diff")
    {
        return Err(format!("the line-level advice is missing: {text}"));
    }
    if text.contains("passes on both versions") {
        return Err(format!("the advice still claims the arm is gone: {text}"));
    }
    Ok(())
}

/// The check report of a one-line change on line `line` of `owner`.
fn line_report(
    label: &str,
    owner: &str,
    (line, old): (usize, &str),
    test: &str,
) -> Result<Value, String> {
    let count = owner.lines().count();
    let body: String = owner
        .lines()
        .enumerate()
        .map(|(index, text)| {
            if index + 1 == line {
                format!("-{old}\n+{text}\n")
            } else {
                format!(" {text}\n")
            }
        })
        .collect();
    let diff = format!(
        "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -1,{count} +1,{count} @@\n{body}"
    );
    check_report(label, owner, &diff, test)
}

/// #21117: every rule that withdraws credit because no tested input separates
/// the versions has the same problem as the collapse: the only call ripr could
/// suggest is the one the test already makes. Each row's packet used to be
/// complete. Its credited twin differs only in the tested arguments.
#[test]
fn a_change_no_tested_input_separates_offers_no_repair_packet() -> Result<(), String> {
    let two = |types: &str, result: &str, body: &str| {
        format!("export function f({types}): {result} {{\n  return {body};\n}}\n")
    };
    let flags = "a: boolean, b: boolean";
    let numbers = "a: number, b: number";
    let json = "export function f(a: string): any {\n  try {\n    return JSON.parse(a);\n  } catch {\n    return a + 'y';\n  }\n}\n".to_string();
    // (label, owner, changed line, its old text, same-value call, separating call)
    type Case<'a> = (
        &'a str,
        String,
        usize,
        &'a str,
        (&'a str, &'a str),
        (&'a str, &'a str),
    );
    let cases: [Case<'_>; 8] = [
        (
            "dropped conjunct",
            two(flags, "boolean", "a"),
            2,
            "  return a && b;",
            ("f(true, true)", "true"),
            ("f(true, false)", "true"),
        ),
        (
            "added conjunct",
            two(flags, "boolean", "a && b"),
            2,
            "  return a;",
            ("f(true, true)", "true"),
            ("f(true, false)", "false"),
        ),
        (
            "dropped term",
            two(numbers, "number", "a"),
            2,
            "  return a + b;",
            ("f(1, 0)", "1"),
            ("f(1, 2)", "1"),
        ),
        (
            "dropped term after a product",
            two(numbers, "number", "a * 2"),
            2,
            "  return a * 2 + b;",
            ("f(1, 0)", "2"),
            ("f(1, 2)", "2"),
        ),
        (
            "swapped rounding",
            two("a: number", "number", "Math.ceil(a)"),
            2,
            "  return Math.floor(a);",
            ("f(2)", "2"),
            ("f(2.5)", "3"),
        ),
        (
            "removed rounding",
            two("a: number", "number", "a"),
            2,
            "  return Math.floor(a);",
            ("f(2)", "2"),
            ("f(2.5)", "2.5"),
        ),
        (
            "compared operand",
            two("ok: boolean, a: number", "boolean", "ok && a >= 5"),
            2,
            "  return ok && a > 5;",
            ("f(true, 9)", "true"),
            ("f(true, 5)", "true"),
        ),
        (
            "JSON.parse catch arm",
            json,
            5,
            "    return a + 'x';",
            ("f('1')", "1"),
            ("f('{')", "'{y'"),
        ),
    ];
    for (label, owner, line, old, same, separating) in &cases {
        let slug = label.replace([' ', '.'], "-");
        let changed = owner
            .lines()
            .nth(line - 1)
            .ok_or_else(|| format!("{label}: no line {line}"))?
            .trim()
            .trim_end_matches(';');
        let report = line_report(&slug, owner, (*line, old), &test_file("f", &[*same]))?;
        no_repair_packet(label, &report, changed)?;

        let report = line_report(&slug, owner, (*line, old), &test_file("f", &[*separating]))?;
        let class = &report["findings"][0]["classification"];
        if class != "exposed" {
            return Err(format!(
                "{label}: a separating test is not credited: {class}"
            ));
        }
    }
    Ok(())
}

/// #21117 control: the rules only withdraw an exact check. Where the related
/// check is weak, the same edit still names the value to assert.
#[test]
fn a_weak_check_on_a_dropped_conjunct_keeps_its_target_check() -> Result<(), String> {
    let owner = "export function f(a: boolean, b: boolean): boolean {\n  return a;\n}\n";
    let test = "import { expect, test } from 'vitest';\nimport { f } from '../src/lib';\ntest('case', () => {\n  expect(f(true, false)).toBeDefined();\n});\n";
    let report = line_report("weak-check", owner, (2, "  return a && b;"), test)?;
    let finding = &report["findings"][0];
    if finding["missing_discriminators"][0]["value"] != "return value == a" {
        return Err(format!("the target check is gone: {finding}"));
    }
    Ok(())
}
