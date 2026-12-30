#![cfg(not(ripr_lib_test_skip = "analysis::classify::shared_owner_value"))]
use super::reading_of;
use crate::analysis::classify::owner_value_sink::parse_expression;

#[test]
fn the_owner_call_and_the_fields_read_from_it_are_named() {
    let read = |operand: &str| {
        reading_of(&parse_expression(operand)?, "mib", &|_| None)
            .map(|(call, value)| format!("{call} | {value}"))
    };
    for (operand, expected) in [
        ("Size::mib(4)", Some("Size :: mib ( 4 ) | self")),
        ("&(Size::mib( 4 )).0", Some("Size :: mib ( 4 ) | self . 0")),
        ("Size::mib(5).0", Some("Size :: mib ( 5 ) | self . 0")),
        // The method is not read.
        ("Size::mib(4).as_mb()", None),
        ("4", None),
        ("size.0", None),
        ("wrap(Size::mib(4))", None),
        ("Size::mib(4).0 + 1", None),
    ] {
        assert_eq!(read(operand).as_deref(), expected, "{operand}");
    }
}
