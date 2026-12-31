//! A boolean projection compared with `true` or `false` (#18871,
//! RIPR-SPEC-0243 rule 9b).
//!
//! `assert.strictEqual(Boolean(get(x)), true)` and
//! `assert.strictEqual(get(x) > 0, true)` pass before and after a change from
//! `return info.value;` to `return info.value + 1;`, so the finding must not
//! read `exposed`. Every row runs `ripr check`, the production path, and
//! asserts the fixture it built (one finding, the return-value probe, one
//! directly related test) and the oracle kind before the class. The control
//! rows keep an exact comparison and stay `exposed`.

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

const GET_OWNER: &str = "export function get(obj, key) {\n  const info = { parent: obj, value: obj[key] };\n  return info.value + 1;\n}\n";
const GET_OLD: &str = "  return info.value;";
const READY_OWNER: &str = "export function isReady() {\n  return false;\n}\n";
const READY_OLD: &str = "  return true;";

/// Which assertion library a row's test file imports.
#[derive(Clone, Copy)]
enum Style {
    NodeAssert,
    Vitest,
    Chai,
    Ava,
}

fn test_file(style: Style, name: &str, assertion: &str) -> String {
    let (header, params) = match style {
        Style::NodeAssert => (
            "import test from 'node:test';\nimport assert from 'node:assert';\n",
            "",
        ),
        Style::Vitest => ("import { expect, test } from 'vitest';\n", ""),
        Style::Chai => (
            "import { expect } from 'chai';\nimport { test } from 'mocha';\n",
            "",
        ),
        Style::Ava => ("import test from 'ava';\n", "t"),
    };
    format!(
        "{header}import {{ {name} }} from '../{name}.js';\n\ntest('{name} case', ({params}) => {{\n  {assertion}\n}});\n"
    )
}

/// The one finding's class and oracle kind, after the fixture is checked.
struct Observed {
    class: String,
    oracle_kind: String,
}

/// Writes `owner` (the new side, edited from `old` on the line that differs)
/// as `<name>.js` with `assertion` in `test/<name>.test.js`, runs the check,
/// and returns the finding after asserting the fixture was built as intended.
fn observe(
    label: &str,
    (name, owner, old): (&str, &str, &str),
    style: Style,
    assertion: &str,
) -> Result<Observed, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-boolean-projection-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        "{ \"name\": \"fixture\", \"version\": \"1.0.0\", \"type\": \"module\" }\n",
    )?;
    write_file(root, &format!("{name}.js"), owner)?;
    write_file(
        root,
        &format!("test/{name}.test.js"),
        &test_file(style, name, assertion),
    )?;
    let mut body = String::new();
    let mut edited = 0;
    for line in owner.lines() {
        if line.starts_with("  return ") && line != old {
            body.push_str(&format!("-{old}\n+{line}\n"));
            edited += 1;
        } else {
            body.push_str(&format!(" {line}\n"));
        }
    }
    if edited != 1 {
        return Err(format!(
            "{label}: expected one edited return line, got {edited}"
        ));
    }
    let count = owner.lines().count();
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{name}.js b/{name}.js\n--- a/{name}.js\n+++ b/{name}.js\n@@ -1,{count} +1,{count} @@\n{body}"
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
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{label}: check output is not JSON: {error}"))?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{label}: no findings array"))?;
    let [finding] = findings.as_slice() else {
        return Err(format!("{label}: expected one finding, got {findings:?}"));
    };
    let text = |value: &Value, what: &str| {
        value
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("{label}: finding has no {what}"))
    };
    let expected_owner = format!("javascript:{name}.js::{name}");
    if text(&finding["probe"]["owner"], "owner")? != expected_owner
        || text(&finding["probe"]["family"], "family")? != "return_value"
    {
        return Err(format!("{label}: unexpected probe in {finding}"));
    }
    let related = finding["related_tests"]
        .as_array()
        .ok_or_else(|| format!("{label}: no related_tests"))?;
    let [related] = related.as_slice() else {
        return Err(format!("{label}: expected one related test in {finding}"));
    };
    if text(&related["relation_reason"], "relation")? != "direct_owner_call" {
        return Err(format!(
            "{label}: the test does not call the owner directly"
        ));
    }
    Ok(Observed {
        class: text(&finding["classification"], "classification")?,
        oracle_kind: text(&related["oracle_kind"], "oracle kind")?,
    })
}

