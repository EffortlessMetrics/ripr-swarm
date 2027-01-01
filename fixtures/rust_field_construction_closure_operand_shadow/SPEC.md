# Fixture: rust_field_construction_closure_operand_shadow

Spec: RIPR-SPEC-0225

Owner: analysis-fixtures

Issue: #16551

## Given

The edit changes `origin_shift`'s returned `lift` from 0 to 1. The test
checks its `x`, then compares the `lift` of a point the test constructed
inside a closure expression. Both versions pass.

## When

`cargo xtask fixtures rust_field_construction_closure_operand_shadow` runs the public diff analyzer.

## Then

Both `field_construction` and `return_value` stay `weakly_exposed`.

## Must Not

- Attribute the inner receiver's field read to the outer owner result.
