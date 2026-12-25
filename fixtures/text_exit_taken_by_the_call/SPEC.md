# Fixture: text_exit_taken_by_the_call

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20831

## Given

`label` changes the text its first guard returns from `"0s"` to `"0sec"`.
`label(0)` returns `"0s"` before the change and `"0sec"` after it, so the test
fails on the old version.

## When

`cargo xtask fixtures text_exit_taken_by_the_call` runs the public diff producer.

## Then

Exactly one return-value finding, `exposed`. RIPR-SPEC-0108 independently pins
the class and the finding count.

## Must Not

Withhold the credit of an assertion whose call takes the changed exit.
