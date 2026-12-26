# Fixture: python_inserted_guard_boundary_input

Spec: RIPR-SPEC-0028

Governing issue: #21929.

## Given

Insert `if count < 0: return 0` above `return count * 2`. The test calls
`scale(0)` and pins `0`. Zero does not enter the new arm, and `0 * 2` is `0`.

## When

`cargo xtask fixtures python_inserted_guard_boundary_input`

## Then

Two findings, both `weakly_exposed`. The predicate finding asks for
`count == -1`. The native test passes on the old file and on the new one.

## Must Not

Report `exposed`, or ask for `count == 0`. The control is
`python_inserted_guard_entering_input`.
