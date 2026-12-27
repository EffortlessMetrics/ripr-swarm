# Fixture: rust_ignored_test_match_arm_equality

Spec: RIPR-SPEC-0197

## Given

The `"CA"` arm of `zone(country)` changes from `3` to `2`. The only test,
`canada_is_zone_two`, pins `assert_eq!(zone("CA"), 2)` and carries `#[ignore]`,
so a default `cargo test` never runs it (#21248).

## When

`cargo xtask fixtures rust_ignored_test_match_arm_equality` runs the public
analyzer.

## Then

Both match-arm findings read `reachable_unrevealed`. The observation stage says
the assertion's execution is unestablished
(`rust_assertion_context_unestablished`), and the refusal note names
`#[ignore]`.

## Must Not

- Read `exposed` or `weakly_exposed` from an assertion in a test that never runs.
- Drop the ignored test from the related-test list.
