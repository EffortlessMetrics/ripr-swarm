//! A changed default parameter value that every related call omits (#14817).
//!
//! `f(x, n = 3)` -> `n = 4` applies the new default only on a call that omits
//! `n`. When every related call omits it with no spread, infection is `yes`
//! (`default_applied`) instead of `infection_unknown`; a call that passes the
//! position, passes `undefined` or an identifier, spreads arguments, or a mix
//! of calls keeps the unknown reading. Every case runs `ripr check`, the
//! production path.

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
    family: String,
    text: String,
    workspace: Workspace,
}

impl OwnerFinding {
    fn json(&self) -> Result<Value, String> {
        serde_json::from_str(&self.text).map_err(|error| error.to_string())
    }
}

fn check(root: &Path, format: &str) -> Result<std::process::Output, String> {
    std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", format, "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))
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
        "ripr-ts-default-applied-{label}-{}-{}",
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
    let output = check(root, "json")?;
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
    let family = finding["probe"]["family"]
        .as_str()
        .ok_or_else(|| format!("{label}: finding has no probe family"))?
        .to_string();
    Ok(OwnerFinding {
        class,
        family,
        text: finding.to_string(),
        workspace,
    })
}

const OWNER: &str = "export function f(x: number, n: number = 4): number {\n  return x * n;\n}\n";
const OLD_LINE: &str = "export function f(x: number, n: number = 3): number {";

fn finding_for(label: &str, test_body: &str) -> Result<OwnerFinding, String> {
    let test = format!(
        "import {{ expect, test }} from 'vitest';\nimport {{ f }} from '../src/lib';\ntest('case', () => {{\n{test_body}\n}});\n"
    );
    owner_finding(
        label,
        &[("src/lib.ts", OWNER), ("tests/lib.test.ts", &test)],
        "src/lib.ts",
        (1, OLD_LINE),
        "f",
    )
}

fn assert_unknown(found: &OwnerFinding, label: &str) -> Result<(), String> {
    if found.class != "infection_unknown" || found.text.contains("default_applied") {
        return Err(format!(
            "{label}: expected infection_unknown: {}",
            found.text
        ));
    }
    Ok(())
}

