# Fixture: method_separating_receiver

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20969

## Given

`Counter::next` changes `Some(self.steps * 2)` to `Some(self.steps + 2)`.
The test asserts it on `Counter { steps: 5 }`. The old version returns `Some(10)`
there and the new one `Some(7)`, so the test fails on the old version.

## When

`cargo xtask fixtures method_separating_receiver` runs the public diff producer.

## Then

Exactly one return-value finding, `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Withhold the credit of an assertion on a receiver for which the versions differ.
