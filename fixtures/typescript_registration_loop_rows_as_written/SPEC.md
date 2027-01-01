# Fixture: typescript_registration_loop_rows_as_written

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #18939 (Rule 21b); #22733.

## Given

`price(q)` returns `2` where it returned `1` when `q >= 10`. The only test
file registers its test in a `for...of` loop over the literal table
`[[10, 2]]` and leaves it as written. The registered test calls `price(10)`
and expects `2`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the loop runs its one row, `price(10)` runs the
changed line, and the exact assertion on its result reads it. This is the
credited control for `typescript_registration_loop_row_cell_written`.

## Must Not

- Withdraw credit from a table no statement writes.
- Infer a runtime mutation result from static evidence.
