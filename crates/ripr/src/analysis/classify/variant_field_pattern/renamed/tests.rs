#![cfg(not(ripr_lib_test_skip = "analysis::classify::variant_field_pattern"))]
use super::rename_sites;

#[test]
fn a_rename_of_the_name_is_counted() {
    for (source, expected) in [
        ("use DecodeError::InvalidChar as Bad;", 1),
        (
            "use crate::error::{DecodeError::InvalidChar as Bad, Other};",
            1,
        ),
        ("pub use InvalidChar as _;", 1),
        ("use E::InvalidChar\n    as Bad;", 1),
        ("use a::InvalidChar as A;\nuse b::InvalidChar as B;", 2),
        // A cast of a unit value reads as a rename: counted, fail closed.
        ("let n = InvalidChar as u8;", 1),
    ] {
        assert_eq!(rename_sites(source, "InvalidChar"), expected, "{source}");
    }
}

#[test]
fn other_uses_of_the_name_are_not_renames() {
    for source in [
        "use DecodeError::InvalidChar;",
        "Err(DecodeError::InvalidChar { c, index })",
        // Another name is renamed to this one, or holds it as a part.
        "use other::Bad as InvalidChar;",
        "use E::InvalidCharacter as Bad;",
        "use E::NotInvalidChar as Bad;",
        // `as` must be its own word.
        "InvalidChar assign",
        "InvalidChar::as_str",
    ] {
        assert_eq!(rename_sites(source, "InvalidChar"), 0, "{source}");
    }
}
