# Fixture: python_operand_and_added_true

Spec: RIPR-SPEC-0028

Governing issue: #18855, #18856.

## Given

`if value == 1:` becomes `if value == 1 and not gnu:`. The only test asserts
`size(1, gnu=False) == "1 Byte"`, where the added operand is true.

## When

`cargo xtask fixtures python_operand_and_added_true`

## Then

Exactly one finding, `weakly_exposed`. It asks for a call where `not gnu` is
false. The native run passes on the old and on the new line.

## Must Not

Report `exposed`. The control is `python_operand_and_added_false`.
