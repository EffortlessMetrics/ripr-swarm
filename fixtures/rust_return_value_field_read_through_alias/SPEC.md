# Fixture: rust_return_value_field_read_through_alias

Spec: RIPR-SPEC-0225

Owner: analysis-fixtures

Issue: #16551

## Given

`origin_shift` returns `Point { x: dx, lift: 1 }`, and the edit changes the
initializer of the field `lift` from `0` to `1`. The test binds the owner's
result to `p`, moves it into `q` with `let q = p;`, and asserts
`q.lift == 1`, which fails on the old code.

## When

`cargo xtask fixtures rust_return_value_field_read_through_alias` runs the public diff analyzer.

## Then

The `return_value` finding reads `exposed`, as it did before #16551: the read
is on a local whose value comes from the owner's result, so dropping foreign
field reads leaves it alone. The `field_construction` finding reads
`exposed` too: run on the old and the new owner, `q.lift` is `0` and `1`, and
the assertion expects `1` (#21049).

## Must Not

- Turn the `return_value` finding into a gap because the read is on an alias
  rather than on the owner call's own binding.
