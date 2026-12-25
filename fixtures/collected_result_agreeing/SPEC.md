# Fixture: collected_result_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21131

## Given

`ships_free` changes `items > 10` to `items >= 10`. The test collects
`ships_free(10)` and `ships_free(11)` in one `vec!`.
It compares `both[1]`, the result at 11, which is 1 on
both versions, so the test passes on both.

## When

`cargo xtask fixtures collected_result_agreeing` runs the public diff producer.

## Then

Exactly one predicate finding, `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit a changed comparison because the call at its boundary is collected beside
the one the assertion compares, or drop the finding.
