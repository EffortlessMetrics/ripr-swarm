//! RIPR-SPEC-0027 / #20481: an edit that only makes an equality strict or loose
//! is tested only by an input that one of the two versions accepts.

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

/// What the report says about one edit of the first line of `isBlank`.
#[derive(Debug, PartialEq)]
struct Reading {
    exposed: bool,
    /// The missing check it names, when it names one.
    missing: Option<String>,
    /// The assertion of a finished repair, when it has one.
    repair: Option<String>,
}

/// Read `if (<old>) {` becoming `if (<new>) {` in `isBlank(<signature>)`, which
/// runs the line `above` first and returns 1 inside the block and 2 after it.
fn read_after(
    above: &str,
    signature: &str,
    old: &str,
    new: &str,
    checks: &[&str],
) -> Result<Reading, String> {
    read_edit(
        &format!("export function isBlank({signature}): number {{\n  {above}\n"),
        &format!("  if ({old}) {{\n"),
        &format!("  if ({new}) {{\n"),
        "    return 1;\n  }\n  return 2;\n}\n",
        checks,
    )
}

/// Read the line `old` becoming `new` between the lines `before` and `after`.
/// `checks` are the body lines of the one test.
fn read_edit(
    before: &str,
    old: &str,
    new: &str,
    after: &str,
    checks: &[&str],
) -> Result<Reading, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-strictness-edit-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","scripts":{"test":"vitest run"},"devDependencies":{"vitest":"*"}}"#,
    )?;
    write_file(root, "src/m.ts", &format!("{before}{new}{after}"))?;
    let checks: String = checks.iter().map(|check| format!("  {check}\n")).collect();
    write_file(
        root,
        "test/m.test.ts",
        &format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ isBlank }} from '../src/m';\nit('reads', () => {{\n{checks}}});\n"
        ),
    )?;
    let context: String = before.lines().map(|line| format!(" {line}\n")).collect();
    let count = before.lines().count() + 1;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,{count} +1,{count} @@\n{context}-{old}+{new}"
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
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "ripr check exited {}: {error}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let [finding] = report["findings"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    else {
        return Err(format!("expected one finding: {report}"));
    };
    let exposed = match finding["classification"].as_str() {
        Some("exposed") => true,
        Some("weakly_exposed") => false,
        _ => return Err(format!("the test must reach the change: {finding}")),
    };
    let ready = finding["preview_actionability"]["repair_packet_ready"] == true;
    Ok(Reading {
        exposed,
        missing: finding["missing_discriminators"][0]["value"]
            .as_str()
            .map(str::to_string),
        repair: ready
            .then(|| finding["typescript_repair_packet"]["assertion_shape"].as_str())
            .flatten()
            .map(str::to_string),
    })
}

fn read(signature: &str, old: &str, new: &str, checks: &[&str]) -> Result<Reading, String> {
    read_after("", signature, old, new, checks)
}

fn weak(missing: Option<&str>) -> Reading {
    Reading {
        exposed: false,
        missing: missing.map(str::to_string),
        repair: None,
    }
}

#[test]
fn a_strictness_edit_needs_an_input_only_one_equality_accepts() -> Result<(), String> {
    let at_null = "expect(isBlank(null)).toBe(1);";
    let at_a = "expect(isBlank('a')).toBe(2);";
    let open = "d?: unknown";
    // Both versions pass these tests.
    for (signature, old, new, checks, missing) in [
        (
            open,
            "d == null",
            "d === null",
            vec![at_null, at_a],
            Some("d == undefined"),
        ),
        (
            open,
            "d != null",
            "d !== null",
            vec!["expect(isBlank(null)).toBe(2);"],
            Some("d == undefined"),
        ),
        (
            open,
            "d == undefined",
            "d === undefined",
            vec!["expect(isBlank(undefined)).toBe(1);", at_a],
            Some("d == null"),
        ),
        (
            open,
            "d == 0",
            "d === 0",
            vec!["expect(isBlank(0)).toBe(1);"],
            Some("d == \"0\""),
        ),
        // No number, and no plain value, tells these apart.
        (
            "d: number",
            "d == 0",
            "d === 0",
            vec!["expect(isBlank(0)).toBe(1);"],
            None,
        ),
        (
            "d: string",
            "d == 'a'",
            "d === 'a'",
            vec!["expect(isBlank('a')).toBe(1);"],
            None,
        ),
        // The default replaces `undefined`.
        (
            "d: unknown = 3",
            "d == null",
            "d === null",
            vec!["expect(isBlank(undefined)).toBe(2);"],
            None,
        ),
    ] {
        assert_eq!(
            read(signature, old, new, &checks)?,
            weak(missing),
            "{signature}: {old} to {new}"
        );
    }
    // An operand with a space inside it has no base name to follow.
    let spaced = read(
        "d?: { x?: unknown }",
        "d ?.x == null",
        "d ?.x === null",
        &["expect(isBlank({ x: null })).toBe(1);"],
    )?;
    assert_eq!(spaced, weak(None));
    // Only one version passes these.
    for (signature, old, new, check) in [
        (
            open,
            "d == null",
            "d === null",
            "expect(isBlank(undefined)).toBe(2);",
        ),
        (
            open,
            "d == null",
            "d === null",
            "expect(isBlank()).toBe(2);",
        ),
        (
            open,
            "d === undefined",
            "d == undefined",
            "expect(isBlank(null)).toBe(1);",
        ),
        (open, "d == 0", "d === 0", "expect(isBlank('0')).toBe(2);"),
        (
            "d: { x?: unknown }",
            "d.x == null",
            "d.x === null",
            "expect(isBlank({ x: undefined })).toBe(2);",
        ),
        (
            "d: { x?: unknown }",
            "d.x == null",
            "d.x === null",
            "expect(isBlank({})).toBe(2);",
        ),
        (
            "d?: { x?: unknown }",
            "d?.x == null",
            "d?.x === null",
            "expect(isBlank({})).toBe(2);",
        ),
        (
            "d: { x?: unknown } = {}",
            "d.x == null",
            "d.x === null",
            "expect(isBlank()).toBe(2);",
        ),
    ] {
        let reading = read(signature, old, new, &[check])?;
        assert!(reading.exposed, "{check} for {old} to {new}: {reading:?}");
    }
    Ok(())
}

