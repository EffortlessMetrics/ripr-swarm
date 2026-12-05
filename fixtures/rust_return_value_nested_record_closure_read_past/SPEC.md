# Fixture: rust_return_value_nested_record_closure_read_past

Spec: RIPR-SPEC-0225

Owner: analysis-fixtures

Issue: #17109

## Given

The edit changes the returned `Outer.inner` literal from
`Inner { x: dx, lift: 0 }` to `Inner { x: dx, lift: 1 }`. The test binds
the owner result and reads `(|o: Outer| o.inner)(p).x`, a part of `inner` the edit
did not change. Both versions pass.

## When

`cargo xtask fixtures rust_return_value_nested_record_closure_read_past` runs the public diff analyzer.

## Then

Both `field_construction` and `return_value` stay `weakly_exposed`.

## Must Not

- Credit a read past the one changed field of the returned literal when that
  field's new initializer is itself a record.
