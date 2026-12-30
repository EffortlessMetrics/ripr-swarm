# Fixture: versions_apart_in_a_loop_noticed

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #23021

## Given

`rest` changed `left += step` to `left -= step` in a loop. The test expects 7, which only the new version returns.

## When

`cargo xtask fixtures versions_apart_in_a_loop_noticed` runs the public diff producer.

## Then

The finding reads `exposed` and names the assertion. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Leave the test uncredited because no rule knows the shape of the loop.
