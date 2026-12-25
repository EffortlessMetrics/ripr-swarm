# Fixture: connective_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21370

## Given

`allowed` returns `size > 100 || flag` instead of `size > 100 && flag`. The test
calls it with one true operand, where only the new version returns `true`.

## When

`cargo xtask fixtures connective_separating` runs the public diff producer.

## Then

The return value finding reads `exposed`. RIPR-SPEC-0108 independently pins
the class and the finding count.

## Must Not

Withhold the credit of an input that makes exactly one operand true.
