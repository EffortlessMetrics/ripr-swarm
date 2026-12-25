# Fixture: collected_result_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21131

## Given

`ships_free` changes `items > 10` to `items >= 10`. The test collects
`ships_free(10)` and `ships_free(11)` in one `vec!`.
It compares `both[0]`, the result at 10, which is 0 on the
old version and 1 on the new one, so the test fails on the old one.

## When

`cargo xtask fixtures collected_result_separating` runs the public diff producer.

## Then

Exactly one predicate finding, `exposed`. RIPR-SPEC-0108 independently pins the
class and the finding count.

## Must Not

Withhold credit from a test that compares the collected result the change shows
in.
