# Fixture: early_exit_before_the_change_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #22892

## Given

`padded` adds now: `Ok(n * 2)` became `Ok(n + 2)`. The line above it parses the text and leaves early with `?`. The test asks for the text `3`, which gave 6 and gives 5.

## When

`cargo xtask fixtures early_exit_before_the_change_separating` runs the public diff producer.

## Then

The finding for the returned value reads `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Take the credit away: this test fails on the old version.
