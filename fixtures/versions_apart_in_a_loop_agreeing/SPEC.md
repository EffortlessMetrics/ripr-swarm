# Fixture: versions_apart_in_a_loop_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #23021

## Given

`rest` changed `left += step` to `left -= step` in a loop. The test subtracts the result from itself, so it passes on both versions.

## When

`cargo xtask fixtures versions_apart_in_a_loop_agreeing` runs the public diff producer.

## Then

The finding does not read `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the test because it calls the function and compares with an exact number.
