# Fixture: method_builds_with_constructor_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21900

## Given

`percent` stopped rounding: `(self.cents * pct + 50) / 100` became `self.cents * pct / 100`. It builds its result with `Money::of`. The test, in another file, asserts 20 percent of 1000, which is 200 on both versions.

## When

`cargo xtask fixtures method_builds_with_constructor_agreeing` runs the public diff producer.

## Then

The finding for the returned value reads `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the assertion because the method builds its result with `Money::of`, which the test calls too. No test tries an input the two versions differ on.
