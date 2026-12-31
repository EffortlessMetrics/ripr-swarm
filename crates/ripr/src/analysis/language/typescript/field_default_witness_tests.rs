#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! #23557: a test of the default of a destructured field on the signature line.

use super::classifier::{classify_resolved_owner, owner_line_context};
use super::*;

const LINE: &str = "export function f({ size = 12 }: Props) {";
const OLD: &str = "export function f({ size = 10 }: Props) {";

/// The finding for the edit of the first line of `source`, which is the only
/// one, with the test `expect(f(call)).toBe(expected)`.
fn verdict_of(source: &str, old: &str, call: &str, expected: &str) -> Result<Finding, String> {
    let (file, test_file) = (Path::new("owner.ts"), Path::new("owner.test.ts"));
    let owners = extract_owners(file, &format!("{source}\n"));
    let tests = extract_tests(
        test_file,
        &format!(
            "import {{ f }} from \"./owner\";\ntest(\"t\", () => {{ expect(f({call})).toBe({expected}); }});\n"
        ),
    );
    let owner = owners.first().ok_or("the source holds a function")?;
    let line = source.lines().next().ok_or("the source holds a line")?;
    let (reexports, relations) = (ReExportIndex::empty(), RelationIndex::empty());
    let mut context = owner_line_context(owner, &tests, None, &reexports, &relations, None);
    context.single_line_replacement = true;
    classify_resolved_owner(
        file,
        1,
        line,
        Some(old),
        owner,
        &owners,
        &context,
        &tests,
        None,
        None,
        &reexports,
        None,
        None,
        None,
    )
    .ok_or_else(|| format!("a finding for {source}"))
}

fn owner(signature: &str, body: &str) -> String {
    format!("{signature}\n  {body}\n}}")
}

#[test]
fn a_test_that_leaves_the_field_out_is_credited() -> Result<(), String> {
    for (line, old, body, call, expected) in [
        (LINE, OLD, "return size * 2;", "{}", "24"),
        (
            "export function f({ size = 12 }: Props = {}) {",
            "export function f({ size = 10 }: Props = {}) {",
            "return size * 2;",
            "",
            "24",
        ),
        (
            "export function f({ label, size = 12 }: Props) {",
            "export function f({ label, size = 10 }: Props) {",
            "return size * 2;",
            "{}",
            "24",
        ),
        (
            "export function f({ by, size: s = 12 }: Props) {",
            "export function f({ by, size: s = 10 }: Props) {",
            "return s * by;",
            "{ by: 3 }",
            "36",
        ),
        (
            "export const f = ({ size = 12 }: Props, by = 2) => {",
            "export const f = ({ size = 10 }: Props, by = 2) => {",
            "return size * by;",
            "{}",
            "24",
        ),
    ] {
        let finding = verdict_of(&owner(line, body), old, call, expected)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{line}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_test_that_passes_the_field_is_asked_to_leave_it_out() -> Result<(), String> {
    let finding = verdict_of(&owner(LINE, "return size * 2;"), OLD, "{ size: 3 }", "6")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|text| text.contains("Add a call that omits `size`")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_call_the_reading_cannot_settle_gets_no_credit() -> Result<(), String> {
    for (body, call, expected) in [
        // Both defaults give this result.
        ("return size > 3;", "{}", "true"),
        // Neither default gives it.
        ("return size * 2;", "{}", "25"),
        ("return size * 2;", "{ ...rest }", "24"),
        ("return size * 2;", "{ other: boom() }", "24"),
        ("return size * 2;", "{}, boom()", "24"),
        ("return size * 2;", "", "24"),
        // `by` has no value here.
        ("return size * by;", "{}", "24"),
        ("log(size);\n  return size * 2;", "{}", "24"),
    ] {
        let finding = verdict_of(&owner(LINE, body), OLD, call, expected)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{body} {call}");
    }
    Ok(())
}

#[test]
fn a_field_every_object_inherits_gets_no_credit_for_its_default() -> Result<(), String> {
    // `f({})` reads the inherited function, on both versions.
    for (field, expected) in [("constructor", "false"), ("toString", "true")] {
        let finding = verdict_of(
            &owner(
                &format!("export function f({{ {field}: size = 12 }}: any) {{"),
                "return size === 12;",
            ),
            &format!("export function f({{ {field}: size = 10 }}: any) {{"),
            "{}",
            expected,
        )?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{field}");
    }
    // A field of that name that the result does not read changes nothing.
    let finding = verdict_of(
        &owner(
            "export function f({ constructor: other, size = 12 }: any) {",
            "return size * 2;",
        ),
        "export function f({ constructor: other, size = 10 }: any) {",
        "{}",
        "24",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}
