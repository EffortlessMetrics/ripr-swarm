# Fixture: old_expression_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21318

## Given

`total` returns `n * 3` instead of `helper(n)`, and `helper(n)` is `n * 2 + 4`.
The test expects 12 for 4, which both versions give.

## When

`cargo xtask fixtures old_expression_agreeing` runs the public diff producer.

## Then

The return value finding reads `weakly_exposed`; a second finding, for the removed call,
reads `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the change because the old expression calls a function that was not run.