#[test]
fn a_call_that_never_brings_the_input_to_the_line_earns_nothing() -> Result<(), String> {
    let open = "d?: any, e?: any";
    // Both versions pass each of these.
    for (above, old, new, check) in [
        (
            "if (d === undefined) return 9;",
            "d == null",
            "d === null",
            "expect(isBlank(undefined)).toBe(9);",
        ),
        (
            "if (d === undefined) return 9;",
            "d == null",
            "d === null",
            "expect(isBlank()).toBe(9);",
        ),
        (
            "if (!d) { return 9; }",
            "d == 0",
            "d === 0",
            "expect(isBlank('')).toBe(9);",
        ),
        (
            "if (typeof d !== 'string') return 9;",
            "d == 0",
            "d === 0",
            "expect(isBlank(false)).toBe(9);",
        ),
        (
            "d = d ?? 5;",
            "d == null",
            "d === null",
            "expect(isBlank(undefined)).toBe(2);",
        ),
        (
            "d = String(d);",
            "d == 0",
            "d === 0",
            "expect(isBlank(false)).toBe(2);",
        ),
        (
            "if (d === undefined) d = null;",
            "d == null",
            "d === null",
            "expect(isBlank()).toBe(1);",
        ),
        (
            "if (e) return 4;",
            "d == null",
            "d === null",
            "expect(isBlank(undefined, true)).toBe(4);",
        ),
        (
            "switch (d) { case undefined: return 9; }",
            "d == null",
            "d === null",
            "expect(isBlank()).toBe(9);",
        ),
        (
            "if (e) { return 4; } else",
            "d == null",
            "d === null",
            "expect(isBlank(undefined, true)).toBe(4);",
        ),
    ] {
        let reading = read_after(above, open, old, new, &[check])?;
        assert!(!reading.exposed, "{above} {check}: {reading:?}");
        assert_eq!(reading.repair, None, "{above} {check}");
    }
    // The same call gets past these, so only one version passes.
    for (above, check) in [
        (
            "if (d === 1) return 9;",
            "expect(isBlank(undefined)).toBe(2);",
        ),
        (
            "if (e) return 4;",
            "expect(isBlank(undefined, false)).toBe(2);",
        ),
        ("if (e) return 4;", "expect(isBlank()).toBe(2);"),
        (
            "if (e) { return 4; } else",
            "expect(isBlank(undefined)).toBe(2);",
        ),
        (
            "{ if (e) return 4; }",
            "expect(isBlank(undefined)).toBe(2);",
        ),
        (
            "const seen = [d].length;",
            "expect(isBlank(undefined)).toBe(2);",
        ),
    ] {
        let reading = read_after(above, open, "d == null", "d === null", &[check])?;
        assert!(reading.exposed, "{above} {check}: {reading:?}");
    }
    // A default of `null` turns the omitted argument into the input.
    let reading = read(
        "d: unknown = null",
        "d == undefined",
        "d === undefined",
        &["expect(isBlank()).toBe(2);"],
    )?;
    assert!(reading.exposed, "{reading:?}");
    Ok(())
}

