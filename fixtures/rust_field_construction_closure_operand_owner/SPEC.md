# Fixture: rust_field_construction_closure_operand_owner

Spec: RIPR-SPEC-0225

Owner: analysis-fixtures

Issue: #16551

## Given

The edit changes the returned `Point.lift` from 0 to 1. The test passes
the owner result into an immediately called closure and compares its
`lift` with 1. The comparison fails on the old code.

## When

`cargo xtask fixtures rust_field_construction_closure_operand_owner` runs the public diff analyzer.

## Then

Both `field_construction` and `return_value` read `exposed`. The closure's
parameter stands for the argument it is given, the owner's bound result, so
`p.lift` in its body reads the changed field of that result. That read
carries the #12010 sink identity (#17109).

## Must Not

- Suppress the observation solely because the parameter shadows a binding.
