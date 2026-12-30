# Fixture: method_builds_with_constructor_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21900

## Given

`percent` stopped rounding: `(self.cents * pct + 50) / 100` became `self.cents * pct / 100`. It builds its result with `Money::of`. The test, in another file, asserts 1 percent of 150, which is 1 now and was 2.

## When

`cargo xtask fixtures method_builds_with_constructor_separating` runs the public diff producer.

## Then

The finding for the returned value reads `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Take the credit away: this test fails on the old version.
