//! #21734: a projection of a changed field of a returned object literal that
//! is the same for the old and the new value is not an observation.

use super::playwright_unit_tests::finding_for_edit;
use super::*;

const OLD: &str = "  return { label: 'yes', n: 1 };";

fn class_for(
    label: &str,
    owner: &str,
    line: usize,
    old: &str,
    body: &str,
) -> Result<ExposureClass, String> {
    let test = format!(
        "import {{ expect, test }} from \"vitest\";\nimport {{ make }} from \"../src/make\";\n\n{body}\n"
    );
    Ok(finding_for_edit(label, "make", owner, line, old, &test)?.class)
}

fn owner(members: &str) -> String {
    format!("export function make() {{\n  return {{ {members} }};\n}}\n")
}

fn one(assertion: &str) -> String {
    format!("test(\"t\", () => {{\n  {assertion}\n}});")
}

#[test]
fn a_projection_both_field_values_share_is_not_an_observation() -> Result<(), String> {
    let new = owner("label: 'yep', n: 1");
    for (label, assertion) in [
        ("length", "expect(make().label.length).toBe(3);"),
        ("index", "expect(make().label[0]).toBe('y');"),
        ("at", "expect(make().label.at(-3)).toBe('y');"),
        (
            "includes",
            "expect(make().label.includes('ye')).toBe(true);",
        ),
    ] {
        let class = class_for(label, &new, 2, OLD, &one(assertion))?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{label}");
    }
    let lines = "export function make() {\n  return {\n    label: 'yep',\n    n: 1,\n  };\n}\n";
    let class = class_for(
        "multiline",
        lines,
        3,
        "    label: 'yes',",
        &one("expect(make().label.length).toBe(3);"),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed, "multiline");
    // Two fields move and the read one keeps its length.
    let class = class_for(
        "two-fields",
        &owner("label: 'yep', n: 2"),
        2,
        OLD,
        &one("expect(make().label.length).toBe(3);"),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed, "two-fields");
    Ok(())
}

#[test]
fn a_reading_that_can_see_the_field_change_keeps_exposed() -> Result<(), String> {
    let new = owner("label: 'yep', n: 1");
    let length = "expect(make().label.length).toBe(3);";
    let beside = |assertion: &str| one(&format!("{length}\n  {assertion}"));
    for (label, body) in [
        ("third-unit", one("expect(make().label[2]).toBe('s');")),
        ("whole-field", beside("expect(make().label).toBe('yes');")),
        (
            "whole-object",
            beside("expect(make()).toEqual({ label: 'yes', n: 1 });"),
        ),
        (
            "other-test",
            format!(
                "{}\n{}",
                one(length),
                "test(\"u\", () => {\n  expect(make().label).toBe('yes');\n});"
            ),
        ),
        (
            "local-beside-whole-read",
            one(
                "const r = make();\n  expect(r.label.length).toBe(3);\n  expect(r.label).toBe('yes');",
            ),
        ),
        ("non-null", one("expect(make().label!.length).toBe(3);")),
        ("cast", one("expect((make() as any).label.length).toBe(3);")),
    ] {
        let class = class_for(label, &new, 2, OLD, &body)?;
        assert_eq!(class, ExposureClass::Exposed, "{label}");
    }
    let class = class_for(
        "longer",
        &owner("label: 'nope', n: 1"),
        2,
        OLD,
        &one(length),
    )?;
    assert_eq!(class, ExposureClass::Exposed, "longer");
    Ok(())
}

/// A literal this rule cannot read keeps the verdict it had.
#[test]
fn an_unread_returned_literal_keeps_exposed() -> Result<(), String> {
    let body = one("expect(make().label.length).toBe(3);");
    for (label, members, old_members) in [
        ("spread", "...base, label: 'yep'", "...base, label: 'yes'"),
        (
            "computed",
            "[key]: 'x', label: 'yep'",
            "[key]: 'x', label: 'yes'",
        ),
        (
            "duplicate",
            "label: 'a', label: 'yep'",
            "label: 'a', label: 'yes'",
        ),
        (
            "getter",
            "label: 'yep', get n() { return 1 }",
            "label: 'yes', get n() { return 1 }",
        ),
    ] {
        let old = format!("  return {{ {old_members} }};");
        let class = class_for(label, &owner(members), 2, &old, &body)?;
        assert_eq!(class, ExposureClass::Exposed, "{label}");
    }
    for (label, source, line) in [
        (
            "second-return",
            "export function make(a?: number) {\n  if (a) return { label: 'no' };\n  return { label: 'yep', n: 1 };\n}\n",
            3,
        ),
        (
            "chained",
            "export function make() {\n  return { label: 'yep', n: 1 } satisfies object;\n}\n",
            2,
        ),
    ] {
        let old = source
            .lines()
            .nth(line - 1)
            .unwrap_or_default()
            .replace("yep", "yes");
        let class = class_for(label, source, line, &old, &body)?;
        assert_eq!(class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}
