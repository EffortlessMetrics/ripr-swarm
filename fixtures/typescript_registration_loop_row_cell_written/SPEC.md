# Fixture: typescript_registration_loop_row_cell_written

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #18939 (Rule 21b); #22733.

## Given

`price(q)` returns `2` where it returned `1` when `q >= 10`. The only test
file registers its test in a `for...of` loop over the literal table
`[[10, 2]]`, but before the loop it writes the row one level down:
`rows[0][0] = 3; rows[0][1] = 0;`. The registered test then calls `price(3)`
and expects `0`, which never runs the changed line.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `static_unknown`, never `exposed`. A write below the table's
first index changes the table as written as much as `rows[0] = [3, 0]` does,
so the literal no longer shows what the loop registers.
`typescript_registration_loop_rows_as_written` is the same table left as
written, the credited control.

Separate executed evidence (not a ripr claim): with Vitest the test passes
before and after the change, since `price(3)` returns `0` on both.

## Must Not

- Credit the exact assertion as if the loop ran the written row `[10, 2]`.
- Infer a runtime mutation result from static evidence.
