//! Added `|| d` / `?? d` fallbacks (#15285 case 4).
//!
//! `x` -> `x || d` changes behavior only when `x` is falsy, `x ?? d` only
//! when it is nullish. An exact assertion on any other input passes on both
//! versions, so the finding reads `exposed` only when a related test's call
//! is seen to supply that input. Every case runs `ripr check`, the production
//! path, and every credited case has a withheld twin that differs only in the
//! argument.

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

/// The classification of one finding and its whole JSON text.
struct OwnerFinding {
    class: String,
    text: String,
}

/// Writes `files` plus a diff that changes line `line` of `owner_file` from
/// `old` to its current text, runs the check, and returns the finding whose
/// owner ends with `owner_name`.
fn owner_finding(
    label: &str,
    files: &[(&str, &str)],
    owner_file: &str,
    (line, old): (usize, &str),
    owner_name: &str,
) -> Result<OwnerFinding, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-added-fallback-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    let mut owner_source = None;
    for (path, contents) in files {
        write_file(root, path, contents)?;
        if *path == owner_file {
            owner_source = Some(*contents);
        }
    }
    let owner_source = owner_source.ok_or_else(|| format!("{label}: no owner file"))?;
    let lines: Vec<&str> = owner_source.lines().collect();
    let new = lines
        .get(line - 1)
        .ok_or_else(|| format!("{label}: owner file has no line {line}"))?;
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
            "diff --git a/{owner_file} b/{owner_file}\n--- a/{owner_file}\n+++ b/{owner_file}\n@@ -1,{count} +1,{count} @@\n{body}"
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
                .is_some_and(|owner| owner.ends_with(owner_name))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `{owner_name}` in {findings:?}"))?;
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("{label}: finding has no classification"))?
        .to_string();
    Ok(OwnerFinding {
        class,
        text: finding.to_string(),
    })
}

const HEADER: &str =
    "import { expect, test } from 'vitest';\nimport { OWNER } from '../src/lib';\n";

/// The finding for an owner whose `new_line` (line `line` of `owner`) was
/// `old_line`, under one test asserting `expect(<call>).<matcher>`.
fn finding(
    label: &str,
    name: &str,
    owner: &str,
    (line, old_line): (usize, &str),
    assertion: &str,
) -> Result<OwnerFinding, String> {
    let test = format!(
        "{}test('case', () => {{\n  {assertion}\n}});\n",
        HEADER.replace("OWNER", name)
    );
    owner_finding(
        label,
        &[("src/lib.ts", owner), ("tests/lib.test.ts", &test)],
        "src/lib.ts",
        (line, old_line),
        name,
    )
}

/// The values written in the test need not be the values compared by the
/// owner. Check the public finding, including its proposed missing input.
#[test]
fn predicate_boundary_guidance_follows_the_compared_input() -> Result<(), String> {
    const RECURSIVE: &str = "  return a > 1 ? a < 3 || f(a - 2) : false;";
    let cases = [
        ("recursive", RECURSIVE, "5", "a == 1", false, None),
        (
            "recursive-at-boundary",
            RECURSIVE,
            "1",
            "a == 1",
            false,
            Some("exposed"),
        ),
        (
            "far",
            "  return a > 1;",
            "5",
            "a == 1",
            true,
            Some("weakly_exposed"),
        ),
        (
            "continued-sum",
            "  return base +\n    a > 60;",
            "58, 2",
            "a == 60",
            false,
            None,
        ),
        (
            "sum-away-from-boundary",
            "  return base +\n    a > 60;",
            "60, 2",
            "a == 60",
            false,
            Some("weakly_exposed"),
        ),
        (
            "continued-conjunction",
            "  return base === 0 &&\n    a > 60;",
            "60",
            "a == 60",
            false,
            Some("exposed"),
        ),
    ];
    for (label, body, args, boundary, names_missing, expected_class) in cases {
        let owner = format!("export function f(a: number, base = 0): boolean {{\n{body}\n}}\n");
        let changed = body.lines().last().ok_or("missing comparison")?;
        let old = changed.replacen(" > ", " >= ", 1);
        let found = finding(
            label,
            "f",
            &owner,
            (1 + body.lines().count(), &old),
            &format!("expect(f({args})).toBe(true);"),
        )?;
        assert_eq!(
            found.text.contains(boundary),
            names_missing,
            "{label}: {}",
            found.text
        );
        if let Some(expected) = expected_class {
            assert_eq!(found.class, expected, "{label}: {}", found.text);
        }
    }
    Ok(())
}

/// An arrow function's captured source ends before the declaration's `;`, so
/// its last line is shorter than the file's. The comparison is still the whole
/// body and the boundary call still witnesses it.
#[test]
fn an_arrow_body_on_its_own_line_keeps_its_boundary() -> Result<(), String> {
    for (label, owner, line, old, args, expected) in [
        (
            "arrow-at-boundary",
            "export const f = (a: number): boolean =>\n  a > 60;\n",
            2,
            "  a >= 60;",
            "60",
            "exposed",
        ),
        (
            "arrow-far",
            "export const f = (a: number): boolean =>\n  a > 60;\n",
            2,
            "  a >= 60;",
            "90",
            "weakly_exposed",
        ),
        (
            "arrow-sum",
            "export const f = (a: number, base = 0): boolean =>\n  base +\n  a > 60;\n",
            3,
            "  a >= 60;",
            "58, 2",
            "exposed",
        ),
    ] {
        let found = finding(
            label,
            "f",
            owner,
            (line, old),
            &format!("expect(f({args})).toBe({});", args == "90"),
        )?;
        assert_eq!(found.class, expected, "{label}: {}", found.text);
        assert_eq!(
            found.text.contains("a == 60"),
            label == "arrow-far",
            "{label}: {}",
            found.text
        );
    }
    Ok(())
}

