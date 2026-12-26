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

/// Known limit: a namespace re-export consumed by name is not followed.
#[test]
fn a_namespace_reexport_consumer_is_not_seen() -> Result<(), String> {
    let finding = finding_beside(
        "then-namespace-reexport",
        &chained(NEW),
        OLD,
        NEW,
        &test_file("", &assertion("Promise.reject('no')")),
        &[
            ("src/index.ts", "export * as ns from './m';\n".to_string()),
            (
                "src/n.ts",
                "import { ns } from './index';\nexport const ok = () => ns.run(Promise.resolve(1), () => '');\n".to_string(),
            ),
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
