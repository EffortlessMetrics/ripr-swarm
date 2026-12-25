# Fixture: check_cases_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21474

## Given

`limit` returns `n.min(10)` instead of `n.min(20)`. One call of `check` expects 10 for 15, which only the new limit gives.

## When

`cargo xtask fixtures check_cases_separating` runs the public diff producer.

## Then

The return value finding reads `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Take the credit away because another call of `check` agrees with both versions.
