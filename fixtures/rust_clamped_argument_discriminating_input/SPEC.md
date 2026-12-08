# Fixture: rust_clamped_argument_discriminating_input

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17347

## Given

The same `level(n)` to `level(n.min(4))` change as
`rust_clamped_argument_invisible_input`. The unit test asserts
`to_level(1) == Some(1)` and `to_level(5) == Some(4)`. Input `5` passes `5`
to `level` on the old code and `4` on the new code.

## When

`cargo xtask fixtures rust_clamped_argument_discriminating_input` runs the
public diff analyzer.

## Then

The return-value finding reads `exposed`. One asserted input separates the
changed operand, so the changed-operand invisibility reading does not apply.

## Must Not

- Withhold credit when any asserted input reaches a different operand value.
