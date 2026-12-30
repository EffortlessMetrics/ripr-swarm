# Fixture: early_exit_before_the_change_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #22892

## Given

`padded` adds now: `Ok(n * 2)` became `Ok(n + 2)`. The line above it parses the text and leaves early with `?`. The test asks for the text `2`, which gives 4 on both versions.

## When

`cargo xtask fixtures early_exit_before_the_change_agreeing` runs the public diff producer.

## Then

The finding for the returned value reads `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the exact comparison. No test tries an input the two versions differ on.
