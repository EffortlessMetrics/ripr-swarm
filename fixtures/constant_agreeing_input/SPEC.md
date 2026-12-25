# Fixture: constant_agreeing_input

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21014

## Given

`packed` changes `items * 2` to `items + 2`. The test asserts `4` for
`PAIR`, a constant that is 2. Both versions return
4, so the test passes on both.

## When

`cargo xtask fixtures constant_agreeing_input` runs the public diff producer.

## Then

Exactly one return-value finding, `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit a changed value from an exact assertion on a constant input for which
both versions return the same value, or drop the finding.
