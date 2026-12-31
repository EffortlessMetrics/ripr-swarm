#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! #23557: a test of the default of a destructured field on the signature line.

use super::field_default_guard_tests::verdict_of;
use super::*;

const LINE: &str = "export function f({ size = 12 }: Props) {";
const OLD: &str = "export function f({ size = 10 }: Props) {";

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
        let finding = verdict_of(&owner(line, body), 1, old, call, expected)?;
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
    let finding = verdict_of(&owner(LINE, "return size * 2;"), 1, OLD, "{ size: 3 }", "6")?;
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
        let finding = verdict_of(&owner(LINE, body), 1, OLD, call, expected)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{body} {call}");
    }
    Ok(())
}
