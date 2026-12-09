#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::PlaceholderScope;

#[test]
fn associated_type_equals_in_a_spaced_generic_preserves_the_initializer() {
    for ty in ["&dyn Iterator<Item = u8>", "&dyn Iterator <Item = u8>"] {
        for (init, lowers) in [("todo!()", true), ("real_value()", false)] {
            let body =
                format!("let expected: {ty} = {init};\nassert!(expected.size_hint().0 > 0);");
            let scope = PlaceholderScope::from_body(&body);
            assert_eq!(
                scope.on_line(&body, 1, "assert!").contains("expected"),
                lowers,
                "{body}"
            );
        }
    }
}
