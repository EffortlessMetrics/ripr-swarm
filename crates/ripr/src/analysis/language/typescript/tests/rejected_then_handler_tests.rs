//! A changed `.then` fulfilment handler the related tests never run, because
//! every call passes a rejected promise, keeps no `exposed` reading (#21650).
//! Calls that can fulfil, other handler positions and receivers the reader
//! cannot settle keep the earlier reading.

use super::*;

const OLD: &str = "    .then((v) => v + 1)";
const NEW: &str = "    .then(() => undefined)";

fn owner(body: &str) -> String {
    format!(
        "export function run(p: Promise<number>, onErr: (e: unknown) => string) {{\n{body}\n}}\n"
    )
}

fn chained(then: &str) -> String {
    owner(&format!("  return p\n{then}\n    .catch((e) => onErr(e));"))
}

fn test_file(head: &str, body: &str) -> String {
    format!(
        "import {{ test, expect }} from 'vitest';\nimport {{ run }} from '../src/m';\n{head}\ntest('err', async () => {{\n{body}\n}});\n"
    )
}

fn assertion(argument: &str) -> String {
    format!("  await expect(run({argument}, (e) => 'Oops ' + e)).resolves.toEqual('Oops no');")
}

/// Classify the replacement of `removed` with the line of `source` that reads
/// `added`.
fn finding(
    label: &str,
    source: &str,
    removed: &str,
    added: &str,
    test: &str,
) -> Result<Finding, String> {
    finding_beside(label, source, removed, added, test, &[])
}