/// #19250: the spread copies a supplied value before the owner reads it.
/// The old and new fallbacks both remain unobserved on this input.
fn copied_option(label: &str, body: &str) -> Result<OwnerFinding, String> {
    let owner = "export function limit(options: { max?: number | string | boolean | null }) {\n  return options.max ?? 20;\n}\n";
    let test = format!(
        "import {{ expect, it }} from 'vitest';\nimport {{ limit }} from '../src/lib';\nit('copy', () => {{ {body} }});\n"
    );
    owner_finding(
        label,
        &[
            ("src/lib.ts", owner),
            ("tests/lib.test.ts", &test),
            ("package.json", r#"{"devDependencies":{"vitest":"4.1.11"}}"#),
        ],
        "src/lib.ts",
        (2, "  return options.max ?? 10;"),
        "limit",
    )
}

#[test]
fn a_copied_literal_property_skips_the_changed_fallback() -> Result<(), String> {
    for value in ["3", "0", "false", "''"] {
        let body =
            format!("const opts = {{ max: {value} }}; expect(limit({{ ...opts }})).toBe({value});");
        let found = copied_option("copied-literal", &body)?;
        assert_eq!(found.class, "infection_unknown", "{value}: {}", found.text);
        let finding: Value =
            serde_json::from_str(&found.text).map_err(|error| error.to_string())?;
        assert_eq!(finding["related_tests"][0]["oracle_strength"], "strong");
        assert_eq!(finding["ripr"]["infect"]["state"], "unknown");
        assert_eq!(
            finding["activation"]["missing_discriminators"],
            serde_json::json!([])
        );
        assert_eq!(
            finding["typescript_preview_card"]["repair_packet_ready"],
            false
        );
    }
    Ok(())
}

#[test]
fn a_fallback_reached_through_a_copy_keeps_its_witness() -> Result<(), String> {
    for body in [
        "const opts = {}; expect(limit({ ...opts })).toBe(10);",
        "const opts = { max: null }; expect(limit({ ...opts })).toBe(10);",
        "const opts = JSON.parse('{}'); expect(limit({ ...opts })).toBe(10);",
        "const opts = { max: 3 }; expect(limit({ ...opts, max: null })).toBe(10);",
        "const opts: { max?: number } = { max: 3 }; delete opts.max; expect(limit({ ...opts })).toBe(10);",
        "const opts: { max?: number } = { max: 3 }; const other = opts; delete other.max; expect(limit({ ...opts })).toBe(10);",
        "const opts = { get max() { return null; } }; expect(limit({ ...opts })).toBe(10);",
        "const opts = { max: 3 }; expect(limit({ ...opts })).toBe(3); });\nit('omitted', () => { expect(limit({})).toBe(10);",
    ] {
        let found = copied_option("copied-enters", body)?;
        assert_eq!(found.class, "exposed", "{body}: {}", found.text);
    }
    Ok(())
}

#[test]
fn a_standalone_literal_default_is_a_signature_edit() -> Result<(), String> {
    for (label, head, tail, import) in [
        (
            "declared",
            "export function pick(",
            "}",
            "import { pick } from '../src/lib';",
        ),
        (
            "assigned",
            "exports.pick = function pick(",
            "};",
            "const { pick } = require('../src/lib');",
        ),
    ] {
        let source = format!("{head}\n  name,\n  pad = '-',\n) {{\n  return name + pad;\n{tail}\n");
        let test = format!(
            "import {{ expect, test }} from 'vitest';\n{import}\ntest('picks', () => {{\n  const ch = String.fromCharCode(33);\n  expect(pick('x', ch)).toBe('x!');\n}});\n"
        );
        let found = owner_finding(
            label,
            &[("src/lib.ts", &source), ("tests/lib.test.ts", &test)],
            "src/lib.ts",
            (3, "  pad = ' ',"),
            "pick",
        )?;
        assert_unknown(&found, label)?;
        assert_ne!(found.family, "field_construction", "{label}");
    }
    Ok(())
}

#[test]
fn a_standalone_literal_assignment_to_a_parameter_in_the_body_is_still_a_write()
-> Result<(), String> {
    let source = "export function f(name, pad = ' ') {\n  pad = 'y'\n  return name + pad;\n}\n";
    let test = "import { expect, test } from 'vitest';\nimport { f } from '../src/lib';\ntest('assigns', () => { expect(f('z')).toBe('zx'); });\n";
    let found = owner_finding(
        "body-assignment",
        &[("src/lib.ts", source), ("tests/lib.test.ts", test)],
        "src/lib.ts",
        (2, "  pad = 'x'"),
        "f",
    )?;
    assert_eq!(found.family, "field_construction");
    Ok(())
}

#[test]
fn a_call_that_omits_the_changed_default_infects() -> Result<(), String> {
    let found = finding_for("omit", "  expect(f(2)).toBe(8);")?;
    if !found
        .text
        .contains("typescript_infection: yes (default_applied)")
    {
        return Err(format!(
            "expected default_applied infection: {}",
            found.text
        ));
    }
    // #17065: literal evaluation shows `8` tracks `n = 3` vs `n = 4` here.
    if found.class != "exposed" {
        return Err(format!(
            "omitting call with discriminating exact assertion must read exposed: {}",
            found.text
        ));
    }
    Ok(())
}

#[test]
fn a_same_result_default_change_stays_weakly_exposed() -> Result<(), String> {
    let owner = "export function f(x: number, n: number = 4): number {\n  return x * n;\n}\n";
    let old_line = "export function f(x: number, n: number = 3): number {";
    let test = "import { expect, test } from 'vitest';\nimport { f } from '../src/lib';\ntest('case', () => {\n  expect(f(0)).toBe(0);\n});\n";
    let found = owner_finding(
        "same-value",
        &[("src/lib.ts", owner), ("tests/lib.test.ts", test)],
        "src/lib.ts",
        (1, old_line),
        "f",
    )?;
    if !found
        .text
        .contains("typescript_infection: yes (default_applied)")
    {
        return Err(format!(
            "expected default_applied infection: {}",
            found.text
        ));
    }
    if found.class != "weakly_exposed" {
        return Err(format!(
            "same evaluated result must not credit exposed: {}",
            found.text
        ));
    }
    Ok(())
}

#[test]
fn a_bare_call_that_omits_the_changed_default_also_infects() -> Result<(), String> {
    let found = finding_for("omit-bare", "  f(2);")?;
    if found.class != "weakly_exposed"
        || !found
            .text
            .contains("typescript_infection: yes (default_applied)")
    {
        return Err(format!("expected infection yes: {}", found.text));
    }
    Ok(())
}

#[test]
fn a_call_that_passes_the_argument_is_not_credited_for_the_default() -> Result<(), String> {
    let found = finding_for("filled", "  expect(f(2, 3)).toBe(6);")?;
    if found.text.contains("default_applied") {
        return Err(format!("a filled call must not infect: {}", found.text));
    }
    Ok(())
}

#[test]
fn an_ambiguous_argument_keeps_infection_unknown() -> Result<(), String> {
    for (label, body) in [
        ("undefined-unread", "  f(2, undefined);"),
        ("identifier", "  const k = 3;\n  expect(f(2, k)).toBe(6);"),
        ("spread", "  const a = [2];\n  expect(f(...a)).toBe(8);"),
        (
            "mixed-loose",
            "  expect(f(2)).toBeGreaterThan(0);\n  expect(f(2, 3)).toBe(6);",
        ),
        ("mixed-unread", "  f(2);\n  expect(f(2, 3)).toBe(6);"),
    ] {
        let found = finding_for(label, body)?;
        assert_unknown(&found, label)?;
    }
    Ok(())
}

#[test]
fn division_after_a_postfix_update_does_not_hide_a_passed_argument() -> Result<(), String> {
    // `i++ / 2, 3, j / 4` is three arguments. Reading the `/` after `i++` as
    // a regex opener once swallowed the commas, so the call looked like it
    // omitted `n` and earned false `default_applied` credit.
    for (label, body) in [
        (
            "postfix-inc",
            "  let i = 1, j = 2;\n  expect(f(i++ / 2, 3, j / 4)).toBe(6);",
        ),
        (
            "postfix-dec",
            "  let i = 1, j = 2;\n  expect(f(i-- / 2, 3, j / 4)).toBe(6);",
        ),
        (
            "non-null",
            "  let i: any = 1, j: any = 2;\n  expect(f(i! / 2, 3, j! / 4)).toBe(6);",
        ),
    ] {
        let found = finding_for(label, body)?;
        if found.text.contains("default_applied") {
            return Err(format!(
                "{label}: a filled call must not infect: {}",
                found.text
            ));
        }
    }
    Ok(())
}

#[test]
fn division_in_an_argument_cannot_earn_default_not_applied_credit() -> Result<(), String> {
    // The real arguments are `i! / 2`, `undefined`, `j! / 4`, `5`, so the
    // changed default at index 1 applies. A reader that opens a regex at the
    // first `/` sees two arguments and puts `5` at index 1, which would read
    // as "every call fills the default".
    let owner = "export function f(x: number, n: number = 4, m: number = 0, k: number = 0): number {\n  return x * n + m + k;\n}\n";
    let old = "export function f(x: number, n: number = 3, m: number = 0, k: number = 0): number {";
    let test = "import { expect, test } from 'vitest';\nimport { f } from '../src/lib';\ntest('case', () => {\n  let i: any = 1, j: any = 2;\n  expect(f(i! / 2, undefined, j! / 4, 5)).toBe(5);\n});\n";
    let found = owner_finding(
        "non-null-unused",
        &[("src/lib.ts", owner), ("tests/lib.test.ts", test)],
        "src/lib.ts",
        (1, old),
        "f",
    )?;
    if found.text.contains("default_not_applied") || found.text.contains("default_applied") {
        return Err(format!(
            "a call that leaves the default to apply must not earn default credit: {}",
            found.text
        ));
    }
    Ok(())
}

#[test]
fn a_nested_template_argument_keeps_infection_unknown() -> Result<(), String> {
    // `f(`${`)`}`, 3)` fills `n`; the flat quote reader pairs the inner
    // backtick with the outer one and stops at the inner `)`.
    let found = finding_for("template", "  expect(f(`${`)`}` as any, 3)).toBe(6);")?;
    assert_unknown(&found, "template")
}

/// #20797: the usual pair of tests passes the argument once and leaves it out
/// once. The exact value of the omitting call fails on one version whatever
/// the other call passes, so the pair keeps its credit in both layouts.
#[test]
fn an_exact_omitting_call_is_credited_beside_a_filled_one() -> Result<(), String> {
    let given = "expect(f(1)).toBe(2)";
    let default = "expect(f()).toBe(8)";
    let apart =
        format!("test('given', () => {{ {given} }})\ntest('default', () => {{ {default} }})\n");
    for (layout, owner) in [
        ("arrow", "export const f = (n = 4) => n * 2\n"),
        ("line", "export function f(n = 4) { return n * 2 }\n"),
        ("block", "export function f(n = 4) {\n  return n * 2;\n}\n"),
    ] {
        for (case, body, class) in [
            ("apart", apart.clone(), "exposed"),
            (
                "given-first",
                format!("test('both', () => {{\n  {given}\n  {default}\n}})\n"),
                "exposed",
            ),
            (
                "default-first",
                format!("test('both', () => {{\n  {default}\n  {given}\n}})\n"),
                "exposed",
            ),
            (
                "unread",
                format!("test('both', () => {{\n  f()\n  {given}\n}})\n"),
                "infection_unknown",
            ),
            (
                "same-value",
                apart.replace(default, "expect(f() > 0).toBe(true)"),
                "infection_unknown",
            ),
        ] {
            let label = format!("{layout}-{case}");
            let test = format!(
                "import {{ expect, test }} from 'vitest'\nimport {{ f }} from '../src/lib'\n{body}"
            );
            let old = owner
                .lines()
                .next()
                .unwrap_or_default()
                .replacen("n = 4", "n = 3", 1);
            let found = owner_finding(
                &label,
                &[("src/lib.ts", owner), ("tests/lib.test.ts", &test)],
                "src/lib.ts",
                (1, &old),
                "f",
            )?;
            assert_eq!(found.class, class, "{label}: {}", found.text);
        }
    }
    Ok(())
}

#[test]
fn a_second_import_name_that_passes_the_argument_is_a_mixed_test() -> Result<(), String> {
    // `g (2, 3)` with a space before the paren is the same call; the alias
    // intake once required `g(` and dropped the binding (#17004 review).
    for (label, call) in [
        ("alias-mixed", "g(2, 3)"),
        ("alias-mixed-space", "g (2, 3)"),
        ("direct-mixed-space", "f (2, 3)"),
    ] {
        for (omitted, class) in [
            ("expect(f(2)).toBeGreaterThan(0)", "infection_unknown"),
            // An exact value of the omitting call needs no other call (#20797).
            ("expect(f(2)).toBe(8)", "exposed"),
        ] {
            // A call with a space before its `(` may stay unread, and then the
            // exact value earns nothing either.
            if class == "exposed" && call.contains(" (") {
                continue;
            }
            let test = format!(
                "import {{ expect, test }} from 'vitest';\nimport {{ f, f as g }} from '../src/lib';\ntest('case', () => {{\n  {omitted};\n  expect({call}).toBe(6);\n}});\n"
            );
            let found = owner_finding(
                label,
                &[("src/lib.ts", OWNER), ("tests/lib.test.ts", &test)],
                "src/lib.ts",
                (1, OLD_LINE),
                "f",
            )?;
            assert_eq!(found.class, class, "{label}: {omitted}: {}", found.text);
        }
    }
    Ok(())
}

/// `assert.equal` of Node's strict assert module checks the default as
/// `strictEqual` does, for a call that omits the argument.
#[test]
fn an_equal_of_the_strict_assert_module_checks_the_changed_default() -> Result<(), String> {
    for (label, import, call, credited) in [
        ("strict", "node:assert/strict", "f(2), 8", true),
        ("filled", "node:assert/strict", "f(2, 5), 10", false),
        ("loose", "node:assert", "f(2), 8", false),
    ] {
        let test = format!(
            "import test from 'node:test';\nimport assert from '{import}';\nimport {{ f }} from '../src/lib';\ntest('case', () => {{\n  assert.equal({call});\n}});\n"
        );
        let found = owner_finding(
            label,
            &[("src/lib.ts", OWNER), ("tests/lib.test.ts", &test)],
            "src/lib.ts",
            (1, OLD_LINE),
            "f",
        )?;
        assert_eq!(
            found.class == "exposed",
            credited,
            "{label}: {}",
            found.text
        );
    }
    Ok(())
}

/// A label, the test's import lines, an extra workspace file, and the
/// filled call.
type RouteCase = (
    &'static str,
    &'static str,
    Option<(&'static str, &'static str)>,
    &'static str,
);

#[test]
fn a_filled_call_through_another_route_to_the_owner_is_a_mixed_test() -> Result<(), String> {
    // Each case omits `n` in `f(2)` but also fills it through a route the
    // call reader does not follow: an alias the owner's own module exports,
    // a body-local loader, a spaced namespace subscript, or a name another
    // workspace module re-exports or rebinds (#17004 review). The omitting call
    // is read loosely: its exact value would earn credit by itself (#20797).
    let cases: [RouteCase; 7] = [
        (
            "same-module-alias-export",
            "import { f, multiply } from '../src/lib';",
            Some((
                "src/lib.ts",
                "export function f(x: number, n: number = 4): number {\n  return x * n;\n}\nexport { f as multiply };\n",
            )),
            "multiply(2, 3)",
        ),
        (
            "same-module-const-rebind",
            "import { f, h } from '../src/lib';",
            Some((
                "src/lib.ts",
                "export function f(x: number, n: number = 4): number {\n  return x * n;\n}\nexport const h = f;\n",
            )),
            "h(2, 3)",
        ),
        (
            "body-require",
            "import { f } from '../src/lib';",
            None,
            "require('../src/lib').f(2, 3)",
        ),
        (
            "ns-subscript-space",
            "import { f } from '../src/lib';\nimport * as m from '../src/lib';",
            None,
            "m [ 'f' ](2, 3)",
        ),
        (
            "ns-subscript-inner-space",
            "import { f } from '../src/lib';\nimport * as m from '../src/lib';",
            None,
            "m[ \"f\" ](2, 3)",
        ),
        (
            "renaming-reexport",
            "import { f } from '../src/lib';\nimport { g } from '../src/ren';",
            Some(("src/ren.ts", "export { f as g } from './lib';\n")),
            "g(2, 3)",
        ),
        (
            "rebinding-module",
            "import { f } from '../src/lib';\nimport { g } from '../src/ren';",
            Some((
                "src/ren.ts",
                "import { f } from './lib';\nexport const g = f;\n",
            )),
            "g(2, 3)",
        ),
    ];
    for (label, imports, extra, call) in cases {
        let run = |label: &str, filled: &str| {
            let test = format!(
                "import {{ expect, test }} from 'vitest';\n{imports}\ntest('case', () => {{\n  expect(f(2)).toBeGreaterThan(0);\n{filled}}});\n"
            );
            let mut files = vec![("src/lib.ts", OWNER), ("tests/lib.test.ts", test.as_str())];
            if let Some(file) = extra {
                files.push(file);
            }
            owner_finding(label, &files, "src/lib.ts", (1, OLD_LINE), "f")
        };
        // Control: the same imports and files without the filled call still
        // earn the default, so the refusal below is the filled route's doing.
        let control = run(&format!("{label}-control"), "")?;
        if !control
            .text
            .contains("typescript_infection: yes (default_applied)")
        {
            return Err(format!(
                "{label} control: the omitting call alone must infect: {}",
                control.text
            ));
        }
        let found = run(label, &format!("  expect({call}).toBe(6);\n"))?;
        if found.text.contains("default_applied") {
            return Err(format!(
                "{label}: a filled route must not infect: {}",
                found.text
            ));
        }
    }
    Ok(())
}

#[test]
fn a_namespace_default_member_that_passes_the_argument_is_a_mixed_test() -> Result<(), String> {
    // A default-exported owner is reachable as `lib.default`, which the call
    // reader does not follow, so `f(2); lib.default(2, 3);` must not credit
    // the default. The control without the namespace call proves the
    // default-export fixture reaches the rule (#17004 review).
    const DEFAULT_OWNER: &str =
        "export default function f(x: number, n: number = 4): number {\n  return x * n;\n}\n";
    const DEFAULT_OLD_LINE: &str = "export default function f(x: number, n: number = 3): number {";
    let run = |label: &str, extra: &str| {
        let test = format!(
            "import {{ expect, test }} from 'vitest';\nimport f, * as lib from '../src/lib';\ntest('case', () => {{\n  expect(f(2)).toBe(8);\n{extra}}});\n"
        );
        owner_finding(
            label,
            &[
                ("src/lib.ts", DEFAULT_OWNER),
                ("tests/lib.test.ts", test.as_str()),
            ],
            "src/lib.ts",
            (1, DEFAULT_OLD_LINE),
            "f",
        )
    };
    let control = run("ns-default-control", "")?;
    if !control
        .text
        .contains("typescript_infection: yes (default_applied)")
    {
        return Err(format!(
            "control: an omitting default-import call must infect: {}",
            control.text
        ));
    }
    let mixed = run("ns-default-mixed", "  expect(lib.default(2, 3)).toBe(6);\n")?;
    if mixed.text.contains("default_applied") {
        return Err(format!(
            "lib.default(2, 3) fills the argument and must not infect: {}",
            mixed.text
        ));
    }
    Ok(())
}

#[test]
fn an_owner_export_alias_is_counted_but_another_export_is_not() -> Result<(), String> {
    // The owner module's other bindings decide whether a second imported
    // name reaches the owner: `multiply` re-exports `f`, `add` does not,
    // whether the export clause is grouped, split or spread over lines
    // (#17004 review).
    const BODY: &str = "export function f(x: number, n: number = 4): number {\n  return x * n;\n}\nexport function add(a: number, b: number): number {\n  return a + b;\n}\n";
    let run = |label: &str, exports: &str, import: &str, second: &str| {
        let owner = format!("{BODY}{exports}");
        let test = format!(
            "import {{ expect, test }} from 'vitest';\nimport {{ f, {import} }} from '../src/lib';\ntest('case', () => {{\n  expect(f(2)).toBe(8);\n  expect({second}).toBe(6);\n}});\n"
        );
        owner_finding(
            label,
            &[
                ("src/lib.ts", owner.as_str()),
                ("tests/lib.test.ts", test.as_str()),
            ],
            "src/lib.ts",
            (1, OLD_LINE),
            "f",
        )
    };
    let credited = "typescript_infection: yes (default_applied)";
    let unrelated: [(&str, &str); 4] = [
        (
            "grouped-unrelated",
            "export { f as multiply, add as plus };\n",
        ),
        (
            "split-unrelated",
            "export { f as multiply };\nexport { add as plus };\n",
        ),
        (
            "unicode-test-string-unrelated",
            "export { f as multiply };\n",
        ),
        (
            "unicode-string-unrelated",
            "export { f as multiply };\nexport const label = \"\\u0041\";\n",
        ),
    ];
    for (label, exports) in unrelated {
        // An escape inside a test string is literal text, not code.
        let second = if label == "unicode-test-string-unrelated" {
            "add(2, \"\\u0034\".length + 3)"
        } else {
            "add(2, 4)"
        };
        let found = run(label, exports, "add", second)?;
        if !found.text.contains(credited) {
            return Err(format!(
                "{label}: an unrelated export must keep the omitted-default reading: {}",
                found.text
            ));
        }
    }
    // Each module is valid JavaScript: `add` is exported once, as `plus`.
    let aliased: [(&str, &str, &str); 4] = [
        (
            "grouped-alias",
            "export { f as multiply, add as plus };\n",
            "multiply(2, 3)",
        ),
        (
            "split-alias",
            "export { add as plus };\nexport { f as multiply };\n",
            "multiply(2, 3)",
        ),
        (
            "multiline-alias",
            "export {\n  add as plus,\n  f as\n  multiply\n};\n",
            "multiply(2, 3)",
        ),
        (
            // `\u006dultiply` is `multiply` spelled with an escape in code.
            "escaped-alias-call",
            "export { f as multiply };\n",
            "\\u006dultiply(2, 3)",
        ),
    ];
    for (label, exports, call) in aliased {
        let found = run(label, exports, "multiply", call)?;
        assert_unknown(&found, label)?;
    }
    Ok(())
}

/// Runs the issue's edit, the default of `f` from 3 to 4, on `owner` (with `4`
/// already written) and a test that imports the class.
fn method_finding(
    label: &str,
    owner: &str,
    line: usize,
    test_body: &str,
) -> Result<OwnerFinding, String> {
    let test = format!(
        "import {{ expect, test }} from 'vitest';\nimport {{ C }} from '../src/lib';\ntest('case', () => {{\n  {test_body}\n}});\n"
    );
    let new = owner
        .lines()
        .nth(line - 1)
        .ok_or_else(|| format!("{label}: no line {line}"))?;
    let old = new.replacen("n = 4", "n = 3", 1);
    assert_ne!(old, new, "{label}");
    owner_finding(
        label,
        &[("src/lib.ts", owner), ("tests/lib.test.ts", &test)],
        "src/lib.ts",
        (line, &old),
        "f",
    )
}

/// #20530: the line breaks of a method do not change what a default edit reads
/// as, whether the test discriminates the default or not.
#[test]
fn a_method_default_reads_the_same_on_one_line_and_on_three() -> Result<(), String> {
    for (label, modifiers, value, test_body, class) in [
        (
            "inline",
            "",
            "n * 2",
            "expect(new C().f()).toBe(8);",
            "exposed",
        ),
        (
            "local",
            "",
            "n * 2",
            "const c = new C(); expect(c.f()).toBe(8);",
            "exposed",
        ),
        (
            "result-local",
            "",
            "n * 2",
            "const c: C = new C(); const r = c.f(); expect(r).toBe(8);",
            "exposed",
        ),
        (
            "static",
            "static ",
            "n * 2",
            "expect(C.f()).toBe(8);",
            "exposed",
        ),
        (
            "same-result",
            "",
            "n % 1",
            "expect(new C().f()).toBe(0);",
            "weakly_exposed",
        ),
        (
            "smoke",
            "",
            "n * 2",
            "expect(new C().f()).toBeGreaterThan(0);",
            "weakly_exposed",
        ),
        (
            "unread-field",
            "",
            "n * this.k",
            "expect(new C().f()).toBe(0);",
            "weakly_exposed",
        ),
        (
            "mixed",
            "",
            "n * 2",
            "expect(new C().f(4)).toBe(8); new C().f();",
            "infection_unknown",
        ),
        (
            "passed",
            "",
            "n * 2",
            "expect(new C().f(4)).toBe(8);",
            "reachable_unrevealed",
        ),
    ] {
        for (layout, open, close) in [("one", " ", " "), ("three", "\n    ", "\n  ")] {
            let owner = format!(
                "export class C {{\n  k = 0;\n  {modifiers}f(n = 4) {{{open}return {value};{close}}}\n}}\n"
            );
            let label = format!("{label}-{layout}");
            let found = method_finding(&label, &owner, 3, test_body)?;
            assert_eq!(found.class, class, "{label}: {}", found.text);
            assert_eq!(found.family, "predicate", "{label}: {}", found.text);
        }
    }
    Ok(())
}

/// A call that is not shown to run this method's changed default earns nothing.
#[test]
fn a_method_default_is_not_credited_through_another_receiver() -> Result<(), String> {
    let owner =
        "export class C {\n  f(n = 4) {\n    return n * 2;\n  }\n}\nexport class S extends C {}\n";
    for (label, test_body) in [
        (
            "other-class",
            "class D { f() { return 8; } } expect(new D().f()).toBe(8); new C().f();",
        ),
        (
            "assigned",
            "const c = new C(); c.f = () => 8; expect(c.f()).toBe(8);",
        ),
    ] {
        let found = method_finding(label, owner, 2, test_body)?;
        assert_ne!(found.class, "exposed", "{label}: {}", found.text);
    }
    for (label, method) in [("async", "async f(n = 4)"), ("generator", "*f(n = 4)")] {
        let owner = format!("export class C {{\n  {method} {{\n    return n * 2;\n  }}\n}}\n");
        let found = method_finding(label, &owner, 2, "expect(new C().f()).toBe(8);")?;
        assert_ne!(found.class, "exposed", "{label}: {}", found.text);
    }
    Ok(())
}

/// #20530: a one-line arrow's recorded source ends before the statement's `;`.
#[test]
fn an_arrow_default_reads_the_same_in_every_layout() -> Result<(), String> {
    for (label, owner) in [
        ("arrow-one", "export const f = (n = 4) => n * 2;\n"),
        ("arrow-wrapped", "export const f = (n = 4) =>\n  n * 2;\n"),
        (
            "arrow-block",
            "export const f = (n = 4) => {\n  return n * 2;\n};\n",
        ),
    ] {
        let first = owner.lines().next().unwrap_or_default();
        let old = first.replacen("n = 4", "n = 3", 1);
        for (case, body, class) in [
            ("omit", "expect(f()).toBe(8);", "exposed"),
            ("mixed", "expect(f(4)).toBe(8); f();", "infection_unknown"),
        ] {
            let test = format!(
                "import {{ expect, test }} from 'vitest';\nimport {{ f }} from '../src/lib';\ntest('case', () => {{\n  {body}\n}});\n"
            );
            let label = format!("{label}-{case}");
            let found = owner_finding(
                &label,
                &[("src/lib.ts", owner), ("tests/lib.test.ts", &test)],
                "src/lib.ts",
                (1, &old),
                "f",
            )?;
            assert_eq!(found.class, class, "{label}: {}", found.text);
        }
    }
    Ok(())
}

/// #20797: a method that adds the parameter to a member the evaluator cannot
/// read still gives another result for each default, and an explicit
/// `undefined` takes the default.
#[test]
fn an_omitting_call_is_credited_through_a_member_and_an_explicit_undefined() -> Result<(), String> {
    let class = |body: &str| {
        format!("export class K {{\n  n = 1;\n  inc(by = 2) {{ return {body}; }}\n}}\n")
    };
    let sum = class("this.n + by");
    let arrow = "export const f = (n = 4) => n * 2\n".to_string();
    for (label, owner, (line, name), body, credited) in [
        (
            "inline",
            &sum,
            (3, "inc"),
            "expect(new K().inc()).toBe(3)",
            true,
        ),
        (
            "local",
            &sum,
            (3, "inc"),
            "const k = new K()\n  expect(k.inc()).toBe(3)",
            true,
        ),
        (
            "given",
            &sum,
            (3, "inc"),
            "expect(new K().inc(1)).toBe(2)",
            false,
        ),
        (
            "member of a member",
            &class("this.n.at(by)"),
            (3, "inc"),
            "expect(new K().inc()).toBe(3)",
            false,
        ),
        (
            "product of zero",
            &class("this.n * by"),
            (3, "inc"),
            "expect(new K().inc()).toBe(0)",
            false,
        ),
        (
            "undefined",
            &arrow,
            (1, "f"),
            "expect(f(undefined)).toBe(8)",
            true,
        ),
        ("null", &arrow, (1, "f"), "expect(f(null)).toBe(0)", false),
    ] {
        let test = format!(
            "import {{ expect, test }} from 'vitest'\nimport {{ f, K }} from '../src/lib'\ntest('t', () => {{\n  {body}\n}})\n"
        );
        let changed = owner.lines().nth(line - 1).unwrap_or_default();
        let old = changed
            .replacen("by = 2", "by = 1", 1)
            .replacen("n = 4", "n = 3", 1);
        let found = owner_finding(
            &format!("omitted-{}", label.replace(' ', "-")),
            &[("src/lib.ts", owner), ("tests/lib.test.ts", &test)],
            "src/lib.ts",
            (line, &old),
            name,
        )?;
        assert_eq!(
            found.class == "exposed",
            credited,
            "{label}: {}",
            found.text
        );
    }
    Ok(())
}

#[test]
fn an_argument_that_may_throw_keeps_infection_unknown() -> Result<(), String> {
    // `f(boom())` evaluates `boom()` before `f` starts; if it throws, `f`
    // never runs and the omitted default never applies (#17004 review). A
    // call, member read or `new` in an argument withholds the credit; a
    // literal, negated number, identifier or literal-only object keeps it.
    let refused = [
        (
            "throwing-call-argument",
            "  const boom = (): number => {\n    throw new Error('stop');\n  };\n  expect(() => f(boom())).toThrow('stop');",
        ),
        (
            "member-argument",
            "  const box = { v: 2 };\n  expect(f(box.v)).toBe(8);",
        ),
        (
            "new-argument",
            "  expect(f(new Number(2) as unknown as number)).toBe(8);",
        ),
        (
            "computed-key-object-argument",
            "  const k = (): string => 'v';\n  expect(f({ [k()]: 2 } as unknown as number)).toBeNaN();",
        ),
    ];
    for (label, body) in refused {
        let found = finding_for(label, body)?;
        assert_unknown(&found, label)?;
    }
    let credited = [
        ("negated-literal-argument", "  expect(f(-2)).toBe(-8);"),
        (
            "identifier-argument",
            "  const two = 2;\n  expect(f(two)).toBe(8);",
        ),
        (
            "literal-object-argument",
            "  expect(f({ v: 2 } as unknown as number)).toBeNaN();",
        ),
    ];
    for (label, body) in credited {
        let found = finding_for(label, body)?;
        if !found
            .text
            .contains("typescript_infection: yes (default_applied)")
        {
            return Err(format!(
                "{label}: an argument that evaluates without running code keeps the default credit: {}",
                found.text
            ));
        }
    }
    Ok(())
}

/// The owner `src/lib.ts` with `params` before the changed `n` default.
fn earlier_parameter_finding(
    label: &str,
    params: &str,
    call: &str,
) -> Result<OwnerFinding, String> {
    let owner = format!("export function f({params}, n: number = 4): number {{\n  return n;\n}}\n");
    let old = format!("export function f({params}, n: number = 3): number {{");
    let test = format!(
        "import {{ expect, test }} from 'vitest';\nimport {{ f }} from '../src/lib';\ntest('case', () => {{\n  expect({call}).toBe(4);\n}});\n"
    );
    owner_finding(
        label,
        &[("src/lib.ts", &owner), ("tests/lib.test.ts", &test)],
        "src/lib.ts",
        (1, &old),
        "f",
    )
}

#[test]
fn an_earlier_parameter_that_may_throw_keeps_infection_unknown() -> Result<(), String> {
    // Binding the earlier parameters runs before the changed default is
    // read: a destructured earlier parameter given `undefined`, or an
    // omitted earlier parameter whose own default throws or reads a
    // binding still in its temporal dead zone, stops the call first
    // (#17004 and #17056 reviews). Plain identifier bindings with no default or
    // a literal default keep the credit.
    let refused = [
        (
            "destructured-earlier",
            "{ a }: { a: number }",
            "f(undefined as unknown as { a: number })",
        ),
        ("array-earlier", "[a]: number[]", "f([1])"),
        ("call-earlier-default", "a: number = Number(1)", "f()"),
        (
            "later-parameter-default",
            "a: number = b, b: number = 1",
            "f()",
        ),
        ("own-parameter-default", "a: number = a", "f()"),
        (
            "nested-binding-default",
            "a: { x: number[] } = { x: [b] }, b: number = 1",
            "f()",
        ),
    ];
    let mut credited_wrongly = Vec::new();
    for (label, params, call) in refused {
        let found = earlier_parameter_finding(label, params, call)?;
        if found.text.contains("default_applied") {
            credited_wrongly.push(label);
            continue;
        }
        // No infection credit of any kind, and the class never rises to
        // exposed. These owners return `n` directly, so the ladder reads
        // weakly_exposed with no infection line once the credit is withheld;
        // the credited controls below carry `typescript_infection: yes` on
        // the same owner shape.
        if found.text.contains("typescript_infection: yes") || found.class == "exposed" {
            return Err(format!(
                "{label}: a withheld credit must leave no infection credit: {}",
                found.text
            ));
        }
    }
    if !credited_wrongly.is_empty() {
        return Err(format!(
            "an earlier binding that may throw withholds the default credit: {credited_wrongly:?}"
        ));
    }
    let credited = [
        ("plain-earlier", "a: number", "f(1)"),
        ("optional-earlier", "a?: number", "f()"),
        ("literal-default-earlier", "a: number = 1", "f()"),
    ];
    for (label, params, call) in credited {
        let found = earlier_parameter_finding(label, params, call)?;
        if !found
            .text
            .contains("typescript_infection: yes (default_applied)")
        {
            return Err(format!(
                "{label}: plain earlier bindings keep the default credit: {}",
                found.text
            ));
        }
    }
    Ok(())
}

fn property_finding(label: &str, setup: &str, body: &str) -> Result<OwnerFinding, String> {
    let owner = format!(
        "export function limit(options: {{ max?: number }}) {{\n{setup}  return options.max ?? 20;\n}}\n"
    );
    let line = setup.lines().count() + 2;
    let test = format!(
        "import {{ expect, test }} from 'vitest';\nimport {{ limit }} from '../src/lib';\ntest('first', () => {{\n{body}\n}});\n"
    );
    owner_finding(
        label,
        &[
            ("src/lib.ts", &owner),
            ("tests/lib.test.ts", &test),
            ("package.json", r#"{"devDependencies":{"vitest":"1.6.0"}}"#),
        ],
        "src/lib.ts",
        (line, "  return options.max ?? 10;"),
        "limit",
    )
}

#[test]
fn changed_property_fallback_guidance_is_scoped_to_the_asserted_calls() -> Result<(), String> {
    let filled = "expect(limit({max: 3})).toBe(3);";
    for (label, body) in [
        ("filled", filled.to_string()),
        ("zero", "expect(limit({max: 0})).toBe(0);".to_string()),
        ("other-call", format!("limit({{}});\n{filled}")),
        (
            "other-test",
            format!("{filled}\n}});\ntest('second', () => {{\nlimit({{}});"),
        ),
    ] {
        let fixture = property_finding(label, "", &body)?;
        let found = fixture.json()?;
        let output = check(&fixture.workspace.0, "human")?;
        let human = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
        let human = human.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            human.contains("Why unknown: The calls to `limit`"),
            "{human}"
        );
        assert!(
            human.contains("try the input described in the Next step"),
            "{human}"
        );
        assert!(
            !human.contains("add or strengthen the test by hand"),
            "{human}"
        );
        assert_eq!(found["classification"], "infection_unknown", "{label}");
        assert_eq!(found["ripr"]["infect"]["state"], "unknown", "{label}");
        let facts = found["activation"]["missing_discriminators"]
            .as_array()
            .ok_or("missing activation evidence")?;
        assert_eq!(facts.len(), 1, "{label}: {facts:?}");
        let reason = facts[0]["reason"].as_str().ok_or("no reason")?;
        assert!(
            reason.contains("whole result ripr could read under a strong assertion"),
            "{reason}"
        );
        assert_eq!(found["ripr"]["infect"]["summary"], reason);
        let input = facts[0]["value"].as_str().ok_or("no input")?;
        assert!(
            input.contains("omits `max`") && input.contains("`20` fallback"),
            "{input}"
        );
        let card = &found["typescript_preview_card"];
        assert_eq!(card["missing_discriminator"], input);
        assert!(
            found["missing"]
                .as_array()
                .is_some_and(|missing| missing.iter().any(|item| item
                    .as_str()
                    .is_some_and(|summary| summary.contains("is unknown. Repair route:")))),
            "{label}: {found}"
        );
        assert!(
            card["suggested_assertion_shape"]
                .as_str()
                .is_some_and(|shape| shape.contains(input))
        );
        assert!(
            found["recommended_next_step"]
                .as_str()
                .is_some_and(|step| step.contains(input))
        );
        assert_eq!(card["repair_packet_ready"], false, "{label}");
    }
    Ok(())
}

#[test]
fn changed_property_fallback_guidance_requires_a_readable_non_nullish_input() -> Result<(), String>
{
    let filled = "expect(limit({max: 3})).toBe(3);";
    let omitted = "expect(limit({})).toBe(10);";
    let entered = property_finding("omitted", "", omitted)?.json()?;
    assert_eq!(entered["classification"], "exposed");
    for (label, setup, body) in [
        ("entered", "", omitted.to_string()),
        ("mixed-assertions", "", format!("{filled}\n{omitted}")),
        (
            "mixed-tests",
            "",
            format!("{filled}\n}});\ntest('second', () => {{\n{omitted}"),
        ),
        (
            "spread",
            "",
            "const opts = {max: 3};\nexpect(limit({...opts})).toBe(3);".to_string(),
        ),
        (
            "opaque",
            "",
            "const opts = load();\nexpect(limit(opts)).toBe(3);".to_string(),
        ),
        (
            "reassigned",
            "",
            "let opts = {max: 3};\nopts = {};\nexpect(limit(opts)).toBe(20);".to_string(),
        ),
        (
            "owner-mutated",
            "  delete options.max;\n",
            filled.to_string(),
        ),
        (
            "owner-alias",
            "  const alias = options;\n  delete alias.max;\n",
            filled.to_string(),
        ),
    ] {
        let found = property_finding(label, setup, &body)?.json()?;
        assert_eq!(
            found["activation"]["missing_discriminators"],
            serde_json::json!([]),
            "{label}"
        );
        assert!(
            found["typescript_preview_card"]["missing_discriminator"].is_null(),
            "{label}"
        );
    }
    Ok(())
}
