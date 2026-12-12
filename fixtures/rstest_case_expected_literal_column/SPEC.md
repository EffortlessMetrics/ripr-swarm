# Fixture: rstest_case_expected_literal_column

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17876

## Given

An rstest table test asserts `size(n) == want` with the `#[case]` column
untouched. `size` changes `n > 100` to `n >= 100`; the `(100, 2)` row fails
on the old version.

## When

`cargo xtask fixtures rstest_case_expected_literal_column` runs the public diff producer.

## Then

Exactly one predicate finding, `exposed`: the expected value is the literal
column. RIPR-SPEC-0108 independently pins the class and the finding count.

## Must Not

Treat an unmodified `#[case]` column as computed by the owner.
