# Fixture: rust_closure_adaptor_tail_boundary_on_boundary_control

Spec: RIPR-SPEC-0108

Owner: analysis-fixtures

Issue: #17961

## Given

`n_big` changes `**x > 18` to `**x >= 18` inside the `filter` closure of
its tail. The test calls it with `&[18, 7]` and pins the count to `1`,
so the boundary element `18` is counted only by the new version.

## When

`cargo xtask fixtures rust_closure_adaptor_tail_boundary_on_boundary_control` runs the public diff analyzer.

## Then

Both findings read `exposed`. The `return_value` finding keeps `exposed`
because the pinned call feeds the closure an element on the boundary.

```expected-classes
probe:src_lib.rs:predicate:8b523f65 -> exposed
probe:src_lib.rs:return_value:3925703a -> exposed
```

## Must Not

- Lose the boundary element that the pinned call feeds the closure.
- Use mutation-runtime outcome vocabulary.
