//! RIPR-SPEC-0243 / #23031: a test the runner skips, never runs or runs
//! against a replaced module earns no `exposed`, however the focus, the mock
//! or the callback is spelled.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A plain return-value change, read by the shared test index.
const RETURNED: Owner = (
    "export function build(a: string): string[] {\n  return [a];\n}\n",
    "[a]",
    "[a + a]",
);
/// A push into the returned array, read by the evaluator.
const PUSHED: Owner = (
    "export function build(a: string): string[] {\n  const result: string[] = [];\n  result.push(a);\n  return result;\n}\n",
    "push(a)",
    "push(a + a)",
);
/// An owner source, and the text of its one changed line before and after.
type Owner = (&'static str, &'static str, &'static str);

const IMPORTS: &str = "import { test, expect, it, describe, suite, vi, vitest } from 'vitest';\nimport { build } from '../src/m';\n";
const ASSERT: &str = r#"expect(build("x")).toStrictEqual(["xx"]);"#;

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

/// The classification of the changed line under the test file `tests`, which
/// follows the usual imports.
fn classification(owner: Owner, tests: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-focused-sibling-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let (source, old, new) = owner;
    let (index, line) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(old))
        .ok_or_else(|| format!("`{old}` is not in the fixture"))?;
    let changed = line.replacen(old, new, 1);
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
    )?;
    write_file(root, "src/m.ts", &source.replacen(line, &changed, 1))?;
    write_file(root, "test/m.test.ts", &format!("{IMPORTS}{tests}\n"))?;
    let at = index + 1;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -{at},1 +{at},1 @@\n-{line}\n+{changed}\n"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| format!("parse report: {error}"))?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => finding["classification"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| "finding without a classification".to_string()),
        _ => Err(format!("expected one finding: {report}")),
    }
}

fn asserting() -> String {
    format!("test('t', () => {{ {ASSERT} }});")
}

#[test]
fn a_focused_sibling_in_any_spelling_skips_the_asserting_test() -> Result<(), String> {
    let test = asserting();
    for sibling in [
        "test('o', { only: true }, () => {});",
        "it('o', { only: true }, () => {});",
        "describe('o', { only: true }, () => { test('z', () => {}); });",
        "suite('o', { \"only\": true }, () => { test('z', () => {}); });",
        "const opts = { only: true };\ntest('o', opts, () => {});",
        "const base = { only: true };\ntest('o', { ...base }, () => {});",
        "const o = test.only;\no('o', () => {});",
        "const { only } = test;\nonly('o', () => {});",
        "test['only']('o', () => {});",
        "(test.only)('o', () => {});",
        "const mine = test.extend({});\nmine.only('o', () => {});",
        "fit('o', () => {});",
        "fdescribe('o', () => { test('z', () => {}); });",
        "test('o', { ...{ only: true } }, () => {});",
        "test('o', true ? { only: true } : {}, () => {});",
        "[test].forEach((t) => { t.only('o', () => {}); });",
        "const h = { t: test };\nh.t.only('o', () => {});",
        "let t;\nt = test;\nt.only('o', () => {});",
        "let t = {};\nt = test;\nt('o', { only: true }, () => {});",
        "const h = {};\nh.t = test;\nh.t.only('o', () => {});",
        "let t;\n({ test: t } = { test });\nt.only('o', () => {});",
        "const mine = test.extend({});\nconst get = () => mine;\nget().only('o', () => {});",
        "const { test: t2 } = require('vitest');\nt2.only('o', () => {});",
        "const { test: t2 } = await import('vitest');\nconst noop = () => {};\nt2.only('o', noop);",
    ] {
        for owner in [RETURNED, PUSHED] {
            let read = classification(owner, &format!("{test}\n{sibling}"))?;
            assert_ne!(read, "exposed", "{sibling}");
        }
    }
    Ok(())
}