#[test]
fn defaults_and_object_fields_are_read_as_the_body_sees_them() -> Result<(), String> {
    let nullish = ("d == null", "d === null");
    let kind = ("d.kind == null", "d.kind === null");
    // Both versions pass each of these.
    for (above, signature, edit, check) in [
        (
            "if (m === 'on') return 9;",
            "d?: any, m = 'on'",
            nullish,
            "expect(isBlank()).toBe(9);",
        ),
        (
            "d.kind = 3;",
            "d: any",
            kind,
            "expect(isBlank({})).toBe(2);",
        ),
        (
            "d.kind ??= 3;",
            "d: any",
            kind,
            "expect(isBlank({})).toBe(2);",
        ),
        (
            "Object.assign(d, { kind: 3 });",
            "d: any",
            kind,
            "expect(isBlank({})).toBe(2);",
        ),
        (
            "const p = d; p.kind = 3;",
            "d: any",
            kind,
            "expect(isBlank({})).toBe(2);",
        ),
        (
            "d.reset();",
            "d: any",
            kind,
            "expect(isBlank({ reset() { this.kind = 3; } })).toBe(2);",
        ),
        (
            "if (d.kind === undefined) return 9;",
            "d: any",
            kind,
            "expect(isBlank({})).toBe(9);",
        ),
        (
            "if (!d.kind) return 9;",
            "d: any",
            kind,
            "expect(isBlank({ id: 1 })).toBe(9);",
        ),
    ] {
        let reading = read_after(above, signature, edit.0, edit.1, &[check])?;
        assert!(!reading.exposed, "{above} {check}: {reading:?}");
        assert_eq!(reading.repair, None, "{above} {check}");
    }
    let reading = read_after(
        "d.id = 1;",
        "d: any",
        "d.id || d.kind == null",
        "d.id || d.kind === null",
        &["expect(isBlank({})).toBe(1);"],
    )?;
    assert!(!reading.exposed, "{reading:?}");
    for above in [
        "e.on = true; if (e.on) return 9;",
        "Object.assign(e, { on: true }); if (e.on) return 9;",
    ] {
        let check = "expect(isBlank(undefined, { on: false })).toBe(9);";
        let reading = read_after(above, "d: any, e: any", nullish.0, nullish.1, &[check])?;
        assert!(!reading.exposed, "{above}: {reading:?}");
    }
    for write in [
        "(d.kind) = 3;",
        "d.kind! = 3;",
        "(d.kind as any) = 3;",
        "arguments[0].kind = 3;",
    ] {
        let check = "expect(isBlank({})).toBe(2);";
        let reading = read_after(write, "d: any", kind.0, kind.1, &[check])?;
        assert!(!reading.exposed, "{write}: {reading:?}");
    }
    let reading = read(
        "d: any, e?: any",
        "e ? d == null : false",
        "e ? d === null : false",
        &["expect(isBlank(undefined, false)).toBe(2);"],
    )?;
    assert!(!reading.exposed, "{reading:?}");
    // Only one version passes each of these.
    for (above, signature, edit, check) in [
        (
            "if (e.on) return 9;",
            "d: any, e: any",
            nullish,
            "expect(isBlank(undefined, { on: false })).toBe(2);",
        ),
        (
            "if (m !== 'on') return 9;",
            "d?: any, m = 'on'",
            nullish,
            "expect(isBlank()).toBe(2);",
        ),
        (
            "if (!d) return 9;",
            "d: any",
            kind,
            "expect(isBlank({ id: 1 })).toBe(2);",
        ),
        (
            "if (d.id === 2) return 9;",
            "d: any",
            kind,
            "expect(isBlank({ id: 1 })).toBe(2);",
        ),
        (
            "const { id } = d;",
            "d: any",
            kind,
            "expect(isBlank({ kind: undefined })).toBe(2);",
        ),
        (
            "",
            "d: string | null",
            nullish,
            "expect(isBlank(undefined as any)).toBe(2);",
        ),
    ] {
        let reading = read_after(above, signature, edit.0, edit.1, &[check])?;
        assert!(reading.exposed, "{above} {check}: {reading:?}");
    }
    let reading = read_edit(
        "",
        "export const isBlank = (d: unknown) => d == null ? 1 : 2;\n",
        "export const isBlank = (d: unknown) => d === null ? 1 : 2;\n",
        "",
        &["expect(isBlank(undefined)).toBe(2);"],
    )?;
    assert!(reading.exposed, "{reading:?}");
    // No input is named when an earlier line answers for it or replaces it.
    for (above, edit) in [
        ("if (d.kind === undefined) return 9;", kind),
        ("if (typeof d.kind === 'undefined') return 9;", kind),
        ("d = d ?? 5;", nullish),
    ] {
        let reading = read_after(
            above,
            "d: any",
            edit.0,
            edit.1,
            &["expect(isBlank('a')).toBe(2);"],
        )?;
        assert_eq!(reading, weak(None), "{above}");
    }
    Ok(())
}

