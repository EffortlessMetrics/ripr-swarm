#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::text"))]
use super::*;

#[test]
fn enum_variant_values_returns_sorted_unique_variants() {
    let values = enum_variant_values(
        "Err(AuthError::RevokedToken) Err(AuthError::ExpiredToken) AuthError::RevokedToken",
    );

    assert_eq!(
        values,
        vec![
            "AuthError::ExpiredToken".to_string(),
            "AuthError::RevokedToken".to_string()
        ]
    );
}

#[test]
fn enum_variant_values_ignores_lowercase_and_unqualified_tokens() {
    assert_eq!(
        enum_variant_values("err(auth_error::revoked) Revoked"),
        Vec::<String>::new()
    );
}

/// #5357: constants were labelled "enum variant value".
#[test]
fn path_value_is_constant_reads_only_syntax_evidence() {
    // Constants by evidence.
    assert!(path_value_is_constant("u64::MAX"));
    assert!(path_value_is_constant("f64::EPSILON"));
    assert!(path_value_is_constant("crate::KIB"));
    assert!(path_value_is_constant("bytesize::units::KIB"));
    // Real variants keep their label.
    assert!(!path_value_is_constant("AuthError::RevokedToken"));
    assert!(!path_value_is_constant("std::cmp::Ordering::Less"));
    assert!(!path_value_is_constant("Level::V2"));
    // Ambiguous all-caps under a CamelCase type: no evidence either way.
    assert!(!path_value_is_constant("Kind::ON"));
    // An underscore is no evidence: `enum Limits { MAX_LEN }` compiles
    // with only a naming lint warning.
    assert!(!path_value_is_constant("Limits::MAX_LEN"));
    assert!(!path_value_is_constant("Grade::A"));
    // Not a path.
    assert!(!path_value_is_constant("KIB"));
}
