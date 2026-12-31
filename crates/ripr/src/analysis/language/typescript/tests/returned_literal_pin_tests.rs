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
            old_reads: super::pure_reads::Reads::default(),
            clause_edit: false,
            strings_only: Vec::new(),
        })
        .map(|pin| ReturnedLiteralPin {
            old_reads: super::pure_reads::effect_free_parameter_read(
                &owner(OWNER_TEXT),
                "!!protocol && SCRIPT_RE.test(protocol)",
            )
            .unwrap_or_default(),
            ..pin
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

/// is-what's shape: the owner calls a function of another module, and one
/// test checks many functions of the package.
const KIND_OLD: &str = "  return isPlain(value) && Object.keys(value).length > 0";
const KIND_SOURCE: &str = "import type { Plain } from './plain.js'\nimport { isPlain } from './plain.js'\n\nexport function isScript(value: unknown): value is Plain {\n  return true\n}\n";
const PLAIN_SOURCE: &str = "import { kind } from './kind.js'\n\nexport type Plain = { [key in string]: unknown }\n\nexport function isPlain(value: unknown): value is Plain {\n  if (kind(value) !== 'Object') return false\n  const proto = Object.getPrototypeOf(value)\n  return !!proto && proto.constructor === Object && proto === Object.prototype\n}\n";
const KIND: &str = "export function kind(value: unknown): string {\n  return Object.prototype.toString.call(value).slice(8, -1)\n}\n";
const KIND_TEST: &str = "import { expect, test } from 'vitest'\n\nimport {\n  isPlain,\n  // isBlob,\n  isScript,\n} from '../src/index'\n\ntest('basic true tests', () => {\n  expect(isPlain({})).toEqual(true)\n  expect(isScript({ 0: '' })).toEqual(true)\n  expect(isScript({ '': '' })).toEqual(true)\n})\n\ntest('classes', () => {\n  function Old() {}\n  Old.prototype.constructor = Old\n  const special = {}\n  Object.setPrototypeOf(special, { toDate: function () { return 1 } })\n  expect(isPlain(new Old())).toEqual(false)\n  expect(isPlain(special)).toEqual(false)\n})\n";

fn package_edit(
    label: &str,
    old: &str,
    source: &str,
    test: &str,
    plain: &str,
    kind: &str,
) -> Result<Finding, String> {
    finding_beside(
        label,
        source,
        test,
        vec![one_line(5, old, "  return true")],
        &[("src/plain.ts", plain), ("src/kind.ts", kind)],
    )
}

fn package_edit_of(label: &str, plain: &str, kind: &str, test: &str) -> Result<Finding, String> {
    package_edit(label, KIND_OLD, KIND_SOURCE, test, plain, kind)
}

/// is-what `isFullObject` and `isPromise`: the suite passes on both versions.
#[test]
fn a_call_that_only_reads_and_checks_of_other_functions_are_read() -> Result<(), String> {
    let finding = package_edit_of("pin-pure-call", PLAIN_SOURCE, KIND, KIND_TEST)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(names_the_literal(&finding), "{:?}", finding.missing);

    let arrow = "export const isPlain = (value: unknown) => typeof value === 'object'\n";
    let finding = package_edit_of("pin-pure-arrow", arrow, KIND, KIND_TEST)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);

    // A row that expects the other result tells the versions apart.
    let finding = package_edit_of(
        "pin-pure-call-false",
        PLAIN_SOURCE,
        KIND,
        &KIND_TEST.replace(
            "  expect(isPlain({})).toEqual(true)\n",
            "  expect(isPlain({})).toEqual(true)\n  expect(isScript({})).toEqual(false)\n",
        ),
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// A called function that may do more than read could be what another check
/// of the test sees.
#[test]
fn a_call_that_may_do_more_than_read_keeps_exposed() -> Result<(), String> {
    let body = |body: &str| {
        format!(
            "let seen = 0\nexport const count = () => seen\nexport function isPlain(value: unknown) {{\n{body}\n}}\n"
        )
    };
    for (label, plain, kind) in [
        ("pin-callee-writes", body("  seen += 1\n  return true"), KIND.to_string()),
        ("pin-callee-inline-write", body("  return (seen = 1) === 1"), KIND.to_string()),
        ("pin-callee-throws", body("  if (!value) throw new Error('x')\n  return true"), KIND.to_string()),
        ("pin-callee-unknown-call", body("  return record(value)"), KIND.to_string()),
        ("pin-callee-default", "export function isPlain(value: unknown, n = next()) {\n  return !!value\n}\n".to_string(), KIND.to_string()),
        ("pin-callee-async", "export async function isPlain(value: unknown) {\n  return !!value\n}\n".to_string(), KIND.to_string()),
        ("pin-callee-let", "export let isPlain = (value: unknown) => !!value\n".to_string(), KIND.to_string()),
        ("pin-callee-reassigned", "export function isPlain(value: unknown) {\n  return !!value\n}\nisPlain = other\n".to_string(), KIND.to_string()),
        ("pin-callee-reexported", "export { isPlain } from './kind.js'\n".to_string(), "export function isPlain(value: unknown) {\n  return !!value\n}\n".to_string()),
        (
            "pin-callee-destructured",
            "export function isPlain(value: unknown) {\n  return !!value\n}\n({ isPlain } = other)\n".to_string(),
            KIND.to_string(),
        ),
        (
            "pin-callee-array-write",
            "export function isPlain(value: unknown) {\n  return !!value\n}\n;[isPlain] = others\n".to_string(),
            KIND.to_string(),
        ),
        ("pin-callee-param-call", "export function isPlain(kind: any) {\n  return kind(1)\n}\n".to_string(), KIND.to_string()),
        ("pin-callee-own-object", "import { Object } from './kind.js'\nexport function isPlain(value: unknown) {\n  return Object.keys(value).length > 0\n}\n".to_string(), KIND.to_string()),
        ("pin-callee-patched-object", "Object.keys = record\nexport function isPlain(value: unknown) {\n  return Object.keys(value).length > 0\n}\n".to_string(), KIND.to_string()),
        ("pin-second-hop-writes", PLAIN_SOURCE.to_string(), "let seen = 0\nexport function kind(value: unknown) {\n  seen++\n  return 'Object'\n}\n".to_string()),
        ("pin-callee-g-regex", "const RE = /a/g\nexport function isPlain(value: string) {\n  return RE.test(value)\n}\n".to_string(), KIND.to_string()),
        ("pin-callee-recursive", "export function isPlain(value: any) {\n  return isPlain(value.next)\n}\n".to_string(), KIND.to_string()),
    ] {
        let finding = package_edit_of(label, &plain, &kind, KIND_TEST)?;
        assert!(
            !names_the_literal(&finding),
            "{label}: {:?}",
            finding.missing
        );
    }
    // A package function, a missing file, and an import under another name.
    for (label, import) in [
        ("pin-callee-package", "import { isPlain } from 'plain'"),
        // Not declared in the module at all.
        (
            "pin-callee-undeclared",
            "import { other } from './plain.js'",
        ),
        ("pin-callee-missing", "import { isPlain } from './gone.js'"),
        (
            "pin-callee-renamed",
            "import { other as isPlain } from './plain.js'",
        ),
        (
            "pin-callee-default-import",
            "import isPlain from './plain.js'",
        ),
    ] {
        let source = KIND_SOURCE.replace("import { isPlain } from './plain.js'", import);
        let finding = package_edit(label, KIND_OLD, &source, KIND_TEST, PLAIN_SOURCE, KIND)?;
        assert!(
            !names_the_literal(&finding),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// A called function the same diff changes was not read before the edit.
#[test]
fn a_called_function_the_diff_changes_keeps_exposed() -> Result<(), String> {
    let mut changed = vec![one_line(5, KIND_OLD, "  return true")];
    changed.push(ChangedFile {
        path: PathBuf::from("src/kind.ts"),
        ..one_line(
            2,
            "  return tick(value)",
            "  return Object.prototype.toString.call(value).slice(8, -1)",
        )
    });
    let finding = finding_beside(
        "pin-callee-changed",
        KIND_SOURCE,
        KIND_TEST,
        changed,
        &[("src/plain.ts", PLAIN_SOURCE), ("src/kind.ts", KIND)],
    )?;
    assert!(!names_the_literal(&finding), "{:?}", finding.missing);
    Ok(())
}

/// The other checks and prototype lines of the file may only be skipped when
/// they cannot see the replaced expression run.
#[test]
fn a_test_file_that_may_watch_the_call_keeps_exposed() -> Result<(), String> {
    let beside = |line: &str| {
        KIND_TEST.replace(
            "  expect(isPlain({})).toEqual(true)\n",
            &format!("  {line}\n  expect(isPlain({{}})).toEqual(true)\n"),
        )
    };
    for (label, test) in [
        (
            "pin-call-count",
            beside("expect(isPlain).toHaveBeenCalledTimes(1)"),
        ),
        (
            "pin-call-count-member",
            beside("expect(isPlain.callCount).toEqual(1)"),
        ),
        (
            "pin-owner-in-expected",
            beside("expect(true).toEqual(isScript({}))"),
        ),
        (
            "pin-owner-in-template",
            beside("expect(`${isScript({})}`).toEqual('false')"),
        ),
        (
            "pin-owner-in-transform",
            beside("expect([isScript({})]).toEqual([false])"),
        ),
        (
            "pin-owner-local",
            beside("const seen = isScript({})\n  expect(seen).toEqual(false)"),
        ),
        (
            "pin-builtin-prototype",
            beside("RegExp.prototype.constructor = 1 as any"),
        ),
        (
            "pin-builtin-prototype-method",
            beside("String.prototype.slice = () => { n += 1; return '' }"),
        ),
        (
            "pin-set-builtin-prototype",
            beside("Object.setPrototypeOf(Array, {})"),
        ),
        (
            "pin-param-prototype",
            beside("function wrap(special: any) { Object.setPrototypeOf(special, {}) }"),
        ),
        (
            "pin-patched-keys",
            beside("Object.keys = () => { n += 1; return [] }"),
        ),
        (
            "pin-patched-quoted-keys",
            beside("Object['keys'] = () => { n += 1; return [] }"),
        ),
        (
            "pin-patched-global",
            beside("globalThis.Object = {} as any"),
        ),
    ] {
        let finding = package_edit_of(label, PLAIN_SOURCE, KIND, &test)?;
        assert!(
            !names_the_literal(&finding),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// A barrel names the module's path as well as the owner when the file is
/// called after its export.
#[test]
fn a_module_named_after_its_export_is_read_through_the_barrel() -> Result<(), String> {
    for (label, barrel, class) in [
        (
            "pin-named-module",
            "export { isScript } from './isScript.js'\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "pin-named-module-star",
            "export * from './isScript.js'\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "pin-named-module-renamed",
            "export { isScript } from './isScript.js'\nexport { isScript as check } from './isScript.js'\n",
            ExposureClass::Exposed,
        ),
    ] {
        let root = ts_unique_tempdir(label)?;
        for (path, text) in [
            ("src/isScript.ts", KIND_SOURCE),
            ("src/plain.ts", PLAIN_SOURCE),
            ("src/kind.ts", KIND),
            ("src/index.ts", barrel),
            (
                "tests/script.test.ts",
                "import { expect, test } from 'vitest'\nimport { isScript } from '../src/index'\n\ntest('basic', () => {\n  expect(isScript({ a: 1 })).toEqual(true)\n})\n",
            ),
        ] {
            ts_write_file(&root.join(path), text)?;
        }
        let changed = ChangedFile {
            path: PathBuf::from("src/isScript.ts"),
            ..one_line(5, KIND_OLD, "  return true")
        };
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root.clone()),
            &OraclePolicy::default(),
            &[changed],
        );
        let _ = std::fs::remove_dir_all(&root);
        let finding = result?
            .findings
            .into_iter()
            .find(|finding| finding.probe.location.line == 5)
            .ok_or_else(|| format!("{label}: expected a finding"))?;
        assert_eq!(finding.class, class, "{label}: {:?}", finding.missing);
    }
    Ok(())
}

fn settled(old: &str, new: &str) -> Option<bool> {
    let owner = TypeScriptOwner {
        params: vec!["a".to_string(), "b".to_string(), "c".to_string()],
        ..owner(OWNER_TEXT)
    };
    super::returned_clause_guard::settled_result(&owner, old, new).map(|(kept, _)| kept)
}

/// The one result an edit cannot change where the old condition gave it,
/// worked out from the two texts.
#[test]
fn an_edited_clause_settles_the_result_it_cannot_change() {
    for (old, new, kept) in [
        // Every clause of a true conjunction held; every clause of a false
        // disjunction did not.
        ("a > 0 && b > 0", "a > 0 || b > 0", Some(true)),
        ("a > 0 || b > 0", "a > 0 && b > 0", Some(false)),
        ("a > 0 && b > 0", "a > 0 && true", Some(true)),
        ("a > 0 && b > 0", "true && b > 0", Some(true)),
        ("a > 0 || b > 0", "a > 0 || false", Some(false)),
        ("!!a && b > 0", "!!a || b > 0", Some(true)),
        ("isPlain(a) && b > 0", "isPlain(a) || b > 0", Some(true)),
        (
            "a > 0 && (b > 0 && c > 0)",
            "a > 0 && (b > 0 || c > 0)",
            Some(true),
        ),
        ("!(a > 0 || b > 0)", "!(a > 0 && b > 0)", Some(true)),
        // One comparison relaxed or tightened.
        ("a > 0", "a >= 0", Some(true)),
        ("a <= 0", "a < 0", Some(false)),
        ("a === b", "a == b", Some(true)),
        ("a !== b", "a != b", Some(false)),
        ("a > 0 && b > 0", "a > 0 && b >= 0", Some(true)),
        // The new clause was not known, or decides against the old result.
        ("a > 0 && b > 0", "a > 0 && c > 0", None),
        ("a > 0 && b > 0", "c > 0 || a > 0", None),
        ("a > 0 && b > 0", "a > 0 && false", None),
        ("a > 0", "a > 1", None),
        ("a > 0", "a < 0", None),
        ("a > 0", "!(a > 0)", None),
        // `===` holding says nothing about `>=` (`undefined >= undefined`).
        ("a === b", "a >= b", None),
        // The kept clause is an object or a string, not `true` itself.
        ("a && b > 0", "a || b > 0", None),
        ("a.has(b) && b > 0", "a.has(b) || b > 0", None),
        ("a ?? b > 0", "a > 0", None),
        // Both results are settled: the edit changes nothing.
        ("a > 0 && b > 0", "b > 0 && a > 0", None),
        ("a > 0", "(a > 0)", None),
        ("!(a > 0 || b > 0)", "!(b > 0) && !(a > 0)", None),
        (
            "a > 0 && b > 0",
            "(b > 0 && a > 0) || (a > 0 && b > 0)",
            None,
        ),
        // An effect on either side.
        ("a > 0 && b > 0", "a > 0 || (b = 1) > 0", None),
        ("a > 0 && b++ > 0", "a > 0 || b > 0", None),
    ] {
        assert_eq!(settled(old, new), kept, "{old} -> {new}");
    }
}

fn clause_edit(label: &str, new: &str, test: &str, plain: &str) -> Result<Finding, String> {
    let new = format!("  return {new}");
    finding_beside(
        label,
        &KIND_SOURCE.replace("  return true", &new),
        test,
        vec![one_line(5, KIND_OLD, &new)],
        &[("src/plain.ts", plain), ("src/kind.ts", KIND)],
    )
}

fn names_the_kept_result(finding: &Finding) -> bool {
    finding
        .missing
        .iter()
        .any(|line| line.contains("gives `true` wherever the replaced one did"))
}

/// is-what `isFullObject` clause mutants and the `&&` to `||` shape of ufo
/// mutant 589: every check expects `true`.
#[test]
fn a_relaxed_clause_no_check_can_tell_is_not_exposed() -> Result<(), String> {
    for (label, new) in [
        (
            "clause-or",
            "isPlain(value) || Object.keys(value).length > 0",
        ),
        ("clause-true", "isPlain(value) && true"),
        (
            "clause-boundary",
            "isPlain(value) && Object.keys(value).length >= 0",
        ),
    ] {
        let finding = clause_edit(label, new, KIND_TEST, PLAIN_SOURCE)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "{label}"
        );
        assert!(
            !finding
                .evidence
                .iter()
                .any(|line| line.contains("repair_packet_ready: true")),
            "{label}: {:?}",
            finding.evidence
        );
    }
    let finding = clause_edit(
        "clause-text",
        "isPlain(value) || Object.keys(value).length > 0",
        KIND_TEST,
        PLAIN_SOURCE,
    )?;
    assert!(names_the_kept_result(&finding), "{:?}", finding.missing);
    // The changed line calls an import, and that limit owns the next step.
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("missing_import_graph")),
        "{:?}",
        finding.recommended_next_step
    );
    // ufo mutant 589 calls nothing imported.
    let or = OLD_RETURN.replace("&&", "||");
    let finding = finding_for(
        "clause-regex",
        &SCRIPT.replacen(OLD_RETURN, &or, 1),
        &rows("    { input: 'blob:', out: true },\n    { input: 'data:', out: true },\n"),
        vec![one_line(5, OLD_RETURN, &or)],
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        finding.recommended_next_step.as_deref(),
        Some(crate::domain::RETURNED_CLAUSE_NEXT_STEP)
    );
    Ok(())
}

#[test]
fn a_relaxed_clause_a_check_may_tell_keeps_its_verdict() -> Result<(), String> {
    let or = "isPlain(value) || Object.keys(value).length > 0";
    // A check that expects `false`.
    let mixed = KIND_TEST.replace(
        "  expect(isPlain({})).toEqual(true)\n",
        "  expect(isScript({})).toEqual(false)\n",
    );
    let finding = clause_edit("clause-false-check", or, &mixed, PLAIN_SOURCE)?;
    assert!(!names_the_kept_result(&finding), "{:?}", finding.missing);
    // A called function that may return something other than a boolean: the
    // relaxed form can return it, where the checks expect `true`.
    for (label, plain) in [
        (
            "clause-callee-value",
            "export function isPlain(value: any) {\n  return value.kind\n}\n",
        ),
        (
            "clause-callee-fallthrough",
            "export function isPlain(value: any) {\n  if (!value) return false\n}\n",
        ),
        (
            "clause-callee-nested-value",
            "import { kind } from './kind.js'\nexport function isPlain(value: any) {\n  return kind(value)\n}\n",
        ),
    ] {
        let finding = clause_edit(label, or, KIND_TEST, plain)?;
        assert!(
            !names_the_kept_result(&finding),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// The old condition may throw where the new one does not, and the `catch`
/// then gives the expected boolean on the old version only (#21989).
#[test]
fn a_changed_clause_whose_throw_the_owner_may_catch_is_refused() {
    let old = "    return protocol.has('a') && protocol.length > 0;";
    let new = "    return protocol.length > 0 || protocol.has('a');";
    let pinned = |body: &str| {
        let source =
            format!("export function isScript(protocol: any) {{\n{body}\n  return true;\n}}\n");
        let line = 4 + source.lines().position(|text| text == new).unwrap_or(0);
        returned_clause_pin(&owner(&source), line, new, Some(old)).is_some()
    };
    assert!(pinned(&format!("  if (protocol) {{\n{new}\n  }}")));
    assert!(!pinned(&format!("  try {{\n{new}\n  }} catch {{}}")));
    assert!(!pinned(&format!(
        "  try {{\n  if (protocol) {{\n{new}\n  }}\n  }} finally {{\n    done = true;\n  }}"
    )));
    // Nothing catches a throw of the `catch` block itself.
    assert!(pinned(&format!(
        "  try {{\n    load();\n  }} catch {{\n{new}\n  }}"
    )));
}

/// A literal gives the value the `catch` returned for a throw, so a changed
/// literal reads the same inside a `try` as outside one (#21989).
#[test]
fn a_literal_inside_a_try_is_read_as_outside_one() {
    let old = "    return protocol.includes('s') && protocol.length > 0;";
    let new = "    return true;";
    for rest in [
        "catch { return true; }",
        "catch {}",
        "catch { errors.push('bad'); return true; }",
        "finally { log(); }",
    ] {
        let source = format!(
            "export function isScript(protocol: any) {{\n  try {{\n{new}\n  }} {rest}\n  return false;\n}}\n"
        );
        let pin = returned_literal_pin(&owner(&source), 6, new, Some(old));
        assert_eq!(pin.map(|pin| pin.strings_only), Some(Vec::new()), "{rest}");
    }
}

/// Which arguments keep the old expression from throwing (#21989).
#[test]
fn only_a_read_that_works_on_every_string_cannot_throw() {
    let strings = |old: &str, catch: &str| {
        let source = format!(
            "export function isScript(protocol: any) {{\n  try {{\n    return {old};\n  }} {catch}\n  return false;\n}}\n"
        );
        let owner = owner(&source);
        let returns = super::literal_arm_return_guard::owner_returns(&owner.file, &source)?;
        super::caught_throws::string_parameters(&owner, &returns, old)
    };
    let reads = "protocol.includes('s') && protocol.length > 0";
    assert_eq!(strings(reads, "catch {}"), Some(vec![0]));
    // These may throw for a string, or ripr cannot tell.
    for old in [
        "protocol.parts.length > 0",
        "protocol.has('s')",
        "protocol instanceof Kind",
        "'a' in protocol",
        "check(protocol)",
        "(protocol && protocol.length).trim() === ''",
    ] {
        assert_eq!(strings(old, "catch {}"), None, "{old}");
    }
    // The parameter may hold something else by the time the return runs.
    assert_eq!(
        strings(reads, "catch { protocol = null; return true; }"),
        None
    );
}

/// A string never reaches the `catch`, so no check can tell the changed
/// clause; any other argument may (#21989). A changed literal gives the value
/// the `catch` returned, and stays weak for every argument.
#[test]
fn a_caught_throw_counts_only_where_an_argument_may_cause_it() -> Result<(), String> {
    let literal = "    return true;";
    let clause = "    return protocol.length > 0 || typeof protocol === 'string';";
    for (label, new, body, class) in [
        ("string", literal, "'js'", ExposureClass::WeaklyExposed),
        ("null", literal, "null", ExposureClass::WeaklyExposed),
        (
            "clause-string",
            clause,
            "'js'",
            ExposureClass::WeaklyExposed,
        ),
        ("clause-null", clause, "null", ExposureClass::Exposed),
    ] {
        let source = format!(
            "export const errors: string[] = [];\n\nexport function isScript(protocol?: any): boolean {{\n  try {{\n{new}\n  }} catch {{\n    errors.push('bad');\n    return true;\n  }}\n}}\n"
        );
        let test = vitest(&format!("    expect(isScript({body})).toBe(true);\n"));
        // `includes` may give anything, so a clause edit needs another check.
        let old = if new == clause {
            "    return protocol.length > 0 && typeof protocol === 'string';"
        } else {
            "    return protocol.includes('s') && protocol.length > 0;"
        };
        let finding = finding_for(
            &format!("caught-{label}"),
            &source,
            &test,
            vec![one_line(5, old, new)],
        )?;
        assert_eq!(finding.class, class, "{label}");
    }
    Ok(())
}

/// Two test files that import one name from a shared index: the second one
/// parses only itself (#21989).
#[test]
fn shared_helpers_are_parsed_once_for_all_test_files() {
    use super::imported_recorders::{ImportedModules, imports_no_recorder};
    let mut sources: std::collections::HashMap<PathBuf, String> = (0..20)
        .map(|at| {
            (
                PathBuf::from(format!("helpers/part{at}.ts")),
                format!("export function part{at}() {{\n  return {at};\n}}\n"),
            )
        })
        .collect();
    let index: String = (0..20)
        .map(|at| format!("export * from './part{at}';\n"))
        .collect();
    sources.insert(PathBuf::from("helpers/index.ts"), index);
    for (file, name) in [("a.test.ts", "part3"), ("b.test.ts", "part7")] {
        sources.insert(
            PathBuf::from(file),
            format!("import {{ {name} }} from './helpers';\n{name}();\n"),
        );
    }
    let mut imported = ImportedModules::of(&sources, None, Path::new("."));
    let mut parses_for = |file: &str| {
        parse::parse_job_sink::count(|| {
            imports_no_recorder(
                Path::new(file),
                &mut imported,
                |_| false,
                |source, _| source.contains("return 7;"),
            )
        })
    };
    let (clean, first) = parses_for("a.test.ts");
    assert!(clean);
    assert!(first >= 22, "{first}");
    // Its own file, and the text of the one part it asks for.
    let (clean, second) = parses_for("b.test.ts");
    assert!(!clean, "the part it imports records");
    assert!(second <= 3, "{second}");
}

/// The helper only forwards the object. Whether the check can notice the edit
/// rests on what the helper, or a file it loads, runs while it loads.
#[test]
fn code_that_runs_while_a_helper_loads_keeps_exposed() -> Result<(), String> {
    const RUN: &str = "Object.defineProperty(tracked, 'b', { get() { log.push(1); return 2; } })";
    let data = "export const log: number[] = [];\nexport const tracked: any = { a: 1, b: 2 };\n";
    let forwards =
        "import { tracked, log } from './data';\nexport { tracked, log } from './data';\n";
    let test = "import { expect, it } from 'vitest';\nimport { isScript } from '../src/script';\nimport { tracked, log } from './helpers';\n\nit('reads both', () => {\n  expect(isScript(tracked)).toBe(true);\n  expect(log).toHaveLength(1);\n});\n";
    let new = "  return value.a === 1 || value.b === 2;";
    let source = format!(
        "// A pair.\n// Both parts count.\n\nexport function isScript(value: any): boolean {{\n{new}\n}}\n"
    );
    let install =
        format!("import {{ tracked, log }} from './data';\n{RUN};\nexport const done = 1;\n");
    let runs = ExposureClass::Exposed;
    let waits = ExposureClass::WeaklyExposed;
    for (label, code, class) in [
        (
            "load-static-field",
            format!("class I {{ static r = {RUN}; }}"),
            &runs,
        ),
        (
            "load-static-block",
            format!("export class I {{ static {{ {RUN}; }} }}"),
            &runs,
        ),
        ("load-default", format!("export default {RUN};"), &runs),
        ("load-namespace", format!("namespace N {{ {RUN}; }}"), &runs),
        (
            "load-extends",
            format!("class I extends ({RUN} && Object) {{}}"),
            &runs,
        ),
        (
            "load-key",
            format!("class I {{ [String({RUN})]() {{}} }}"),
            &runs,
        ),
        (
            "load-properties",
            "Object.defineProperties(tracked, { b: { get: () => log.push(1) } });".to_string(),
            &runs,
        ),
        (
            "load-sibling",
            "export { done } from './install';".to_string(),
            &runs,
        ),
        // Controls: a method, an instance field and a function wait for a call.
        (
            "wait-method",
            format!("export class I {{ go() {{ {RUN}; }} }}"),
            &waits,
        ),
        (
            "wait-field",
            format!("export class I {{ r = {RUN}; }}"),
            &waits,
        ),
        (
            "wait-function",
            format!("export const go = () => {RUN};"),
            &waits,
        ),
    ] {
        let finding = finding_beside(
            label,
            &source,
            test,
            vec![one_line(5, "  return value.a === 1 && value.b === 2;", new)],
            &[
                ("tests/helpers.ts", &format!("{forwards}{code}\n")),
                ("tests/data.ts", data),
                ("tests/install.ts", &install),
            ],
        )?;
        assert_eq!(&finding.class, class, "{label}: {:?}", finding.missing);
    }
    let created = "export const log: number[] = [];\nconst b = { get: () => { log.push(1); return 2; } };\nexport const tracked = Object.create({ a: 1 }, { b });\n";
    let finding = finding_beside(
        "created",
        &source,
        test,
        vec![one_line(5, "  return value.a === 1 && value.b === 2;", new)],
        &[("tests/helpers.ts", created)],
    )?;
    assert_eq!(finding.class, runs, "{:?}", finding.missing);
    Ok(())
}

/// `probe` with a braced body and no `return` gives `undefined`, so `&&` gives
/// `undefined` where `||` gave `false`. `instanceof` may call a hook of the
/// class, which can record that it ran.
#[test]
fn a_clause_that_gives_no_boolean_or_runs_a_hook_keeps_exposed() -> Result<(), String> {
    let kind = "import { expect, it } from 'vitest';\nimport { isScript } from '../src/script';\nimport { Kind, seen } from '../src/kind';\n\nit('knows a kind', () => {\n  expect(isScript(new Kind())).toBe(true);\n  expect(seen).toHaveLength(1);\n});\n";
    let zero = "import { expect, it } from 'vitest';\nimport { isScript } from '../src/script';\n\nit('rejects zero', () => {\n  expect(isScript(0)).toBe(false);\n});\n";
    let hook = "export const seen: number[] = [];\nexport class Kind { a = 1; static [Symbol.hasInstance]() { seen.push(1); return true; } }\n";
    let plain = "export const seen: number[] = [1];\nexport class Kind { a = 1; }\n";
    let import = "import { Kind } from './kind';";
    let is_kind = (
        "  return value.a === 1 && value instanceof Kind;",
        "  return value.a === 1 || value instanceof Kind;",
    );
    let probed = (
        "  return probe(value) || value === 1;",
        "  return probe(value) && value === 1;",
    );
    for (label, first, (old, new), test, beside, class) in [
        ("hook", import, is_kind, kind, hook, ExposureClass::Exposed),
        (
            "no-hook",
            import,
            is_kind,
            kind,
            plain,
            ExposureClass::WeaklyExposed,
        ),
        (
            "braced-function",
            "function probe(x: any): any { x === 1; }",
            probed,
            zero,
            plain,
            ExposureClass::Exposed,
        ),
        (
            "braced-arrow",
            "const probe = (x: any): any => { x === 1; };",
            probed,
            zero,
            plain,
            ExposureClass::Exposed,
        ),
        (
            "concise-arrow",
            "const probe = (x: any) => x === 1;",
            probed,
            zero,
            plain,
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let finding = finding_beside(
            label,
            &format!(
                "{first}\n// Both parts count.\n\nexport function isScript(value: any): boolean {{\n{new}\n}}\n"
            ),
            test,
            vec![one_line(5, old, new)],
            &[("src/kind.ts", beside)],
        )?;
        assert_eq!(finding.class, class, "{label}: {:?}", finding.missing);
    }
    Ok(())
}

/// The diff edits the object the test passes in as well, so nothing says the
/// test passed on the old expression.
#[test]
fn an_imported_file_the_diff_also_edits_keeps_exposed() -> Result<(), String> {
    const OLD: &str = "  return value.a === 1 && value.b === 2;";
    let test = "import { expect, it } from 'vitest';\nimport { isScript } from '../src/script';\nimport { sample } from './helpers';\n\nit('reads both', () => {\n  expect(isScript(sample)).toBe(true);\n});\n";
    let files = [
        (
            "tests/helpers.ts",
            "export const sample = { a: 1, b: 0 };\n",
        ),
        ("tests/unused.ts", "export const other = 0;\n"),
    ];
    for (label, new) in [
        ("edited-clause", "  return value.a === 1 || value.b === 2;"),
        ("edited-literal", "  return true;"),
    ] {
        let source = format!(
            "// A pair.\n// Both parts count.\n\nexport function isScript(value: any): boolean {{\n{new}\n}}\n"
        );
        for (edited, class) in [
            ("tests/helpers.ts", ExposureClass::Exposed),
            // Control: the test does not import this one.
            ("tests/unused.ts", ExposureClass::WeaklyExposed),
        ] {
            let mut beside = one_line(1, "export const before = 2;", "export const after = 0;");
            beside.path = PathBuf::from(edited);
            let finding = finding_beside(
                label,
                &source,
                test,
                vec![one_line(5, OLD, new), beside],
                &files,
            )?;
            assert_eq!(
                finding.class, class,
                "{label} {edited}: {:?}",
                finding.missing
            );
        }
    }
    Ok(())
}

/// A helper file that hands the test an object recording what is read from it
/// lets a second check notice an edit that returns the same value.
#[test]
fn an_imported_file_that_may_record_the_read_keeps_exposed() -> Result<(), String> {
    const OLD: &str = "  return value.a === 1 && value.b === 2;";
    const OR: &str = "  return value.a === 1 || value.b === 2;";
    let source = |line: &str| {
        format!(
            "// A pair.\n// Both parts count.\n\nexport function isScript(value: any): boolean {{\n{line}\n}}\n"
        )
    };
    let getter = "export const log: number[] = [];\nexport const tracked = { a: 1, get b() { log.push(1); return 2; } };\n";
    let has = "export const log: string[] = [];\nexport const tracked = { has(key: string) { log.push(key); return true; } };\n";
    let plain = "export const log: number[] = [1];\nexport const tracked = { a: 1, b: 2 };\n";
    let reads_prototype = "export type Names = keyof typeof globalThis;\nexport const log: number[] = [1];\nconst base = { a: 1, b: 2 };\nconst prototype = Object.getPrototypeOf(base);\nexport const tracked = prototype === Object.prototype ? base : prototype;\n";
    let writes = "export const log: number[] = [1];\nclass Pair {}\nPair.prototype.a = 1;\nexport const tracked = new Pair();\n";
    let global = "export const log: number[] = [1];\nglobalThis.Object = { keys: () => [] } as any;\nexport const tracked = { a: 1, b: 2 };\n";
    let writes_quoted = "export const log: number[] = [1];\nclass Pair {}\nPair['prototype'].a = 1;\nexport const tracked = new Pair();\n";
    let test = |from: &str| {
        format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ isScript }} from '../src/script';\nimport {{ tracked, log }} from '{from}';\n\nit('reads both', () => {{\n  expect(isScript(tracked)).toBe(true);\n  expect(log).toHaveLength(1);\n}});\n"
        )
    };
    let barrel = "export { tracked, log } from './recorder';\n";
    let star = "export * from './other';\nexport * from './recorder';\n";
    // The barrel only forwards both names, but code it runs adds the recorder.
    let data = "export const log: number[] = [];\nexport const tracked: any = { a: 1, b: 2 };\n";
    let installs = "import { tracked, log } from './data';\nexport { tracked, log } from './data';\nObject.defineProperty(tracked, 'b', { get() { log.push(1); return 2; } });\n";
    let install = "import { tracked, log } from './data';\nObject.defineProperty(tracked, 'b', { get() { log.push(1); return 2; } });\n";
    let bare = "import './install';\nexport { tracked, log } from './data';\n";
    let wrapper = "import { tracked as inner } from './recorder';\nexport { log } from './recorder';\nexport const tracked = inner;\n";
    let other = "import { tracked } from './recorder';\n\nexport class Url {\n  get host() {\n    return tracked.a;\n  }\n}\n";
    for (label, from, files, new, class) in [
        (
            "recorder-getter",
            "./helpers",
            vec![("tests/helpers.ts", getter)],
            OR,
            ExposureClass::Exposed,
        ),
        (
            "recorder-barrel",
            "./helpers",
            vec![
                ("tests/helpers/index.ts", barrel),
                ("tests/helpers/recorder.ts", getter),
            ],
            OR,
            ExposureClass::Exposed,
        ),
        (
            "recorder-star",
            "./helpers",
            vec![
                ("tests/helpers/index.ts", star),
                ("tests/helpers/other.ts", other),
                ("tests/helpers/recorder.ts", getter),
            ],
            OR,
            ExposureClass::Exposed,
        ),
        (
            "recorder-barrel-code",
            "./helpers",
            vec![("tests/helpers.ts", installs), ("tests/data.ts", data)],
            OR,
            ExposureClass::Exposed,
        ),
        (
            "recorder-bare-import",
            "./helpers",
            vec![
                ("tests/helpers.ts", bare),
                ("tests/data.ts", data),
                ("tests/install.ts", install),
            ],
            OR,
            ExposureClass::Exposed,
        ),
        (
            "recorder-second-hop",
            "./helpers",
            vec![("tests/helpers.ts", wrapper), ("tests/recorder.ts", getter)],
            OR,
            ExposureClass::Exposed,
        ),
        (
            "recorder-missing",
            "./gone",
            vec![("tests/helpers.ts", plain)],
            OR,
            ExposureClass::Exposed,
        ),
        (
            "recorder-prototype",
            "./helpers",
            vec![("tests/helpers.ts", writes)],
            OR,
            ExposureClass::Exposed,
        ),
        (
            "recorder-prototype-quoted",
            "./helpers",
            vec![("tests/helpers.ts", writes_quoted)],
            OR,
            ExposureClass::Exposed,
        ),
        // Controls: a plain object, a local only named `prototype`
        // beside a type over `globalThis`, and a getter in a file the barrel only
        // happens to export as well, which itself uses the name.
        (
            "recorder-plain",
            "./helpers",
            vec![("tests/helpers.ts", plain)],
            OR,
            ExposureClass::WeaklyExposed,
        ),
        (
            "recorder-global",
            "./helpers",
            vec![("tests/helpers.ts", global)],
            OR,
            ExposureClass::Exposed,
        ),
        (
            "recorder-bare-import-plain",
            "./helpers",
            vec![
                ("tests/helpers.ts", bare),
                ("tests/data.ts", data),
                ("tests/install.ts", "process.title = 't';\n"),
            ],
            OR,
            ExposureClass::WeaklyExposed,
        ),
        (
            "recorder-prototype-local",
            "./helpers",
            vec![("tests/helpers.ts", reads_prototype)],
            OR,
            ExposureClass::WeaklyExposed,
        ),
        (
            "recorder-elsewhere",
            "./helpers",
            vec![
                ("tests/helpers/index.ts", star),
                ("tests/helpers/other.ts", other),
                ("tests/helpers/recorder.ts", plain),
            ],
            OR,
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let finding = finding_beside(
            label,
            &source(new),
            &test(from),
            vec![one_line(5, OLD, new)],
            &files,
        )?;
        assert_eq!(finding.class, class, "{label}: {:?}", finding.missing);
    }
    // The edit to a literal reads the same way.
    let old = "  return value.has('a');";
    let finding = finding_beside(
        "recorder-literal",
        &source("  return true;"),
        &test("./helpers"),
        vec![one_line(5, old, "  return true;")],
        &[("tests/helpers.ts", has)],
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}
