# Fixture: owner_value_collapsed_by_asserted_method

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17872

## Given

The test asserts `size(100).max(5) == 5` and
`size(100).is_positive() == true`. `size` changes `n > 100` to `n >= 100`,
moving `size(100)` from 1 to 2; `.max(5)` and `.is_positive()` read the same
for both, so the test passes on both versions.

## When

`cargo xtask fixtures owner_value_collapsed_by_asserted_method` runs the public diff producer.

## Then

Exactly one predicate finding, `weakly_exposed`: every asserted operand
collapses the owner's old and new values to one. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit an exact assertion on a method of the owner's value when that method
gives the same result for the old and the new value, or drop the finding.
