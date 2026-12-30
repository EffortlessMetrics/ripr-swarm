# Fixture: capacity_change_agreeing

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #21272

## Given

`page` returns `Vec::with_capacity(rows + 1)` instead of
`Vec::with_capacity(rows)`. The test compares the returned vector with an empty
one, which it equals on both versions.

## When

`cargo xtask fixtures capacity_change_agreeing` runs the public diff producer.

## Then

Exactly one return value finding, `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the changed capacity because a test compares the returned vector, or
drop the finding.
