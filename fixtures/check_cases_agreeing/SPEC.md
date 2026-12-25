# Fixture: check_cases_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21474

## Given

`limit` returns `n.min(10)` instead of `n.min(20)`. Every call of `check` gives a value under both limits, so both versions pass.

## When

`cargo xtask fixtures check_cases_agreeing` runs the public diff producer.

## Then

The return value finding reads `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the change because the inputs stand in the calls of `check` and not in its assertion.
