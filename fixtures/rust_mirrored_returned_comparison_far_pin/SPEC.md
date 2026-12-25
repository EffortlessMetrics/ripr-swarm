# Fixture: rust_mirrored_returned_comparison_far_pin

Spec: RIPR-SPEC-0226

Issue: #19481

## Given

`gate(input)` returned `input >= 10`, and the edit rewrites it as
`10 < input`, the same comparison as `input > 10`. The two versions differ
only at `input == 10`. `boundary` calls `gate(10)` and `gate(9)` without
asserting, and `far` asserts `gate(100) == true`, which holds under both.

Executed separately with `cargo test` (not a claim of this analysis): both
tests pass on the tree before the edit and on the tree after it.

## When

Run `cargo xtask fixtures rust_mirrored_returned_comparison_far_pin`.

## Then

The returned comparison is read as `input > 10`, the same as its plain
spelling, so the far pin does not pair with the boundary call. Both the
`predicate` and the `return_value` findings read `weakly_exposed`
(RIPR-SPEC-0226 example 1, corrected).

## Must Not

- Read the `return_value` finding `exposed` because the literal sits on the
  left of the comparison.
