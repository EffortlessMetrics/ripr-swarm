# Fixture: rust_ignored_test_variant_field_matches

Spec: RIPR-SPEC-0197

## Given

The `pos` field of the returned `ParseError::BadDigit` changes from `i + 1` to
`i`. The only test pins `Err(ParseError::BadDigit { pos: 0 })` through
`assert!(matches!(..))` and carries a reason-bearing `#[ignore = "slow"]`, so a
default `cargo test` never runs it (#21248).

## When

`cargo xtask fixtures rust_ignored_test_variant_field_matches` runs the public
analyzer.

## Then

The field-construction finding reads `reachable_unrevealed`, the same class as
the error-path and return-value findings of the same line.

## Must Not

- Read `exposed` or `weakly_exposed` from an assertion in a test that never runs.
- Read the field finding differently from the return-value finding of its line.
