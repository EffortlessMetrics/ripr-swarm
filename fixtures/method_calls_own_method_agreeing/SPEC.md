# Fixture: method_calls_own_method_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #22839

## Given

`total` multiplies now: `self.twice() + n` became `self.twice() * n`. It calls `twice`, another method of its type. The test asks for `Money { cents: 1 }.total(2)`, which is 4 on both versions.

## When

`cargo xtask fixtures method_calls_own_method_agreeing` runs the public diff producer.

## Then

The finding for the returned value reads `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the exact comparison. No test tries an input the two versions differ on.
