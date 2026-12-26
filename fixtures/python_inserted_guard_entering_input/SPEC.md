# Fixture: python_inserted_guard_entering_input

Spec: RIPR-SPEC-0028

Governing issue: #21929.

## Given

Insert `if count < 0: return 0` above `return count * 2`. The test calls
`scale(-1)` and pins `0`. The old file returns `-2`.

## When

`cargo xtask fixtures python_inserted_guard_entering_input`

## Then

Two findings, both `exposed`. The native test passes on the new file and
stops passing on the old one.

## Must Not

Report `weakly_exposed` for want of a call at `count == 0`, which runs
the same code on both versions. The stay-weak case is
`python_inserted_guard_boundary_input`.
