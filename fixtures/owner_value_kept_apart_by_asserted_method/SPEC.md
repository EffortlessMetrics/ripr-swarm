# Fixture: owner_value_kept_apart_by_asserted_method

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17872

## Given

The test asserts `size(100).max(1) == 2`. `size` changes `n > 100` to
`n >= 100`, moving `size(100)` from 1 to 2; `.max(1)` keeps the two apart, so
the test fails on the old version.

## When

`cargo xtask fixtures owner_value_kept_apart_by_asserted_method` runs the public diff producer.

## Then

Exactly one predicate finding, `exposed`: the asserted operand still tells
the old value from the new. RIPR-SPEC-0108 independently pins the class and
the finding count.

## Must Not

Withhold credit from every assertion that calls a method on the owner's
value.
