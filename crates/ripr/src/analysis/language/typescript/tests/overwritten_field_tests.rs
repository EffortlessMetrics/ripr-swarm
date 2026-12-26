//! The value an object-literal argument leaves in a compared field. A later
//! spread, computed key or duplicate replaces an earlier member, so the
//! earlier text is not the input the changed comparison reads.

use super::*;

const LITERAL: &str = "export function pick(o: any): string {\n  if (o.n > 4) {\n    return 'a';\n  }\n  return 'b';\n}\n";
const OPERANDS: &str = "export function pick(o: any): string {\n  if (o.n > o.m) {\n    return 'a';\n  }\n  return 'b';\n}\n";

fn pick_class(
    label: &str,
    source: &str,
    changed: &str,
    body: &str,
) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/pick.ts"), source)?;
    ts_write_file(
        &root.join("tests/pick.test.ts"),
        &format!(
            "import {{ it, expect }} from 'vitest';\nimport {{ pick }} from '../src/pick';\n\nit('picks', () => {{\n  {body}\n}});\n"
        ),
    )?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/pick.ts", &[(2, changed)])],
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
                .is_some_and(|owner| owner.0.ends_with("::pick"))
        })
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding for `pick`"))
}

#[test]
fn a_replaced_object_field_is_not_the_boundary_input() -> Result<(), String> {
    for (label, argument) in [
        ("field-spread", "{ n: 4, ...{ n: 9 } }"),
        ("field-spread-name", "{ n: 4, ...over }"),
        ("field-computed", "{ n: 4, ['n']: 9 }"),
        ("field-duplicate", "{ n: 4, n: 9 }"),
        ("field-quoted-duplicate", "{ n: 4, 'n': 9 }"),
        ("field-getter", "{ n: 4, get n() { return 9; } }"),
        ("field-shorthand", "{ n: 4, n }"),
        ("field-commented-duplicate", "{ n: 4, /* x */ n: 9 }"),
    ] {
        let body =
            format!("const over = {{ n: 9 }}; const n = 9; expect(pick({argument})).toBe('a');");
        assert_eq!(
            pick_class(label, LITERAL, "  if (o.n >= 4) {", &body)?,
            ExposureClass::WeaklyExposed,
            "{label}"
        );
    }
    for (label, argument) in [
        ("pair-spread", "{ n: 4, m: 4, ...{ n: 9 } }"),
        ("pair-duplicate", "{ n: 4, m: 4, n: 9 }"),
    ] {
        let body = format!("expect(pick({argument})).toBe('a');");
        assert_eq!(
            pick_class(label, OPERANDS, "  if (o.n >= o.m) {", &body)?,
            ExposureClass::WeaklyExposed,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn the_last_plain_object_field_keeps_the_boundary_input() -> Result<(), String> {
    for (label, argument) in [
        ("field-plain", "{ n: 4 }"),
        ("field-quoted", "{ 'n': 4 }"),
        ("field-after-spread", "{ ...over, n: 4 }"),
        ("field-after-computed", "{ ['n']: 9, n: 4 }"),
        ("field-after-duplicate", "{ n: 9, n: 4 }"),
        (
            "field-other-members",
            "{ n: 4, m: 1, x, f() { return 1; }, get g() { return 2; } }",
        ),
    ] {
        let body =
            format!("const over = {{ n: 9 }}; const x = 9; expect(pick({argument})).toBe('b');");
        assert_eq!(
            pick_class(label, LITERAL, "  if (o.n >= 4) {", &body)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    for (label, argument) in [
        ("pair-plain", "{ n: 4, m: 4 }"),
        ("pair-after-spread", "{ ...{ n: 9 }, n: 4, m: 4 }"),
    ] {
        let body = format!("expect(pick({argument})).toBe('b');");
        assert_eq!(
            pick_class(label, OPERANDS, "  if (o.n >= o.m) {", &body)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}
