//! #18936: a `return <expression>` replaced by a literal every related
//! assertion already expects.

use super::*;

const SCRIPT: &str = "const SCRIPT_RE = /^(blob|data|javascript|vbscript):$/i;\n\n// isScript(\"https:\") is false.\nexport function isScript(protocol?: string) {\n  return !!protocol && SCRIPT_RE.test(protocol);\n}\n";
const OLD_RETURN: &str = "  return !!protocol && SCRIPT_RE.test(protocol);";
const NEW_RETURN: &str = "  return true;";

fn owner(source: &str) -> TypeScriptOwner {
    TypeScriptOwner {
        name: "isScript".to_string(),
        file: PathBuf::from("src/script.ts"),
        start_line: 4,
        end_line: 4 + source.lines().count(),
        source_text: Some(source.to_string()),
        params: vec!["protocol".to_string()],
        ..test_owner("isScript", "src/script.ts")
    }
}

const OWNER_TEXT: &str = "export function isScript(protocol?: string) {\n  return true;\n}\n";

#[test]
fn a_return_replaced_by_a_literal_is_located() {
    assert_eq!(
        returned_literal_pin(&owner(OWNER_TEXT), 5, NEW_RETURN, Some(OLD_RETURN)),
        Some(ReturnedLiteralPin {
            new_value: ArmConstant::Boolean(true),
            new_text: "true".to_string(),
            old_regexes: vec!["SCRIPT_RE".to_string()],
        })
    );
}

#[test]
fn a_literal_replacing_a_literal_or_an_unpaired_line_is_refused() {
    let owner = owner(OWNER_TEXT);
    assert_eq!(
        returned_literal_pin(&owner, 5, NEW_RETURN, Some("  return false;")),
        None
    );
    assert_eq!(returned_literal_pin(&owner, 5, NEW_RETURN, None), None);
    assert_eq!(
        returned_literal_pin(&owner, 5, NEW_RETURN, Some("  const ok = check(protocol);")),
        None
    );
    // A constant gave every call another value: an assertion expecting the
    // literal failed before the edit.
    for constant in [
        "  return NaN;",
        "  return SCRIPT_RE.global;",
        "  return 'protocol' in {};",
    ] {
        assert_eq!(
            returned_literal_pin(&owner, 5, NEW_RETURN, Some(constant)),
            None,
            "{constant}"
        );
    }
    // The recorded owner text holds another line at that offset.
    assert_eq!(
        returned_literal_pin(&owner, 4, NEW_RETURN, Some(OLD_RETURN)),
        None
    );
}

#[test]
fn a_non_literal_or_undefined_new_return_is_refused() {
    for (text, new) in [
        (
            "export function isScript(protocol?: string) {\n  return undefined;\n}\n",
            "  return undefined;",
        ),
        (
            "export function isScript(protocol?: string) {\n  return !protocol;\n}\n",
            "  return !protocol;",
        ),
    ] {
        assert_eq!(
            returned_literal_pin(&owner(text), 5, new, Some(OLD_RETURN)),
            None,
            "{new}"
        );
    }
}

#[test]
fn a_nested_callback_return_is_not_the_owners() {
    let text = "export function isScript(protocol?: string) {\n  return [protocol].some((p) => {\n    return true;\n  });\n}\n";
    assert_eq!(
        returned_literal_pin(&owner(text), 6, "    return true;", Some("    return !!p;")),
        None
    );
}

#[test]
fn a_method_owner_is_refused() {
    let method = TypeScriptOwner {
        owner_kind: OwnerKind::Method,
        ..owner("  isScript(protocol?: string) {\n    return true;\n  }\n")
    };
    assert_eq!(
        returned_literal_pin(&method, 5, "    return true;", Some(OLD_RETURN)),
        None
    );
}

/// Runs the TypeScript adapter on `changed_source` (the head side of
/// `src/script.ts`) with one test file and the given diff, returning the
/// finding on line 5.
fn finding_for(
    label: &str,
    changed_source: &str,
    test: &str,
    changed: Vec<ChangedFile>,
) -> Result<Finding, String> {
    finding_beside(label, changed_source, test, changed, &[])
}

