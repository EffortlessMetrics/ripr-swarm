# Fixture: unchanged_error_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21535

## Given

`parse` rejects 5 too: `n < 5` became `n <= 5`. The test asserts the error for 5, which only the new version returns.

## When

`cargo xtask fixtures unchanged_error_separating` runs the public diff producer.

## Then

The finding for the returned error reads `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Take the credit away because the other assertion agrees with both versions.
