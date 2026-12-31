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

/// #21281: names and text in another alphabet before the `return` change
/// neither reading.
#[test]
fn text_in_another_alphabet_before_the_return_changes_no_reading() -> Result<(), String> {
    let owner = |members: &str| {
        format!(
            "export function make() {{\n  const größe = '日本語'; // имя\n  return {{ {members} }};\n}}\n"
        )
    };
    let body = one("expect(make().label.length).toBe(3);");
    let same = class_for("same", &owner("label: 'yep', n: 1"), 3, OLD, &body)?;
    assert_eq!(same, ExposureClass::WeaklyExposed);
    let longer = class_for("longer", &owner("label: 'nope', n: 1"), 3, OLD, &body)?;
    assert_eq!(longer, ExposureClass::Exposed);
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

/// `toHaveLength` / `toHaveSize` are weak oracles: they give no `exposed`
/// alone, nor beside an equal projection, so no projection rule reads them.
#[test]
fn a_length_matcher_does_not_report_a_same_length_field_as_exposed() -> Result<(), String> {
    let new = owner("label: 'yep', n: 1");
    for matcher in ["toHaveLength", "toHaveSize"] {
        let alone = format!("expect(make().label).{matcher}(3);");
        let beside = format!("expect(make().label.length).toBe(3);\n  {alone}");
        for (label, assertion) in [("alone", &alone), ("beside", &beside)] {
            let class = class_for(label, &new, 2, OLD, &one(assertion))?;
            assert_eq!(class, ExposureClass::WeaklyExposed, "{label} {matcher}");
        }
    }
    Ok(())
}

#[test]
fn another_change_beside_the_field_keeps_exposed() -> Result<(), String> {
    let body = one("expect(make().label.length).toBe(3);");
    for (label, new, old) in [
        (
            "statement",
            "  boom(); return { label: 'yep' };",
            "  check(); return { label: 'yes' };",
        ),
        (
            "sibling",
            "  return { label: 'yep', n: a.b.c };",
            "  return { label: 'yes', n: a.b };",
        ),
    ] {
        let source = format!("export function make() {{\n{new}\n}}\n");
        let class = class_for(label, &source, 2, old, &body)?;
        assert_eq!(class, ExposureClass::Exposed, "{label}");
    }
    // The same statement on both versions does not hide the field.
    let source = "export function make() {\n  check(); return { label: 'yep' };\n}\n";
    let old = "  check(); return { label: 'yes' };";
    let class = class_for("same-statement", source, 2, old, &body)?;
    assert_eq!(class, ExposureClass::WeaklyExposed, "same-statement");
    Ok(())
}

#[test]
fn a_comment_opener_in_a_string_and_a_one_line_owner_are_read() -> Result<(), String> {
    let body = one("expect(make().label.length).toBe(3);");
    let url = owner("url: 'http://x/*', label: 'yep'");
    let old = "  return { url: 'http://x/*', label: 'yes' };";
    let class = class_for("url", &url, 2, old, &body)?;
    assert_eq!(class, ExposureClass::WeaklyExposed, "url");
    let commented = owner("/* c */ label: 'yep'");
    let old = "  return { /* c */ label: 'yes' };";
    let class = class_for("comment", &commented, 2, old, &body)?;
    assert_eq!(class, ExposureClass::Exposed, "comment");
    let one_line = "export function make() { return { label: 'yep' }; }\n";
    let old = "export function make() { return { label: 'yes' }; }";
    let class = class_for("one-line", one_line, 1, old, &body)?;
    assert_eq!(class, ExposureClass::WeaklyExposed, "one-line");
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

/// The exact check on a destructured local is the witness beside an equal
/// projection, in any order. A check on another field is not.
#[test]
fn a_destructured_check_beside_an_equal_projection_keeps_exposed() -> Result<(), String> {
    let new = owner("label: 'yep', n: 1");
    let length = "expect(make().label.length).toBe(3);";
    let bind = "const { label } = make();";
    let exact = "expect(label).toBe('yep');";
    for (label, body, expected) in [
        (
            "length-first",
            format!("{length}\n  {bind}\n  {exact}"),
            ExposureClass::Exposed,
        ),
        (
            "length-between",
            format!("{bind}\n  {length}\n  {exact}"),
            ExposureClass::Exposed,
        ),
        (
            "length-last",
            format!("{bind}\n  {exact}\n  {length}"),
            ExposureClass::Exposed,
        ),
        (
            "renamed",
            format!("{length}\n  const {{ label: q }} = make();\n  expect(q).toBe('yep');"),
            ExposureClass::Exposed,
        ),
        (
            "sibling",
            format!("{length}\n  const {{ n }} = make();\n  expect(n).toBe(1);"),
            ExposureClass::WeaklyExposed,
        ),
        // `make()` holds a label on both versions, so the default is not used.
        (
            "default",
            format!("{length}\n  const {{ label = 'yep' }} = make();\n  {exact}"),
            ExposureClass::Exposed,
        ),
        (
            "rewritten",
            format!("{length}\n  let {{ label }} = make();\n  label = 'yep';\n  {exact}"),
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let class = class_for(label, &new, 2, OLD, &one(&body))?;
        assert_eq!(class, expected, "{label}");
        // An `async` callback without an `await` runs the same way.
        let awaiting = one(&body).replace("() => {", "async () => {");
        assert!(awaiting.contains("async"), "premise: {awaiting}");
        let class = class_for(label, &new, 2, OLD, &awaiting)?;
        assert_eq!(class, expected, "async {label}");
    }
    Ok(())
}

/// The expected side, a message that runs code, or the owner's arguments can
/// read the moved value while the observed projection stays equal.
#[test]
fn an_assertion_that_reads_the_moved_field_elsewhere_keeps_exposed() -> Result<(), String> {
    let new = owner("label: 'yep', n: 1");
    for (label, assertion, expected) in [
        (
            "expected",
            "expect(make().label.length).toBe(make().label === 'yep' ? 3 : 4);",
            ExposureClass::Exposed,
        ),
        (
            "expected-local",
            "const r = make();\n  expect(make().label.length).toBe(r.label === 'yep' ? 3 : 4);",
            ExposureClass::Exposed,
        ),
        (
            "message-throws",
            "expect(make().label.length, make().label === 'yep' ? '' : (() => { throw new Error('x'); })()).toBe(3);",
            ExposureClass::Exposed,
        ),
        (
            "expected-same-projection",
            "expect(make().label.length).toBe(make().label.length + 0);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "expected-local-same-projection",
            "const r = make();\n  expect(make().label.length).toBe(r.label.length + 0);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "expected-sibling",
            "expect(make().label.length).toBe(make().n + 2);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "expected-constant",
            "const want = 3;\n  expect(make().label.length).toBe(want);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "message-prints",
            "expect(make().label.length, `got ${make().label}`).toBe(3);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "own-sibling",
            "expect(make(make().n).label.length).toBe(3);",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let class = class_for(label, &new, 2, OLD, &one(assertion))?;
        assert_eq!(class, expected, "{label}");
    }
    let recursive = "export function make(n = 1): { label: string } {\n  if (n > 0 && make(n - 1).label !== 'yep') throw new Error('bad');\n  return { label: 'yep' };\n}\n";
    let old = "  return { label: 'yes' };";
    let body = one("expect(make().label.length).toBe(3);");
    let class = class_for("recursive", recursive, 3, old, &body)?;
    assert_eq!(class, ExposureClass::Exposed, "recursive");
    // The owner reads its own moved result as its argument and refuses it.
    let reads_argument = "export function make(prev?: string) {\n  if (prev === 'yes') throw new Error('seen');\n  return { label: 'yep', n: 1 };\n}\n";
    let body = one("expect(make(make().label).label.length).toBe(3);");
    let class = class_for("own-result", reads_argument, 3, OLD, &body)?;
    assert_eq!(class, ExposureClass::Exposed, "own-result");
    Ok(())
}

#[test]
fn a_zero_that_changes_its_sign_keeps_exposed() -> Result<(), String> {
    let new = owner("xs: [0, 1]");
    let old = "  return { xs: [-0, 2] };";
    for (label, assertion, expected) in [
        (
            "index",
            "expect(make().xs[0]).toBe(0);",
            ExposureClass::Exposed,
        ),
        (
            "at",
            "expect(make().xs.at(0)).toBe(0);",
            ExposureClass::Exposed,
        ),
        (
            "length",
            "expect(make().xs.length).toBe(2);",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let class = class_for(label, &new, 2, old, &one(assertion))?;
        assert_eq!(class, expected, "{label}");
    }
    let class = class_for(
        "same-sign",
        &new,
        2,
        "  return { xs: [0, 2] };",
        &one("expect(make().xs[0]).toBe(0);"),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed, "same-sign");
    Ok(())
}
