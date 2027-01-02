# Fixture: old_value_returned_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #23280

## Given

`Ids::next_id` hands out numbers with `fetch_add(1)`, which returns the counter from before the call. The step changed from 1 to 2. The test starts at 7 and checks the first two numbers.

## When

`cargo xtask fixtures old_value_returned_separating` runs the public diff producer.

## Then

The finding for the returned value reads `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Withhold the credit: the second number is 8 on the old version and 9 on the new one.
