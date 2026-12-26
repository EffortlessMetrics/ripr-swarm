# Fixture: field_construction_struct_update_overrides_changed_field

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #18807

## Given

`origin_shift` changes the `lift` field of its returned record from `0` to
`1`. Both tests bind the owner's value to `p` and then read `lift` only from a
struct update that sets `lift` itself: `Point { lift: 1, ..p }`. One reads it
through a closure whose parameter is also named `p`, the other as `.lift`. The
update takes from `p` only the fields it does not name, so the changed field
never reaches the comparison and both tests pass for either version.

## When

`cargo xtask fixtures field_construction_struct_update_overrides_changed_field` runs the public diff analyzer.

## Then

The `field_construction` and `return_value` findings read `weakly_exposed`.
The base of a struct update that sets every changed field, and a closure's own
parameters, do not connect an assertion to the owner's value.

```expected-classes
probe:src_lib.rs:field_construction:95f32f27 -> weakly_exposed
probe:src_lib.rs:return_value:81022a5f -> weakly_exposed
```

## Must Not

- Credit the shared field name `lift` in a struct update that overrides it.
- Use mutation-runtime outcome vocabulary.