/// A method reaches itself through `this`, like a function through its name.
#[test]
fn a_method_calling_itself_through_this_is_recursion() -> Result<(), String> {
    for (label, inner, names_missing) in [
        ("method-recursion", "this.f(a - 2)", false),
        ("other-method", "this.flat(a - 2)", true),
    ] {
        let owner = format!(
            "export class Walk {{\n  flat(a: number): boolean {{\n    return a === 3;\n  }}\n  f(a: number): boolean {{\n    return a > 1 ? a < 3 || {inner} : false;\n  }}\n}}\n"
        );
        let old = format!("    return a >= 1 ? a < 3 || {inner} : false;");
        let test = "import { expect, test } from 'vitest';\nimport { Walk } from '../src/lib';\ntest('walks', () => {\n  expect(new Walk().f(5)).toBe(true);\n});\n";
        let found = owner_finding(
            label,
            &[("src/lib.ts", &owner), ("tests/lib.test.ts", test)],
            "src/lib.ts",
            (6, &old),
            "f",
        )?;
        assert_eq!(found.class, "weakly_exposed", "{label}: {}", found.text);
        assert_eq!(
            found.text.contains("a == 1"),
            names_missing,
            "{label}: {}",
            found.text
        );
    }
    Ok(())
}

/// A property that shares the owner's name is not a recursive call, so the
/// boundary input is still named.
#[test]
fn a_property_named_like_the_owner_is_not_recursion() -> Result<(), String> {
    let found = finding(
        "owner-named-property",
        "size",
        "export function size(a: number): boolean {\n  const o = { size: a };\n  return o.size > 60;\n}\n",
        (3, "  return o.size >= 60;"),
        "expect(size(100)).toBe(true);",
    )?;
    assert_eq!(found.class, "weakly_exposed", "{}", found.text);
    assert!(found.text.contains("o.size == 60"), "{}", found.text);
    Ok(())
}

