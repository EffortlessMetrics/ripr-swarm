use super::replace_identifier;

#[test]
fn replace_identifier_renames_whole_identifiers_only() {
    assert_eq!(
        replace_identifier(
            "assert_eq!(checkout(100).min(1), 1);",
            "checkout",
            "discount"
        ),
        "assert_eq!(discount(100).min(1), 1);"
    );
    assert_eq!(
        replace_identifier("app::checkout(1) + checkout(2)", "checkout", "discount"),
        "app::discount(1) + discount(2)"
    );
    // A longer name that only contains the wrapper's name is kept.
    assert_eq!(
        replace_identifier("checkout_all(1) + precheckout(2)", "checkout", "discount"),
        "checkout_all(1) + precheckout(2)"
    );
    // A match glued to the end of an earlier one is part of one identifier.
    assert_eq!(
        replace_identifier("checkoutcheckout(1)", "checkout", "discount"),
        "checkoutcheckout(1)"
    );
}