/// [`finding_for`] with further workspace files.
fn finding_beside(
    label: &str,
    changed_source: &str,
    test: &str,
    changed: Vec<ChangedFile>,
    beside: &[(&str, &str)],
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    for (path, text) in beside {
        ts_write_file(&root.join(path), text)?;
    }
    ts_write_file(&root.join("src/script.ts"), changed_source)?;
    ts_write_file(&root.join("src/index.ts"), "export * from './script';\n")?;
    ts_write_file(&root.join("tests/script.test.ts"), test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &changed,
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 5)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

fn one_line(line: usize, removed: &str, added: &str) -> ChangedFile {
    ChangedFile {
        path: PathBuf::from("src/script.ts"),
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
    }
}

fn literal_edit(label: &str, test: &str) -> Result<Finding, String> {
    finding_for(
        label,
        &SCRIPT.replacen(OLD_RETURN, NEW_RETURN, 1),
        test,
        vec![one_line(5, OLD_RETURN, NEW_RETURN)],
    )
}

fn rows(rows: &str) -> String {
    format!(
        "import {{ describe, test, expect }} from 'vitest';\nimport {{ isScript }} from '../src/script';\n\ndescribe('isScript', () => {{\n  const tests = [\n{rows}  ];\n  for (const t of tests) {{\n    test(t.input, () => {{\n      expect(isScript(t.input)).toBe(t.out);\n    }});\n  }}\n}});\n"
    )
}

fn vitest(body: &str) -> String {
    format!(
        "import {{ describe, it, expect }} from 'vitest';\nimport {{ isScript }} from '../src/script';\n\ndescribe('isScript', () => {{\n  it('reads the scheme', async () => {{\n{body}  }});\n}});\n"
    )
}

fn names_the_literal(finding: &Finding) -> bool {
    finding.missing.iter().any(|line| {
        line.contains("Every related exact assertion on `isScript` already expects `true`")
    })
}

/// ufo `isScriptProtocol` (Stryker mutant 587): every row expects `true`,
/// which `return true` yields for any input, so the suite passes on both.
#[test]
fn a_literal_every_row_already_expects_is_not_exposed() -> Result<(), String> {
    let finding = literal_edit(
        "pin-rows",
        &rows("    { input: 'blob:', out: true },\n    { input: 'data:', out: true },\n"),
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(names_the_literal(&finding), "{:?}", finding.missing);
    // Asking for `return value == true` again would be a repair that passes
    // on both versions: no discriminator is named and no packet is ready.
    assert!(finding.activation.missing_discriminators.is_empty());
    assert_eq!(
        finding.recommended_next_step.as_deref(),
        Some(crate::domain::RETURNED_LITERAL_NEXT_STEP)
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("repair_packet_ready: true")),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn hand_written_assertions_that_all_expect_the_literal_are_not_exposed() -> Result<(), String> {
    let finding = literal_edit(
        "pin-plain",
        &vitest(
            "    expect(isScript('blob:')).toBe(true);\n    expect(isScript('data:')).toBe(true);\n",
        ),
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(names_the_literal(&finding), "{:?}", finding.missing);
    Ok(())
}

/// ufo's tests import from the package barrel (`export * from "./utils"`):
/// the call is still the owner's own. A renamed re-export keeps the verdict.
#[test]
fn a_barrel_import_of_the_owner_reads_the_same_way() -> Result<(), String> {
    let barrel =
        rows("    { input: 'blob:', out: true },\n").replace("'../src/script'", "'../src'");
    let finding = literal_edit("pin-barrel", &barrel)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(names_the_literal(&finding), "{:?}", finding.missing);
    let control = literal_edit(
        "pin-barrel-control",
        &barrel.replace(
            "input: 'blob:', out: true }",
            "input: 'https:', out: false }",
        ),
    )?;
    assert_eq!(control.class, ExposureClass::Exposed);
    Ok(())
}

/// One row that expects another result fails on the literal: it keeps the
/// verdict.
#[test]
fn a_row_expecting_another_result_keeps_exposed() -> Result<(), String> {
    for (label, test) in [
        (
            "pin-false-row",
            rows("    { input: 'blob:', out: true },\n    { input: 'https:', out: false },\n"),
        ),
        (
            "pin-false-plain",
            vitest(
                "    expect(isScript('blob:')).toBe(true);\n    expect(isScript('https:')).toBe(false);\n",
            ),
        ),
    ] {
        let finding = literal_edit(label, &test)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
        assert!(!names_the_literal(&finding), "{label}");
    }
    Ok(())
}

/// A truthiness check, a negated check, a check on a transform of the
/// result or a dynamic expected side may still separate the versions.
#[test]
fn an_assertion_the_reader_cannot_equate_keeps_the_verdict() -> Result<(), String> {
    for (label, extra) in [
        ("pin-falsy", "    expect(isScript('https:')).toBeFalsy();\n"),
        (
            "pin-negated",
            "    expect(isScript('https:')).not.toBe(true);\n",
        ),
        (
            "pin-transform",
            "    expect(!isScript('https:')).toBe(true);\n",
        ),
        (
            "pin-dynamic",
            "    const want = 'x'.length === 1;\n    expect(isScript('https:')).toBe(want);\n",
        ),
    ] {
        let finding = literal_edit(
            label,
            &vitest(&format!(
                "    expect(isScript('blob:')).toBe(true);\n{extra}"
            )),
        )?;
        assert!(
            !names_the_literal(&finding),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// An owner call outside every test this reader judges may feed an
/// assertion it never sees: a hook-held result, or a registration through a
/// renamed runner import that ripr does not read as a test.
#[test]
fn an_owner_call_outside_the_related_tests_keeps_exposed() -> Result<(), String> {
    let pinned = vitest("    expect(isScript('blob:')).toBe(true);\n");
    for (label, test) in [
        (
            "pin-unread-registration",
            format!(
                "{pinned}\nimport {{ test as check }} from 'vitest';\ncheck('neg', () => {{\n  expect(isScript('https:')).toBe(false);\n}});\n"
            ),
        ),
        (
            "pin-unread-check",
            vitest(
                "    expect(isScript('blob:')).toBe(true);\n    const verify = expect;\n    verify(isScript('https:')).toBe(false);\n",
            ),
        ),
    ] {
        let finding = literal_edit(label, &test)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
        assert!(!names_the_literal(&finding), "{label}");
    }
    // A value nothing checks cannot notice the edit.
    let held = literal_edit(
        "pin-module-local",
        &format!("{pinned}\nexport const held = isScript('https:');\n"),
    )?;
    assert_eq!(held.class, ExposureClass::WeaklyExposed);
    assert!(!names_the_literal(&held));
    Ok(())
}

/// A test file the diff also changes may be new: nothing says it held on
/// the replaced expression.
#[test]
fn a_related_test_the_diff_changes_is_left_to_running_both_versions() -> Result<(), String> {
    // The literal rule refuses a test the diff touches: it may be re-expected.
    // `blob:` gives `true` on both versions whatever the test expected before.
    let test = vitest("    expect(isScript('blob:')).toBe(true);\n");
    let finding = finding_for(
        "pin-test-changed",
        &SCRIPT.replacen(OLD_RETURN, NEW_RETURN, 1),
        &test,
        vec![
            one_line(5, OLD_RETURN, NEW_RETURN),
            ChangedFile {
                path: PathBuf::from("tests/script.test.ts"),
                added_lines: vec![crate::analysis::diff::ChangedLine {
                    line: 6,
                    text: "    expect(isScript('blob:')).toBe(true);".to_string(),
                    new_side_line: 6,
                }],
                removed_lines: Vec::new(),
            },
        ],
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(!names_the_literal(&finding));
    Ok(())
}

/// The collapsed-conditional rule names the input to add, so its text stays;
/// the discriminator every assertion already checks is still not requested.
#[test]
fn a_rule_that_names_the_input_keeps_its_text() -> Result<(), String> {
    let finding = finding_for(
        "pin-collapsed",
        "const SCRIPT_RE = /^x/;\n\n\nexport function isScript(wide: boolean): boolean {\n  return true;\n}\n",
        &vitest("    expect(isScript(false)).toBe(true);\n"),
        vec![one_line(5, "  return wide ? false : true;", NEW_RETURN)],
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("collapses the conditional")),
        "{:?}",
        finding.missing
    );
    assert!(!names_the_literal(&finding));
    assert!(finding.activation.missing_discriminators.is_empty());
    Ok(())
}

/// A recursive owner feeds the changed result through another expression:
/// `isScript('ab')` was `!isScript('b')`, so an expected `true` can fail.
#[test]
fn an_owner_named_again_in_its_module_keeps_exposed() -> Result<(), String> {
    for (label, mention) in [
        ("pin-reentrant", "!isScript(p)"),
        ("pin-reentrant-key", "!self['isScript'](p)"),
    ] {
        let source = format!(
            "const SCRIPT_RE = /^x/;\nimport * as self from './script';\n\nexport function isScript(protocol: string): boolean {{\n  return true;\n}}\n\nexport const not = (p: string) => {mention};\n"
        );
        let finding = finding_for(
            label,
            &source,
            &vitest("    expect(isScript('blob:')).toBe(true);\n"),
            vec![one_line(
                5,
                "  return SCRIPT_RE.test(protocol);",
                NEW_RETURN,
            )],
        )?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
        assert!(!names_the_literal(&finding), "{label}");
    }
    Ok(())
}

/// date-fns `tzOffset`: `return NaN;` fixed to `return 0;` with a test that
/// expects `0`. The old constant failed that test, so it pins the fix.
#[test]
fn a_constant_replaced_by_the_expected_literal_keeps_exposed() -> Result<(), String> {
    let source = "const SCRIPT_RE = /^x/;\n\n\nexport function isScript(protocol?: string): number {\n  return 0;\n}\n";
    let finding = finding_for(
        "pin-constant-old",
        source,
        &vitest("    expect(isScript(undefined)).toBe(0);\n"),
        vec![one_line(5, "  return NaN;", "  return 0;")],
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// A string literal reads the same way as a boolean one. The old expression
/// returns `script` for this input too; for `x:` it returns `x:`, and running
/// both versions credits that test (#21049).
#[test]
fn a_string_literal_every_assertion_expects_is_not_exposed() -> Result<(), String> {
    let source = "const SCRIPT_RE = /^x/;\n\n\nexport function isScript(protocol: string): string {\n  return 'script';\n}\n";
    let old = "  return protocol.slice(0, 6);";
    let pinned = finding_for(
        "pin-string",
        source,
        &vitest("    expect(isScript('script:a')).toBe('script');\n"),
        vec![one_line(5, old, "  return 'script';")],
    )?;
    assert_eq!(pinned.class, ExposureClass::WeaklyExposed);
    let control = finding_for(
        "pin-string-control",
        source,
        &vitest("    expect(isScript('y:')).toBe('plain');\n"),
        vec![one_line(5, old, "  return 'script';")],
    )?;
    assert_eq!(control.class, ExposureClass::Exposed);
    Ok(())
}

/// The assumption the reading rests on: an unchanged related test held on the
/// replaced expression. `protocol.length > 0` throws for `undefined`, so this
/// test failed before the edit, which ripr cannot see without running it; the
/// finding states the condition instead.
#[test]
fn an_unchanged_test_is_taken_to_hold_before_the_edit() -> Result<(), String> {
    let source = "const SCRIPT_RE = /^x/;\n\n\nexport function isScript(protocol?: string): boolean {\n  return true;\n}\n";
    let finding = finding_for(
        "pin-old-throws",
        source,
        &vitest("    expect(isScript(undefined)).toBe(true);\n"),
        vec![one_line(5, "  return protocol.length > 0;", NEW_RETURN)],
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("a test that passed before the edit")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// The owner is named outside the judged assertions: a local, a hook, an
/// alias, a callback argument, a nested call, a second call on the line. Each
/// may feed a check the reader never judged.
#[test]
fn an_owner_mention_outside_the_judged_checks_keeps_the_verdict() -> Result<(), String> {
    let pinned = "    expect(isScript('blob:')).toBe(true);\n";
    for (label, test) in [
        (
            "pin-bound-local",
            vitest("    const seen = isScript('blob:');\n    expect(seen).toBe(true);\n"),
        ),
        (
            "pin-hook",
            vitest(pinned).replace(
                "  it('reads",
                "  let held = true;\n  beforeEach(() => {\n    held = isScript('https:');\n  });\n  it('reads",
            ),
        ),
        (
            "pin-alias",
            vitest(&format!(
                "{pinned}    const check = isScript;\n    const verify = expect;\n    verify(check('https:')).toBe(false);\n"
            )),
        ),
        (
            "pin-callback",
            vitest(&format!(
                "{pinned}    const verify = expect;\n    verify(['https:'].map(isScript)[0]).toBe(false);\n"
            )),
        ),
        (
            "pin-nested",
            vitest("    expect(isScript(isScript('https:') ? 'https:' : 'blob:')).toBe(true);\n"),
        ),
        (
            "pin-same-line",
            vitest(
                "    const verify = expect;\n    expect(isScript('blob:')).toBe(true); verify(isScript('https:')).toBe(false);\n",
            ),
        ),
        (
            "pin-renamed-import",
            format!(
                "import {{ isScript as other }} from '../src/script';\n{}",
                vitest(&format!(
                    "{pinned}    const verify = expect;\n    verify(other('https:')).toBe(false);\n"
                ))
            ),
        ),
    ] {
        let finding = literal_edit(label, &test)?;
        assert!(
            !names_the_literal(&finding),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// A check that passes because its comparison fails, or that reads a promise
/// the literal no longer is, separates the versions while expecting the
/// literal.
#[test]
fn a_caught_expected_or_promised_check_keeps_the_verdict() -> Result<(), String> {
    for (label, test) in [
        (
            "pin-caught",
            vitest(
                "    let failed = false;\n    try {\n      expect(isScript('https:')).toBe(true);\n    } catch {\n      failed = true;\n    }\n    if (!failed) throw new Error('matched');\n",
            ),
        ),
        (
            "pin-fails",
            vitest("    expect(isScript('https:')).toBe(true);\n").replace("  it(", "  it.fails("),
        ),
        (
            "pin-fail-inside",
            vitest("    test.fail();\n    expect(isScript('https:')).toBe(true);\n"),
        ),
        (
            "pin-resolves",
            vitest("    await expect(isScript('blob:')).resolves.toBe(true);\n")
                .replace(", () => {\n    await", ", async () => {\n    await"),
        ),
    ] {
        let finding = literal_edit(label, &test)?;
        assert!(
            !names_the_literal(&finding),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// Formatting the import or a check over several lines changes nothing.
#[test]
fn a_check_and_an_import_over_several_lines_are_read() -> Result<(), String> {
    let test = vitest(
        "    expect(\n      isScript('blob:'),\n    ).toBe(true);\n    expect(isScript('data:')).toBe(true);\n",
    )
    .replace("import { isScript }", "import {\n  isScript,\n}");
    let finding = literal_edit("pin-multi-line", &test)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(names_the_literal(&finding), "{:?}", finding.missing);
    Ok(())
}

/// Another source names the owner: a wrapper whose test expects a result the
/// edit changes, or a test ripr did not relate. Neither is judged, so the
/// verdict stays. A barrel that re-exports the owner by name is no use of it.
#[test]
fn another_source_that_names_the_owner_keeps_exposed_when_a_test_may_run_it() -> Result<(), String>
{
    let changed = SCRIPT.replacen(OLD_RETURN, NEW_RETURN, 1);
    let test = vitest("    expect(isScript('blob:')).toBe(true);\n");
    // A source no test reaches cannot notice the edit; the literal rule stands
    // aside for all of them, and running both versions decides.
    let no_test = ExposureClass::WeaklyExposed;
    let may_run = ExposureClass::Exposed;
    for (label, path, text, expected) in [
        (
            "pin-wrapper-function",
            "src/safe.ts",
            "import { isScript } from './script';\nexport function isSafe(p: string) {\n  return !isScript(p);\n}\n",
            &no_test,
        ),
        (
            "pin-wrapper-object",
            "src/safe.ts",
            "import { isScript } from './script';\nexport const api = { check: isScript };\n",
            &no_test,
        ),
        (
            "pin-module-constant",
            "src/safe.ts",
            "import { isScript } from './script';\nexport const HTTPS_SAFE = !isScript('https:');\n",
            &no_test,
        ),
        (
            "pin-renamed-export",
            "src/safe.ts",
            "export { isScript as other } from './script';\n",
            &no_test,
        ),
        (
            "pin-dynamic-import",
            "tests/other.test.ts",
            "import { expect, test } from 'vitest';\ntest('o', async () => {\n  const m = await import('../src/script');\n  expect(m['isScript']('https:')).toBe(false);\n});\n",
            &may_run,
        ),
        (
            "pin-top-level-check",
            "test/check.js",
            "import assert from 'node:assert';\nimport { isScript } from '../src/script';\nassert.strictEqual(isScript('https:'), false);\n",
            &may_run,
        ),
        (
            "pin-undiscovered-wrapper",
            "tests/safe.test.ts",
            "import { expect, test } from 'vitest';\nimport { isSafe } from '../src/build/safe';\ntest('safe', () => {\n  expect(isSafe('https:')).toBe(true);\n});\n",
            &may_run,
        ),
        (
            "pin-aliased-build-wrapper",
            "tests/safe.test.ts",
            "import { expect, test } from 'vitest';\nimport { isSafe } from '@/build/safe';\ntest('safe', () => {\n  expect(isSafe('https:')).toBe(true);\n});\n",
            &may_run,
        ),
        (
            "pin-hash-alias-wrapper",
            "tests/safe.test.ts",
            "import { expect, test } from 'vitest';\nimport { isSafe } from '#build/safe';\ntest('safe', () => {\n  expect(isSafe('https:')).toBe(true);\n});\n",
            &may_run,
        ),
        (
            "pin-base-url-wrapper",
            "tests/safe.test.ts",
            "import { expect, test } from 'vitest';\nimport { isSafe } from 'src/build/safe';\ntest('safe', () => {\n  expect(isSafe('https:')).toBe(true);\n});\n",
            &may_run,
        ),
        (
            "pin-minified-wrapper",
            "tests/safe.test.ts",
            "import { expect, test } from 'vitest';\nimport { isSafe } from '../src/safe.min.js';\ntest('safe', () => {\n  expect(isSafe('https:')).toBe(true);\n});\n",
            &may_run,
        ),
        (
            "pin-component",
            "src/App.vue",
            "<script setup>\nimport { isScript } from './script';\n</script>\n",
            &no_test,
        ),
    ] {
        let finding = finding_beside(
            label,
            &changed,
            &test,
            vec![one_line(5, OLD_RETURN, NEW_RETURN)],
            &[(path, text)],
        )?;
        assert_eq!(&finding.class, expected, "{label}");
        assert!(!names_the_literal(&finding), "{label}");
    }
    let barrel = finding_beside(
        "pin-named-barrel",
        &changed,
        &test,
        vec![one_line(5, OLD_RETURN, NEW_RETURN)],
        &[(
            "src/named.ts",
            "export {\n  isScript,\n} from './script';\n",
        )],
    )?;
    assert_eq!(barrel.class, ExposureClass::WeaklyExposed);
    assert!(names_the_literal(&barrel), "{:?}", barrel.missing);
    Ok(())
}

/// The related file can reach the owner by a key no name scan sees, or watch
/// what the replaced expression did.
#[test]
fn a_related_file_that_can_see_past_the_checks_keeps_the_verdict() -> Result<(), String> {
    let pinned = "    expect(isScript('blob:')).toBe(true);\n";
    let beside = |extra: &str| {
        vitest(pinned)
            .replace(
                "import { isScript }",
                "import * as S from '../src/script';\nimport { isScript }",
            )
            .replace(
                "  it('reads",
                &format!("  it('other', () => {{\n    {extra}\n  }});\n  it('reads"),
            )
    };
    for (label, test) in [
        (
            "pin-namespace-key",
            beside("expect(S['isScript']('https:')).toBe(false);"),
        ),
        (
            "pin-namespace-values",
            beside("expect(Object.values(S)[0]('https:')).toBe(false);"),
        ),
        (
            "pin-spied-regex",
            vitest(&format!(
                "    const seen = vi.spyOn(RegExp.prototype, 'test');\n{pinned}    if (seen.mock.calls.length !== 1) throw new Error('unread');\n"
            )),
        ),
        (
            "pin-escaped-name",
            beside("expect(isScr\\u0069pt('https:')).toBe(false);"),
        ),
        (
            "pin-namespace-suffix",
            beside(
                "const keysS = { key: 'isScript' };\n    if (S[keysS.key]('https:') !== false) throw new Error('unread');",
            ),
        ),
        (
            "pin-getter",
            beside(
                "let reads = 0;\n    const seen = { get length() { reads += 1; return 1; } };\n    if (reads !== 1) throw new Error('unread');",
            ),
        ),
        (
            "pin-own-method",
            beside(
                "let reads = 0;\n    const seen = { includes() { reads += 1; return true; } };\n    if (reads !== 1) throw new Error('unread');",
            ),
        ),
        (
            "pin-own-quoted-method",
            beside(
                "let reads = 0;\n    const seen = { 'includes'() { reads += 1; return true; } };\n    if (reads !== 1) throw new Error('unread');",
            ),
        ),
        (
            "pin-own-assigned-method",
            beside(
                "let reads = 0;\n    const seen = {};\n    seen.includes = () => { reads += 1; return true; };\n    if (reads !== 1) throw new Error('unread');",
            ),
        ),
        (
            "pin-actual-module",
            vitest(&format!(
                "{pinned}    const m = await vi.importActual('../src/script');\n    if (m['isScript']('https:') !== false) throw new Error('unread');\n"
            )),
        ),
    ] {
        let finding = literal_edit(label, &test)?;
        assert!(
            !names_the_literal(&finding),
            "{label}: {:?}",
            finding.missing
        );
    }
    // The same file without the second reading is judged.
    let control = literal_edit(
        "pin-namespace-control",
        &beside("expect(S.isScript('data:')).toBe(true);"),
    )?;
    assert!(names_the_literal(&control), "{:?}", control.missing);
    Ok(())
}

/// A replaced expression that calls code ripr does not know may write state
/// another check reads; a member that shares a parameter's name reads no
/// parameter.
#[test]
fn an_old_expression_that_may_do_more_than_read_is_refused() {
    let owner = owner(OWNER_TEXT);
    for old in [
        "  return seen.delete(protocol);",
        "  return check(protocol);",
        "  return (last = protocol) !== '';",
        "  return protocol++ > 0;",
        "  return new Set(protocol).size > 0;",
        "  return config.protocol;",
    ] {
        assert_eq!(
            returned_literal_pin(&owner, 5, NEW_RETURN, Some(old)),
            None,
            "{old}"
        );
    }
    for old in [
        "  return protocol?.length > 0;",
        "  return protocol.startsWith('x') || /^y/.test(protocol);",
        "  return typeof protocol === 'string';",
    ] {
        assert!(
            returned_literal_pin(&owner, 5, NEW_RETURN, Some(old)).is_some(),
            "{old}"
        );
    }
}

/// `.test` on a global regex keeps `lastIndex`, so dropping the call can
/// change a later one.
#[test]
fn a_stateful_or_unknown_module_regex_keeps_exposed() -> Result<(), String> {
    for (label, declaration) in [
        ("pin-global-regex", "const SCRIPT_RE = /^x/gi;"),
        ("pin-object-test", "const SCRIPT_RE = makeTester();"),
    ] {
        let source = format!(
            "{declaration}\n\n\nexport function isScript(protocol: string): boolean {{\n  return true;\n}}\n"
        );
        let finding = finding_for(
            label,
            &source,
            &vitest("    expect(isScript('blob:')).toBe(true);\n"),
            vec![one_line(
                5,
                "  return SCRIPT_RE.test(protocol);",
                NEW_RETURN,
            )],
        )?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

/// A default export can be imported under any name, through any specifier. A
/// CommonJS binding can rename the owner after a member that contains its name.
#[test]
fn an_owner_a_test_may_know_by_another_name_keeps_the_verdict() -> Result<(), String> {
    let changed = SCRIPT.replacen(OLD_RETURN, NEW_RETURN, 1);
    let edit = || vec![one_line(5, OLD_RETURN, NEW_RETURN)];
    let default_export = finding_for(
        "pin-default-export",
        &changed.replace("export function", "export default function"),
        &vitest("    expect(isScript('blob:')).toBe(true);\n")
            .replace("import { isScript }", "import isScript"),
        edit(),
    )?;
    assert!(
        !names_the_literal(&default_export),
        "{:?}",
        default_export.missing
    );
    for (label, first, expected) in [
        (
            "pin-require-rename",
            "const { isScriptStrict, isScript: check } = require('../src/script');\n",
            false,
        ),
        (
            "pin-require-control",
            "const { isScriptStrict } = require('../src/script');\n",
            true,
        ),
    ] {
        let finding = finding_for(
            label,
            &changed,
            &format!(
                "{first}const {{ isScript }} = require('../src/script');\n\ntest('a', () => {{\n  expect(isScript('blob:')).toBe(true);\n}});\n"
            ),
            edit(),
        )?;
        assert_eq!(
            names_the_literal(&finding),
            expected,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}
