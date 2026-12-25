# Fixture: condition_agreeing_receiver

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21006

## Given

`Account::ships_free` changes `items > 5` to `items >= 5`, beside
`|| self.credits > 0`. The test asserts it at 5 on
`Account { credits: 1 }`. The credits decide on both
versions, so both return 1 and the test passes on both.

## When

`cargo xtask fixtures condition_agreeing_receiver` runs the public diff producer.

## Then

Exactly one predicate finding, `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit a changed comparison from an exact assertion on a receiver for which
both versions return the same value, or drop the finding.
