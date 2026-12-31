# Fixture: condition_after_an_earlier_return_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #22965

## Given

`tier` changed `if n > 10` to `if n >= 10`. A loop above it never returns for 10, so the test at 10 reaches the condition and fails on the old version.

## When

`cargo xtask fixtures condition_after_an_earlier_return_separating` runs the public diff producer.

## Then

The finding for the condition reads `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Withdraw the credit because a loop above the condition holds a `return`.
