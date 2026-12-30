# Fixture: unchanged_error_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21535

## Given

`parse` rejects 5 too: `n < 5` became `n <= 5`. The test asserts the error for 1, which both versions return.

## When

`cargo xtask fixtures unchanged_error_agreeing` runs the public diff producer.

## Then

The finding for the returned error reads `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the error because a test asserts it. The error did not change, and no test tries 5.
