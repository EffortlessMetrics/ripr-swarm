# Fixture: typescript_deleted_guard_operand_not_side_effect

Spec: RIPR-SPEC-0243

## Given

`record(...)` returns an object whose `match` arrow opens with a multi-line
guard. The edit deletes the last operand, `Array.isArray(value)`, together
with the `||` that ended the line before it. The tests assert
`record(1).match({ a: 1 })` and `record(1).match(null)`. Neither passes an
array, so neither notices the deletion.

## When

`cargo xtask fixtures typescript_deleted_guard_operand_not_side_effect`

## Then

Both findings read `weakly_exposed`. The deleted line is read as an operand
of the condition (`|| Array.isArray(value)`, family `predicate`), not as a
side-effect call statement that a value assertion confirms (#18982).

## Must Not

Report the deleted operand as `exposed` ("appear noticed by tests"). The
RIPR-SPEC-0108 honesty corpus independently caps both findings at
`weakly_exposed`.
