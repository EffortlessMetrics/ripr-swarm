# Fixture: write_separating_input

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20986

## Given

`Counter::grow` changes `self.steps *= 2;` to `self.steps += 2;`.
The test runs it on `Counter { steps: 5 }` and asserts `steps`. The old version leaves
10 there and the new one 7, so the test fails on the old version.

## When

`cargo xtask fixtures write_separating_input` runs the public diff producer.

## Then

Exactly one field-construction finding, `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Withhold the credit of an assertion on a value the versions leave different.
