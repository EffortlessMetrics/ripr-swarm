# Fixture: python_operand_or_never_evaluated

Spec: RIPR-SPEC-0028

Governing issue: #18855, #18856.

## Given

`return name.startswith("a") or name.endswith("z")` becomes
`... or name.endswith("y")`. The only test asserts `is_named("abc")`, where
the first operand is true and the second is never evaluated.

## When

`cargo xtask fixtures python_operand_or_never_evaluated`

## Then

Exactly one finding, `weakly_exposed`. It names the edited operand and asks
for a call where the operand before it is false. The native run passes on the
old and on the new line.

## Must Not

Report `exposed`.