#[test]
fn a_joined_condition_must_let_the_input_decide() -> Result<(), String> {
    let at_null = "expect(isBlank(null)).toBe(2);";
    let reading = read(
        "d?: unknown",
        "d == null || d === 1",
        "d === null || d === 1",
        &["expect(isBlank()).toBe(2);"],
    )?;
    assert!(reading.exposed, "{reading:?}");
    // The default of the other parameter is its value.
    let reading = read(
        "d?: unknown, on = 1",
        "on === 1 && d == null",
        "on === 1 && d === null",
        &["expect(isBlank()).toBe(2);"],
    )?;
    assert!(reading.exposed, "{reading:?}");
    let blank = ("d === '' || d == undefined", "d === '' || d === undefined");
    let reading = read("d: unknown", blank.0, blank.1, &[at_null])?;
    assert!(reading.exposed, "{reading:?}");
    let reading = read(
        "d: unknown",
        blank.0,
        blank.1,
        &[
            "expect(isBlank(undefined)).toBe(1);",
            "expect(isBlank('')).toBe(1);",
        ],
    )?;
    assert_eq!(reading, weak(Some("d == null")));
    // `null` already takes the first clause, so both versions return 1.
    let reading = read(
        "d: unknown",
        "d === null || d == undefined",
        "d === null || d === undefined",
        &["expect(isBlank(null)).toBe(1);"],
    )?;
    assert_eq!(reading, weak(None));
    Ok(())
}

#[test]
fn a_write_through_a_cast_or_parentheses_is_a_write() -> Result<(), String> {
    let edit = ("d == null", "d === null");
    let at_undefined = "expect(isBlank(undefined)).toBe(2);";
    // Both versions pass each of these: the comparison never sees `undefined`.
    for above in [
        "(d as string) = d?.trim() ?? '';",
        "(d as any) ??= 3;",
        "(d satisfies any) = 3;",
        "(<any>d)++;",
        "d! = 5;",
        "(d!) = 3;",
        "(d)++;",
        "--(d);",
        "[(d)] = [3];",
        "({ x: (d) } = { x: 3 });",
        "for ((d) of [3]) {}",
        "(/* a */ d /* b */)++;",
        "[(/* a */ d /* b */), e] = [3, 4];",
        "const set = () => { (d as any) = 3; }; set();",
    ] {
        let reading = read_after(above, "d?: any, e?: any", edit.0, edit.1, &[at_undefined])?;
        assert_eq!(reading, weak(None), "{above}");
    }
    // The same for a field, for another value an exit reads, and for one
    // another clause reads.
    let field = ("d.kind == null", "d.kind === null");
    let at_empty = "expect(isBlank({})).toBe(2);";
    for (above, (old, new), check) in [
        ("(d.kind)++;", field, at_empty),
        ("--(d.kind as number);", field, at_empty),
        ("d.kind!++;", field, at_empty),
        ("(/* a */ d.kind /* b */)++;", field, at_empty),
        ("((d.kind)) = 3;", field, at_empty),
        ("(d.kind!) = 3;", field, at_empty),
        ("[(d.kind)] = [3];", field, at_empty),
        ("for ((d.kind) of [3]) {}", field, at_empty),
        (
            "(e.n as number)++; if (e.n === 1) return 9;",
            edit,
            "expect(isBlank(undefined, { n: 0 })).toBe(9);",
        ),
        (
            "(/* a */ e /* b */)++; if (e === 1) return 9;",
            edit,
            "expect(isBlank(undefined, 0)).toBe(9);",
        ),
        (
            "(e as any) = 5; if (e > 2) return 9;",
            edit,
            "expect(isBlank(undefined, 1)).toBe(9);",
        ),
        (
            "(e as any) = 1;",
            ("e || d == null", "e || d === null"),
            "expect(isBlank(undefined, 0)).toBe(1);",
        ),
    ] {
        let reading = read_after(above, "d?: any, e?: any", old, new, &[check])?;
        assert!(!reading.exposed, "{above} {check}: {reading:?}");
        assert_eq!(reading.repair, None, "{above} {check}");
    }
    // Reads through the same spellings, and writes to anything no condition
    // reads, keep the credit.
    for above in [
        "const kept = (d as any);",
        "(globalThis as any).last = (d);",
        "let count = 0; (count)++;",
        "(e as any).seen = 1;",
        "['a'].forEach((x) => (e[x] = 1));",
        "Math.max(e.n++, 1);",
    ] {
        let check = "expect(isBlank(undefined, { n: 0 })).toBe(2);";
        let reading = read_after(above, "d?: any, e?: any", edit.0, edit.1, &[check])?;
        assert!(reading.exposed, "{above}: {reading:?}");
    }
    Ok(())
}

