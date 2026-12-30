# Fixture: method_agreeing_receiver

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20969

## Given

`Counter::next` changes `Some(self.steps * 2)` to `Some(self.steps + 2)`.
The test asserts it on `Counter { steps: 2 }`. Both versions return `Some(4)` there,
so the test passes on both.

## When

`cargo xtask fixtures method_agreeing_receiver` runs the public diff producer.

## Then

Exactly one return-value finding, `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit a changed method from an exact assertion on a receiver for which both
versions return the same value, or drop the finding.
