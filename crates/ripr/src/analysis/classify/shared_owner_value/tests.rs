#![cfg(not(ripr_lib_test_skip = "analysis::classify::shared_owner_value"))]
use super::owner_call_at_root;

#[test]
fn the_owner_call_a_chain_starts_from_is_read() {
    let root = |operand: &str| owner_call_at_root(operand, "mib");
    let call = Some("Size :: mib ( 4 )".to_string());
    for operand in [
        "Size::mib(4)",
        "Size::mib(4).0",
        "Size::mib( 4 ).scaled(1_000_000)",
        "&(Size::mib(4)).as_mb()",
    ] {
        assert_eq!(root(operand), call, "{operand}");
    }
    assert_ne!(root("Size::mib(5).as_mb()"), call);
    for operand in [
        "4",
        "size.as_mb()",
        "wrap(Size::mib(4))",
        "Size::mib(4).as_mb() + 1",
        "Size::kib(4).plus(Size::mib(4))",
        "Size::mib(4).plus(Size::mib(4))",
    ] {
        assert_eq!(root(operand), None, "{operand}");
    }
}
