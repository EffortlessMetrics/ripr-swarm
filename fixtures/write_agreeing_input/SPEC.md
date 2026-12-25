# Fixture: write_agreeing_input

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20986

## Given

`Counter::grow` changes `self.steps *= 2;` to `self.steps += 2;`.
The test runs it on `Counter { steps: 2 }` and asserts `steps`. Both versions leave 4
there, so the test passes on both.

## When

`cargo xtask fixtures write_agreeing_input` runs the public diff producer.

## Then

Exactly one field-construction finding, `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit a changed write from an exact assertion on a value that both versions
leave the same, or drop the finding.
