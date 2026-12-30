# Fixture: constant_separating_input

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21014

## Given

`packed` changes `items * 2` to `items + 2`. The test asserts `7` for
`CASE`, a constant that is 5. The old version returns
10, so the test fails on it.

## When

`cargo xtask fixtures constant_separating_input` runs the public diff producer.

## Then

Exactly one return-value finding, `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Withhold the credit of an assertion on a constant input for which
the versions differ.