#[test]
fn the_repair_never_repeats_a_call_both_versions_answer_alike() -> Result<(), String> {
    let edit = ("d == null", "d === null");
    let loose = read(
        "d: unknown",
        edit.0,
        edit.1,
        &["expect(isBlank('a')).toBeTruthy();"],
    )?;
    assert_eq!(loose, weak(Some("d == undefined")));
    let guarded = read_after(
        "if (!d) return 9;",
        "d: unknown",
        edit.0,
        edit.1,
        &["expect(isBlank(undefined)).toBeGreaterThan(0);"],
    )?;
    assert_eq!(guarded, weak(None));
    // The control: a comparison edit still gets its finished repair.
    let control = read(
        "d: number",
        "d > 3",
        "d >= 3",
        &["expect(isBlank(5)).toBe(1);"],
    )?;
    assert_eq!(
        control.repair.as_deref(),
        Some("expect(isBlank(3)).toBe(expected)")
    );
    Ok(())
}

/// #22229: an assigned or returned value holds the same boundary as an `if`.
#[test]
fn an_assigned_or_returned_equality_needs_the_same_input() -> Result<(), String> {
    let both_agree = &[
        "expect(isBlank(null)).toBe(1);",
        "expect(isBlank(3)).toBe(2);",
    ];
    let told_apart = &["expect(isBlank(undefined)).toBe(2);"];
    let told_apart_text = &["expect(isBlank(undefined)).toBe('b');"];
    let head = "export function isBlank(d: any): any {\n  let r: any;\n  const o: any = {};\n";
    for (before, line, after) in [
        ("", "  r = d == null ? 1 : 2;\n", "  return r;\n}\n"),
        ("", "  r = d == null;\n", "  return r ? 1 : 2;\n}\n"),
        ("", "  o.k = d == null ? 1 : 2;\n", "  return o.k;\n}\n"),
        ("  r =\n", "    d == null ? 1 : 2;\n", "  return r;\n}\n"),
        (
            "  if (d !== 3) {\n",
            "    r = d == null ? 1 : 2;\n",
            "  } else r = 2;\n  return r;\n}\n",
        ),
        ("", "  return (r = d == null ? 1 : 2);\n", "}\n"),
        ("", "  return Number(d == null ? 1 : 2);\n", "}\n"),
        ("", "  return Number(`${d == null ? 1 : 2}`);\n", "}\n"),
        ("", "  r = 0; r = d == null ? 1 : 2; return r;\n", "}\n"),
        ("  return {\n", "    k: d == null ? 1 : 2,\n", "  }.k;\n}\n"),
        (
            "",
            "  return Number(`${{ k: d == null ? 1 : 2 }.k}`);\n",
            "}\n",
        ),
        (
            "",
            "  return Number((d == null ? 'a' : 'bc')?.length);\n",
            "}\n",
        ),
        // A function that ends above the comparison does not hold it.
        (
            "",
            "  return { a: [1].map((x) => x + 1), k: d == null ? 1 : 2 }.k;\n",
            "}\n",
        ),
        // The left side of `??` always runs.
        (
            "",
            "  return { a: o.x || 0, k: (d == null ? null : 2) ?? 3 }.k;\n",
            "}\n",
        ),
        // The `||` decides about something else.
        (
            "",
            "  return { a: o.x || 0, k: d == null ? 1 : 2 }.k;\n",
            "}\n",
        ),
        (
            "",
            "  o.k = [o.x || 0, d == null ? 1 : 2];\n",
            "  return o.k[1];\n}\n",
        ),
    ] {
        let before = format!("{head}{before}");
        let edited = line.replace("==", "===");
        let reading = read_edit(&before, line, &edited, after, both_agree)?;
        assert_eq!(reading, weak(Some("d == undefined")), "{line}");
        let reading = read_edit(&before, line, &edited, after, told_apart)?;
        assert!(reading.exposed, "{line}: {reading:?}");
    }
    // The other way round, and with `!=`.
    for (old, new, check, missing) in [
        (
            "  r = d === null ? 1 : 2;\n",
            "  r = d == null ? 1 : 2;\n",
            "expect(isBlank(null)).toBe(1);",
            "d == undefined",
        ),
        (
            "  r = d != 0 ? 1 : 2;\n",
            "  r = d !== 0 ? 1 : 2;\n",
            "expect(isBlank(0)).toBe(2);",
            "d == \"0\"",
        ),
    ] {
        let reading = read_edit(head, old, new, "  return r;\n}\n", &[check])?;
        assert_eq!(reading, weak(Some(missing)), "{new}");
    }
    // A template that spells the comparison is no second one.
    let spelled = read_edit(
        "export function isBlank(d: any): any {\n",
        "  if (d == null) return `is d === null`;\n",
        "  if (d === null) return `is d === null`;\n",
        "  return 'b';\n}\n",
        told_apart_text,
    )?;
    assert!(spelled.exposed, "{spelled:?}");
    // No constant to name an input for: the returned value is read as before.
    let two_values = read_edit(
        "export function isBlank(a: any, b: any): any {\n",
        "  return a === b;\n",
        "  return a == b;\n",
        "}\n",
        &["expect(isBlank(1, '1')).toBe(false);"],
    )?;
    assert!(two_values.exposed, "{two_values:?}");
    let expression_body = read_edit(
        "",
        "export const isBlank = (d: any) => d == null;\n",
        "export const isBlank = (d: any) => d === null;\n",
        "",
        &["expect(isBlank(undefined)).toBe(false);"],
    )?;
    assert!(expression_body.exposed, "{expression_body:?}");
    // The arrow function ends before the `;` of its last line.
    let below = |body: &str, check: &str| {
        read_edit(
            "export const isBlank = (d?: any, e?: any) =>\n",
            &format!("  {body};\n"),
            &format!("  {};\n", body.replace("d == null", "d === null")),
            "",
            &[check],
        )
    };
    let reading = below("d == null", "expect(isBlank(undefined)).toBe(false);")?;
    assert!(reading.exposed, "{reading:?}");
    let reading = below("d == null", "expect(isBlank(null)).toBe(true);")?;
    assert_eq!(reading, weak(Some("d == undefined")));
    let reading = below(
        "d == null || d === ''",
        "expect(isBlank(undefined)).toBe(false);",
    )?;
    assert!(reading.exposed, "{reading:?}");
    // The function's text starts a line below its declaration.
    for (before, line, after, check) in [
        (
            "export const isBlank =\n",
            "  (d: any) => d == null;\n",
            "",
            "expect(isBlank(undefined)).toBe(false);",
        ),
        (
            "export const isBlank =\n  (d: any) => {\n",
            "    if (d == null) return 1;\n",
            "    return 2;\n  };\n",
            "expect(isBlank(undefined)).toBe(2);",
        ),
    ] {
        let edited = line.replace("==", "===");
        let reading = read_edit(before, line, &edited, after, &[check])?;
        assert!(reading.exposed, "{line}: {reading:?}");
    }
    let grouped = read_edit(
        "export function isBlank(d: any): any {\n  return (\n",
        "    d == null || d === ''\n",
        "    d === null || d === ''\n",
        "  );\n}\n",
        &["expect(isBlank(undefined)).toBe(false);"],
    )?;
    assert!(grouped.exposed, "{grouped:?}");
    let reading = below(
        "e || d == null",
        "expect(isBlank(undefined, true)).toBe(true);",
    )?;
    assert!(!reading.exposed, "{reading:?}");
    Ok(())
}

