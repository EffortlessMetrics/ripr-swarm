# Fixture: rust_return_value_field_read_on_other_value

Spec: RIPR-SPEC-0225

Owner: analysis-fixtures

Issue: #16551

## Given

`origin_shift` returns `Point { x: dx, lift: 1 }`, and the edit changes the
initializer of the field `lift` from `0` to `1`. The test builds its own
`Point { x: 0, lift: 1 }`, calls `origin_shift(3)` without reading the
result, and asserts `expected.lift == 1`. The test passes on the old code and
on the new.

## When

`cargo xtask fixtures rust_return_value_field_read_on_other_value` runs the public diff analyzer.

## Then

Both the `field_construction` and the `return_value` finding stay
`weakly_exposed`.

## Must Not

- Promote the `return_value` finding to `exposed` because the assertion reads
  a field named like the changed one off a value the owner never returned.
