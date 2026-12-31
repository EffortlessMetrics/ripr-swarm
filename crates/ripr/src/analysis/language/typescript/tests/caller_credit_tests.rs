//! A change in a function that tests reach only through its callers earns
//! credit when an equality on the caller holds on the changed version alone
//! (#21401). A caller that hides the change, or one whose settings a test can
//! change, earns none.

use super::*;

const PACKAGE: &str =
    r#"{"type":"module","scripts":{"test":"vitest run"},"devDependencies":{"vitest":"3.2.4"}}"#;

/// `clamp`, whose `>= 1` becomes `>= 2`, and what stands below it.
fn below_clamp(rest: &str) -> String {
    format!(
        "export const clamp = (n: number): string => {{\n  return n >= 2 ? 'big' : 'small';\n}};\n{rest}\n"
    )
}

fn verdict(label: &str, files: &[(&str, &str)]) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("package.json"), PACKAGE)?;
    for (path, text) in files {
        ts_write_file(&root.join(path), text)?;
    }
    let line = |text: &str| crate::analysis::diff::ChangedLine {
        line: 2,
        text: text.to_string(),
        new_side_line: 2,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/m.ts"),
        added_lines: vec![line("  return n >= 2 ? 'big' : 'small';")],
        removed_lines: vec![line("  return n >= 1 ? 'big' : 'small';")],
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
        .next()
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding"))
}

/// The class for a test that imports `names` from `src/m.ts` and runs `body`.
fn of_a_test(label: &str, rest: &str, names: &str, body: &str) -> Result<ExposureClass, String> {
    let test = format!(
        "import {{ expect, it }} from 'vitest';\nimport {{ {names} }} from './m';\nit('sizes', () => {{\n  {body}\n}});\n"
    );
    verdict(
        label,
        &[("src/m.ts", &below_clamp(rest)), ("src/m.test.ts", &test)],
    )
}

const TOTAL: &str = "export const total = (n: number): string => clamp(n);";