#[test]
fn an_assigned_equality_the_input_may_not_reach_earns_nothing() -> Result<(), String> {
    let head = "export function isBlank(d?: any, e?: any): any {\n  let r: any = 0;\n";
    let edit = "  r = d == null ? 1 : 2;\n";
    let tail = "  return r;\n}\n";
    // Both versions pass each of these.
    for (above, line, after, check) in [
        (
            "  d = 5;\n",
            edit,
            tail,
            "expect(isBlank(undefined)).toBe(2);",
        ),
        (
            "  (d as any) = 5;\n",
            edit,
            tail,
            "expect(isBlank(undefined)).toBe(2);",
        ),
        (
            "",
            "  r = e || d == null ? 1 : 2;\n",
            tail,
            "expect(isBlank(undefined, 1)).toBe(1);",
        ),
        (
            "",
            "  r = e ? d == null : 3;\n",
            tail,
            "expect(isBlank(undefined, 0)).toBe(3);",
        ),
        // An arrow in a comment does not make the rest a condition.
        (
            "",
            "  r = e && d == null; // => flag\n",
            tail,
            "expect(isBlank(undefined, false)).toBe(false);",
        ),
        (
            "  r = e ? 5 : 0;\n  r ||=\n",
            "    d == null ? 1 : 2;\n",
            tail,
            "expect(isBlank(undefined, true)).toBe(5);",
        ),
        (
            "  r = e && Boolean(\n",
            "    d == null\n",
            "  );\n  return r;\n}\n",
            "expect(isBlank(undefined, false)).toBe(false);",
        ),
        (
            "  return e && Boolean(\n",
            "    d == null\n",
            "  );\n}\n",
            "expect(isBlank(undefined, false)).toBe(false);",
        ),
        // The `if` is not the condition that the comparison stands in.
        (
            "",
            "  if (e) return e || d == null;\n",
            tail,
            "expect(isBlank(undefined, true)).toBe(true);",
        ),
        (
            "",
            "  return String(e?.f(d == null));\n",
            "}\n",
            "expect(isBlank(undefined)).toBe('undefined');",
        ),
        (
            "",
            "  [r = d == null] = [7];\n",
            tail,
            "expect(isBlank(undefined)).toBe(7);",
        ),
        (
            "",
            "  ({ r = d == null } = e);\n",
            tail,
            "expect(isBlank(undefined, { r: 7 })).toBe(7);",
        ),
        // `write` is declared below the template.
        (
            "  write();\n",
            "  return `${e.k == null}`;\n",
            "  function write() { e.k = 5; }\n}\n",
            "expect(isBlank(1, {})).toBe('false');",
        ),
        (
            "",
            "  return class K { p = d == null }.name;\n",
            "}\n",
            "expect(isBlank(undefined)).toBe('K');",
        ),
        // Nothing calls the inner function.
        (
            "  const o = {\n    get k() {\n",
            "      return d == null;\n",
            "    },\n  };\n  return o ? 1 : 2;\n}\n",
            "expect(isBlank(undefined)).toBe(1);",
        ),
        (
            "  const o = {\n    f() {\n",
            "      if (d == null) return 0;\n",
            "      return 1;\n    },\n  };\n  return o ? 1 : 2;\n}\n",
            "expect(isBlank(undefined)).toBe(1);",
        ),
        // The inner function's default is replaced by its call.
        (
            "",
            "  const g = (x = d == null ? 1 : 2) => x;\n",
            "  return g(7);\n}\n",
            "expect(isBlank(undefined)).toBe(7);",
        ),
        (
            "",
            "  return ((x = d == null ? 1 : 2) => x)(7);\n",
            "}\n",
            "expect(isBlank(undefined)).toBe(7);",
        ),
        // Two equalities changed, so no single input is named.
        (
            "",
            "  r = d == null ? 1 : e == null ? 2 : 3;\n",
            tail,
            "expect(isBlank(null, 3)).toBe(1);",
        ),
    ] {
        let edited = line.replace("==", "===");
        let reading = read_edit(&format!("{head}{above}"), line, &edited, after, &[check])?;
        assert!(!reading.exposed, "{above}{line}: {reading:?}");
        assert_eq!(reading.repair, None, "{above}{line}");
    }
    // A function on one line that writes the value first.
    let line =
        "export function isBlank(d?: any): any { d = 5; if (d == null) return 1; return 2; }\n";
    let reading = read_edit(
        "",
        line,
        &line.replace("==", "==="),
        "",
        &["expect(isBlank(undefined)).toBe(2);"],
    )?;
    assert!(!reading.exposed, "{reading:?}");
    Ok(())
}

