# Fixture: enum_parameter_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21660

## Given

`padded` became `start + 2`, it was `start * 2`. `start` comes from a `match` on an enum of the file. The test asserts the result for `Kind::Per(2)`, which is 4 on both versions.

## When

`cargo xtask fixtures enum_parameter_agreeing` runs the public diff producer.

## Then

The finding for the returned value reads `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the assertion because the parameter is an enum. No test tries an input the two versions differ on.
