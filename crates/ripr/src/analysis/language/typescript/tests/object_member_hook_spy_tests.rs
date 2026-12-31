//! #22352: a setup-hook spy with a fabricated value on an exported object
//! literal method withholds `exposed`, matching an in-body fabricated spy.

use super::*;

const OWNER: &str = "export const def = {\n  code(a: number) {\n    return a + 2;\n  },\n  other(a: number) {\n    return a;\n  },\n};\n";
const CHANGED_LINE: (usize, &str) = (3, "    return a + 2;");

/// The finding names the method that a direct call credits, and else its object
/// (#21708).
fn finding(label: &str, test_source: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/def.ts"), OWNER)?;
    ts_write_file(&root.join("tests/def.test.ts"), test_source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/def.ts", &[CHANGED_LINE])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    result
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("::def") || owner.0.ends_with("::code"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `def` or its `code`"))
}

fn class_of(label: &str, test_source: &str) -> Result<ExposureClass, String> {
    Ok(finding(label, test_source)?.class)
}

fn vitest_prelude(hooks: &str, body: &str) -> String {
    format!(
        "import {{ expect, test, vi, beforeEach, beforeAll }} from 'vitest';\nimport {{ def }} from '../src/def';\n{hooks}\ntest('t', () => {{\n{body}\n}});\n"
    )
}

#[test]
fn setup_hook_spy_with_fabrication_withholds_exposed() -> Result<(), String> {
    for (label, source) in [
        (
            "before-each-mock-return",
            vitest_prelude(
                "beforeEach(() => { vi.spyOn(def, 'code').mockReturnValue(3); });",
                "  expect(def.code(1)).toBe(3);",
            ),
        ),
        (
            "before-all-mock-implementation",
            vitest_prelude(
                "beforeAll(() => { vi.spyOn(def, 'code').mockImplementation(() => 3); });",
                "  expect(def.code(1)).toBe(3);",
            ),
        ),
        (
            "jest-spy-on",
            "import { expect, test, beforeEach, jest } from '@jest/globals';\nimport { def } from '../src/def';\nbeforeEach(() => { jest.spyOn(def, 'code').mockReturnValue(3); });\ntest('t', () => {\n  expect(def.code(1)).toBe(3);\n});\n".to_string(),
        ),
        (
            "concise-arrow",
            vitest_prelude(
                "beforeEach(() => vi.spyOn(def, 'code').mockReturnValue(3));",
                "  expect(def.code(1)).toBe(3);",
            ),
        ),
        (
            "async-concise-arrow",
            vitest_prelude(
                "beforeEach(async () => vi.spyOn(def, 'code').mockReturnValue(3));",
                "  expect(def.code(1)).toBe(3);",
            ),
        ),
        (
            "async-block-return",
            vitest_prelude(
                "beforeEach(async () => { return vi.spyOn(def, 'code').mockReturnValue(3); });",
                "  expect(def.code(1)).toBe(3);",
            ),
        ),
    ] {
        let finding = finding(label, &source)?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
        assert!(
            finding.evidence.iter().any(|line| {
                line.contains("typescript_limitation: typescript_spy_fabricated_observer")
            }),
            "{label}: {:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn setup_hook_spy_without_fabrication_stays_exposed() -> Result<(), String> {
    let source = vitest_prelude(
        "beforeEach(() => { vi.spyOn(def, 'code'); });",
        "  expect(def.code(1)).toBe(3);",
    );
    assert_eq!(class_of("call-through", &source)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn setup_hook_spy_on_another_member_stays_exposed() -> Result<(), String> {
    let source = vitest_prelude(
        "beforeEach(() => { vi.spyOn(def, 'other').mockReturnValue(1); });",
        "  expect(def.code(1)).toBe(3);",
    );
    assert_eq!(class_of("other-member", &source)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn sibling_describe_setup_hook_does_not_withhold_credit() -> Result<(), String> {
    let source = "import { expect, test, vi, beforeEach } from 'vitest';\nimport { def } from '../src/def';\ndescribe('other', () => {\n  beforeEach(() => { vi.spyOn(def, 'code').mockReturnValue(1); });\n  test('ignored', () => { expect(def.code(0)).toBe(1); });\n});\ntest('t', () => {\n  expect(def.code(1)).toBe(3);\n});\n";
    assert_eq!(
        class_of("sibling-describe", source)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn nested_describe_setup_hook_withholds_enclosed_test() -> Result<(), String> {
    let source = "import { expect, test, vi, beforeEach, describe } from 'vitest';\nimport { def } from '../src/def';\ndescribe('suite', () => {\n  beforeEach(() => { vi.spyOn(def, 'code').mockReturnValue(3); });\n  test('t', () => {\n    expect(def.code(1)).toBe(3);\n  });\n});\n";
    assert_eq!(
        class_of("nested-describe", source)?,
        ExposureClass::NoStaticPath
    );
    Ok(())
}

const STATIC_OWNER: &str =
    "export class def {\n  static code(a: number) {\n    return a + 2;\n  }\n}\n";

#[test]
fn class_static_setup_hook_parity() -> Result<(), String> {
    let root = ts_unique_tempdir("static-hook-parity")?;
    ts_write_file(&root.join("src/def.ts"), STATIC_OWNER)?;
    let source = "import { expect, test, vi, beforeEach } from 'vitest';\nimport { def } from '../src/def';\nbeforeEach(() => { vi.spyOn(def, 'code').mockReturnValue(3); });\ntest('t', () => {\n  expect(def.code(1)).toBe(3);\n});\n";
    ts_write_file(&root.join("tests/def.test.ts"), source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/def.ts", &[CHANGED_LINE])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    let finding = result
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("::code"))
        })
        .ok_or_else(|| "expected a finding for static `code`".to_string())?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn global_setup_hook_without_explicit_import_matches_issue_shape() -> Result<(), String> {
    let source = "import { expect, test, vi } from 'vitest';\nimport { def } from '../src/def';\nbeforeEach(() => { vi.spyOn(def, 'code').mockReturnValue(3); });\ntest('t', () => {\n  expect(def.code(1)).toBe(3);\n});\n";
    assert_eq!(
        class_of("global-before-each", source)?,
        ExposureClass::NoStaticPath
    );
    Ok(())
}

#[test]
fn setup_hook_replacement_with_indirect_call_withholds_exposed() -> Result<(), String> {
    let source = vitest_prelude(
        "beforeEach(() => { vi.spyOn(def, 'code').mockReturnValue(3); });",
        "  const run = (n: number) => def.code(n);\n  expect(run(1)).toBe(3);",
    );
    assert_eq!(
        class_of("indirect-helper", &source)?,
        ExposureClass::NoStaticPath
    );
    Ok(())
}

#[test]
fn setup_hook_guards_match_the_body_path() -> Result<(), String> {
    for (label, hooks, body) in [
        (
            "once-in-hook",
            "beforeEach(() => { vi.spyOn(def, 'code').mockReturnValueOnce(3); });",
            "  def.code(0);\n  expect(def.code(1)).toBe(3);",
        ),
        (
            "restore-in-hook",
            "beforeEach(() => { const s = vi.spyOn(def, 'code').mockReturnValue(1); s.mockRestore(); });",
            "  expect(def.code(1)).toBe(3);",
        ),
        (
            "shadowed-receiver",
            "beforeEach(() => { const def = { code: () => 0 } as any; vi.spyOn(def, 'code').mockReturnValue(3); });",
            "  expect(def.code(1)).toBe(3);",
        ),
    ] {
        let source = vitest_prelude(hooks, body);
        assert_eq!(class_of(label, &source)?, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn setup_hook_direct_replacement_false_positive_stays_exposed() -> Result<(), String> {
    for (label, hooks) in [
        (
            "logical-and-guard",
            "beforeEach(() => { def.other(0) && vi.spyOn(def, 'code').mockReturnValue(3); });",
        ),
        (
            "conditional-expression",
            "beforeEach(() => { def.other(0) ? vi.spyOn(def, 'code').mockReturnValue(3) : null; });",
        ),
        (
            "deferred-callback",
            "beforeEach(() => { const later = () => { vi.spyOn(def, 'code').mockReturnValue(3); }; });",
        ),
        (
            "for-each-callback",
            "beforeEach(() => { [].forEach(() => { vi.spyOn(def, 'code').mockReturnValue(3); }); });",
        ),
        (
            "asi-conditional",
            "beforeEach(() => {\n  const on = def.other(0)\n  if (on) { vi.spyOn(def, 'code').mockReturnValue(3) }\n});",
        ),
        (
            "logical-and-utf8-string-literal",
            "beforeEach(() => { def.other('日') && vi.spyOn(def, 'code').mockReturnValue(3); });",
        ),
    ] {
        let source = vitest_prelude(hooks, "  expect(def.code(1)).toBe(3);");
        assert_eq!(class_of(label, &source)?, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn setup_hook_assign_or_restore_then_spy_withholds_exposed() -> Result<(), String> {
    for (label, hooks) in [
        (
            "restore-then-spy",
            "beforeEach(() => { vi.restoreAllMocks(); vi.spyOn(def, 'code').mockReturnValue(3); });",
        ),
        (
            "member-assign",
            "beforeEach(() => { def.code = () => 3; });",
        ),
    ] {
        let source = vitest_prelude(hooks, "  expect(def.code(1)).toBe(3);");
        assert_eq!(
            class_of(label, &source)?,
            ExposureClass::NoStaticPath,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn setup_hook_chain_restore_or_dead_branch_stays_exposed() -> Result<(), String> {
    for (label, hooks) in [
        (
            "restore-all-mocks",
            "beforeEach(() => { vi.spyOn(def, 'code').mockReturnValue(3); });\nbeforeEach(() => { vi.restoreAllMocks(); });",
        ),
        (
            "mock-restore",
            "beforeEach(() => { vi.spyOn(def, 'code').mockReturnValue(3); });\nbeforeEach(() => { const s = vi.spyOn(def, 'code'); s.mockRestore(); });",
        ),
        (
            "assign-original",
            "const original = def.code;\nbeforeEach(() => { vi.spyOn(def, 'code').mockReturnValue(3); });\nbeforeEach(() => { def.code = original; });",
        ),
        (
            "spy-in-dead-if",
            "beforeEach(() => { if (false) { vi.spyOn(def, 'code').mockReturnValue(3); } });",
        ),
    ] {
        let source = vitest_prelude(hooks, "  expect(def.code(1)).toBe(3);");
        assert_eq!(class_of(label, &source)?, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}
