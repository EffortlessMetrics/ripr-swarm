# Fixture: limit_call_agreeing

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #21263

## Given

`batch` adds `.saturating_add(5)` to the initializer of `limit`, which only
`if items > limit` reads. The test compares the whole `Batch` of `batch(3)`,
which is the same with and without the call, so the test passes both ways.

## When

`cargo xtask fixtures limit_call_agreeing` runs the public diff producer.

## Then

Exactly one call deletion finding, `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the added call because a test compares a whole struct, or drop the
finding.
