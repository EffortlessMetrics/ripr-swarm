# Fixture: enum_parameter_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21660

## Given

`padded` became `start + 2`, it was `start * 2`. `start` comes from a `match` on an enum of the file. The test asserts the result for `Kind::Per(3)`, which is 5 now and was 6.

## When

`cargo xtask fixtures enum_parameter_separating` runs the public diff producer.

## Then

The finding for the returned value reads `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Take the credit away: this test fails on the old version.
