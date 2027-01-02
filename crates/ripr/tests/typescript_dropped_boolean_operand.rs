//! A dropped (or added) `&&` / `||` operand (#16969).
//!
//! `ArrayBuffer.isView(p) && !(p instanceof DataView)` becoming
//! `ArrayBuffer.isView(p)` changes the result only for a `DataView` input.
//! An exact assertion that reaches the owner with a `true` and a `false`
//! input passes on both versions, so the finding reads `exposed` only when a
//! related test's literal call makes the old and the new expression differ.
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
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-dropped-operand-{label}-{}-{}",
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
/// withheld row names the operand; a credited row does not.
fn assert_rows(
    name: &str,
    owner: &str,
    old: (usize, &str),
    limitation: &str,
    rows: &[Row<'_>],
) -> Result<(), String> {
    let mut misses = Vec::new();
    for (label, calls, expected) in rows {
        let found = owner_finding(label, owner, old, name, &test_file(name, calls))?;
        if found.class != *expected {
            misses.push(format!("{label}: expected {expected}, got {}", found.class));
        }
        if found.text.contains(limitation) != (*expected == "weakly_exposed") {
            misses.push(format!(
                "{label}: the dropped-operand limitation is on the wrong side"
            ));
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}

#[test]
fn the_issue_shape_reads_weak_in_both_directions() -> Result<(), String> {
    let calls: &[(&str, &str)] = &[
        ("isTyped(new Uint8Array())", "true"),
        ("isTyped([])", "false"),
    ];
    // Dropped: neither tested input is a `DataView`.
    assert_rows(
        "isTyped",
        "export const isTyped = (p: any): boolean =>\n  ArrayBuffer.isView(p);\n",
        (2, "  ArrayBuffer.isView(p) && !(p instanceof DataView);"),
        "only adds or drops the `&&` conjunct `!(p instanceof DataView)`",
        &[("issue-dropped", calls, "weakly_exposed")],
    )?;
    // Added: the same inputs give the same results on both versions.
    assert_rows(
        "isTyped",
        "export const isTyped = (p: any): boolean =>\n  ArrayBuffer.isView(p) && !(p instanceof DataView);\n",
        (2, "  ArrayBuffer.isView(p);"),
        "only adds or drops the `&&` conjunct `!(p instanceof DataView)`",
        &[("issue-added", calls, "weakly_exposed")],
    )
}

#[test]
fn a_dropped_conjunct_keeps_credit_only_with_a_deciding_literal_input() -> Result<(), String> {
    let limitation = "only adds or drops the `&&` conjunct `inStock`";
    let rows: &[Row<'_>] = &[
        // `canShip(true, false)` is false before and true after.
        (
            "deciding",
            &[
                ("canShip(true, true)", "true"),
                ("canShip(true, false)", "false"),
            ],
            "exposed",
        ),
        // Both inputs give the same result on both versions.
        (
            "undecided",
            &[
                ("canShip(true, true)", "true"),
                ("canShip(false, true)", "false"),
            ],
            "weakly_exposed",
        ),
    ];
    assert_rows(
        "canShip",
        "export function canShip(paid: boolean, inStock: boolean): boolean {\n  return paid;\n}\n",
        (2, "  return paid && inStock;"),
        limitation,
        rows,
    )?;
    // The same through an expression-bodied arrow owner on one line.
    assert_rows(
        "canShip",
        "export const canShip = (paid: boolean, inStock: boolean): boolean => paid;\n",
        (
            1,
            "export const canShip = (paid: boolean, inStock: boolean): boolean => paid && inStock;",
        ),
        limitation,
        rows,
    )
}

#[test]
fn a_dropped_disjunct_keeps_credit_only_with_a_deciding_literal_input() -> Result<(), String> {
    assert_rows(
        "either",
        "export function either(paid: boolean, inStock: boolean): boolean {\n  return paid;\n}\n",
        (2, "  return paid || inStock;"),
        "only adds or drops the `||` disjunct `inStock`",
        &[
            // `either(false, true)` is true before and false after.
            ("deciding", &[("either(false, true)", "true")], "exposed"),
            (
                "undecided",
                &[
                    ("either(true, true)", "true"),
                    ("either(false, false)", "false"),
                ],
                "weakly_exposed",
            ),
        ],
    )
}

#[test]
fn a_dropped_operand_sharing_text_with_its_neighbour_is_read() -> Result<(), String> {
    // `on && only` against `only`: the dropped conjunct and the kept one
    // share the `on` text, so the change only lines up with `operand && `
    // at a split shorter than the longest common prefix.
    assert_rows(
        "ok",
        "export function ok(on: boolean, only: boolean): boolean {\n  return only;\n}\n",
        (2, "  return on && only;"),
        "only adds or drops the `&&` conjunct `on`",
        &[
            // `ok(false, true)` is false before and true after.
            ("deciding", &[("ok(false, true)", "false")], "exposed"),
            (
                "undecided",
                &[("ok(true, true)", "true"), ("ok(true, false)", "false")],
                "weakly_exposed",
            ),
        ],
    )
}

#[test]
fn a_parameter_rebound_on_the_declaration_line_is_no_witness() -> Result<(), String> {
    // `paid = false;` after the opening brace makes both versions return
    // `false` for `canShip(true, false)`, so the suite passes on the edit;
    // the literal arguments (`paid = true`) are not what the return reads.
    let found = owner_finding(
        "declaration-write",
        "export function canShip(paid: boolean, inStock: boolean): boolean { paid = false;\n  return paid;\n}\n",
        (2, "  return paid && inStock;"),
        "canShip",
        &test_file("canShip", &[("canShip(true, false)", "false")]),
    )?;
    if found.class == "exposed" {
        return Err(format!(
            "a rebound parameter credited the literal call: {}",
            found.text
        ));
    }
    Ok(())
}

#[test]
fn an_unrelated_import_of_the_owner_name_is_no_witness() -> Result<(), String> {
    // The owner is imported as `real`; the bare `canShip` comes from another
    // module, so its deciding literal call says nothing about the owner.
    let test = "import { expect, test } from 'vitest';\nimport { canShip as real } from '../src/lib';\nimport { canShip } from '../src/other';\ntest('case', () => {\n  expect(real(true, true)).toBe(true);\n  expect(canShip(true, false)).toBe(false);\n});\n";
    let found = owner_finding(
        "unrelated-import",
        "export function canShip(paid: boolean, inStock: boolean): boolean {\n  return paid;\n}\n",
        (2, "  return paid && inStock;"),
        "canShip",
        test,
    )?;
    if found.class == "exposed" {
        return Err(format!(
            "an unrelated `canShip` call credited the owner: {}",
            found.text
        ));
    }
    Ok(())
}

#[test]
fn type_only_syntax_on_the_kept_operand_still_drops_the_conjunct() -> Result<(), String> {
    // #18980: `typeof id === 'string' && REGEX.test(id)` becoming
    // `REGEX.test(id as string)` admits a `String` object; the suite
    // passes. The cast, `satisfies` and a non-null `!` have no runtime
    // effect, so each reads like the no-cast edit.
    let limitation = "only adds or drops the `&&` conjunct `typeof id === 'string'`";
    let old = (4, "  return typeof id === 'string' && REGEX.test(id);");
    let calls: &[(&str, &str)] = &[
        ("validate('abcd')", "true"),
        ("validate('zzzz')", "false"),
        ("validate(123)", "false"),
        ("validate(null)", "false"),
    ];
    // A `String` object passes the new regex test and fails the old guard,
    // but the literal evaluator does not fold `new String(...)`, so this
    // control reads the same with and without the cast.
    let boxed: &[(&str, &str)] = &[("validate(new String('abcd'))", "false")];
    for (label, kept) in [
        ("no-cast", "REGEX.test(id)"),
        ("as-cast", "REGEX.test(id as string)"),
        ("satisfies", "REGEX.test(id satisfies unknown)"),
        ("non-null", "REGEX.test(id!)"),
    ] {
        let owner = format!(
            "const REGEX = /^[0-9a-f]{{4}}$/i;\n\nexport function validate(id: unknown) {{\n  return {kept};\n}}\n"
        );
        assert_rows(
            "validate",
            &owner,
            old,
            limitation,
            &[
                (label, calls, "weakly_exposed"),
                (&format!("{label}-boxed"), boxed, "weakly_exposed"),
            ],
        )?;
    }
    Ok(())
}

#[test]
fn a_cast_on_the_kept_operand_keeps_credit_with_a_deciding_literal_input() -> Result<(), String> {
    // The witness evaluates both sides with type syntax erased, so a
    // deciding literal call still credits the edit.
    let limitation = "only adds or drops the `&&` conjunct `inStock`";
    for (label, kept) in [("as-cast", "paid as boolean"), ("non-null", "paid!")] {
        let owner = format!(
            "export function canShip(paid: boolean, inStock: boolean): boolean {{\n  return {kept};\n}}\n"
        );
        assert_rows(
            "canShip",
            &owner,
            (2, "  return paid && inStock;"),
            limitation,
            &[
                (
                    &format!("{label}-deciding"),
                    &[
                        ("canShip(true, true)", "true"),
                        ("canShip(true, false)", "false"),
                    ],
                    "exposed",
                ),
                (
                    &format!("{label}-undecided"),
                    &[
                        ("canShip(true, true)", "true"),
                        ("canShip(false, true)", "false"),
                    ],
                    "weakly_exposed",
                ),
            ],
        )?;
    }
    Ok(())
}

/// #20455: `if (!freezeShallow(obj) || !deep) return obj` must name the dropped
/// `!deep` disjunct instead of a falsy `!freezeShallow(obj)` fallback; a shallow
/// `Object.isFrozen` test stays `weakly_exposed` until a witness proves body
/// behavior.
#[test]
fn immer_freeze_deep_disjunct_reads_the_operand_not_a_negated_call() -> Result<(), String> {
    let owner = "export function freezeShallow(obj) {\n\tif (Object.isFrozen(obj) || typeof obj !== 'object') return false\n\tObject.freeze(obj)\n\treturn true\n}\nexport function freeze(obj, deep = false) {\n\tif (!freezeShallow(obj)) return obj\n\tObject.values(obj).forEach(v => freeze(v, true))\n\treturn obj\n}\n";
    let old = (7, "\tif (!freezeShallow(obj) || !deep) return obj");
    let limitation = "only adds or drops the `||` disjunct `!deep`";
    let weak_only = r#"import { expect, test } from 'vitest';
import { freeze } from '../src/lib';
test('deep only', () => {
  const x = { a: { b: 1 } };
  freeze(x, true);
  expect(Object.isFrozen(x.a)).toBe(true);
});
"#;
    let weak = owner_finding("freeze-weak", owner, old, "freeze", weak_only)?;
    if weak.class != "weakly_exposed" {
        return Err(format!(
            "freeze-weak: expected weakly_exposed without a shallow call, got {}",
            weak.class
        ));
    }
    if !weak.text.contains(limitation) {
        return Err("freeze-weak: expected the !deep disjunct limitation".to_string());
    }
    if weak.text.contains("missing or falsy") {
        return Err("freeze-weak: must not read the disjunct as a value fallback".to_string());
    }
    let killing = r#"import { expect, test } from 'vitest';
import { freeze } from '../src/lib';
test('deep', () => {
  const x = { a: { b: 1 } };
  freeze(x, true);
  expect(Object.isFrozen(x.a)).toBe(true);
});
test('shallow default', () => {
  const x = { a: { b: 1 } };
  freeze(x);
  expect(Object.isFrozen(x.a)).toBe(false);
});
"#;
    let found = owner_finding("freeze-killing", owner, old, "freeze", killing)?;
    if found.class != "weakly_exposed" {
        return Err(format!(
            "freeze-killing: shallow isFrozen test must stay weakly_exposed until body witness, got {}",
            found.class
        ));
    }
    if !found.text.contains(limitation) {
        return Err("freeze-killing: expected the !deep disjunct limitation".to_string());
    }
    let unrelated = r#"import { expect, test } from 'vitest';
import { freeze } from '../src/lib';
test('only deep', () => {
  const x = { a: { b: 1 } };
  freeze(x, true);
  expect(Object.isFrozen(x.a)).toBe(true);
});
"#;
    let still_weak = owner_finding("freeze-unrelated", owner, old, "freeze", unrelated)?;
    if still_weak.class != "weakly_exposed" {
        return Err(format!(
            "freeze-unrelated: deep-only test must stay weakly_exposed, got {}",
            still_weak.class
        ));
    }
    let mistargeted = r#"import { expect, test } from 'vitest';
import { freeze } from '../src/lib';
test('unrelated root', () => {
  const x = { a: { b: 1 } };
  const other = { a: { b: 1 } };
  freeze(other);
  expect(Object.isFrozen(x.a)).toBe(false);
});
"#;
    let no_credit = owner_finding("freeze-mistarget", owner, old, "freeze", mistargeted)?;
    if no_credit.class == "exposed" {
        return Err(
            "freeze-mistarget: must not credit isFrozen on an argument not passed to freeze"
                .to_string(),
        );
    }
    let pre_frozen = r#"import { expect, test } from 'vitest';
import { freeze } from '../src/lib';
test('pre frozen', () => {
  const x = Object.freeze({ a: { b: 1 } });
  freeze(x);
  expect(Object.isFrozen(x.a)).toBe(false);
});
"#;
    let frozen = owner_finding("freeze-pre-frozen-root", owner, old, "freeze", pre_frozen)?;
    if frozen.class == "exposed" {
        return Err("freeze-pre-frozen-root: already-frozen root must not credit".to_string());
    }
    let shadow_import = r#"import { expect, test } from 'vitest';
import { freeze as real } from '../src/lib';
import { freeze } from '../src/other';
test('shadow import', () => {
  const x = { a: { b: 1 } };
  real(x, true);
  freeze(x);
  expect(Object.isFrozen(x.a)).toBe(false);
});
"#;
    let import_shadow = owner_finding(
        "freeze-unrelated-import",
        owner,
        old,
        "freeze",
        shadow_import,
    )?;
    if import_shadow.class == "exposed" {
        return Err(
            "freeze-unrelated-import: unrelated bare freeze import must not credit".to_string(),
        );
    }
    Ok(())
}

/// #23806: the finding states what ripr could show, not what is tested. A
/// call the evaluator does not decide (a member of an object argument, a
/// callback over an array of objects) passes a deciding input here, so the
/// finding must not say that no related test passes one.
#[test]
fn an_input_ripr_cannot_evaluate_is_not_reported_as_missing() -> Result<(), String> {
    const SHOWN: &str = "ripr could not show that any related test input is such an input, and cannot tell whether a test already passes one";
    const ABSENT: &str = "no related test is shown to pass an input";
    let member = owner_finding(
        "unread-member",
        "type O = { checked: boolean; disabled: boolean };\nexport function pick(option: O): boolean {\n  return option.checked;\n}\n",
        (3, "  return option.checked && !option.disabled;"),
        "pick",
        &test_file(
            "pick",
            &[("pick({ checked: true, disabled: true })", "false")],
        ),
    )?;
    let callback = owner_finding(
        "unread-callback",
        "type O = { checked: boolean; disabled: boolean };\nexport function pick(options: O[]): number {\n  return options.filter((option) => option.checked).length;\n}\n",
        (
            3,
            "  return options.filter((option) => option.checked && !option.disabled).length;",
        ),
        "pick",
        &test_file(
            "pick",
            &[("pick([{ checked: true, disabled: true }])", "0")],
        ),
    )?;
    // Inputs the evaluator reads and that do not decide get the same line.
    let undecided = owner_finding(
        "read-undecided",
        "export function pick(checked: boolean, disabled: boolean): boolean {\n  return checked;\n}\n",
        (2, "  return checked && !disabled;"),
        "pick",
        &test_file(
            "pick",
            &[
                ("pick(true, false)", "true"),
                ("pick(false, true)", "false"),
            ],
        ),
    )?;
    for (label, found) in [
        ("member", &member),
        ("callback", &callback),
        ("undecided", &undecided),
    ] {
        if found.class != "weakly_exposed" {
            return Err(format!(
                "{label}: expected weakly_exposed, got {}",
                found.class
            ));
        }
        if !found.text.contains(SHOWN) || found.text.contains(ABSENT) {
            return Err(format!("{label}: wrong limitation: {}", found.text));
        }
    }
    // Control: a literal deciding input keeps the credit and carries no line.
    let decided = owner_finding(
        "read-decided",
        "export function pick(checked: boolean, disabled: boolean): boolean {\n  return checked;\n}\n",
        (2, "  return checked && !disabled;"),
        "pick",
        &test_file("pick", &[("pick(true, true)", "false")]),
    )?;
    if decided.class != "exposed" || decided.text.contains(SHOWN) {
        return Err(format!(
            "decided control: {} {}",
            decided.class, decided.text
        ));
    }
    Ok(())
}
