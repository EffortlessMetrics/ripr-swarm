//! Related-test discovery through file-level aliases (#18016).
//!
//! Three declarations the discovery used to miss, each pinned through
//! `ripr check` (the production path) with a discriminating control:
//!
//! - a test registered through a top-level alias of the runner's `test`
//!   function (`const testX = cond ? test.skip : test;`, p-limit). An
//!   unresolved condition may select `.skip`, so such a test reaches its
//!   owner as a guarded registration with no oracle credit; a literal
//!   condition selects its branch;
//! - a named case that calls the owner through a top-level `const fn =
//!   mod.default` pick off an ES namespace import (clsx);
//! - an aliased barrel import (`import { discount as barrelDiscount }`), which
//!   must receive the same boundary witness as the direct-name import.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, body: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, body).map_err(|error| format!("write {}: {error}", path.display()))
}

/// A workspace holding `files` plus `change.diff`, which rewrites the single
/// line of `owner_file` that reads `old_line` into `new_line`. The owner file
/// on disk is the edited (`new`) version.
fn workspace(
    files: &[(&str, &str)],
    owner_file: &str,
    old_line: &str,
    new_line: &str,
) -> Result<Workspace, String> {
    let call = COUNTER.fetch_add(1, Ordering::Relaxed);
    let root =
        std::env::temp_dir().join(format!("ripr-ts-discovery-{}-{call}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let guard = Workspace(root);
    let root = &guard.0;
    write_file(
        root,
        "ripr.toml",
        "[languages]\nenabled = [\"typescript\"]\n",
    )?;
    write_file(
        root,
        "package.json",
        "{\"name\":\"fixture\",\"type\":\"module\",\"scripts\":{\"test\":\"ava\"}}\n",
    )?;
    let mut owner_body = None;
    for (path, body) in files {
        write_file(root, path, body)?;
        if *path == owner_file {
            owner_body = Some(*body);
        }
    }
    let owner_body = owner_body.ok_or("owner file missing from fixture")?;
    let lines: Vec<&str> = owner_body.lines().collect();
    let at = lines
        .iter()
        .position(|line| *line == new_line)
        .ok_or("the edited line is not in the owner file")?;
    let mut diff = format!(
        "diff --git a/{owner_file} b/{owner_file}\n--- a/{owner_file}\n+++ b/{owner_file}\n@@ -1,{} +1,{} @@\n",
        lines.len(),
        lines.len()
    );
    for (index, line) in lines.iter().enumerate() {
        if index == at {
            diff.push_str(&format!("-{old_line}\n+{new_line}\n"));
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    write_file(root, "change.diff", &diff)?;
    Ok(guard)
}

fn check(root: &Path) -> Result<Value, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "json: {error}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

fn rows(json: &Value) -> Result<Vec<Value>, String> {
    json.pointer("/findings/0/related_tests")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| format!("no related_tests in {json}"))
}

fn row_named(rows: &[Value], name: &str) -> Option<Value> {
    rows.iter().find(|row| row["name"] == name).cloned()
}

// ---- (a) a test registered through a runner alias (p-limit) -----------------

const LIMIT_OLD: &str = "\t\tqueue.pop().reject(new Error('cleared'));";
const LIMIT_NEW: &str = "\t\tqueue.pop().run(new Error('cleared'));";
const LIMIT_SOURCE: &str = concat!(
    "export default function pLimit(concurrency) {\n",
    "\tconst queue = [];\n",
    "\tconst generator = () => concurrency;\n",
    "\tgenerator.clearQueue = () => {\n",
    "\t\tqueue.pop().run(new Error('cleared'));\n",
    "\t};\n",
    "\treturn generator;\n",
    "}\n",
);
const ALIAS_CALLS_OWNER: &str = concat!(
    "import test from 'ava';\n",
    "import pLimit from './index.js';\n",
    "\n",
    "const testClearQueueRejects = process.versions.node.startsWith('20.') ? test.skip : test;\n",
    "\n",
    "testClearQueueRejects('clearQueue rejects pending promises', async t => {\n",
    "\tconst limit = pLimit({concurrency: 1, rejectOnClear: true});\n",
    "\tlimit.clearQueue();\n",
    "\tt.is(limit.pendingCount, 0);\n",
    "});\n",
);

fn limit_rows(test_source: &str) -> Result<Vec<Value>, String> {
    let guard = workspace(
        &[("index.js", LIMIT_SOURCE), ("test.js", test_source)],
        "index.js",
        LIMIT_OLD,
        LIMIT_NEW,
    )?;
    rows(&check(&guard.0)?)
}

#[test]
fn a_test_registered_through_a_runner_alias_is_listed() -> Result<(), String> {
    let found = limit_rows(ALIAS_CALLS_OWNER)?;
    let row = row_named(&found, "clearQueue rejects pending promises")
        .ok_or_else(|| format!("the alias-registered test is missing: {found:?}"))?;
    assert_eq!(row["relation_reason"], "direct_owner_call", "{row}");
    // The same test written with the runner itself is listed identically.
    let direct = ALIAS_CALLS_OWNER.replace("testClearQueueRejects(", "test(");
    let direct_rows = limit_rows(&direct)?;
    assert!(
        row_named(&direct_rows, "clearQueue rejects pending promises").is_some(),
        "control: the plain registration is listed: {direct_rows:?}"
    );
    Ok(())
}

#[test]
fn an_alias_registered_test_that_never_calls_the_owner_is_not_listed() -> Result<(), String> {
    let source = concat!(
        "import test from 'ava';\n",
        "import pLimit from './index.js';\n",
        "\n",
        "const testClearQueueRejects = process.versions.node.startsWith('20.') ? test.skip : test;\n",
        "\n",
        "testClearQueueRejects('unrelated helper test', async t => {\n",
        "\tt.is(1 + 1, 2);\n",
        "});\n",
        "\n",
        "test('calls the owner', async t => {\n",
        "\tconst limit = pLimit(1);\n",
        "\tlimit.clearQueue();\n",
        "\tt.is(limit.pendingCount, 0);\n",
        "});\n",
    );
    let found = limit_rows(source)?;
    assert!(
        row_named(&found, "calls the owner").is_some(),
        "control: the owner-calling test is listed: {found:?}"
    );
    assert!(
        row_named(&found, "unrelated helper test").is_none(),
        "{found:?}"
    );
    Ok(())
}

const SKIP_OLD: &str = "    return price - 10;";
const SKIP_NEW: &str = "    return price - 20;";
const SKIP_SOURCE: &str = concat!(
    "export function discount(price) {\n",
    "  if (price >= 100) {\n",
    "    return price - 20;\n",
    "  }\n",
    "  return price;\n",
    "}\n",
);

/// The finding for a `node:test` file whose only test is registered through
/// `const testDiscount = <init>;` (#18016 over-credit audit repro).
fn skip_alias_finding(init: &str) -> Result<Value, String> {
    let test_source = format!(
        concat!(
            "import test from 'node:test';\n",
            "import assert from 'node:assert';\n",
            "import {{ discount }} from '../index.js';\n",
            "\n",
            "const testDiscount = {init};\n",
            "\n",
            "testDiscount('discount takes ten off at 100', () => {{\n",
            "  assert.strictEqual(discount(100), 90);\n",
            "}});\n",
        ),
        init = init
    );
    let guard = workspace(
        &[
            ("index.js", SKIP_SOURCE),
            ("test/index.test.js", &test_source),
        ],
        "index.js",
        SKIP_OLD,
        SKIP_NEW,
    )?;
    let json = check(&guard.0)?;
    json.pointer("/findings/0")
        .cloned()
        .ok_or_else(|| format!("no finding in {json}"))
}

fn finding_rows(finding: &Value) -> Vec<Value> {
    finding["related_tests"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

#[test]
fn a_conditional_skip_alias_reaches_the_owner_but_earns_no_oracle_credit() -> Result<(), String> {
    // `process.platform !== 'plan9'` is true on every real host, so this test
    // is skipped; an unresolved condition may pick `.skip`, so the alias is a
    // guarded registration: listed, never `exposed` (#18016 over-credit audit).
    for init in [
        "process.platform !== 'plan9' ? test.skip : test",
        "process.env.CI ? test : test.skip",
    ] {
        let finding = skip_alias_finding(init)?;
        let found = finding_rows(&finding);
        let row = row_named(&found, "discount takes ten off at 100")
            .ok_or_else(|| format!("{init}: the guarded test still reaches: {found:?}"))?;
        assert_ne!(row["oracle_strength"], "strong", "{init}: {row}");
        assert_eq!(
            finding["classification"], "static_unknown",
            "{init}: {finding}"
        );
        assert!(
            finding["missing"].to_string().contains("under a condition"),
            "{init}: the guard is disclosed: {finding}"
        );
    }
    Ok(())
}

#[test]
fn a_literal_alias_condition_selects_its_branch() -> Result<(), String> {
    // Always the skip: nothing registers, like a direct `test.skip(...)`.
    for init in ["true ? test.skip : test", "0 ? test : test.skip"] {
        let skipped = skip_alias_finding(init)?;
        assert!(
            row_named(&finding_rows(&skipped), "discount takes ten off at 100").is_none(),
            "{init}: {skipped}"
        );
        assert_eq!(
            skipped["classification"], "no_static_path",
            "{init}: {skipped}"
        );
    }
    // Always the runner: the test runs and its exact assertion is credited,
    // the same as a plain alias.
    for init in [
        "false ? test.skip : test",
        "true ? test : test.skip",
        "test",
    ] {
        let finding = skip_alias_finding(init)?;
        assert_eq!(finding["classification"], "exposed", "{init}: {finding}");
    }
    Ok(())
}

#[test]
fn an_unverified_runner_alias_registers_nothing() -> Result<(), String> {
    // Each spelling binds a name the extractor cannot prove is the runner's
    // `test`: a mutable binding, a call result, a branch that is not the
    // runner, and an alias that is reassigned.
    let spellings = [
        "let testClearQueueRejects = test;\n",
        "const testClearQueueRejects = test.extend({});\n",
        "const testClearQueueRejects = process.env.CI ? other : test;\n",
        "const testClearQueueRejects = test.skip;\n",
        "const testClearQueueRejects = test;\ntestClearQueueRejects = other;\n",
    ];
    for spelling in spellings {
        let source = ALIAS_CALLS_OWNER.replace(
            "const testClearQueueRejects = process.versions.node.startsWith('20.') ? test.skip : test;\n",
            spelling,
        );
        let found = limit_rows(&source)?;
        assert!(
            row_named(&found, "clearQueue rejects pending promises").is_none(),
            "{spelling:?} must not register a test: {found:?}"
        );
    }
    Ok(())
}

#[test]
fn only_skip_modifier_aliases_and_default_imports_of_the_runner_register() -> Result<(), String> {
    let line = "const testClearQueueRejects = process.versions.node.startsWith('20.') ? test.skip : test;\n";
    // Refused: other modifiers, a conditional with no plain branch, and a
    // default import that is not a known runner.
    let refused: [&str; 5] = [
        "const testClearQueueRejects = test.only;\n",
        "const testClearQueueRejects = test.serial;\n",
        "const testClearQueueRejects = c ? test.only : test;\n",
        "const testClearQueueRejects = c ? test.serial : test;\n",
        "const testClearQueueRejects = c ? test.skip : test.skip;\n",
    ];
    for spelling in refused {
        let source = ALIAS_CALLS_OWNER.replace(line, spelling);
        let found = limit_rows(&source)?;
        assert!(
            row_named(&found, "clearQueue rejects pending promises").is_none(),
            "{spelling:?} must not register a test: {found:?}"
        );
    }
    // A default import named `test` from a module that is not a known runner.
    let source = ALIAS_CALLS_OWNER.replace("from 'ava'", "from './mytest.js'");
    let found = limit_rows(&source)?;
    assert!(
        row_named(&found, "clearQueue rejects pending promises").is_none(),
        "a non-runner default import must not register: {found:?}"
    );
    Ok(())
}

#[test]
fn an_exported_runner_alias_is_not_read() -> Result<(), String> {
    // Pinned behaviour: `export const t = test` is an export declaration, not
    // a top-level variable statement, so it records nothing. Other modules can
    // import and use the alias, but the file's own registrations through it
    // stay unrecognized (conservative: no credit).
    let source = ALIAS_CALLS_OWNER.replace(
        "const testClearQueueRejects = process.versions.node.startsWith('20.') ? test.skip : test;\n",
        "export const testClearQueueRejects = test;\n",
    );
    let found = limit_rows(&source)?;
    assert!(
        row_named(&found, "clearQueue rejects pending promises").is_none(),
        "{found:?}"
    );
    Ok(())
}

#[test]
fn a_shadowing_binding_of_the_alias_name_registers_nothing() -> Result<(), String> {
    // The alias name is rebound by a callback parameter, an inner `const`, or
    // an inner function: the file no longer has one binding of that name, so
    // the alias is not read and the inner call stays an ordinary call.
    let alias = "const testClearQueueRejects = process.versions.node.startsWith('20.') ? test.skip : test;\n";
    let registration = concat!(
        "testClearQueueRejects('clearQueue rejects pending promises', async t => {\n",
        "\tconst limit = pLimit({concurrency: 1, rejectOnClear: true});\n",
        "\tlimit.clearQueue();\n",
        "\tt.is(limit.pendingCount, 0);\n",
        "});\n",
    );
    let shadows = [
        format!(
            "[1].forEach(testClearQueueRejects => {{ {} }});\n",
            registration.trim()
        ),
        format!(
            "{{ const testClearQueueRejects = wrap; {} }}\n",
            registration.trim()
        ),
        format!(
            "function inner(testClearQueueRejects) {{ {} }}\ninner(wrap);\n",
            registration.trim()
        ),
    ];
    for shadow in shadows {
        let source = format!(
            "import test from 'ava';\nimport pLimit from './index.js';\n\n{alias}\n{shadow}"
        );
        let found = limit_rows(&source)?;
        assert!(
            row_named(&found, "clearQueue rejects pending promises").is_none(),
            "a shadowed alias must not register:\n{source}\n{found:?}"
        );
    }
    Ok(())
}

// ---- (b) a named case through a namespace pick (clsx) -----------------------

const CLSX_OLD: &str = "\tif (typeof mix === 'string' || typeof mix === 'number') {";
const CLSX_NEW: &str = "\tif (typeof mix === 'string' || typeof mix === 'boolean') {";
const CLSX_SOURCE: &str = concat!(
    "function toVal(mix) {\n",
    "\tvar str = '';\n",
    "\tif (typeof mix === 'string' || typeof mix === 'boolean') {\n",
    "\t\tstr += mix;\n",
    "\t}\n",
    "\treturn str;\n",
    "}\n",
    "\n",
    "export function clsx() {\n",
    "\tvar str = '';\n",
    "\tfor (var i = 0; i < arguments.length; i++) {\n",
    "\t\tstr += toVal(arguments[i]);\n",
    "\t}\n",
    "\treturn str;\n",
    "}\n",
    "\n",
    "export default clsx;\n",
);
const CLSX_TEST: &str = concat!(
    "import { test } from 'uvu';\n",
    "import * as assert from 'uvu/assert';\n",
    "import * as mod from '../src';\n",
    "\n",
    "const fn = mod.default;\n",
    "\n",
    "test('exports', () => {\n",
    "\tassert.type(mod.default(), 'string');\n",
    "});\n",
    "\n",
    "test('numbers', () => {\n",
    "\tassert.is(fn(1), '1');\n",
    "});\n",
    "\n",
    "test('numbers (variadic)', () => {\n",
    "\tassert.is(fn(0, 1), '1');\n",
    "});\n",
    "\n",
    "test.run();\n",
);

fn clsx_rows(test_source: &str) -> Result<Vec<Value>, String> {
    let guard = workspace(
        &[
            ("src/index.js", CLSX_SOURCE),
            ("test/index.js", test_source),
        ],
        "src/index.js",
        CLSX_OLD,
        CLSX_NEW,
    )?;
    rows(&check(&guard.0)?)
}

#[test]
fn named_cases_calling_a_namespace_member_alias_are_listed() -> Result<(), String> {
    let found = clsx_rows(CLSX_TEST)?;
    for name in ["exports", "numbers", "numbers (variadic)"] {
        assert!(
            row_named(&found, name).is_some(),
            "{name} is missing: {found:?}"
        );
    }
    Ok(())
}

#[test]
fn a_namespace_member_alias_the_file_can_replace_is_not_followed() -> Result<(), String> {
    // Each variant lets the alias bind something other than the module's own
    // export, so the cases that call `fn` stay unrelated.
    let variants = [
        CLSX_TEST.replace("const fn = mod.default;", "let fn = mod.default;"),
        CLSX_TEST.replace("const fn = mod.default;", "const fn = mod?.default;"),
        CLSX_TEST.replace(
            "const fn = mod.default;",
            "const fn = mod.default;\nmod.default = () => '';",
        ),
        CLSX_TEST.replace(
            "const fn = mod.default;",
            "const fn = mod.default;\nObject.assign(mod, { default: () => '' });",
        ),
        // A spy or property definition passes the bare namespace, so it still
        // counts as a write even though ES namespace member calls do not.
        CLSX_TEST.replace(
            "const fn = mod.default;",
            "jest.spyOn(mod, 'default');\nconst fn = mod.default;",
        ),
        CLSX_TEST.replace(
            "const fn = mod.default;",
            "Object.defineProperty(mod, 'default', { value: () => '' });\nconst fn = mod.default;",
        ),
    ];
    for variant in variants {
        let found = clsx_rows(&variant)?;
        for name in ["numbers", "numbers (variadic)"] {
            assert!(
                row_named(&found, name).is_none(),
                "{name} must stay unrelated for:\n{variant}\n{found:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_member_of_a_different_namespace_is_not_credited_to_the_owner() -> Result<(), String> {
    // `other` is a real module that exports a same-named member (`default`),
    // so only the namespace identity separates it from `mod`.
    let test_source = CLSX_TEST
        .replace(
            "import * as mod from '../src';\n",
            "import * as mod from '../src';\nimport * as other from './other';\n",
        )
        .replace("const fn = mod.default;", "const fn = other.default;");
    let guard = workspace(
        &[
            ("src/index.js", CLSX_SOURCE),
            ("test/index.js", &test_source),
            (
                "test/other.js",
                "export default function other() { return ''; }\n",
            ),
        ],
        "src/index.js",
        CLSX_OLD,
        CLSX_NEW,
    )?;
    let found = rows(&check(&guard.0)?)?;
    for name in ["numbers", "numbers (variadic)"] {
        assert!(
            row_named(&found, name).is_none(),
            "{name} calls `other.default`, not the owner: {found:?}"
        );
    }
    // Control: the same file with `mod` credits the cases.
    let credited = clsx_rows(CLSX_TEST)?;
    assert!(row_named(&credited, "numbers").is_some(), "{credited:?}");
    Ok(())
}

#[test]
fn a_production_file_calling_a_namespace_member_pick_reaches_the_owner() -> Result<(), String> {
    // Production-side twin of the pick: `const f = ns.f` in a non-test file.
    let caller = concat!(
        "import * as ns from './x';\n",
        "import * as other from './y';\n",
        "const f = ns.f;\n",
        "const g = other.f;\n",
        "export function viaPick(a) {\n",
        "  return f(a);\n",
        "}\n",
        "export function viaOther(a) {\n",
        "  return g(a);\n",
        "}\n",
    );
    let guard = workspace(
        &[
            ("src/x.js", "export function f(a) {\n  return a + 2;\n}\n"),
            ("src/y.js", "export function f(a) {\n  return a;\n}\n"),
            ("src/caller.js", caller),
            (
                "tests/caller.test.js",
                concat!(
                    "import { viaPick, viaOther } from '../src/caller.js';\n",
                    "import test from 'ava';\n",
                    "test('pick', t => { t.is(viaPick(1), 3); });\n",
                    "test('other', t => { t.is(viaOther(1), 1); });\n",
                ),
            ),
        ],
        "src/x.js",
        "  return a;",
        "  return a + 2;",
    );
    // The fixture helper edits the owner line to `new_line`; the owner on disk
    // already holds the edited text.
    let guard = guard?;
    let json = check(&guard.0)?;
    let found = rows(&json)?;
    let names: Vec<&str> = found.iter().filter_map(|r| r["name"].as_str()).collect();
    assert!(
        !names.contains(&"other"),
        "y.f must not credit x.f: {names:?}"
    );
    assert!(
        names.contains(&"pick"),
        "control: the pick reaches x.f: {names:?}"
    );
    Ok(())
}

// ---- (c) an aliased barrel import -------------------------------------------

const DISCOUNT_OLD: &str = "  if (total >= 100) {";
const DISCOUNT_NEW: &str = "  if (total > 100) {";
const DISCOUNT_SOURCE: &str = concat!(
    "export function discount(total: number): number {\n",
    "  if (total > 100) {\n",
    "    return total - 20;\n",
    "  }\n",
    "  return total;\n",
    "}\n",
);

fn barrel_finding(import: &str, call: &str, argument: u32, expected: u32) -> Result<Value, String> {
    let guard = workspace(
        &[
            ("src/pricing.ts", DISCOUNT_SOURCE),
            ("src/index.ts", "export { discount } from './pricing';\n"),
            (
                "tests/pricing.test.ts",
                "import { discount } from '../src/pricing';\nit('direct weak', () => { expect(discount(200)).toBeTruthy(); });\n",
            ),
            (
                "tests/barrel.test.ts",
                &format!(
                    "{import}\nit('barrel strong', () => {{ expect({call}({argument})).toBe({expected}); }});\n"
                ),
            ),
        ],
        "src/pricing.ts",
        DISCOUNT_OLD,
        DISCOUNT_NEW,
    )?;
    check(&guard.0)
}

#[test]
fn an_aliased_barrel_import_gets_the_direct_name_boundary_witness() -> Result<(), String> {
    let direct = barrel_finding(
        "import { discount } from '../src/index';",
        "discount",
        100,
        80,
    )?;
    let aliased = barrel_finding(
        "import { discount as barrelDiscount } from '../src/index';",
        "barrelDiscount",
        100,
        80,
    )?;
    for (label, finding) in [("direct", &direct), ("aliased", &aliased)] {
        let found = rows(finding)?;
        let row = row_named(&found, "barrel strong")
            .ok_or_else(|| format!("{label}: missing barrel row: {found:?}"))?;
        assert_eq!(
            row["relation_reason"], "re_export_chain_followed",
            "{label}: {row}"
        );
        assert_eq!(row["oracle_strength"], "strong", "{label}: {row}");
        assert!(row["miss"].is_null(), "{label}: {row}");
        assert_eq!(
            finding.pointer("/findings/0/oracle_strength"),
            Some(&Value::from("strong")),
            "{label}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn an_aliased_barrel_assertion_off_the_boundary_is_not_credited() -> Result<(), String> {
    let finding = barrel_finding(
        "import { discount as barrelDiscount } from '../src/index';",
        "barrelDiscount",
        50,
        50,
    )?;
    let found = rows(&finding)?;
    let row = row_named(&found, "barrel strong")
        .ok_or_else(|| format!("missing barrel row: {found:?}"))?;
    assert_eq!(row["relation_reason"], "re_export_chain_followed", "{row}");
    assert_eq!(row["miss"], "observation_unconfirmed", "{row}");
    assert_eq!(
        finding.pointer("/findings/0/oracle_strength"),
        Some(&Value::from("smoke")),
        "{finding}"
    );
    Ok(())
}