/// The rule is for an edit of the operator alone.
#[test]
fn another_edit_of_an_assigned_value_keeps_its_reading() -> Result<(), String> {
    let head = "export function isBlank(d?: any): any {\n  let r: any = 0;\n";
    for (old, new, check) in [
        (
            "  r = d == null ? 1 : 2;\n",
            "  r = d === null ? 3 : 2;\n",
            "expect(isBlank(null)).toBe(3);",
        ),
        // `typeof` gives a string: both versions answer alike.
        (
            "  r = typeof d == 'string' ? 1 : 2;\n",
            "  r = typeof d === 'string' ? 1 : 2;\n",
            "expect(isBlank('a')).toBe(1);",
        ),
        (
            "  r = \"a == b\";\n",
            "  r = \"a === b\";\n",
            "expect(isBlank(1)).toBe('a === b');",
        ),
        (
            "  r = d > 3 ? 1 : 2;\n",
            "  r = d >= 3 ? 1 : 2;\n",
            "expect(isBlank(3)).toBe(1);",
        ),
    ] {
        let reading = read_edit(head, old, new, "  return r;\n}\n", &[check])?;
        assert!(reading.exposed, "{new}: {reading:?}");
    }
    Ok(())
}

#[test]
fn a_test_may_read_the_property_the_value_is_returned_in() -> Result<(), String> {
    let head = "export function isBlank(d?: any, e?: any): any {\n";
    let read = |before: &str, after: &str, checks: &[&str]| {
        read_edit(
            &format!("{head}{before}"),
            "    kind: d == null,\n",
            "    kind: d === null,\n",
            after,
            checks,
        )
    };
    let (literal, end) = ("  return {\n    other: 7,\n", "  };\n}\n");
    let (local, local_end) = (
        "  let r: any = {\n    other: 7,\n",
        "  };\n  return r;\n}\n",
    );
    for (before, after, checks) in [
        (
            literal,
            end,
            &["expect(isBlank(undefined).kind).toBe(false);"][..],
        ),
        (
            literal,
            end,
            &["expect(isBlank(undefined)?.kind).toBe(false);"],
        ),
        (
            literal,
            end,
            &[
                "const got = isBlank(undefined);",
                "expect(got.kind).toBe(false);",
            ],
        ),
        (
            local,
            local_end,
            &["expect(isBlank(undefined).kind).toBe(false);"],
        ),
        (
            local,
            local_end,
            &["expect(isBlank(undefined)).toEqual({ other: 7, kind: false });"],
        ),
        (
            "  return { kind: 7, a: {\n",
            "  } };\n}\n",
            &["expect(isBlank(undefined).a.kind).toBe(false);"],
        ),
        (
            "  const r = {\n",
            "  };\n  return { kind: 7, r };\n}\n",
            &["expect(isBlank(undefined).r.kind).toBe(false);"],
        ),
        (
            literal,
            end,
            &["expect(isBlank(undefined)['kind']).toBe(false);"],
        ),
        (
            "  return [7, {\n",
            "  }];\n}\n",
            &["expect(isBlank(undefined)[1].kind).toBe(false);"],
        ),
        (
            "  return { kind: {\n",
            "  } };\n}\n",
            &["expect(isBlank(undefined).kind.kind).toBe(false);"],
        ),
        (
            "  const r = {\n",
            "  };\n  if (e) return null;\n  return r;\n}\n",
            &["expect(isBlank(undefined).kind).toBe(false);"],
        ),
    ] {
        let reading = read(before, after, checks)?;
        assert!(reading.exposed, "{before}{checks:?}: {reading:?}");
    }
    for (before, after, checks) in [
        (
            literal,
            end,
            &["expect(isBlank(null).kind).toBe(true);"][..],
        ),
        // The input and the changed property are never in one assertion.
        (
            literal,
            end,
            &[
                "expect(isBlank(undefined).other).toBe(7);",
                "expect(isBlank(null).kind).toBe(true);",
            ],
        ),
        (
            literal,
            end,
            &[
                "const got = isBlank(undefined);",
                "expect(got.other).toBe(7);",
                "expect(isBlank(null).kind).toBe(true);",
            ],
        ),
        (
            literal,
            end,
            &["expect(isBlank(null, isBlank(undefined)).kind).toBe(true);"],
        ),
        (
            "  return { kind: 7, a: {\n",
            "  } };\n}\n",
            &["expect(isBlank(undefined).kind).toBe(7);"],
        ),
        (
            "  const r = {\n",
            "  };\n  return { kind: 7, r };\n}\n",
            &["expect(isBlank(undefined).kind).toBe(7);"],
        ),
        (
            "  const r = {\n",
            "  };\n  if (!e) return { kind: 7, r };\n  return r;\n}\n",
            &["expect(isBlank(undefined).kind).toBe(7);"],
        ),
        (
            "  const r = {\n",
            "  };\n  if (!e) return { kind: 7 };\n  return r;\n}\n",
            &["expect(isBlank(undefined).kind).toBe(7);"],
        ),
        (
            "  const r = {\n",
            "  };\n  const get = () => r;\n  return { kind: 7, get };\n}\n",
            &["expect(isBlank(undefined).kind).toBe(7);"],
        ),
    ] {
        let reading = read(before, after, checks)?;
        assert!(!reading.exposed, "{before}{checks:?}: {reading:?}");
    }
    // A `let` written again below its comparison.
    let reading = read_edit(
        &format!("{head}  let r =\n"),
        "    d == null ? 1 : 2;\n",
        "    d === null ? 1 : 2;\n",
        "  r = 7;\n  return r;\n}\n",
        &["expect(isBlank(undefined)).toBe(7);"],
    )?;
    assert!(!reading.exposed, "{reading:?}");
    let member = |line: &str, check: &str| {
        read_edit(
            &format!("{head}  const r: any = {{ other: 7 }};\n"),
            line,
            &line.replace("==", "==="),
            "  return r;\n}\n",
            &[check],
        )
    };
    let line = "  r.kind = d == null;\n";
    let reading = member(line, "expect(isBlank(undefined).kind).toBe(false);")?;
    assert!(reading.exposed, "{reading:?}");
    let reading = member(line, "expect(isBlank(undefined).other).toBe(7);")?;
    assert!(!reading.exposed, "{reading:?}");
    let line = "  r[1] = d == null;\n";
    let reading = member(line, "expect(isBlank(undefined)[1]).toBe(false);")?;
    assert!(reading.exposed, "{reading:?}");
    // Text has a length of its own.
    let reading = read_edit(
        &format!("{head}  const r: any = {{}};\n"),
        "  r.length = d == null ? 1 : 2;\n",
        "  r.length = d === null ? 1 : 2;\n",
        "  if (!e) return 'abc';\n  return r;\n}\n",
        &["expect(isBlank(undefined).length).toBe(3);"],
    )?;
    assert!(!reading.exposed, "{reading:?}");
    Ok(())
}
