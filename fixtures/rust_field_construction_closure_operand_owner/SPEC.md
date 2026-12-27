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

Both `field_construction` and `return_value` read `exposed`. On the composed
history-sync tree (#16016) the #12010 sink-identity rule first read this
closure-projected field read as `weakly_exposed`; the record-field credit
route now resolves it, matching main (#17109).

## Must Not

- Suppress the observation solely because the parameter shadows a binding.
