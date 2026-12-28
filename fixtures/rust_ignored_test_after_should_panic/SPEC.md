# Fixture: rust_ignored_test_after_should_panic

Spec: RIPR-SPEC-0197

## Given

The `"CA"` arm of `zone(country)` changes from `3` to `2`. The only test pins
`assert_eq!(zone("CA"), 2)` and carries `#[should_panic]` and then `#[ignore]`,
so a default `cargo test` never runs it (#21248). The execution scan names the
first outcome-settling attribute, `#[should_panic]`.

## When

`cargo xtask fixtures rust_ignored_test_after_should_panic` runs the public
analyzer.

## Then

Both match-arm findings read `reachable_unrevealed`, as they do when
`#[ignore]` is written first, and the refusal note names `#[ignore]`.

## Must Not

- Read `exposed` or `weakly_exposed` from an assertion in a test that never runs.
- Let the order of a test's attributes change the class.