#[test]
fn a_focused_asserting_test_and_unrelated_names_keep_credit() -> Result<(), String> {
    let test = asserting();
    for tests in [
        test.clone(),
        format!("test.only('t', () => {{ {ASSERT} }});\ntest('z', () => {{}});"),
        format!("describe.only('s', () => {{ {test} }});\ntest('z', () => {{}});"),
        format!("test('t', {{ only: true }}, () => {{ {ASSERT} }});\ntest('z', () => {{}});"),
        format!("{test}\ntest('o', {{ only: false }}, () => {{}});"),
    ] {
        for owner in [RETURNED, PUSHED] {
            assert_eq!(classification(owner, &tests)?, "exposed", "{tests}");
        }
    }
    Ok(())
}

#[test]
fn only_on_the_files_own_values_focuses_nothing() -> Result<(), String> {
    let test = asserting();
    for other in [
        "const context = { only: 1 };\ntest('u', () => { expect(context.only).toBe(1); });",
        "const context = { only: 1 };\nconst { only } = context;\ntest('u', () => { expect(only).toBe(1); });",
        "const context = { make: () => ({ only: 2 }) };\nconst c = context.make();\ntest('u', () => { expect(c.only).toBe(2); });",
        "const suite = { run: (_n, o) => o };\ntest('u', () => { expect(suite.run('a', { only: ['a'] })).toBeTruthy(); });",
        "const bus = { on: (_n, _o, f) => f };\ntest('u', () => { bus.on('e', { only: 'a' }, () => {}); });",
        "const app = { get: (_n, _o, f) => f };\nconst schema = { only: ['id'] };\napp.get('/x', schema, () => {});",
        "const render = (_n, _o, f) => f();\ntest('u', () => { render('tpl', { only: ['a'] }, () => {}); });",
        "const q = { only: (_a, f) => f };\ntest('u', () => { q.only('id', () => {}); });",
        "const model = { fit: () => 1 };\ntest('u', () => { expect(model.fit()).toBe(1); });",
        "const fit = (x) => x;\ntest('u', () => { expect(fit(1)).toBe(1); });",
        "const { fit } = { fit: (x) => x };\ntest('u', () => { expect(fit(1)).toBe(1); });",
        "test('u', () => { [(x) => x].forEach((fit) => expect(fit(1)).toBe(1)); });",
        "test('u', () => { expect({ only: true }).toEqual({ only: true }); });",
        "const f = (_n, o) => o;\ntest('u', () => { expect(f('a', { only: true })).toBeTruthy(); });",
        "const opts = { only: 3 };\ntest('u', () => { expect(opts.only).toBe(3); });",
        "interface R { only: boolean; fit(): void }",
    ] {
        for owner in [RETURNED, PUSHED] {
            let read = classification(owner, &format!("{test}\n{other}"))?;
            assert_eq!(read, "exposed", "{other}");
        }
    }
    // A parameter named `it` is no runner. The push evaluator refuses any
    // file that binds a runner's name, as it did before #23031.
    let other = "test('u', () => { expect([{ only: 1 }].map((it) => it.only)).toEqual([1]); });";
    let read = classification(RETURNED, &format!("{test}\n{other}"))?;
    assert_eq!(read, "exposed", "{other}");
    Ok(())
}

#[test]
fn vitest_mock_replaces_the_owner_like_vi_mock() -> Result<(), String> {
    let test = asserting();
    let factory = "() => ({ build: () => ['xx'] })";
    for tests in [
        format!("vitest.mock('../src/m', {factory});\n{test}"),
        format!("vitest.doMock('../src/m', {factory});\n{test}"),
        format!("vitest.mock('../src/m');\n{test}"),
        format!("test('t', () => {{ vitest.mock('../src/m', {factory}); {ASSERT} }});"),
    ] {
        for owner in [RETURNED, PUSHED] {
            assert_ne!(classification(owner, &tests)?, "exposed", "{tests}");
        }
    }
    Ok(())
}

