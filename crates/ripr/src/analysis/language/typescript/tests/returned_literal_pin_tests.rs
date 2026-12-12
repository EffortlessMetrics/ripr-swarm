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
    let root = ts_unique_tempdir(label)?;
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
        "import {{ describe, it, expect }} from 'vitest';\nimport {{ isScript }} from '../src/script';\n\ndescribe('isScript', () => {{\n  it('reads the scheme', () => {{\n{body}  }});\n}});\n"
    )
}

fn names_the_literal(finding: &Finding) -> bool {
    finding
        .missing
        .iter()
        .any(|line| line.contains("Every exact assertion on `isScript` expects `true`"))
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
        &barrel.replace("out: true }", "out: false }"),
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
        (
            "pin-module-local",
            format!("{pinned}\nexport const held = isScript('https:');\n"),
        ),
    ] {
        let finding = literal_edit(label, &test)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
        assert!(!names_the_literal(&finding), "{label}");
    }
    Ok(())
}

/// A test file the diff also changes may be new: nothing says it held on
/// the replaced expression.
#[test]
fn a_related_test_the_diff_changes_keeps_exposed() -> Result<(), String> {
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
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(!names_the_literal(&finding));
    Ok(())
}

/// A recursive owner feeds the changed result through another expression:
/// `isScript('ab')` was `!isScript('b')`, so an expected `true` can fail.
#[test]
fn an_owner_named_again_in_its_module_keeps_exposed() -> Result<(), String> {
    let source = "const SCRIPT_RE = /^x/;\n\n\nexport function isScript(protocol: string): boolean {\n  return true;\n}\n\nexport const not = (p: string) => !isScript(p);\n";
    let finding = finding_for(
        "pin-reentrant",
        source,
        &vitest("    expect(isScript('blob:')).toBe(true);\n"),
        vec![one_line(
            5,
            "  return SCRIPT_RE.test(protocol);",
            NEW_RETURN,
        )],
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(!names_the_literal(&finding));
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

/// A string literal reads the same way as a boolean one.
#[test]
fn a_string_literal_every_assertion_expects_is_not_exposed() -> Result<(), String> {
    let source = "const SCRIPT_RE = /^x/;\n\n\nexport function isScript(protocol: string): string {\n  return 'script';\n}\n";
    let old = "  return String(SCRIPT_RE.exec(protocol));";
    let pinned = finding_for(
        "pin-string",
        source,
        &vitest("    expect(isScript('x:')).toBe('script');\n"),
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
