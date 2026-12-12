# Fixture: python_operand_and_added_false

Spec: RIPR-SPEC-0028

Governing issue: #18855, #18856.

## Given

`if value == 1:` becomes `if value == 1 and not gnu:`. The only test asserts
`size(1, gnu=True) == "1B"`, where the added operand is false and the branch
changes.

## When

`cargo xtask fixtures python_operand_and_added_false`

## Then

Exactly one finding, `exposed`. The native run fails on the old line and
passes on the new one.

## Must Not

Withhold credit: the call activates the added operand.
