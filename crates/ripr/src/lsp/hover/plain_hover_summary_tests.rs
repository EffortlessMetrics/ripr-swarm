#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::plain_hover_summary;

#[test]
fn rewrites_producer_prose_but_not_user_source_text() {
    assert_eq!(
        plain_hover_summary("the equality-boundary check is missing"),
        "the equality-boundary check is missing"
    );
    // Known forms that append source text: the tail stays verbatim.
    assert_eq!(
        plain_hover_summary("Complete propagation witness reaches return value: discriminator"),
        "Complete propagation witness reaches return value: discriminator"
    );
    assert_eq!(
        plain_hover_summary("Related tests appear to reach f: discriminator_holds, discriminator"),
        "Related tests appear to reach f: discriminator_holds, discriminator"
    );
    // Backticked source text stays verbatim.
    assert_eq!(
        plain_hover_summary("no strong discriminator for `discriminator`"),
        "no strong check for `discriminator`"
    );
    // A lone backtick may belong to source text: leave the line alone.
    assert_eq!(
        plain_hover_summary("no strong discriminator for `x"),
        "no strong discriminator for `x"
    );
}

#[test]
fn says_spot_where_the_producer_says_seam() {
    assert_eq!(
        plain_hover_summary(
            "Related tests exercise the wrapper seam's converted callee (the changed owner is not invoked by them): seam_helper, seam"
        ),
        "Related tests exercise the wrapper spot's converted callee (the changed owner is not invoked by them): seam_helper, seam"
    );
    assert_eq!(
        plain_hover_summary("no test reaches this seam; other seams are fine"),
        "no test reaches this spot; other spots are fine"
    );
}

#[test]
fn protects_bracketed_literals_and_name_token_tails() {
    assert_eq!(
        plain_hover_summary(
            "Tests have literals [\"discriminator\", 3], but no detected value matches changed boundary [4]; no discriminator found"
        ),
        "Tests have literals [\"discriminator\", 3], but no detected value matches changed boundary [4]; no check found"
    );
    assert_eq!(
        plain_hover_summary(
            "No test is seen calling f; tests share only its file or a name token: discriminator_ok, discriminator"
        ),
        "No test is seen calling f; tests share only its file or a name token: discriminator_ok, discriminator"
    );
}

#[test]
fn every_source_text_prefix_still_appears_in_a_producer() {
    // The prefix list is a reviewed allowlist; if a producer rewords its
    // summary the entry stops protecting anything, so fail loudly (#12284).
    // Production code only: test fixtures in the same files repeat the
    // wording and would mask a production reword.
    let producers = [
        include_str!("../../analysis/classify/flow.rs"),
        include_str!("../../analysis/classify/reach.rs"),
        include_str!("../../analysis/classify/infection.rs"),
        include_str!("../../../../ripr-contract/src/domain/classification.rs"),
    ]
    .map(|source| {
        // Cut at the real test module: producers carry earlier item-level
        // `#[cfg(test)]` attributes that a bare first-match cut would hit.
        source
            .split("#[cfg(test)]\nmod tests {")
            .next()
            .unwrap_or(source)
    })
    .join("\n");
    for prefix in super::SOURCE_TEXT_AFTER_COLON_PREFIXES {
        assert!(
            producers.contains(prefix),
            "no producer emits {prefix:?}; update SOURCE_TEXT_AFTER_COLON_PREFIXES"
        );
    }
}

#[test]
fn rewrites_producer_prose_after_a_label_colon() {
    // Real producer summaries (boundary_pairing.rs, Python static limit):
    // the colon separates a label from producer prose, which is rewritten.
    assert_eq!(
        plain_hover_summary(
            "Discriminator unconfirmed: no admitted discriminating oracle is paired with the owner's boundary call (same_test_pairing_missing); a boundary input and a separate exact oracle do not establish that discriminator"
        ),
        "Check unconfirmed: no admitted discriminating oracle is paired with the owner's boundary call (same_test_pairing_missing); a boundary input and a separate exact oracle do not establish that check"
    );
    assert_eq!(
        plain_hover_summary(
            "Static limit `x`: cannot prove whether the generated cases include the changed discriminator."
        ),
        "Static limit `x`: cannot prove whether the generated cases include the changed check."
    );
    // A Rust path colon is not a label colon.
    assert_eq!(
        plain_hover_summary("std::cmp::max discriminator"),
        "std::cmp::max check"
    );
}
