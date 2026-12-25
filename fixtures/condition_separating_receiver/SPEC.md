# Fixture: condition_separating_receiver

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21006

## Given

`Account::ships_free` changes `items > 5` to `items >= 5`, beside
`|| self.credits > 0`. The test asserts it at 5 on
`Account { credits: 0 }`. The old version returns 0 and
the new one 1, so the test fails on the old version.

## When

`cargo xtask fixtures condition_separating_receiver` runs the public diff producer.

## Then

Exactly one predicate finding, `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Withhold the credit of an assertion on a receiver for which the versions differ.
