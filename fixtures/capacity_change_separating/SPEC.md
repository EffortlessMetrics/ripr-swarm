# Fixture: capacity_change_separating

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #21272

## Given

`page` returns `Vec::with_capacity(rows + 1)` instead of
`Vec::with_capacity(rows)`. The test also compares the capacity of the returned
vector with 3, which fails on the old version.

## When

`cargo xtask fixtures capacity_change_separating` runs the public diff producer.

## Then

Exactly one return value finding, `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Withhold credit from a changed capacity that a test reads.
