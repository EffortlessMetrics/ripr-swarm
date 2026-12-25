# Fixture: connective_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21370

## Given

`allowed` returns `size > 100 || flag` instead of `size > 100 && flag`. The test
calls it with two false operands, where both versions return `false`.

## When

`cargo xtask fixtures connective_agreeing` runs the public diff producer.

## Then

The return value finding reads `weakly_exposed`. RIPR-SPEC-0108 independently pins
the class and the finding count.

## Must Not

Credit the changed operator because an assertion calls the function.