/// One `(label, owner, style, assertion, expected oracle kind, expected class)`.
type Row<'a> = (&'a str, Style, &'a str, &'a str, &'a str);

fn assert_rows(owner: (&str, &str, &str), rows: &[Row<'_>]) -> Result<(), String> {
    let mut misses = Vec::new();
    for (label, style, assertion, oracle_kind, class) in rows {
        let observed = observe(label, owner, *style, assertion)?;
        if observed.oracle_kind != *oracle_kind || observed.class != *class {
            misses.push(format!(
                "{label}: expected {oracle_kind} / {class}, got {} / {}",
                observed.oracle_kind, observed.class
            ));
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}

const GET: (&str, &str, &str) = ("get", GET_OWNER, GET_OLD);
const TEN: (&str, &str, &str) = (
    "ten",
    "export function ten() {\n  return 12;\n}\n",
    "  return 10;",
);

#[test]
fn a_truthiness_projection_compared_with_a_boolean_is_not_exact() -> Result<(), String> {
    assert_rows(
        GET,
        &[
            (
                "boolean-call",
                Style::NodeAssert,
                "assert.strictEqual(Boolean(get({ a: 1 }, 'a')), true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "not-false",
                Style::NodeAssert,
                "assert.strictEqual(!get({ a: 1 }, 'a'), false);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "double-not",
                Style::NodeAssert,
                "assert.strictEqual(!!get({ a: 1 }, 'a'), true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "is-integer",
                Style::NodeAssert,
                "assert.strictEqual(Number.isInteger(get({ a: 1 }, 'a')), true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "is-nan-false",
                Style::NodeAssert,
                "assert.strictEqual(isNaN(get({ a: 1 }, 'a')), false);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "parenthesized",
                Style::NodeAssert,
                "assert.strictEqual((Boolean(get({ a: 1 }, 'a'))), true);",
                "smoke_only",
                "weakly_exposed",
            ),
        ],
    )
}

#[test]
fn a_relational_projection_compared_with_a_boolean_is_not_exact() -> Result<(), String> {
    assert_rows(
        GET,
        &[
            (
                "greater-than",
                Style::NodeAssert,
                "assert.strictEqual(get({ a: 1 }, 'a') > 0, true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "at-least",
                Style::NodeAssert,
                "assert.strictEqual(get({ a: 1 }, 'a') >= 1, true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "in-operator",
                Style::NodeAssert,
                "assert.strictEqual('a' in get({ a: 1 }, 'a'), true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "instanceof",
                Style::NodeAssert,
                "assert.strictEqual(get({ a: 1 }, 'a') instanceof Object, false);",
                "relational_check",
                "weakly_exposed",
            ),
        ],
    )
}

#[test]
fn the_jest_and_other_spellings_follow_the_same_rule() -> Result<(), String> {
    assert_rows(
        GET,
        &[
            (
                "expect-boolean-to-be",
                Style::Vitest,
                "expect(Boolean(get({ a: 1 }, 'a'))).toBe(true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "expect-greater-to-equal",
                Style::Vitest,
                "expect(get({ a: 1 }, 'a') > 0).toEqual(true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "expect-not-to-strict-equal",
                Style::Vitest,
                "expect(!get({ a: 1 }, 'a')).toStrictEqual(false);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "chai-equal",
                Style::Chai,
                "expect(Boolean(get({ a: 1 }, 'a'))).to.equal(true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "ava-is",
                Style::Ava,
                "t.is(Boolean(get({ a: 1 }, 'a')), true);",
                "smoke_only",
                "weakly_exposed",
            ),
        ],
    )
}

/// `assert(<projection> === true)` (#17786's form) follows the same rule:
/// it keeps the truthiness reading and never reads `exposed`.
#[test]
fn a_bare_assert_of_a_projection_compared_with_a_boolean_is_not_exact() -> Result<(), String> {
    assert_rows(
        GET,
        &[
            (
                "assert-boolean-call",
                Style::NodeAssert,
                "assert(Boolean(get({ a: 1 }, 'a')) === true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "assert-greater-than",
                Style::NodeAssert,
                "assert((get({ a: 1 }, 'a') > 0) === true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "assert-ok-not-false",
                Style::NodeAssert,
                "assert.ok(!get({ a: 1 }, 'a') === false);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "assert-literal-first",
                Style::NodeAssert,
                "assert(true === Number.isInteger(get({ a: 1 }, 'a')));",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "assert-exact-value-control",
                Style::NodeAssert,
                "assert(get({ a: 1 }, 'a') === 2);",
                "exact_value",
                "exposed",
            ),
        ],
    )
}

#[test]
fn exact_comparisons_keep_their_credit() -> Result<(), String> {
    assert_rows(
        GET,
        &[
            (
                "bare-owner-value",
                Style::NodeAssert,
                "assert.strictEqual(get({ a: 1 }, 'a'), 2);",
                "exact_value",
                "exposed",
            ),
            (
                "equality-inside-the-actual",
                Style::NodeAssert,
                "assert.strictEqual(get({ a: 1 }, 'a') === 2, true);",
                "exact_value",
                "exposed",
            ),
            (
                "string-text-with-operators",
                Style::NodeAssert,
                "assert.strictEqual(`${get({ a: 1 }, 'a')} > Boolean(x)`, '2 > Boolean(x)');",
                "exact_value",
                "exposed",
            ),
            (
                "operator-text-in-a-string-actual",
                Style::NodeAssert,
                "assert.strictEqual(get({ a: 1 }, 'a') + ' > Boolean(x) in y', '2 > Boolean(x) in y');",
                "exact_value",
                "exposed",
            ),
            (
                "arrow-inside-the-actual",
                Style::NodeAssert,
                "assert.strictEqual([get({ a: 1 }, 'a')].filter((v) => v > 1).length, 1);",
                "exact_value",
                "exposed",
            ),
            (
                "expect-bare-owner-value",
                Style::Vitest,
                "expect(get({ a: 1 }, 'a')).toBe(2);",
                "exact_value",
                "exposed",
            ),
        ],
    )
}

#[test]
fn a_boolean_owner_compared_with_a_boolean_stays_exact() -> Result<(), String> {
    assert_rows(
        ("isReady", READY_OWNER, READY_OLD),
        &[
            (
                "bare-boolean-owner",
                Style::NodeAssert,
                "assert.strictEqual(isReady(), true);",
                "exact_value",
                "exposed",
            ),
            (
                "expect-bare-boolean-owner",
                Style::Vitest,
                "expect(isReady()).toBe(true);",
                "exact_value",
                "exposed",
            ),
        ],
    )
}

#[test]
fn a_string_argument_with_an_operator_expected_true_stays_exact() -> Result<(), String> {
    // The text `>` and `Boolean(` sit inside a string, not in the actual
    // expression's code, and the actual is the bare owner call.
    assert_rows(
        ("isReady", READY_OWNER, READY_OLD),
        &[(
            "operator-text-in-a-message",
            Style::NodeAssert,
            "assert.strictEqual(isReady(), true, 'x > 0 and Boolean(y)');",
            "exact_value",
            "exposed",
        )],
    )
}

#[test]
fn a_local_projection_retains_the_grade_of_its_initializer() -> Result<(), String> {
    assert_rows(
        GET,
        &[
            (
                "local-comparison",
                Style::Vitest,
                "const ok = get({ a: 1 }, 'a') > 0; expect(ok).toBe(true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "local-boolean",
                Style::Vitest,
                "const v = Boolean(get({ a: 1 }, 'a')); expect(v).toBe(true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "local-bare-assert",
                Style::NodeAssert,
                "const ok = get({ a: 1 }, 'a') > 0; assert(ok === true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "local-expected",
                Style::NodeAssert,
                "const yes = true; assert.strictEqual(get({ a: 1 }, 'a') > 0, yes);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "local-chai",
                Style::Chai,
                "const ok = Boolean(get({ a: 1 }, 'a')); expect(ok).to.equal(true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "local-ava",
                Style::Ava,
                "const ok = get({ a: 1 }, 'a') > 0; t.is(ok, true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "local-exact",
                Style::Vitest,
                "const ok = get({ a: 1 }, 'a') === 2; expect(ok).toBe(true);",
                "exact_value",
                "exposed",
            ),
            (
                "local-strong-sibling",
                Style::Vitest,
                "const ok = get({ a: 1 }, 'a') > 0; expect(ok).toBe(true); expect(get({ a: 1 }, 'a')).toBe(2);",
                "exact_value",
                "exposed",
            ),
        ],
    )
}

#[test]
fn only_checks_that_pin_the_value_stay_exact() -> Result<(), String> {
    assert_rows(
        GET,
        &[
            (
                "present",
                Style::NodeAssert,
                "assert.strictEqual(get({ a: 1 }, 'a') !== undefined, true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "nonnull",
                Style::NodeAssert,
                "assert.strictEqual(get({ a: 1 }, 'a') != null, true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "excluded",
                Style::Vitest,
                "expect(get({ a: 1 }, 'a') !== 4).toBe(true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "included",
                Style::Vitest,
                "expect(get({ a: 1 }, 'a') !== 2).toBe(false);",
                "exact_value",
                "exposed",
            ),
            (
                "set-miss",
                Style::Vitest,
                "expect(new Set([get({ a: 1 }, 'a')]).has(4)).toBe(false);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "set-hit",
                Style::Vitest,
                "expect(new Set([get({ a: 1 }, 'a')]).has(2)).toBe(true);",
                "exact_value",
                "exposed",
            ),
            (
                "safe-integer",
                Style::Vitest,
                "expect(Number.isSafeInteger(get({ a: 1 }, 'a'))).toBe(true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "qualified",
                Style::Vitest,
                "expect(globalThis.isNaN(get({ a: 1 }, 'a'))).toBe(false);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "conditional",
                Style::Vitest,
                "expect(get({ a: 1 }, 'a') ? true : false).toBe(!0);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "double-comparison",
                Style::Vitest,
                "expect(get({ a: 1 }, 'a') > 0 === true).toBe(true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "identity",
                Style::Vitest,
                "expect(get({ a: 1 }, 'a') > 0 && true).toBe(true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "array-predicate",
                Style::Vitest,
                "expect([get({ a: 1 }, 'a')].some(v => v > 0)).toBe(true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "array-projection",
                Style::Vitest,
                "expect([get({ a: 1 }, 'a') > 0]).toEqual([true]);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "object-projection",
                Style::Vitest,
                "expect({ ok: get({ a: 1 }, 'a') > 0 }).toEqual({ ok: true });",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "object-mixed",
                Style::Vitest,
                "expect({ ok: get({ a: 1 }, 'a') > 0, value: get({ a: 1 }, 'a') }).toEqual({ ok: true, value: 2 });",
                "exact_value",
                "exposed",
            ),
            (
                "array-mixed",
                Style::Vitest,
                "expect([get({ a: 1 }, 'a') > 0, get({ a: 1 }, 'a')]).toEqual([true, 2]);",
                "exact_value",
                "exposed",
            ),
            (
                "promise-projection",
                Style::Vitest,
                "return expect(Promise.resolve(get({ a: 1 }, 'a') > 0)).resolves.toBe(true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "promise-exact",
                Style::Vitest,
                "return expect(Promise.resolve(get({ a: 1 }, 'a') === 2)).resolves.toBe(true);",
                "exact_value",
                "exposed",
            ),
        ],
    )
}

#[test]
fn a_wrapper_does_not_turn_an_excluded_value_into_a_pin() -> Result<(), String> {
    assert_rows(
        GET,
        &[
            (
                "negated-exclusion",
                Style::Vitest,
                "expect(!(get({ a: 1 }, 'a') !== 4)).toBe(false);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "wrapped-exclusion",
                Style::Vitest,
                "expect(Boolean(get({ a: 1 }, 'a') !== 4)).toBe(true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "chosen-exclusion",
                Style::Vitest,
                "expect(get({ a: 1 }, 'a') !== 4 ? false : true).toBe(false);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "set-extra-member",
                Style::Vitest,
                "expect(new Set([get({ a: 1 }, 'a'), 2]).has(2)).toBe(true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "set-membership",
                Style::Vitest,
                "expect(new Set([1, 2, 3]).has(get({ a: 1 }, 'a'))).toBe(true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "anchored-miss",
                Style::Vitest,
                "expect(/^99$/.test(String(get({ a: 1 }, 'a')))).toBe(false);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "some-other-element",
                Style::Vitest,
                "expect([get({ a: 1 }, 'a'), 2].some(v => v === 2)).toBe(true);",
                "relational_check",
                "weakly_exposed",
            ),
            (
                "some-builtin",
                Style::Vitest,
                "expect([get({ a: 1 }, 'a')].some(Boolean)).toBe(true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "negated-pin",
                Style::Vitest,
                "expect(!(get({ a: 1 }, 'a') !== 2)).toBe(true);",
                "exact_value",
                "exposed",
            ),
            (
                "every-pin",
                Style::Vitest,
                "expect([get({ a: 1 }, 'a')].every(v => v === 2)).toBe(true);",
                "exact_value",
                "exposed",
            ),
        ],
    )
}

/// The #19028 comment shape: `return 10;` to `return 12;`. An equality that
/// answers alike for 10 and 12 observes nothing; one that does not still pins.
#[test]
fn an_equality_answering_alike_for_both_returns_is_no_witness() -> Result<(), String> {
    assert_rows(
        TEN,
        &[
            (
                "same-equal",
                Style::Vitest,
                "expect(ten() === 5).toBe(false);",
                "exact_value",
                "infection_unknown",
            ),
            (
                "same-unequal",
                Style::Vitest,
                "expect(ten() !== 5).toBe(true);",
                "relational_check",
                "infection_unknown",
            ),
            (
                "same-reversed",
                Style::Vitest,
                "expect(5 === ten()).toBe(false);",
                "exact_value",
                "infection_unknown",
            ),
            (
                "same-loose",
                Style::Vitest,
                "expect(ten() == 5).toBe(false);",
                "exact_value",
                "infection_unknown",
            ),
            (
                "same-negated",
                Style::Vitest,
                "expect(!(ten() === 5)).toBe(true);",
                "exact_value",
                "infection_unknown",
            ),
            (
                "same-wrapped",
                Style::Vitest,
                "expect(Boolean(ten() === 5)).toBe(false);",
                "exact_value",
                "infection_unknown",
            ),
            (
                "same-twice",
                Style::Vitest,
                "expect((ten() === 5) === false).toBe(true);",
                "exact_value",
                "infection_unknown",
            ),
            (
                "same-array",
                Style::Vitest,
                "expect([ten() === 5]).toEqual([false]);",
                "exact_value",
                "infection_unknown",
            ),
            (
                "old-equal-false",
                Style::Vitest,
                "expect(ten() === 10).toBe(false);",
                "exact_value",
                "exposed",
            ),
            (
                "new-equal-true",
                Style::Vitest,
                "expect(ten() === 12).toBe(true);",
                "exact_value",
                "exposed",
            ),
            (
                "old-unequal-false",
                Style::Vitest,
                "expect(ten() !== 10).toBe(false);",
                "exact_value",
                "exposed",
            ),
            (
                "old-negated",
                Style::Vitest,
                "expect(!(ten() === 10)).toBe(true);",
                "exact_value",
                "exposed",
            ),
            (
                "old-array",
                Style::Vitest,
                "expect([ten() === 10]).toEqual([false]);",
                "exact_value",
                "exposed",
            ),
        ],
    )
}

/// `Boolean(a && b)` with both comparisons exact fails on the new value, like
/// `a && b` on its own (#21991).
#[test]
fn a_joined_exact_comparison_keeps_its_credit_under_a_wrapper() -> Result<(), String> {
    assert_rows(
        GET,
        &[
            (
                "wrapped-conjunction",
                Style::Vitest,
                "expect(Boolean(get({ a: 1 }, 'a') === 2 && get({ a: 2 }, 'a') === 3)).toBe(true);",
                "exact_value",
                "exposed",
            ),
            (
                "negated-disjunction",
                Style::Vitest,
                "expect(!(get({ a: 1 }, 'a') !== 2 || get({ a: 2 }, 'a') !== 3)).toBe(true);",
                "exact_value",
                "exposed",
            ),
            (
                "chosen-conjunction",
                Style::NodeAssert,
                "assert.strictEqual(get({ a: 1 }, 'a') === 2 && get({ a: 2 }, 'a') === 3 ? true : false, true);",
                "exact_value",
                "exposed",
            ),
            (
                "one-open-clause",
                Style::Vitest,
                "const n = 2;\n  expect(Boolean(get({ a: 1 }, 'a') > 0 && n === 2)).toBe(true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "excluded-values",
                Style::Vitest,
                "expect(!(get({ a: 1 }, 'a') === 5 || get({ a: 1 }, 'a') === 6)).toBe(true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "agreeing-readings",
                Style::Vitest,
                "expect(Boolean(get({ a: 1 }, 'a') === get({ a: 1 }, 'a') && get({ a: 2 }, 'a') === 3)).toBe(true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "another-call",
                Style::Vitest,
                "const xs = [1, 2];\n  expect(Boolean(get({ a: 1 }, 'a') === 2 && xs.indexOf(2) === 1)).toBe(true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "name-taken-elsewhere",
                Style::Vitest,
                "const echo = (Boolean) => Boolean;\n  expect(Boolean(get({ a: 1 }, 'a') === 2 && get({ a: 2 }, 'a') === 3)).toBe(true);",
                "smoke_only",
                "weakly_exposed",
            ),
            (
                "held-in-a-local",
                Style::Vitest,
                "const ok = Boolean(get({ a: 1 }, 'a') === 2 && get({ a: 2 }, 'a') === 3);\n  expect(ok).toBe(true);",
                "smoke_only",
                "weakly_exposed",
            ),
        ],
    )
}

/// `Boolean(..)` around a comparison adds nothing the comparison lacks: a
/// test that passes on both versions earns no credit through it (#21991).
#[test]
fn a_blind_comparison_earns_nothing_under_a_wrapper() -> Result<(), String> {
    let owner = (
        "next",
        "export function next(n) {\n  return n * 2;\n}\n",
        "  return n + 1;",
    );
    let blind = [
        "next(1) === 2",
        "Boolean(next(1) === 2)",
        "Boolean(next(1) === 2 && next(1) !== 5)",
        "!!(next(1) === 2 && next(1) === 2)",
        "Boolean(next(1) === 2 && next(1) === 2)",
    ];
    for (at, observed) in blind.into_iter().enumerate() {
        let assertion = format!("expect({observed}).toBe(true);");
        let seen = observe(&format!("blind-{at}"), owner, Style::Vitest, &assertion)?;
        assert_ne!(seen.class, "exposed", "{observed}");
    }
    // A built-in in the owner is read by another rule.
    let floor = (
        "next",
        "export function next(n) {\n  return Math.max(n, 1) + 1;\n}\n",
        "  return Math.max(n, 0) + 1;",
    );
    for observed in [
        "Boolean(next(1) === 2)",
        "Boolean(next(1) === 2 && next(2) === 3)",
        "Boolean(next(1) === 2 && /* not max(n, 0) */ next(2) === 3)",
    ] {
        let assertion = format!("expect({observed}).toBe(true);");
        let seen = observe("floor", floor, Style::Vitest, &assertion)?;
        assert_ne!(seen.class, "exposed", "{observed}");
    }
    // Naming the built-in elsewhere in the file changes nothing.
    let beside = "const kept = [0, 1].filter(Boolean);\n  expect(Boolean(next(1) === 2 && next(2) === 3)).toBe(true);";
    let seen = observe("beside", floor, Style::Vitest, beside)?;
    assert_ne!(seen.class, "exposed");
    // Held in a local, the check reads as it did before the join was followed.
    let held = "const ok = Boolean(next(1) === 2 && next(2) === 3);\n  expect(ok).toBe(true);";
    let seen = observe("held", floor, Style::Vitest, held)?;
    assert_ne!(seen.class, "exposed");
    // A method with the built-in's name can run the owner on another input.
    let own =
        "const own = { Boolean: (v) => next(3) };\n  expect(own.Boolean(next(1) === 2)).toBe(6);";
    let seen = observe("own-method", owner, Style::Vitest, own)?;
    assert_eq!(seen.class, "exposed");
    // A local can hold the call that tells the versions apart.
    for observed in [
        "Boolean(r === 6) && next(1) === 2",
        "Boolean(r === 6) ? next(1) === 2 : false",
    ] {
        let assertion = format!("const r = next(3);\n  expect({observed}).toBe(true);");
        let seen = observe("local", owner, Style::Vitest, &assertion)?;
        assert_eq!(seen.class, "exposed", "{observed}");
    }
    for observed in [
        "Boolean(next(3) === 6)",
        "Boolean(next(1) === 2 && next(3) === 6)",
    ] {
        let assertion = format!("expect({observed}).toBe(true);");
        let seen = observe("seen", owner, Style::Vitest, &assertion)?;
        assert_eq!(seen.class, "exposed", "{observed}");
    }
    Ok(())
}
