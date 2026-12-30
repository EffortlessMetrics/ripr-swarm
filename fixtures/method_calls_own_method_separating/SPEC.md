# Fixture: method_calls_own_method_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #22839

## Given

`total` multiplies now: `self.twice() + n` became `self.twice() * n`. It calls `twice`, another method of its type. The test asks for `Money { cents: 2 }.total(2)`, which was 6 and is 8.

## When

`cargo xtask fixtures method_calls_own_method_separating` runs the public diff producer.

## Then

The finding for the returned value reads `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Take the credit away: this test fails on the old version.
