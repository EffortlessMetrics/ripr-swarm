# Fixture: duration_in_milliseconds_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21946

## Given

`padded` adds now: `left.as_millis() * 2` became `left.as_millis() + 2`. It takes a `Duration` and returns a `u128`. The test asks for 3 milliseconds, which gave 6 and gives 5.

## When

`cargo xtask fixtures duration_in_milliseconds_separating` runs the public diff producer.

## Then

The finding for the returned value reads `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Take the credit away: this test fails on the old version.
