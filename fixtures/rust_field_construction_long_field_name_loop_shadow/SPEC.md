# Fixture: rust_field_construction_long_field_name_loop_shadow

Spec: RIPR-SPEC-0225

Owner: analysis-fixtures

Issue: #16551

## Given

`origin_shift` returns `Point { x: dx, lift: 1 }`, and the edit changes the
initializer of the field `lift` from `0` to `1`. The test binds the owner's
result to `p` and checks `p.x`, then a `for p in [Point { x: 0, lift: 1 }]`
loop shadows `p` and reads `p.lift` inside it, so the `lift` it reads is not
the owner's. The test passes on the old code and on the new.

## When

`cargo xtask fixtures rust_field_construction_long_field_name_loop_shadow` runs the public diff analyzer.

## Then

Both the `field_construction` and the `return_value` finding stay
`weakly_exposed`.

## Must Not

- Promote either finding to `exposed` because a `.lift` read appears in the
  test.