/// Checks `(label, assertion, expected class)` rows and reports each miss.
fn assert_rows(
    name: &str,
    owner: &str,
    old: (usize, &str),
    operand: &str,
    rows: &[(&str, &str, &str)],
) -> Result<(), String> {
    let needle = format!("only differs when `{operand}` is");
    let mut misses = Vec::new();
    for (label, assertion, expected) in rows {
        let found = finding(label, name, owner, old, assertion)?;
        if found.class != *expected {
            misses.push(format!("{label}: expected {expected}, got {}", found.class));
        }
        // A withheld row names the input class; a credited row does not.
        if found.text.contains(&needle) != (*expected == "weakly_exposed") {
            misses.push(format!(
                "{label}: input-class limitation is on the wrong side"
            ));
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}

const PARSE: &str = "export function parse(qs: string): Record<string, string> {\n  const out: Record<string, string> = {};\n  for (const pair of qs.split('&')) {\n    const kv = pair.split('=');\n    out[kv[0]] = kv[1] || '';\n  }\n  return out;\n}\n";
const PARSE_OLD: (usize, &str) = (5, "    out[kv[0]] = kv[1];");

#[test]
fn the_issue_shape_reads_weak_for_both_the_populated_and_the_missing_slot_test()
-> Result<(), String> {
    // `kv` is a local derived from the argument, so no call is read as
    // leaving `kv[1]` empty: the populated-pair test (passes on both
    // versions) and the missing-slot test (a real discriminator the analyzer
    // cannot trace) both stay below `exposed`.
    assert_rows(
        "parse",
        PARSE,
        PARSE_OLD,
        "kv[1]",
        &[
            (
                "populated-pair",
                "expect(parse('a=1&b=2')).toEqual({ a: '1', b: '2' });",
                "weakly_exposed",
            ),
            (
                "missing-slot",
                "expect(parse('a')).toEqual({ a: '' });",
                "weakly_exposed",
            ),
        ],
    )
}

#[test]
fn a_removed_fallback_is_the_same_input_class() -> Result<(), String> {
    let owner = PARSE.replace("kv[1] || ''", "kv[1]");
    assert_rows(
        "parse",
        &owner,
        (5, "    out[kv[0]] = kv[1] || '';"),
        "kv[1]",
        &[(
            "removed-populated-pair",
            "expect(parse('a=1&b=2')).toEqual({ a: '1', b: '2' });",
            "weakly_exposed",
        )],
    )
}

fn label_owner(signature: &str, operator: &str) -> String {
    format!("export function label({signature}): string {{\n  return name {operator} 'anon';\n}}\n")
}
const LABEL_OLD: (usize, &str) = (2, "  return name;");

#[test]
fn an_or_fallback_on_a_parameter_needs_a_falsy_or_null_argument() -> Result<(), String> {
    assert_rows(
        "label",
        &label_owner("name?: string | null", "||"),
        LABEL_OLD,
        "name",
        &[
            ("or-empty", "expect(label('')).toBe('anon');", "exposed"),
            ("or-null", "expect(label(null)).toBe('anon');", "exposed"),
            (
                "or-string",
                "expect(label('bob')).toBe('bob');",
                "weakly_exposed",
            ),
            (
                "or-variable",
                "expect(label(who)).toBe('bob');",
                "weakly_exposed",
            ),
            // Read by running the call on both versions (#22621).
            ("or-omitted", "expect(label()).toBe('anon');", "exposed"),
            (
                "or-undefined",
                "expect(label(undefined)).toBe('anon');",
                "exposed",
            ),
        ],
    )
}

#[test]
fn a_nullish_fallback_on_a_parameter_needs_a_null_argument() -> Result<(), String> {
    assert_rows(
        "label",
        &label_owner("name?: string | null", "??"),
        LABEL_OLD,
        "name",
        &[
            (
                "nullish-null",
                "expect(label(null)).toBe('anon');",
                "exposed",
            ),
            // `''` is not nullish: `name ?? 'anon'` still returns it.
            (
                "nullish-empty",
                "expect(label('')).toBe('');",
                "weakly_exposed",
            ),
            (
                "nullish-string",
                "expect(label('bob')).toBe('bob');",
                "weakly_exposed",
            ),
        ],
    )
}

#[test]
fn a_defaulted_parameter_absorbs_an_omitted_argument() -> Result<(), String> {
    // `label()` returns the default `'x'` on both versions.
    assert_rows(
        "label",
        &label_owner("name: string = 'x'", "||"),
        LABEL_OLD,
        "name",
        &[
            (
                "default-omitted",
                "expect(label()).toBe('x');",
                "weakly_exposed",
            ),
            (
                "default-undefined",
                "expect(label(undefined)).toBe('x');",
                "weakly_exposed",
            ),
            (
                "default-empty",
                "expect(label('')).toBe('anon');",
                "exposed",
            ),
        ],
    )
}

#[test]
fn a_fallback_on_a_field_reads_the_object_literal_argument() -> Result<(), String> {
    let owner = "export function title(opts: { name?: string; id?: number }): string {\n  return opts.name || 'untitled';\n}\n";
    assert_rows(
        "title",
        owner,
        (2, "  return opts.name;"),
        "opts.name",
        &[
            (
                "field-absent",
                "expect(title({})).toBe('untitled');",
                "exposed",
            ),
            (
                "field-other-key",
                "expect(title({ id: 1 })).toBe('untitled');",
                "exposed",
            ),
            (
                "field-empty",
                "expect(title({ name: '' })).toBe('untitled');",
                "exposed",
            ),
            (
                "field-present",
                "expect(title({ name: 'a' })).toBe('a');",
                "weakly_exposed",
            ),
            // A spread may carry the field.
            (
                "field-spread",
                "expect(title({ ...base })).toBe('a');",
                "weakly_exposed",
            ),
        ],
    )
}

#[test]
fn a_fallback_on_a_computed_operand_is_never_read_as_supplied() -> Result<(), String> {
    // The argument is empty, the operand is not: both versions return `'-'`.
    let owner =
        "export function pick(a: string, b: string): string {\n  return a.concat('-') || b;\n}\n";
    assert_rows(
        "pick",
        owner,
        (2, "  return a.concat('-');"),
        "a.concat('-')",
        &[(
            "computed-operand",
            "expect(pick('', 'z')).toBe('-');",
            "weakly_exposed",
        )],
    )
}

#[test]
fn a_fallback_inside_a_conditional_or_object_literal_is_still_detected() -> Result<(), String> {
    // The default ends at a ternary `:` or a closing brace, and the padding
    // before it stays with the line. A ternary arm is also a predicate
    // probe, which the boundary witness keeps below `exposed` on its own, so
    // only the detection (the named operand) is checked there.
    let arm = "export function label(flag: boolean, name: string): string {\n  return flag ? name || 'anon' : 'other';\n}\n";
    assert_rows(
        "label",
        arm,
        (2, "  return flag ? name : 'other';"),
        "name",
        &[(
            "arm-string",
            "expect(label(true, 'bob')).toBe('bob');",
            "weakly_exposed",
        )],
    )?;
    let object = "export function wrap(name: string): { name: string } {\n  return { name: name || 'anon' };\n}\n";
    assert_rows(
        "wrap",
        object,
        (2, "  return { name: name };"),
        "name",
        &[
            (
                "object-string",
                "expect(wrap('Bob')).toEqual({ name: 'Bob' });",
                "weakly_exposed",
            ),
            (
                "object-empty",
                "expect(wrap('')).toEqual({ name: 'anon' });",
                "exposed",
            ),
        ],
    )
}

#[test]
fn a_ternary_around_the_fallback_is_not_a_fallback_only_edit() -> Result<(), String> {
    // `(name || 'anon') ? 'present' : 'missing'` also differs for a truthy
    // name, so the input-class limitation must not withhold the credit.
    let owner = "export function label(name: string): string {\n  return name || 'anon' ? 'present' : 'missing';\n}\n";
    let found = finding(
        "ternary-wrap",
        "label",
        owner,
        (2, "  return name;"),
        "expect(label('Bob')).toBe('present');",
    )?;
    if found.text.contains("only differs when `name` is") {
        return Err(format!(
            "ternary-wrap: read as a fallback-only edit: {}",
            found.text
        ));
    }
    Ok(())
}

#[test]
fn a_concise_arrow_owner_reads_its_own_parameter() -> Result<(), String> {
    assert_rows(
        "label",
        "export const label = (name: string) => name || 'anon';\n",
        (1, "export const label = (name: string) => name;"),
        "name",
        &[
            ("arrow-empty", "expect(label('')).toBe('anon');", "exposed"),
            (
                "arrow-string",
                "expect(label('bob')).toBe('bob');",
                "weakly_exposed",
            ),
        ],
    )?;
    assert_rows(
        "title",
        "export const title = (opts: { name?: string }): string => opts.name || 'untitled';\n",
        (
            1,
            "export const title = (opts: { name?: string }): string => opts.name;",
        ),
        "opts.name",
        &[
            (
                "arrow-field-absent",
                "expect(title({})).toBe('untitled');",
                "exposed",
            ),
            (
                "arrow-field-present",
                "expect(title({ name: 'a' })).toBe('a');",
                "weakly_exposed",
            ),
        ],
    )
}

#[test]
fn a_nested_callback_parameter_is_not_the_owner_parameter() -> Result<(), String> {
    // The inner `name` shadows the owner's: `label('')` does not reach it.
    let owner = "export function label(name: string, xs: string[]): string[] {\n  return xs.map((name) => name || 'anon');\n}\n";
    assert_rows(
        "label",
        owner,
        (2, "  return xs.map((name) => name);"),
        "name",
        &[(
            "callback-shadow",
            "expect(label('', ['a'])).toEqual(['a']);",
            "weakly_exposed",
        )],
    )
}

#[test]
fn a_callback_fallback_names_the_arrow_body_operand() -> Result<(), String> {
    // #17028: the limitation names the value the fallback tests (`i.name`),
    // not the callback's arrow head (`(i) => i.name`). The class stays
    // `weakly_exposed`: no owner argument reaches the callback parameter.
    let owner = "export function names(items: { name?: string }[]): string[] {\n  return items.map((i) => i.name || 'none');\n}\n";
    assert_rows(
        "names",
        owner,
        (2, "  return items.map((i) => i.name);"),
        "i.name",
        &[(
            "callback-field",
            "expect(names([{ name: 'a' }])).toEqual(['a']);",
            "weakly_exposed",
        )],
    )?;
    let found = finding(
        "callback-field-head",
        "names",
        owner,
        (2, "  return items.map((i) => i.name);"),
        "expect(names([{}])).toEqual(['none']);",
    )?;
    if found.text.contains("`(i) => i.name`") {
        return Err(format!(
            "callback-field-head: limitation still prints the arrow head: {}",
            found.text
        ));
    }
    Ok(())
}

#[test]
fn a_dynamic_subscript_or_reassigned_operand_is_never_read_as_supplied() -> Result<(), String> {
    let dynamic = "export function get(opts: Record<string, string>, key: string): string {\n  return opts[key] || 'none';\n}\n";
    assert_rows(
        "get",
        dynamic,
        (2, "  return opts[key];"),
        "opts[key]",
        &[(
            "dynamic-key",
            "expect(get({ key: '', name: 'a' }, 'name')).toBe('a');",
            "weakly_exposed",
        )],
    )?;
    // The argument is empty, the reassigned operand is not.
    let reassigned = "export function label(name: string): string {\n  name = 'n' + name;\n  return name || 'anon';\n}\n";
    assert_rows(
        "label",
        reassigned,
        (3, "  return name;"),
        "name",
        &[(
            "reassigned-empty",
            "expect(label('')).toBe('n');",
            "weakly_exposed",
        )],
    )
}

#[test]
fn spreads_computed_keys_and_accessors_are_unreadable_literals() -> Result<(), String> {
    let pick =
        "export function pick(parts: string[]): string {\n  return parts[1] || 'default';\n}\n";
    assert_rows(
        "pick",
        pick,
        (2, "  return parts[1];"),
        "parts[1]",
        &[
            (
                "position-short",
                "expect(pick(['a'])).toBe('default');",
                "exposed",
            ),
            (
                "position-empty",
                "expect(pick(['a', ''])).toBe('default');",
                "exposed",
            ),
            (
                "position-after-spread",
                "expect(pick([...['a', 'b'], ''])).toBe('b');",
                "weakly_exposed",
            ),
            (
                "position-commented-spread",
                "expect(pick([/* c */ ...['a', 'b'], ''])).toBe('b');",
                "weakly_exposed",
            ),
        ],
    )?;
    let title = "export function title(opts: { name?: string }): string {\n  return opts.name || 'untitled';\n}\n";
    assert_rows(
        "title",
        title,
        (2, "  return opts.name;"),
        "opts.name",
        &[
            (
                "computed-override",
                "expect(title({ name: '', ['na' + 'me']: 'Bob' })).toBe('Bob');",
                "weakly_exposed",
            ),
            (
                "getter",
                "expect(title({ get name() { return 'Bob'; } })).toBe('Bob');",
                "weakly_exposed",
            ),
            // The prototype supplies `name`: `Bob` on both versions.
            (
                "proto-entry",
                "expect(title({ __proto__: { name: 'Bob' } })).toBe('Bob');",
                "weakly_exposed",
            ),
            (
                "quoted-proto-entry",
                "expect(title({ '__proto__': { name: 'Bob' } })).toBe('Bob');",
                "weakly_exposed",
            ),
            // Escaped keys spell `name` and `__proto__` without their text.
            (
                "escaped-own-key",
                r"expect(title({ 'na\u006de': 'Bob' })).toBe('Bob');",
                "weakly_exposed",
            ),
            (
                "escaped-proto-key",
                r"expect(title({ '__pr\u006fto__': { name: 'Bob' } })).toBe('Bob');",
                "weakly_exposed",
            ),
            // A comment before an own key keeps `name` present.
            (
                "commented-own-key",
                "expect(title({ /* note */ name: 'Bob' })).toBe('Bob');",
                "weakly_exposed",
            ),
            (
                "line-commented-own-key",
                "expect(title({ // note\n name: 'Bob' })).toBe('Bob');",
                "weakly_exposed",
            ),
            // Controls: an own empty value and a plain missing key still read.
            (
                "own-empty",
                "expect(title({ name: '' })).toBe('untitled');",
                "exposed",
            ),
            (
                "own-missing",
                "expect(title({})).toBe('untitled');",
                "exposed",
            ),
        ],
    )?;
    // `{}` inherits a non-null `constructor`; a fallback on it never fires.
    let inherited = "export function make(opts: { constructor?: unknown }): unknown {\n  return opts.constructor ?? 'none';\n}\n";
    assert_rows(
        "make",
        inherited,
        (2, "  return opts.constructor;"),
        "opts.constructor",
        &[(
            "inherited-member",
            "expect(make({})).toBe(Object);",
            "weakly_exposed",
        )],
    )
}

#[test]
fn a_later_shorthand_or_method_overrides_the_field() -> Result<(), String> {
    let title = "export function title(opts: { name?: unknown }): unknown {\n  return opts.name || 'untitled';\n}\n";
    assert_rows(
        "title",
        title,
        (2, "  return opts.name;"),
        "opts.name",
        &[
            (
                "own-null",
                "expect(title({ name: null })).toBe('untitled');",
                "exposed",
            ),
            // The later method wins, so both versions return it and this
            // assertion fails on both: it cannot tell them apart.
            (
                "method-override",
                "expect(title({ name: null, name() {} })).toBe('untitled');",
                "weakly_exposed",
            ),
            (
                "shorthand-override",
                "expect(title({ name: null, name })).toBe(name);",
                "weakly_exposed",
            ),
        ],
    )
}

#[test]
fn a_non_ascii_arrow_default_is_read_without_panicking() -> Result<(), String> {
    for (label, default) in [("utf8-default", "éééé"), ("ascii-default", "eeee")] {
        assert_rows(
            "label",
            &format!("export const label = (name = \"{default}\") => name || 'anon';\n"),
            (
                1,
                &format!("export const label = (name = \"{default}\") => name;"),
            ),
            "name",
            &[(label, "expect(label(null)).toBe('anon');", "exposed")],
        )?;
    }
    Ok(())
}

#[test]
fn a_member_or_destructuring_write_unbinds_the_argument() -> Result<(), String> {
    let member = "export function title(opts: { name?: string }): string {\n  opts.name = 'Bob';\n  return opts.name || 'untitled';\n}\n";
    assert_rows(
        "title",
        member,
        (3, "  return opts.name;"),
        "opts.name",
        &[(
            "member-write",
            "expect(title({})).toBe('Bob');",
            "weakly_exposed",
        )],
    )?;
    for (label, write) in [
        ("array-pattern-write", "  [name] = ['Bob'];"),
        ("object-pattern-write", "  ({ name } = { name: 'Bob' });"),
        ("grouped-write", "  (name = 'Bob');"),
        ("nested-array-pattern-write", "  [[name]] = [['Bob']];"),
        (
            "nested-object-pattern-write",
            "  ({ a: [name] } = { a: ['Bob'] });",
        ),
        ("parenthesized-pattern-target", "  [(name)] = ['Bob'];"),
    ] {
        let owner = format!(
            "export function label(name: string | null): string {{\n{write}\n  return name || 'anon';\n}}\n"
        );
        assert_rows(
            "label",
            &owner,
            (3, "  return name;"),
            "name",
            &[(label, "expect(label(null)).toBe('Bob');", "weakly_exposed")],
        )?;
    }
    Ok(())
}

#[test]
fn a_bare_arrow_parameter_is_read_and_its_body_writes_are_seen() -> Result<(), String> {
    assert_rows(
        "label",
        "export const label = name => name || 'anon';\n",
        (1, "export const label = name => name;"),
        "name",
        &[(
            "bare-arrow-null",
            "expect(label(null)).toBe('anon');",
            "exposed",
        )],
    )?;
    let written =
        "export const label = name => {\n  (name = 'Bob');\n  return name || 'anon';\n};\n";
    assert_rows(
        "label",
        written,
        (3, "  return name;"),
        "name",
        &[(
            "bare-arrow-grouped-write",
            "expect(label(null)).toBe('Bob');",
            "weakly_exposed",
        )],
    )
}

#[test]
fn a_renamed_destructured_field_or_block_callback_is_not_the_argument() -> Result<(), String> {
    let renamed = "export function label({ input: name }: { input: string | null }): string {\n  return name || 'anon';\n}\n";
    assert_rows(
        "label",
        renamed,
        (2, "  return name;"),
        "name",
        &[(
            "renamed-destructure",
            "expect(label({ input: 'Bob', name: null })).toBe('Bob');",
            "weakly_exposed",
        )],
    )?;
    let callback = "export function label(name: string | null, xs: string[]): string[] {\n  return xs.map((name) => { return name || 'anon'; });\n}\n";
    assert_rows(
        "label",
        callback,
        (2, "  return xs.map((name) => { return name; });"),
        "name",
        &[(
            "block-callback-shadow",
            "expect(label(null, ['Bob'])).toEqual(['Bob']);",
            "weakly_exposed",
        )],
    )
}

#[test]
fn template_literals_and_numeric_key_spellings_are_not_read_as_witnesses() -> Result<(), String> {
    // A nested template's commas would split into fake entries.
    assert_rows(
        "pick",
        "export function pick(parts: (string | null)[]): string {\n  return parts[1] || 'none';\n}\n",
        (2, "  return parts[1];"),
        "parts[1]",
        &[
            (
                "nested-template-entry",
                "expect(pick([`${`a, null, b`}`, 'Bob'])).toBe('Bob');",
                "weakly_exposed",
            ),
            (
                "position-null",
                "expect(pick(['A', null])).toBe('none');",
                "exposed",
            ),
        ],
    )?;
    // `0x10` defines the key `16`, so the field is present, not absent.
    assert_rows(
        "pick",
        "export function pick(opts: Record<string, string | null>): string {\n  return opts['16'] || 'none';\n}\n",
        (2, "  return opts['16'];"),
        "opts['16']",
        &[
            (
                "hex-key",
                "expect(pick({ 0x10: 'Bob' })).toBe('Bob');",
                "weakly_exposed",
            ),
            (
                "quoted-key-null",
                "expect(pick({ '16': null })).toBe('none');",
                "exposed",
            ),
            (
                "key-absent",
                "expect(pick({ a: 'x' })).toBe('none');",
                "exposed",
            ),
        ],
    )?;
    // `NaN` counts while the test file does not bind that name (#22621).
    assert_rows(
        "value",
        "export function value(opts: { n?: number }): number {\n  return opts.n || 99;\n}\n",
        (2, "  return opts.n;"),
        "opts.n",
        &[
            (
                "nan-field",
                "expect(value({ n: NaN })).toBe(99);",
                "exposed",
            ),
            ("zero-field", "expect(value({ n: 0 })).toBe(99);", "exposed"),
        ],
    )
}

#[test]
fn parenthesized_spaced_and_parameter_default_writes_unbind_the_argument() -> Result<(), String> {
    for (label, write) in [
        ("parenthesized-target", "  (name) = 'Bob';"),
        ("read-only-group", "  (name);"),
    ] {
        let expected = if label == "read-only-group" {
            "exposed"
        } else {
            "weakly_exposed"
        };
        let owner = format!(
            "export function label(name: string | null): string {{\n{write}\n  return name || 'anon';\n}}\n"
        );
        assert_rows(
            "label",
            &owner,
            (3, "  return name;"),
            "name",
            &[(label, "expect(label(null)).toBe('anon');", expected)],
        )?;
    }
    for (label, write) in [
        ("spaced-member-write", "  opts. name = 'Bob';"),
        ("commented-member-write", "  opts./* note */name = 'Bob';"),
    ] {
        let owner = format!(
            "export function title(opts: {{ name?: string }}): string {{\n{write}\n  return opts.name || 'untitled';\n}}\n"
        );
        assert_rows(
            "title",
            &owner,
            (3, "  return opts.name;"),
            "opts.name",
            &[(label, "expect(title({})).toBe('Bob');", "weakly_exposed")],
        )?;
    }
    for (label, signature, expected) in [
        (
            "default-writes-operand",
            "name: string | null, other = (name = 'Bob')",
            "weakly_exposed",
        ),
        (
            "default-chain-writes-operand",
            "{ name, other = name = 'Bob' }: { name: string | null; other?: string }",
            "weakly_exposed",
        ),
        (
            "conditional-default-writes-operand",
            "{ name, other = false ? 'skip' : name = 'Bob' }: { name: string | null; other?: string }",
            "weakly_exposed",
        ),
        (
            "arrow-body-default-writes-operand",
            "name: string | null, other = () => { name = 'Bob' }",
            "exposed",
        ),
        (
            "array-default-writes-operand",
            "{ name, other = [name = 'Bob'] }: { name: string | null; other?: string[] }",
            "weakly_exposed",
        ),
        (
            "own-default-only",
            "name: string | null = 'x', other = 'y'",
            "exposed",
        ),
    ] {
        let owner = format!(
            "export function label({signature}): string {{\n  return name || 'anon';\n}}\n"
        );
        // A default that runs leaves 'Bob' on both versions; the arrow body
        // never runs here, which running the call shows (#22621).
        let result = if matches!(
            label,
            "arrow-body-default-writes-operand" | "own-default-only"
        ) {
            "anon"
        } else {
            "Bob"
        };
        let argument = if signature.starts_with('{') {
            "{ name: null }"
        } else {
            "null"
        };
        let call = format!("expect(label({argument})).toBe('{result}');");
        let call = call.as_str();
        assert_rows(
            "label",
            &owner,
            (2, "  return name;"),
            "name",
            &[(label, call, expected)],
        )?;
    }
    Ok(())
}

#[test]
fn the_advice_names_only_inputs_that_change_the_result() -> Result<(), String> {
    // `kv[1] || ''`: an empty `kv[1]` stores '' on both versions, so the
    // advice does not suggest one, and it does not claim the tested
    // assertion passes on both versions.
    let parse = finding(
        "advice-parse",
        "parse",
        PARSE,
        PARSE_OLD,
        "expect(parse('a=1&b=2')).toEqual({ a: '1', b: '2' });",
    )?;
    let mut misses = Vec::new();
    for needle in ["leaves `kv[1]` missing, 0, or false", "not established"] {
        if !parse.text.contains(needle) {
            misses.push(format!("parse advice lacks `{needle}`"));
        }
    }
    for needle in ["passes on both versions", "missing, empty"] {
        if parse.text.contains(needle) {
            misses.push(format!("parse advice still has `{needle}`"));
        }
    }
    // An owner that overwrites the field gets no input advice at all.
    let rebound = finding(
        "advice-rebound",
        "title",
        "export function title(opts: { name?: string }): string {\n  opts.name = 'Bob';\n  return opts.name || 'untitled';\n}\n",
        (3, "  return opts.name;"),
        "expect(title({})).toBe('Bob');",
    )?;
    if !rebound
        .text
        .contains("writes or rebinds `opts.name` before the fallback reads it")
    {
        misses.push("rebound advice does not name the write".to_string());
    }
    if rebound.text.contains("Add a call") {
        misses.push("rebound advice still suggests a call".to_string());
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}

#[test]
fn a_bare_arrow_owner_that_reassigns_its_parameter_after_a_call_is_withheld() -> Result<(), String>
{
    // `name.trim()` puts a call parenthesis pair before the body's `return`;
    // the reassignment scan must still find the bare parameter and see the
    // write, so `label('')` is not read as reaching the fallback.
    let owner = "export const label = name => {\n  name = name.trim() || 'pre';\n  return name || 'anon';\n};\n";
    assert_rows(
        "label",
        owner,
        (3, "  return name;"),
        "name",
        &[(
            "bare-arrow-call-then-write",
            "expect(label('')).toBe('pre');",
            "weakly_exposed",
        )],
    )
}

#[test]
fn a_nested_callback_spelled_like_the_owner_arrow_is_not_the_owner_parameter() -> Result<(), String>
{
    let owner = "export const label = (name) => ['a'].map((name) => name || 'd');\n";
    assert_rows(
        "label",
        owner,
        (
            1,
            "export const label = (name) => ['a'].map((name) => name);",
        ),
        "name",
        &[(
            "same-spelled-callback",
            "expect(label('')).toEqual(['a']);",
            "weakly_exposed",
        )],
    )
}

#[test]
fn a_field_written_with_a_fallback_before_the_fallback_unbinds_the_argument() -> Result<(), String>
{
    let owner = "export function title(opts: { name?: string }): string {\n  opts.name = opts.name || 'pre';\n  return opts.name || 'untitled';\n}\n";
    assert_rows(
        "title",
        owner,
        (3, "  return opts.name;"),
        "opts.name",
        &[(
            "field-fallback-write",
            "expect(title({})).toBe('pre');",
            "weakly_exposed",
        )],
    )
}

#[test]
fn a_fallback_behind_a_short_circuit_guard_is_not_witnessed_by_the_operand_alone()
-> Result<(), String> {
    // `a && (b || 'd')` never evaluates the fallback when `a` is falsy, so an
    // empty `b` beside a falsy guard does not discriminate the edit. Beside a
    // truthy one, running the call on both versions does (#22621).
    let owner = "export function pick(a: boolean, b: string): string | boolean {\n  return a && (b || 'd');\n}\n";
    assert_rows(
        "pick",
        owner,
        (2, "  return a && (b);"),
        "b",
        &[
            (
                "guard-falsy",
                "expect(pick(false, '')).toBe(false);",
                "weakly_exposed",
            ),
            (
                "guard-truthy",
                "expect(pick(true, '')).toBe('d');",
                "exposed",
            ),
        ],
    )
}

#[test]
fn a_bare_undefined_is_a_witness_unless_the_test_shadows_it() -> Result<(), String> {
    let owner = "export function title(opts: { name?: string }): string {\n  return opts.name || 'untitled';\n}\n";
    assert_rows(
        "title",
        owner,
        (2, "  return opts.name;"),
        "opts.name",
        &[
            (
                "undefined-field",
                "expect(title({ name: undefined })).toBe('untitled');",
                "exposed",
            ),
            (
                "shadowed-undefined-field",
                "const undefined = 'untitled'; expect(title({ name: undefined })).toBe('untitled');",
                "weakly_exposed",
            ),
            (
                "void-zero-field",
                "expect(title({ name: void 0 })).toBe('untitled');",
                "exposed",
            ),
        ],
    )
}

/// Run the separator replacement through the production CLI, including test
/// extraction and row substitution, using the same fixture as the other input classes.
fn join_separator_class(join: &str, registration: &str) -> Result<String, String> {
    let line = format!("  return words.join({join});");
    let owner = format!(
        "export function joinWords(words: string[], joiner?: string): string {{\n{line}\n}}\n"
    );
    let test = format!(
        "import {{ it, expect }} from 'vitest';\nimport {{ joinWords }} from '../src/lib';\n{registration}\n"
    );
    let result = owner_finding(
        "join-separator",
        &[("src/lib.ts", &owner), ("tests/lib.test.ts", &test)],
        "src/lib.ts",
        (2, &line.replace("'_'", "'-'")),
        "joinWords",
    )?;
    Ok(result.class)
}

#[test]
fn join_separator_must_appear_in_the_asserted_call_result() -> Result<(), String> {
    for (join, args, expected, class_wanted) in [
        ("joiner ?? '_'", "['a']", "'a'", "weakly_exposed"),
        ("joiner ?? '_'", "['a','b'], '+'", "'a+b'", "weakly_exposed"),
        ("joiner ?? '_'", "['a','b']", "'other'", "weakly_exposed"),
        ("joiner ?? '_'", "['a','b']", "'a-b'", "exposed"),
        ("joiner ?? '_'", "['a','b'], null", "'a_b'", "exposed"),
        ("'_'", "[]", "''", "weakly_exposed"),
        ("'_'", "['a','b']", "'a-b'", "exposed"),
    ] {
        let registration =
            format!("it('joins', () => {{ expect(joinWords({args})).toBe({expected}); }});");
        assert_eq!(
            join_separator_class(join, &registration)?,
            class_wanted,
            "{registration}"
        );
    }
    Ok(())
}

#[test]
fn join_separator_undefined_only_selects_the_fallback_when_unshadowed() -> Result<(), String> {
    let call = "expect(joinWords(['a','b'], undefined)).toBe('a-b');";
    let registration = format!("it('joins', () => {{ {call} }});");
    assert_eq!(
        join_separator_class("joiner ?? '_'", &registration)?,
        "exposed"
    );
    for shadowed in [
        format!("it('joins', () => {{ const undefined = '+'; {call} }});"),
        format!("const undefined = '+';\n{registration}"),
    ] {
        assert_eq!(
            join_separator_class("joiner ?? '_'", &shadowed)?,
            "weakly_exposed"
        );
    }
    Ok(())
}

#[test]
fn join_separator_tuple_rows_supply_the_array_separator_and_expected_value_together()
-> Result<(), String> {
    for (rows, wanted) in [
        ("[[['a'],'a'],[[],'']]", "weakly_exposed"),
        ("[[['a'],'a'],[['foo','bar'],'foo-bar']]", "exposed"),
        ("[[['a'],'foo-bar'],[['foo','bar'],'a']]", "weakly_exposed"),
    ] {
        let registration = format!(
            "it.each({rows})('joins', (words, expected) => {{ expect(joinWords(words)).toBe(expected); }});"
        );
        assert_eq!(
            join_separator_class("joiner ?? '_'", &registration)?,
            wanted,
            "{registration}"
        );
    }
    let split = "it.each([[['a'],null,'a'],[['a','b'],'+','a+b']])('joins', (words, sep, expected) => { expect(joinWords(words, sep)).toBe(expected); });";
    assert_eq!(
        join_separator_class("joiner ?? '_'", split)?,
        "weakly_exposed"
    );
    Ok(())
}

/// A function handed to Angular's `assertInInjectionContext(..)` is only read
/// for its name, and a returned function may be declared under the same name
/// (Hono): neither calls the owner, so the missing boundary is named (#20486).
/// The same shapes with a call of the name keep the recursive reading.
#[test]
fn a_mention_that_runs_nothing_is_not_recursion() -> Result<(), String> {
    const ANGULAR: &str = "import { assertInInjectionContext } from '@angular/core';\n";
    const RENAMED: &str =
        "import { assertInInjectionContext as inContext } from '@angular/core';\n";
    const OWN: &str = "import { assertInInjectionContext } from './own';\n";
    const RUN: &str = "return size > 10 ? 2 : 1;";
    let plain = |first: &str| {
        format!("export function charge(size: number): number {{\n  {first}\n  {RUN}\n}}\n")
    };
    let returned = |name: &str, first: &str| {
        format!(
            "export function charge(rate: number) {{\n  return function {name}(size: number): number {{\n    {first}\n    {RUN}\n  }};\n}}\n"
        )
    };
    // (label, imports, owner, the call the test checks, read as recursion)
    let cases = [
        (
            "angular",
            ANGULAR,
            plain("assertInInjectionContext(charge);"),
            "charge(5)",
            false,
        ),
        (
            "angular-renamed",
            RENAMED,
            plain("inContext(charge);"),
            "charge(5)",
            false,
        ),
        (
            "angular-and-call",
            ANGULAR,
            plain("assertInInjectionContext(charge); if (size < 0) charge(-size);"),
            "charge(5)",
            true,
        ),
        (
            "angular-called",
            ANGULAR,
            plain("assertInInjectionContext(charge(1));"),
            "charge(5)",
            true,
        ),
        (
            "own-function",
            OWN,
            plain("assertInInjectionContext(charge);"),
            "charge(5)",
            true,
        ),
        (
            "member",
            ANGULAR,
            plain("own.assertInInjectionContext(charge);"),
            "charge(5)",
            true,
        ),
        (
            "returned",
            "",
            returned("charge", "note(size);"),
            "charge(1)(5)",
            false,
        ),
        (
            "returned-and-call",
            "",
            returned("charge", "if (size < 0) charge(-size);"),
            "charge(1)(5)",
            true,
        ),
    ];
    for (label, imports, body, call, recursion) in cases {
        let owner = format!("{imports}{body}");
        let line = owner
            .lines()
            .position(|line| line.trim() == RUN)
            .ok_or("missing comparison")?;
        let old = owner
            .lines()
            .nth(line)
            .ok_or("missing comparison")?
            .replacen('>', ">=", 1);
        let test = format!(
            "import {{ expect, test }} from 'vitest';\nimport {{ charge }} from '../src/lib';\ntest('charge', () => {{\n  expect({call}).toBe(1);\n}});\n"
        );
        let found = owner_finding(
            label,
            &[("src/lib.ts", &owner), ("tests/lib.test.ts", &test)],
            "src/lib.ts",
            (line + 1, &old),
            "charge",
        )?;
        assert_eq!(found.class, "weakly_exposed", "{label}: {}", found.text);
        assert_eq!(
            found.text.contains("refers to its own name"),
            recursion,
            "{label}: {}",
            found.text
        );
    }
    Ok(())
}

/// `function minLength` returning `{ reference: minLength, ... }` calls
/// nothing: the missing boundary is named (#20486). Every other use of the
/// name, any way the owner body could read the property back, and a test that
/// calls it through the property keep the recursive reading.
#[test]
fn a_function_storing_itself_on_the_returned_object_is_not_recursion() -> Result<(), String> {
    const RUN: &str = "return value.length <= this.requirement;";
    const STORED: &str = "    reference: minLength,\n";
    const TAIL: &str = "  expect(action['~run']('abcd')).toBe(false);\n";
    // (label, stored property, statement before the changed line, extra test
    // line, the boundary is named)
    let cases = [
        ("issue", STORED, "", "", true),
        ("shorthand", "    minLength,\n", "", "", true),
        (
            "expected-property",
            STORED,
            "",
            "expect(action).toMatchObject({ reference: minLength });",
            true,
        ),
        ("this-member", STORED, "note(this.requirement);", "", true),
        ("direct-call", STORED, "minLength(2);", "", false),
        ("in-template", STORED, "`${minLength(2)}`;", "", false),
        ("passed", STORED, "[1].map(minLength);", "", false),
        ("aliased", STORED, "const f = minLength; f(2);", "", false),
        ("applied", STORED, "minLength.call(null, 2);", "", false),
        ("through-this", STORED, "this.reference(2);", "", false),
        (
            "through-this-optional",
            STORED,
            "this?.reference?.(2);",
            "",
            false,
        ),
        (
            "through-this-index",
            STORED,
            "this['reference'](2);",
            "",
            false,
        ),
        (
            "this-aliased",
            STORED,
            "const self = this; self.reference(2);",
            "",
            false,
        ),
        (
            "this-destructured",
            STORED,
            "const { reference } = this;",
            "",
            false,
        ),
        ("this-passed", STORED, "note(this);", "", false),
        ("this-method", STORED, "this.again(2);", "", false),
        ("then-key", "    then: minLength,\n", "", "", false),
        (
            "nested",
            "    meta: { reference: minLength },\n",
            "",
            "",
            false,
        ),
        (
            "wrapped-value",
            "    reference: wrap(minLength),\n",
            "",
            "",
            false,
        ),
        (
            "test-calls-it",
            STORED,
            "",
            "action.reference(2)['~run']('ab');",
            false,
        ),
        (
            "test-renames-it",
            STORED,
            "",
            "const { reference: again } = action;",
            false,
        ),
        (
            "test-indexes-it",
            STORED,
            "",
            "action['reference'](2)['~run']('ab');",
            false,
        ),
    ];
    let test_head = "import { expect, test } from 'vitest';\nimport { minLength } from '../src/lib';\ntest('minLength', () => {\n  const action = minLength(3);\n  expect(action['~run']('ab')).toBe(true);\n";
    for (label, stored, before, test_line, named) in cases {
        let owner = format!(
            "export function minLength(requirement: number) {{\n  return {{\n{stored}    requirement,\n    '~run'(value: string): boolean {{\n      {before}\n      {RUN}\n    }},\n  }};\n}}\n"
        );
        let line = owner
            .lines()
            .position(|line| line.trim() == RUN)
            .ok_or("missing comparison")?;
        let old = format!("      {}", RUN.replacen("<=", "<", 1));
        let test = format!("{test_head}{TAIL}  {test_line}\n}});\n");
        let found = owner_finding(
            label,
            &[("src/lib.ts", &owner), ("tests/lib.test.ts", &test)],
            "src/lib.ts",
            (line + 1, &old),
            "minLength",
        )?;
        assert_eq!(found.class, "weakly_exposed", "{label}: {}", found.text);
        assert_eq!(
            found.text.contains("value.length == this.requirement"),
            named,
            "{label}: {}",
            found.text
        );
        assert_eq!(
            found.text.contains("refers to its own name"),
            !named,
            "{label}: {}",
            found.text
        );
    }
    Ok(())
}

/// #20744: a part added to a condition is no fallback value. The advice names
/// the part and the inputs on which it decides, not "leave the rest false".
#[test]
fn a_part_added_to_a_condition_names_the_input_it_decides() -> Result<(), String> {
    let advice = |label: &str, old: &str, new: &str| -> Result<String, String> {
        let source = format!(
            "export function join(s: string, base: string): string {{\n  const next = s[base.length];\n  {new}\n    return s;\n  }}\n  return base + s;\n}}\n"
        );
        let test = "import { expect, test } from 'vitest';\nimport { join } from '../src/join';\ntest('join', () => {\n  expect(join('/a', '/x')).toBe('/x/a');\n});\n";
        let found = owner_finding(
            label,
            &[
                ("package.json", r#"{"devDependencies":{"vitest":"4"}}"#),
                ("src/join.ts", &source),
                ("test/join.test.ts", test),
            ],
            "src/join.ts",
            (3, &format!("  {old}")),
            "join",
        )?;
        assert_eq!(found.class, "weakly_exposed", "{label}: {}", found.text);
        Ok(found.text.replace("\\\"", "\""))
    };
    for (label, old, new, expected) in [
        (
            "or-on-a-local",
            r#"if (!next || next === "/") {"#,
            r#"if (!next || next === "/" || next === "$") {"#,
            r#"adds `next === "$"` to a condition, so the two versions differ only for an input where `next === "$"` decides the condition: it is true and every part joined to it with `||` is false"#,
        ),
        (
            "or-dropped",
            r#"if (s === "/" || s === "$") {"#,
            r#"if (s === "/") {"#,
            r#"drops `s === "$"` from a condition"#,
        ),
        (
            "and-on-a-local",
            r#"if (next !== "/") {"#,
            r#"if (next !== "/" && next !== "$") {"#,
            r#"`next !== "$"` decides the condition: it is false and every part joined to it with `&&` is true"#,
        ),
    ] {
        let text = advice(label, old, new)?;
        assert!(text.contains(expected), "{label}: {text}");
        assert!(!text.contains("missing or falsy"), "{label}: {text}");
    }
    // The same name in a condition and in a returned fallback: the edit is the
    // fallback's.
    let text = advice(
        "or-in-both-places",
        r#"if (next || base) return s;  if (next) {"#,
        r#"if (next || base) return s || base;  if (next) {"#,
    )?;
    assert!(!text.contains("to a condition"), "{text}");
    // A fallback inside an argument is still a value.
    let text = advice(
        "or-as-a-value",
        r#"if (next === String(base)) {"#,
        r#"if (next === String(base || "/")) {"#,
    )?;
    assert!(text.contains("missing or falsy"), "{text}");
    assert!(!text.contains("to a condition"), "{text}");
    Ok(())
}