#[test]
fn an_equality_on_a_caller_notices_the_edit() -> Result<(), String> {
    for (label, rest, body) in [
        ("caller-plain", TOTAL, "expect(total(1)).toBe('small');"),
        (
            "caller-in-an-object",
            "export const total = (n: number) => ({ size: clamp(n), n });",
            "expect(total(1)).toEqual({ size: 'small', n: 1 });",
        ),
        (
            "caller-two-steps",
            "const inner = (n: number): string => clamp(n - 1);\nexport const total = (n: number): string => `${inner(n)}!`;",
            "expect(total(2)).toBe('small!');",
        ),
        (
            "caller-callback",
            "export const total = (ns: number[]): string[] => ns.map(clamp);",
            "expect(total([1, 4])).toEqual(['small', 'big']);",
        ),
        (
            "caller-settings-copied-out",
            "const settings = { off: false };\nexport const shown = { ...settings };\nexport const total = (n: number): string => (settings.off ? 'small' : clamp(n));",
            "expect(total(1)).toBe('small');",
        ),
    ] {
        assert_eq!(
            of_a_test(label, rest, "total", body)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    let far = verdict(
        "caller-in-another-file",
        &[
            ("src/m.ts", &below_clamp("")),
            (
                "src/k.ts",
                "import { clamp } from './m';\nexport const total = (n: number): string => clamp(n);\n",
            ),
            (
                "src/k.test.ts",
                "import { expect, it } from 'vitest';\nimport { total } from './k';\nit('sizes', () => {\n  expect(total(1)).toBe('small');\n});\n",
            ),
        ],
    )?;
    assert_eq!(far, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_caller_that_hides_the_edit_earns_nothing() -> Result<(), String> {
    for (label, rest, body) in [
        ("hidden-other-input", TOTAL, "expect(total(5)).toBe('big');"),
        (
            "hidden-by-a-comparison",
            "export const total = (n: number): boolean => clamp(n).length > 1;",
            "expect(total(1)).toBe(true);",
        ),
        (
            "hidden-by-a-branch",
            "export const total = (n: number): string => (n === 1 ? 'small' : clamp(n));",
            "expect(total(1)).toBe('small');",
        ),
        (
            "hidden-by-the-clock",
            "export const total = (n: number): string => (Date.now() > 5 ? 'small' : clamp(n));",
            "expect(total(1)).toBe('small');",
        ),
        (
            "hidden-by-an-earlier-call",
            "let calls = 0;\nexport const total = (n: number): string => (calls++ > 0 ? 'small' : clamp(n));",
            "total(5); expect(total(1)).toBe('small');",
        ),
    ] {
        assert_eq!(
            of_a_test(label, rest, "total", body)?,
            ExposureClass::StaticUnknown,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn settings_another_file_can_change_earn_nothing() -> Result<(), String> {
    for (label, shown, change) in [
        ("settings-own-name", "export { settings };", "settings.off"),
        (
            "settings-alias",
            "export const shown = settings;",
            "shown.off",
        ),
        (
            "settings-inside",
            "const mine = settings;\nexport const shown = { inner: mine };",
            "shown.inner.off",
        ),
        (
            "settings-listed",
            "export const shown = [settings];",
            "shown[0].off",
        ),
        (
            "settings-returned",
            "export const shown = () => settings;",
            "shown().off",
        ),
    ] {
        let rest = format!(
            "const settings = {{ off: false }};\n{shown}\nexport const total = (n: number): string => (settings.off ? 'small' : clamp(n));"
        );
        let name = change.split(['.', '[', '(']).next().unwrap_or_default();
        assert_eq!(
            of_a_test(
                label,
                &rest,
                &format!("{name}, total"),
                &format!("{change} = true;\n  expect(total(1)).toBe('small');"),
            )?,
            ExposureClass::StaticUnknown,
            "{label}"
        );
    }
    Ok(())
}

/// The same for `import * as sizes from './m'`.
fn of_a_whole_import(label: &str, rest: &str, body: &str) -> Result<ExposureClass, String> {
    let test = format!(
        "import {{ expect, it }} from 'vitest';\nimport * as sizes from './m';\nit('sizes', () => {{\n  {body}\n}});\n"
    );
    verdict(
        label,
        &[("src/m.ts", &below_clamp(rest)), ("src/m.test.ts", &test)],
    )
}

#[test]
fn a_caller_of_a_whole_module_import_notices_the_edit() -> Result<(), String> {
    for (label, body) in [
        ("whole-call", "expect(sizes.total(1)).toBe('small');"),
        ("whole-optional", "expect(sizes?.total(1)).toBe('small');"),
    ] {
        assert_eq!(
            of_a_whole_import(label, TOTAL, body)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    let barrel = verdict(
        "whole-barrel",
        &[
            ("src/m.ts", &below_clamp(TOTAL)),
            ("src/index.ts", "export * from './m';\n"),
            (
                "src/m.test.ts",
                "import { expect, it } from 'vitest';\nimport * as sizes from './index';\nit('sizes', () => {\n  expect(sizes.total(1)).toBe('small');\n});\n",
            ),
        ],
    )?;
    assert_eq!(barrel, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_whole_module_import_that_hides_the_edit_earns_nothing() -> Result<(), String> {
    let settings = "export const settings = { off: false };\nexport const total = (n: number): string => (settings.off ? 'small' : clamp(n));";
    for (label, rest, body) in [
        (
            "whole-other-input",
            TOTAL,
            "expect(sizes.total(5)).toBe('big');",
        ),
        (
            "whole-settings",
            settings,
            "sizes.settings.off = true;\n  expect(sizes.total(1)).toBe('small');",
        ),
        (
            "whole-settings-alias",
            settings,
            "const own = sizes.settings;\n  own.off = true;\n  expect(sizes.total(1)).toBe('small');",
        ),
        (
            "whole-shadowed",
            TOTAL,
            "const other = sizes.total(1);\n  { const sizes = { total: (_: number) => 'small' }; expect(sizes.total(1)).toBe('small'); }",
        ),
        (
            "whole-handed-on",
            TOTAL,
            "const patched: any = Object.assign({}, sizes, { total: () => 'small' });\n  sizes.total(1);\n  expect(patched.total(1)).toBe('small');",
        ),
        (
            "whole-receiver",
            "export function total(this: any, n: number): string { return this ? 'small' : clamp(n); }",
            "expect(sizes.total(1)).toBe('small');",
        ),
    ] {
        assert_ne!(
            of_a_whole_import(label, rest, body)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}
