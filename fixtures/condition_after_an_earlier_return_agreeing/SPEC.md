# Fixture: condition_after_an_earlier_return_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #22965

## Given

`tier` changed `if n > 10` to `if n >= 10`. A loop above it returns 1 for every number under 20, so the test at 10 never reaches the condition and passes on both versions.

## When

`cargo xtask fixtures condition_after_an_earlier_return_agreeing` runs the public diff producer.

## Then

The finding for the condition reads `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the test because it calls the function with the boundary value.
