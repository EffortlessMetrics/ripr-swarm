# Fixture: field_construction_struct_update_closure_reads_owner_control

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #18807

## Given

`origin_shift` changes the `lift` field of its returned record from `0` to
`1`. The test binds the owner's value to `p` and passes it to a closure whose
parameter is also named `p`: `(|p: Point| p.lift)(p)`. The closure reads the
owner's `lift`, so the assertion fails for the old version.

## When

`cargo xtask fixtures field_construction_struct_update_closure_reads_owner_control` runs the public diff analyzer.

## Then

The `field_construction` and `return_value` findings stay `exposed`: the
closure's parameter is not the test's `p`, but its argument is.

```expected-classes
probe:src_lib.rs:field_construction:95f32f27 -> exposed
probe:src_lib.rs:return_value:81022a5f -> exposed
```

## Must Not

- Withdraw credit from an owner value passed to a closure.
- Use mutation-runtime outcome vocabulary.
