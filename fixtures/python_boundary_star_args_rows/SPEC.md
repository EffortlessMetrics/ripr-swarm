# Fixture: python_boundary_star_args_rows

Spec: RIPR-SPEC-0028

## Given

`clamp(value, floor=None)` changes `value < floor` to `value <= floor`. The
only related test is a pytest `parametrize` table whose rows are lists, and
the test calls the owner as `clamp(*args)`. No row puts `value` equal to
`floor`, so pytest passes both before and after the edit (#15287).

## When

`cargo xtask fixtures python_boundary_star_args_rows`

## Then

The single finding is `weakly_exposed` and names the missing input
`value == floor`. Each row spells out the argument list its case passes, so the
rows give `value` the inputs 1, 0.0001 and 5 and `floor` the inputs 0.01 and 1
(the first row takes its default). None of them reaches the changed boundary
(#20516).

## Must Not

Promote the predicate to `exposed` through the strong exact-value oracle.
RIPR-SPEC-0108 enforces the class and `must_not_promote` independently of the
generated goldens.
