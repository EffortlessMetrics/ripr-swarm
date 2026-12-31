# Fixture: text_exit_shared_by_another_input

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20831

## Given

`label` changes the text its first guard returns from `Some("0s")` to `Some("0sec")`.
`label(1 + 2)` returns `Some("0sec")` from the tail on both versions, so the test passes on
both. Its text is the text of the changed `return`.
The number is written as a sum because the earlier-exit reading (#20277) answers for
a plain literal.

## When

`cargo xtask fixtures text_exit_shared_by_another_input` runs the public diff producer.

## Then

Exactly one return-value finding, `weakly_exposed`. RIPR-SPEC-0108 independently pins
the class and the finding count.

## Must Not

Credit the changed exit from an assertion whose call returns the same value on
both versions, or drop the finding.
