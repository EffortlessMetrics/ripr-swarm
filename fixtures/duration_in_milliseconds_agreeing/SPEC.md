# Fixture: duration_in_milliseconds_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21946

## Given

`padded` adds now: `left.as_millis() * 2` became `left.as_millis() + 2`. It takes a `Duration` and returns a `u128`. The test asks for 2 milliseconds, which gives 4 on both versions.

## When

`cargo xtask fixtures duration_in_milliseconds_agreeing` runs the public diff producer.

## Then

The finding for the returned value reads `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the exact comparison. No test tries an input the two versions differ on.
