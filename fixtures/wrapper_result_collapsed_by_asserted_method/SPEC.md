# Fixture: wrapper_result_collapsed_by_asserted_method

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20202

## Given

`checkout` returns `discount`'s result unchanged and the test asserts
`checkout(100).min(1) == 1`. `discount` changes `price > 100` to
`price >= 100`, moving `discount(100)` from 100 to 90; `.min(1)` reads 1 for
both, so the test passes on both versions.

## When

`cargo xtask fixtures wrapper_result_collapsed_by_asserted_method` runs the public diff producer.

## Then

Exactly one predicate finding, `weakly_exposed`, as the same assertion on
`discount(100)` reads. RIPR-SPEC-0108 independently pins the class and the
finding count.

## Must Not

Credit an exact assertion on a forwarding wrapper's result when the operand
gives the same value for the old and the new version, or drop the finding.