/// [`finding`] in a workspace that holds `others` too.
fn finding_beside(
    label: &str,
    source: &str,
    removed: &str,
    added: &str,
    test: &str,
    others: &[(&str, String)],
) -> Result<Finding, String> {
    let line = source
        .lines()
        .position(|text| text == added)
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: changed line missing"))?;
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/m.ts"), source)?;
    ts_write_file(&root.join("tests/m.test.ts"), test)?;
    for (path, text) in others {
        ts_write_file(&root.join(path), text)?;
    }
    let changed = ChangedFile {
        path: PathBuf::from("src/m.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: added.to_string(),
            new_side_line: line,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: removed.to_string(),
            new_side_line: line,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: no finding on line {line}"))
}

fn says_unrun(finding: &Finding) -> bool {
    finding.missing.iter().any(|missing| {
        missing.contains("`.then` fulfilment handler: the related test calls that were read")
    })
}

#[test]
fn a_handler_fed_only_rejected_promises_is_not_exposed() -> Result<(), String> {
    for (label, test) in [
        (
            "in place",
            test_file("", &assertion("Promise.reject('no')")),
        ),
        (
            "test constant",
            test_file(
                "",
                &format!("  const bad = Promise.reject('no');\n{}", assertion("bad")),
            ),
        ),
    ] {
        let finding = finding(
            &format!("then-rejected-{label}"),
            &chained(NEW),
            OLD,
            NEW,
            &test,
        )?;
        assert!(!finding.related_tests.is_empty(), "{label}: relates");
        assert_eq!(
            finding.class,
            ExposureClass::ReachableUnrevealed,
            "{label}: {:?}",
            finding.missing
        );
        assert!(says_unrun(&finding), "{label}: {:?}", finding.missing);
    }
    Ok(())
}

#[test]
fn a_line_inside_a_multiline_handler_is_not_exposed() -> Result<(), String> {
    let source = chained("    .then((v) => {\n      return v + 2;\n    })");
    let finding = finding(
        "then-rejected-multiline",
        &source,
        "      return v + 1;",
        "      return v + 2;",
        &test_file("", &assertion("Promise.reject('no')")),
    )?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert!(says_unrun(&finding), "{:?}", finding.missing);
    Ok(())
}

#[test]
fn an_input_that_may_fulfil_keeps_exposed() -> Result<(), String> {
    let rejected = assertion("Promise.reject('no')");
    for (label, head, body) in [
        ("resolved", "", assertion("Promise.resolve(1)")),
        (
            "one of two calls resolves",
            "",
            format!("{rejected}\n{}", assertion("Promise.resolve(1)")),
        ),
        (
            "let binding",
            "",
            format!("  let bad = Promise.reject('no');\n{}", assertion("bad")),
        ),
        (
            "async function",
            "",
            format!(
                "  async function fail(): Promise<number> {{\n    throw 'no';\n  }}\n{}",
                assertion("fail()")
            ),
        ),
        (
            "thenable",
            "",
            assertion("{ then: (ok: (v: number) => void) => ok(1) } as any"),
        ),
        (
            "recovered",
            "",
            assertion("Promise.reject('no').catch(() => 1)"),
        ),
        (
            "Promise replaced",
            "import Promise from 'bluebird';\n",
            rejected.clone(),
        ),
        (
            "Promise patched",
            "",
            format!("  Promise.reject = (e: unknown) => Promise.resolve(1) as any;\n{rejected}"),
        ),
        (
            "Promise spied",
            "",
            format!("  jest.spyOn(Promise, 'reject').mockResolvedValue(1 as never);\n{rejected}"),
        ),
        (
            "Promise stubbed",
            "",
            format!("  vi.stubGlobal('Promise', Fake);\n{rejected}"),
        ),
        (
            "Promise assigned by key",
            "",
            format!("  globalThis['Promise'] = Fake;\n{rejected}"),
        ),
    ] {
        let finding = finding(
            &format!("then-fulfils-{label}"),
            &chained(NEW),
            OLD,
            NEW,
            &test_file(head, &body),
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// A second test beside the rejected one that reaches the owner some other way
/// than a plain call keeps the earlier reading.
#[test]
fn a_sibling_test_that_may_run_the_handler_keeps_exposed() -> Result<(), String> {
    for (label, head, body) in [
        ("call", "", "await run.call(null, Promise.resolve(1), f);"),
        (
            "apply",
            "",
            "await run.apply(null, [Promise.resolve(1), f]);",
        ),
        ("map", "", "[Promise.resolve(1)].map(run);"),
        (
            "alias",
            "",
            "const g = run; await g(Promise.resolve(1), f);",
        ),
        ("spaced call", "", "await run (Promise.resolve(1), f);"),
        (
            "import alias",
            "import { run as go } from '../src/m';",
            "await go.call(null, Promise.resolve(1), f);",
        ),
        (
            "namespace",
            "import * as m from '../src/m';",
            "await m.run.call(null, Promise.resolve(1), f);",
        ),
        (
            "namespace key",
            "import * as m from '../src/m';",
            "await m['run'](Promise.resolve(1), f);",
        ),
        (
            "namespace default",
            "import * as m from '../src/m';",
            "await m.default(Promise.resolve(1), f);",
        ),
        (
            "namespace export alias",
            "import * as m from '../src/m';",
            "await m.go(Promise.resolve(1), f);",
        ),
        (
            "dynamic import",
            "",
            "const m = await import('../src/m'); await m.run(Promise.resolve(1), f);",
        ),
    ] {
        let test = format!(
            "{}test('ok', async () => {{\n  const f = () => '';\n  {body}\n}});\n",
            test_file(head, &assertion("Promise.reject('no')"))
        );
        let finding = finding(
            &format!("then-sibling-{label}"),
            &chained(NEW),
            OLD,
            NEW,
            &test,
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn another_module_that_imports_the_owner_keeps_exposed() -> Result<(), String> {
    let test = test_file("", &assertion("Promise.reject('no')"));
    let caller =
        "import { run } from './m';\nexport const ok = () => run(Promise.resolve(1), () => '');\n";
    for (label, others) in [
        (
            "test file using .call",
            vec![(
                "tests/other.test.ts",
                "import { test } from 'vitest';\nimport { run } from '../src/m';\ntest('ok', () => {\n  run.call(null, Promise.resolve(1), () => '');\n});\n".to_string(),
            )],
        ),
        (
            "production caller",
            vec![
                ("src/n.ts", caller.to_string()),
                (
                    "tests/n.test.ts",
                    "import { test } from 'vitest';\nimport { ok } from '../src/n';\ntest('ok', () => {\n  ok();\n});\n".to_string(),
                ),
            ],
        ),
        (
            "production caller through a barrel",
            vec![
                ("src/index.ts", "export { run as go } from './m';\n".to_string()),
                (
                    "src/n.ts",
                    "import { go } from './index';\nexport const ok = () => go(Promise.resolve(1), () => '');\n".to_string(),
                ),
            ],
        ),
    ] {
        let finding = finding_beside(
            &format!("then-module-{label}"),
            &chained(NEW),
            OLD,
            NEW,
            &test,
            &others,
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// Sibling tests and modules that cannot run the handler do not restore the
/// credit.
#[test]
fn unrelated_siblings_and_modules_stay_unrevealed() -> Result<(), String> {
    let test = format!(
        "{}test('also', async () => {{\n  await expect(run (Promise.reject('x'), () => 'a')).resolves.toBe('a');\n}});\n",
        test_file("", &assertion("Promise.reject('no')"))
    );
    let finding = finding_beside(
        "then-unrelated",
        &chained(NEW),
        OLD,
        NEW,
        &test,
        &[(
            "src/n.ts",
            "import { other } from './o';\nexport const run = () => other();\n".to_string(),
        )],
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// A module that loads the owner's module at all may call it, whatever it
/// binds and however its specifier is spelled.
#[test]
fn another_module_that_loads_the_owner_module_keeps_exposed() -> Result<(), String> {
    let call = "(Promise.resolve(1), () => '')";
    let one = |text: String| vec![("src/n.ts", text)];
    for (label, others) in [
        (
            "namespace import",
            one(format!(
                "import * as m from './m';\nexport const ok = () => m.run{call};\n"
            )),
        ),
        (
            "require member",
            one(format!(
                "export const ok = () => require('./m').run{call};\n"
            )),
        ),
        (
            "awaited import",
            one(format!(
                "export const ok = async () => (await import('./m')).run{call};\n"
            )),
        ),
        (
            "computed import",
            one("export const load = (name: string) => import(name);\n".to_string()),
        ),
        (
            "aliased require",
            one(format!(
                "const load = require;\nexport const ok = () => load(name).run{call};\n"
            )),
        ),
        (
            "import equals",
            one(format!(
                "import m = require('./m');\nexport const ok = () => m.run{call};\n"
            )),
        ),
        (
            "actual module",
            one("export const ok = () => vi.importActual('./m');\n".to_string()),
        ),
        (
            "namespace re-export",
            vec![
                ("src/index.ts", "export * as ns from './m';\n".to_string()),
                (
                    "src/n.ts",
                    format!(
                        "import {{ ns }} from './index';\nexport const ok = () => ns.run{call};\n"
                    ),
                ),
            ],
        ),
        (
            "star barrel",
            vec![("src/index.ts", "export * from './m.js';\n".to_string())],
        ),
    ] {
        let finding = finding_beside(
            &format!("then-loads-{label}"),
            &chained(NEW),
            OLD,
            NEW,
            &test_file("", &assertion("Promise.reject('no')")),
            &others,
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// An alias the adapter cannot read may name the owner's module.
#[test]
fn an_unresolved_specifier_keeps_exposed() -> Result<(), String> {
    let config = "{ \"extends\": \"@tsconfig/node20/tsconfig.json\" }\n";
    for (label, import) in [
        ("named", "import { run } from '@/m';"),
        ("namespace", "import * as run from '@core';"),
        ("subpath", "import run from '#anything';"),
        ("bare", "import run from 'src/m';"),
        ("local dependency", "import run from 'linked';"),
    ] {
        let finding = finding_beside(
            &format!("then-alias-{label}"),
            &chained(NEW),
            OLD,
            NEW,
            &test_file("", &assertion("Promise.reject('no')")),
            &[
                ("tsconfig.json", config.to_string()),
                (
                    "package.json",
                    "{ \"dependencies\": { \"linked\": \"workspace:*\" } }\n".to_string(),
                ),
                ("src/n.ts", format!("{import}\nexport const ok = run;\n")),
            ],
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// Builtins, registry dependencies, other files and type imports leave the
/// owner's module unloaded.
#[test]
fn a_module_that_cannot_load_the_owner_module_stays_unrevealed() -> Result<(), String> {
    let other = "import type { run } from './m';\nimport { readFile } from 'node:fs';\nimport path from 'path';\nimport { test } from 'vitest';\nimport x from '@scope/lib/sub';\nimport { run as other } from './o';\nexport const run2 = () => other();\n";
    let finding = finding_beside(
        "then-external",
        &chained(NEW),
        OLD,
        NEW,
        &test_file("", &assertion("Promise.reject('no')")),
        &[
            (
                "package.json",
                "{ \"devDependencies\": { \"vitest\": \"^1.0.0\", \"@scope/lib\": \"1.0.0\" } }\n"
                    .to_string(),
            ),
            ("src/o.ts", "export const run = () => 1;\n".to_string()),
            ("src/n.ts", other.to_string()),
        ],
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// A method can be reached through an instance under any name, so only free
/// functions are read; a spread moves the arguments after it.
#[test]
fn a_method_owner_or_a_spread_argument_keeps_exposed() -> Result<(), String> {
    let method = "export class Client {\n  run(p: Promise<number>, onErr: (e: unknown) => string) {\n    return p\n    .then(() => undefined)\n      .catch((e) => onErr(e));\n  }\n}\nexport const client = new Client();\n";
    let method_test = "import { test, expect } from 'vitest';\nimport { Client } from '../src/m';\ntest('err', async () => {\n  await expect(new Client().run(Promise.reject('no'), (e) => 'Oops ' + e)).resolves.toEqual('Oops no');\n});\n";
    let second = "export function run(a: number, p: Promise<number>) {\n  return p\n    .then(() => undefined)\n    .catch(() => a);\n}\n";
    let spread = test_file(
        "",
        "  const pair = [1, Promise.resolve(1)] as const;\n  await expect(run(...pair, Promise.reject('no'))).resolves.toBe(1);",
    );
    let keyed = format!(
        "{}export const go = () => module.exports['run'](Promise.resolve(1));\n",
        chained(NEW)
    );
    let rejected = test_file("", &assertion("Promise.reject('no')"));
    for (label, source, test) in [
        ("method", method.to_string(), method_test.to_string()),
        ("spread", second.to_string(), spread),
        ("own module by key", keyed, rejected),
    ] {
        let finding = finding(&format!("then-{label}"), &source, OLD, NEW, &test)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_promise_type_in_the_test_file_is_not_a_use_of_promise() -> Result<(), String> {
    let finding = finding(
        "then-rejected-typed",
        &chained(NEW),
        OLD,
        NEW,
        &test_file(
            "",
            &format!(
                "  const bad: Promise<number> = Promise.reject('no');\n{}",
                assertion("bad")
            ),
        ),
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn other_handlers_and_receivers_keep_exposed() -> Result<(), String> {
    let test = test_file("", &assertion("Promise.reject('no')"));
    for (label, source, removed, added) in [
        (
            "catch handler",
            owner("  return p\n    .then((v) => v + 1)\n    .catch((e) => onErr(e));"),
            "    .catch((e) => e);",
            "    .catch((e) => onErr(e));",
        ),
        (
            "second argument",
            owner("  return p.then(\n    (v) => v + 1,\n    (e) => onErr(e),\n  );"),
            "    (e) => e,",
            "    (e) => onErr(e),",
        ),
        (
            "finally handler",
            owner("  return p\n    .finally(() => 2)\n    .catch((e) => onErr(e));"),
            "    .finally(() => 1)",
            "    .finally(() => 2)",
        ),
        (
            "recovered first",
            owner(
                "  return p.catch(() => 0)\n    .then(() => undefined)\n    .catch((e) => onErr(e));",
            ),
            OLD,
            NEW,
        ),
        (
            "second then",
            owner(
                "  return p.then((v) => v, () => 0)\n    .then(() => undefined)\n    .catch((e) => onErr(e));",
            ),
            OLD,
            NEW,
        ),
        (
            "awaited first",
            "export async function run(p: Promise<number>, onErr: (e: unknown) => string) {\n  await p.catch(onErr);\n  return p\n    .then(() => undefined)\n    .catch((e) => onErr(e));\n}\n".to_string(),
            OLD,
            NEW,
        ),
        (
            "defaulted parameter",
            "export function run(p: Promise<number> = Promise.resolve(1), onErr: (e: unknown) => string) {\n  return p\n    .then(() => undefined)\n    .catch((e) => onErr(e));\n}\n".to_string(),
            OLD,
            NEW,
        ),
        (
            "handed on by its module",
            format!("{}export const all = (ps: Promise<number>[]) => ps.map(run);\n", chained(NEW)),
            OLD,
            NEW,
        ),
        (
            "reassigned",
            owner(
                "  p = p.catch(() => 0);\n  return p\n    .then(() => undefined)\n    .catch((e) => onErr(e));",
            ),
            OLD,
            NEW,
        ),
    ] {
        let finding = finding(
            &format!("then-other-{label}"),
            &source,
            removed,
            added,
            &test,
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_one_line_chain_with_an_edited_handler_is_not_exposed() -> Result<(), String> {
    let new = "  return p.then(() => undefined).catch((e) => onErr(e));";
    let finding = finding(
        "then-rejected-one-line",
        &owner(new),
        "  return p.then((v) => v + 1).catch((e) => onErr(e));",
        new,
        &test_file("", &assertion("Promise.reject('no')")),
    )?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert!(says_unrun(&finding), "{:?}", finding.missing);
    Ok(())
}

#[test]
fn an_edit_outside_the_handler_is_not_read_as_unrun() -> Result<(), String> {
    let test = test_file("", &assertion("Promise.reject('no')"));
    let source = owner("  return p\n    .then((v) => v + 1);");
    let finding = finding(
        "then-edit-outside",
        &source,
        "    .then((v) => v + 1).catch((e) => onErr(e));",
        "    .then((v) => v + 1);",
        &test,
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// A committed diff reads the test file as committed: dropping a `Promise`
/// patch in the working tree only does not turn the committed test into one
/// that never runs the handler.
#[test]
fn an_uncommitted_test_edit_does_not_hide_a_committed_promise_patch() -> Result<(), String> {
    const COMMITTED: &str = "import { test, expect } from 'vitest';\nimport { run } from '../src/m';\nPromise.reject = (e: unknown) => Promise.resolve(1) as any;\ntest('err', async () => {\n  await expect(run(Promise.reject('no'), (e) => 'Oops ' + e)).resolves.toEqual('Oops no');\n});\n";
    let worktree = COMMITTED.replace(
        "Promise.reject = (e: unknown) => Promise.resolve(1) as any;\n",
        "",
    );
    assert_ne!(worktree, COMMITTED);
    let changed = |text: &str| crate::analysis::diff::ChangedLine {
        line: 3,
        text: text.to_string(),
        new_side_line: 3,
    };
    for (committed, class) in [
        (false, ExposureClass::ReachableUnrevealed),
        (true, ExposureClass::Exposed),
    ] {
        let root = ts_unique_tempdir("then-committed-patch")?;
        ts_write_file(&root.join("src/m.ts"), &chained(NEW))?;
        ts_write_file(&root.join("tests/m.test.ts"), &worktree)?;
        let overlay = committed.then(|| {
            std::sync::Arc::new(
                crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
                    &root,
                    [("tests/m.test.ts", Some(COMMITTED.as_bytes()))],
                ),
            )
        });
        let result = crate::analysis::committed_source::with_overlay(overlay, || {
            TypeScriptAdapter.analyze_diff(
                &ts_analysis_options(root.clone()),
                &OraclePolicy::default(),
                &[ChangedFile {
                    path: PathBuf::from("src/m.ts"),
                    added_lines: vec![changed(NEW)],
                    removed_lines: vec![changed(OLD)],
                }],
            )
        });
        let _ = std::fs::remove_dir_all(&root);
        let finding = result?
            .findings
            .into_iter()
            .find(|finding| finding.probe.location.line == 3)
            .ok_or("no finding on the changed line")?;
        assert_eq!(finding.class, class, "committed patch: {committed}");
    }
    Ok(())
}
