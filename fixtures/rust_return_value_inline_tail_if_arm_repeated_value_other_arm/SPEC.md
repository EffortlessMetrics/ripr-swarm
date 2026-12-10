# Fixture: rust_return_value_inline_tail_if_arm_repeated_value_other_arm

Spec: RIPR-SPEC-0443

Owner: analysis-fixtures

Issue: #17463

## Given

The then-arm of a one-line tail `if` changes from `Some(x)` to `None`, so
both arms now read `None`. The only test pins `assert_eq!(find_even(3), None)`.
Input `3` takes the unchanged else-arm, so the test passes on the old code and
on the new code.

## When

`cargo xtask fixtures rust_return_value_inline_tail_if_arm_repeated_value_other_arm` runs the public diff analyzer.

## Then

The line carries one `return_value` finding on the changed arm. It stays
`weakly_exposed`: the probe carries the changed arm's column, the pin
rebuilds the old line at that arm, and the test's input does not take it.

## Must Not

- Read `exposed` because the asserted `None` also appears in the old line's
  else-arm.