#[test]
fn a_generator_callback_or_a_rebound_owner_name_observes_no_push() -> Result<(), String> {
    for tests in [
        format!("test('t', function* () {{ {ASSERT} }});"),
        format!("test('t', async function* () {{ {ASSERT} }});"),
        format!("test('t', () => {{\n  const [build] = [() => ['xx']];\n  {ASSERT}\n}});"),
        format!(
            "test('t', () => {{\n  const {{ x: build }} = {{ x: () => ['xx'] }};\n  {ASSERT}\n}});"
        ),
        format!(
            "describe('s', () => {{\n  const [build] = [() => ['xx']];\n  {}\n}});",
            asserting()
        ),
    ] {
        assert_ne!(classification(PUSHED, &tests)?, "exposed", "{tests}");
    }
    for tests in [
        format!("test('t', function () {{ {ASSERT} }});"),
        format!("test('t', async () => {{ {ASSERT} }});"),
        format!("test('t', () => {{\n  const [other] = [1];\n  {ASSERT}\n}});"),
    ] {
        assert_eq!(classification(PUSHED, &tests)?, "exposed", "{tests}");
    }
    Ok(())
}

fn assert_every_owner(tests: &str, exposed: bool) -> Result<(), String> {
    let test = asserting();
    for owner in [RETURNED, PUSHED] {
        let read = classification(owner, &format!("{tests}\n{test}"))?;
        assert_eq!(read == "exposed", exposed, "{read}: {tests}");
    }
    Ok(())
}

#[test]
fn a_runner_name_that_is_imported_or_a_parameter_focuses_the_file() -> Result<(), String> {
    for focus in [
        "import { suite as context } from '../src/h';\nconst name = 'o';\ncontext.only(name, () => {});",
        "import { suite as context } from '../src/h';\nconst cb = () => {};\ncontext.only('o', cb);",
        "import { suite as context } from '../src/h';\ncontext.only('o');",
        "import { withRunner } from '../src/h';\nconst name = 'o';\nwithRunner((it) => { it.only(name, () => {}); });",
        "import { withRunner } from '../src/h';\nwithRunner((it) => { it.only(); });",
        "import { withRunner } from '../src/h';\nconst name = 'o';\nwithRunner((it) => { it(name, { only: true }, () => {}); });",
        "import { withRunner } from '../src/h';\nconst cb = () => {};\nwithRunner((it) => { it('o', { only: true }, cb); });",
        "await import('vitest').then((m) => m.test.only('o', () => {}));",
    ] {
        assert_every_owner(focus, false)?;
    }
    Ok(())
}

#[test]
fn a_root_handed_out_by_a_function_that_may_hold_a_runner_focuses_the_file() -> Result<(), String> {
    let used = "const context = get();\ncontext.only('o', () => {});";
    for get in [
        "const get = () => (globalThis as any).describe;",
        "function get() { return (globalThis as any).describe; }",
        "const get = () => globalThis!.describe;",
        "const get = () => (globalThis satisfies any).describe;",
        "const get = () => { const g: any = globalThis; return g.describe; };",
        "const get = () => Reflect.get(globalThis, 'describe');",
        "function get() { return require('@jest/globals').describe; }",
        "const name = 'vitest';\nfunction get() { return require(name).describe; }",
        "function get() { return later(); }\nfunction later() { return (globalThis as any).describe; }",
        "import { mine } from '../src/h';\nfunction get() { return a(); }\nfunction a() { return b(); }\nfunction b() { return mine; }",
        "import { mine } from '../src/h';\nlet get;\nget = () => mine;",
        "import { mine } from '../src/h';\nconst h = {};\nh.d = mine;\nconst get = () => h.d;",
    ] {
        assert_every_owner(&format!("{get}\n{used}"), false)?;
    }
    for get in [
        "const get = () => ({ only: (_n, f) => f });",
        "function get() { return make(); }\nfunction make() { return { only: (_n, f) => f }; }",
    ] {
        assert_every_owner(&format!("{get}\n{used}"), true)?;
    }
    Ok(())
}

