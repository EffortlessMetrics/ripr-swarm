use super::integer_literal_fits_type;

#[test]
fn literal_type_requires_valid_negation_suffix_and_range() {
    for literal in ["-0u32", "-0", "-0_0u32"] {
        assert!(!integer_literal_fits_type(literal, "u32"), "{literal}");
    }
    for literal in ["0", "0u32", "212u32", "4294967295u32"] {
        assert!(integer_literal_fits_type(literal, "u32"), "{literal}");
    }
    for literal in ["0", "-0", "-0i32", "-2147483648i32"] {
        assert!(integer_literal_fits_type(literal, "i32"), "{literal}");
    }
    assert!(!integer_literal_fits_type("212i32", "u32"));
    assert!(!integer_literal_fits_type("212u32", "i32"));
    assert!(!integer_literal_fits_type("4294967296u32", "u32"));
    assert!(!integer_literal_fits_type("-2147483649i32", "i32"));
}
