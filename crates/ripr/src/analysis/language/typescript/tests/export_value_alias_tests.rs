//! `export const name = local as T` (#17395): a module that exports its own
//! binding under a new name through a `const` whose whole initializer is the
//! binding behind type-only wrappers relates the test of `name` to `local`,
//! the same as `export { local as name }`. Shapes that could make `name`
//! another value (a `let` binding, a member call on the binding) stay
//! `no_static_path`.
//!
//! Every case runs `TypeScriptAdapter::analyze_diff` over a real workspace
//! and compares against the explicit `export { scaleImpl as scale }` row.

use super::*;
use crate::domain::RelationReason;

const CHANGED: &str = "  if (n > 10) {";

fn owner(binding: &str, export: &str) -> String {
    format!(
        "type P = (n: number) => number;\n{binding} scaleImpl = (n: number): number => {{\n{CHANGED}\n    return n * 2;\n  }}\n  return n;\n}};\n{export}\n"
    )
}

const TEST: &str = "import { expect, test } from 'vitest';\nimport { scale } from '../src';\ntest('scale', () => {\n  expect(scale(11)).toBe(22);\n});\n";

fn finding(label: &str, files: &[(&str, String)]) -> Result<Finding, String> {
    let source = files
        .iter()
        .find(|(path, _)| *path == "src/scale.ts")
        .map(|(_, source)| source.as_str())
        .ok_or_else(|| format!("{label}: the fixture has no src/scale.ts"))?;
    let line = source
        .lines()
        .position(|line| line == CHANGED)
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: the changed line is missing"))?;
    let root = ts_unique_tempdir(label)?;
    for (path, source) in files {
        ts_write_file(&root.join(path), source)?;
    }
    ts_write_file(&root.join("test/scale.test.ts"), TEST)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/scale.ts", &[(line, CHANGED)])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    result
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

fn workspace(source: String) -> Vec<(&'static str, String)> {
    vec![
        ("src/scale.ts", source),
        ("src/index.ts", "export * from './scale';\n".to_string()),
    ]
}

fn reasons(finding: &Finding) -> Vec<Option<RelationReason>> {
    finding
        .related_tests
        .iter()
        .map(|related| related.relation_reason)
        .collect()
}

#[test]
fn a_type_asserted_const_alias_relates_like_an_explicit_rename() -> Result<(), String> {
    let baseline = finding(
        "eva-explicit-rename",
        &workspace(owner("const", "export { scaleImpl as scale };")),
    )?;
    assert_eq!(
        reasons(&baseline),
        vec![Some(RelationReason::ReExportChainFollowed)],
        "the explicit rename baseline reaches the owner"
    );
    for (label, export) in [
        (
            "eva-as-unknown-as",
            "export const scale = scaleImpl as unknown as P;",
        ),
        ("eva-as", "export const scale = scaleImpl as P;"),
        (
            "eva-satisfies",
            "export const scale = scaleImpl satisfies P;",
        ),
        ("eva-plain", "export const scale = scaleImpl;"),
        (
            "eva-parenthesized",
            "export const scale = (scaleImpl as P);",
        ),
        ("eva-non-null", "export const scale = scaleImpl!;"),
    ] {
        let finding = finding(label, &workspace(owner("const", export)))?;
        assert_eq!(reasons(&finding), reasons(&baseline), "{label}");
        assert_eq!(finding.class, baseline.class, "{label}");
    }
    Ok(())
}

#[test]
fn an_alias_of_a_let_or_derived_binding_stays_unrelated() -> Result<(), String> {
    for (label, binding, export) in [
        (
            "eva-let-binding",
            "let",
            "export const scale = scaleImpl as unknown as P;",
        ),
        (
            "eva-member",
            "const",
            "export const scale = (scaleImpl as any).bind(null) as P;",
        ),
    ] {
        let finding = finding(label, &workspace(owner(binding, export)))?;
        assert!(
            finding.related_tests.is_empty(),
            "{label}: no path is established, related: {:?}",
            finding.related_tests
        );
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    }
    Ok(())
}

#[test]
fn an_alias_of_a_named_default_function_relates_like_an_explicit_rename() -> Result<(), String> {
    let function = |export: &str| {
        format!(
            "type P = (n: number) => number;\nexport default function scaleImpl(n: number): number {{\n{CHANGED}\n    return n * 2;\n  }}\n  return n;\n}}\n{export}\n"
        )
    };
    let baseline = finding(
        "eva-default-explicit-rename",
        &workspace(function("export { scaleImpl as scale };")),
    )?;
    assert_eq!(
        reasons(&baseline),
        vec![Some(RelationReason::ReExportChainFollowed)],
        "the explicit rename baseline reaches the owner"
    );
    let finding = finding(
        "eva-default-alias",
        &workspace(function("export const scale = scaleImpl as P;")),
    )?;
    assert_eq!(reasons(&finding), reasons(&baseline));
    assert_eq!(finding.class, baseline.class);
    Ok(())
}

/// A `const` alias is its own export binding. Two star sources that export
/// `scale` as the alias and as the original are ambiguous, as in ECMAScript,
/// while two that both forward the original stay one binding.
#[test]
fn a_const_alias_stays_a_distinct_binding_in_star_ambiguity() -> Result<(), String> {
    let source = owner(
        "const",
        "export { scaleImpl };\nexport const alias = scaleImpl as P;",
    );
    let barrels = |second: &str| {
        vec![
            ("src/scale.ts", source.clone()),
            (
                "src/a.ts",
                "export { scaleImpl as scale } from './scale';\n".to_string(),
            ),
            (
                "src/b.ts",
                format!("export {{ {second} as scale }} from './scale';\n"),
            ),
            (
                "src/index.ts",
                "export * from './a';\nexport * from './b';\n".to_string(),
            ),
        ]
    };
    let same = finding("eva-star-same-binding", &barrels("scaleImpl"))?;
    assert_eq!(
        reasons(&same),
        vec![Some(RelationReason::ReExportChainFollowed)],
        "two forwards of one binding are not ambiguous"
    );
    let mixed = finding("eva-star-alias-and-original", &barrels("alias"))?;
    assert!(
        mixed.related_tests.is_empty(),
        "the alias and the original are different bindings: {:?}",
        mixed.related_tests
    );
    assert_eq!(mixed.class, ExposureClass::NoStaticPath);
    Ok(())
}