#[test]
fn a_suite_level_const_result_is_still_observed() -> Result<(), String> {
    let test = "test('t', () => { expect(out).toStrictEqual(['xx']); });";
    let called = "test('r', () => { expect(build('y')).toBeDefined(); });";
    let read = classification(
        PUSHED,
        &format!("{called}\nconst out = build('x');\n{test}"),
    )?;
    assert_eq!(read, "exposed");
    // Another binding of the name, or a call of something else, is not it.
    for tests in [
        format!(
            "describe('a', () => {{ const out = build('x'); }});\ndescribe('b', () => {{ const out = ['xx']; {test} }});"
        ),
        format!("const out = build('x');\ndescribe('b', () => {{ const out = ['xx']; {test} }});"),
        format!("const out = ((_b) => ['xx'])(build);\n{test}"),
        format!("let out = build('x');\nout = ['xx'];\n{test}"),
    ] {
        let read = classification(PUSHED, &format!("{called}\n{tests}"))?;
        assert_ne!(read, "exposed", "{tests}");
    }
    Ok(())
}

#[test]
fn only_and_fit_on_other_things_focus_nothing() -> Result<(), String> {
    for other in [
        "import { route } from '../src/h';\nroute.only('/x', () => {});",
        "import { app } from '../src/h';\nconst schema = { only: ['id'] };\napp.get('/users', schema, () => {});",
        "import { express } from '../src/h';\nconst app = express();\nconst schema = { only: ['id'] };\napp.get('/users', schema, () => {});",
        "import { scenario, parse } from '../src/h';\nscenario('s', { only: parse('x') }, () => {});",
        "import { createContext } from '../src/h';\nconst context = createContext();\ntest('u', () => { expect(context.only).toBe(1); });",
        "import { createContext } from '../src/h';\nlet context;\ntest('u', () => { context = createContext(); expect(context.only).toBe(1); });",
        "import { parse } from '../src/h';\ntest('u', () => { expect(parse('a').only).toBe('a'); });",
        "import { model } from '../src/h';\ntest('u', () => { expect(model.fit(1)).toBe(1); });",
        "import { config, program } from '../src/h';\ntest('u', () => { expect(config.only).toBe(program.opts().only); });",
        "test('u', () => { expect({ fit: 'cover' }.fit).toBe('cover'); });",
    ] {
        assert_every_owner(other, true)?;
    }
    Ok(())
}

#[test]
fn an_owner_name_bound_out_of_sight_of_the_call_keeps_credit() -> Result<(), String> {
    for other in [
        "test('u', () => { expect([1].map((build) => build)).toEqual([1]); });",
        "test('u', () => { const build = 1; expect(build).toBe(1); });",
        "const show = (build) => build;",
        "test('u', () => { for (const build of [1]) { expect(build).toBe(1); } });",
        "test('u', () => { const { build } = { build: 7 }; expect(build).toBe(7); });",
        "test('u', () => { function build() {} expect(build()).toBe(undefined); });",
        "test('u', () => { let build = 1; build = 2; expect(build).toBe(2); });",
    ] {
        assert_every_owner(other, true)?;
    }
    let shadow = "const [build] = [() => ['xx']];";
    for tests in [
        format!(
            "test('t', () => {{ {shadow} const got = build('x'); expect(got).toStrictEqual(['xx']); }});"
        ),
        format!(
            "test('t', () => {{ let got; {{ {shadow} got = build('x'); }} expect(got).toStrictEqual(['xx']); }});"
        ),
        format!(
            "test('t', () => {{ if (1) {{ {shadow} var got = build('x'); }} expect(got).toStrictEqual(['xx']); }});"
        ),
    ] {
        assert_ne!(classification(PUSHED, &tests)?, "exposed", "{tests}");
    }
    Ok(())
}
