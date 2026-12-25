# Fixture: old_expression_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21318

## Given

`total` returns `n * 3` instead of `helper(n)`, and `helper(n)` is `n * 2 + 5`.
The test expects 12 for 4, and the old version gives 13.

## When

`cargo xtask fixtures old_expression_separating` runs the public diff producer.

## Then

The return value finding reads `exposed`; a second finding, for the removed call,
reads `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Withhold the credit because the old expression calls another function: run at 4 it gives another value.
