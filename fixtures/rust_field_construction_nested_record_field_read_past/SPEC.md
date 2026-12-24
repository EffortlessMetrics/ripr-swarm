# Fixture: rust_field_construction_nested_record_field_read_past

Spec: RIPR-SPEC-0001

Owner: analysis-fixtures

Issue: #17154

## Given

`origin_shift` returns `Outer { inner: Inner { x: dx, lift: 1 }, k: 2 }`,
and the edit changes the nested `lift` initializer from `0` to `1`. The only
test calls the owner and reads the nested field the edit left alone:
`assert_eq!(p.inner.x, 3)`. It passes on the old code and on the new.

## When

`cargo xtask fixtures rust_field_construction_nested_record_field_read_past` runs the public diff analyzer.

## Then

Both findings stay `weakly_exposed`. The read names `inner`, the changed
field, but goes on past it to `x`, which holds the same value on both
versions. A read of `p.inner.lift` or of `p.inner` whole still confirms.

```expected-classes
probe:src_lib.rs:field_construction:2b325917 -> weakly_exposed
probe:src_lib.rs:return_value:0137cee3 -> weakly_exposed
```

## Must Not

- Promote either finding to `exposed` because the assertion reads a field
  that shares the changed field's name.
