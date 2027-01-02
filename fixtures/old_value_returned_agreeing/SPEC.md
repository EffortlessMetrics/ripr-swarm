# Fixture: old_value_returned_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #23280

## Given

`Ids::next_id` hands out numbers with `fetch_add(1)`, which returns the counter from before the call. The step changed from 1 to 2. The test starts at 7 and checks only the first number.

## When

`cargo xtask fixtures old_value_returned_agreeing` runs the public diff producer.

## Then

The finding for the returned value reads `reachable_unrevealed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the test: the first number is 7 on both versions.
