# Fixture: limit_call_separating

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #21263

## Given

`batch` adds `.saturating_add(5)` to the initializer of `limit`, which the
returned `Batch` holds as its size. The test compares the whole `Batch` of
`batch(3)`, whose size is 3 without the call and 8 with it, so the test fails
without it.

## When

`cargo xtask fixtures limit_call_separating` runs the public diff producer.

## Then

Exactly one call deletion finding, `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Withhold credit from an added call whose value reaches the compared struct.
