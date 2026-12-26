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
    let line = source
        .lines()
        .position(|text| text == added)
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: changed line missing"))?;
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/m.ts"), source)?;
    ts_write_file(&root.join("tests/m.test.ts"), test)?;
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
    finding
        .missing
        .iter()
        .any(|missing| missing.contains("`.then` fulfilment handler that the related tests never"))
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
            "async function fail(): Promise<number> {\n  throw 'no';\n}\n",
            assertion("fail()"),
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
            "Promise.reject = (e: unknown) => Promise.resolve(1) as any;\n",
            rejected.clone(),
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
