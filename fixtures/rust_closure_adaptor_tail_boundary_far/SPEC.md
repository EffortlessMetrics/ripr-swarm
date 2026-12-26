# Fixture: rust_closure_adaptor_tail_boundary_far

Spec: RIPR-SPEC-0108

Owner: analysis-fixtures

Issue: #17961

## Given

`n_big` changes `**x > 18` to `**x >= 18` inside the `filter` closure of
its tail. The test calls it with `&[40, 7]` and pins the count to `1`.
No element is `18`, so the test passes for either version.

## When

`cargo xtask fixtures rust_closure_adaptor_tail_boundary_far` runs the public diff analyzer.

## Then

The `return_value` finding for the whole tail reads `weakly_exposed`, as
the `predicate` finding for the closure comparison already does. An exact
pin on the owner's return does not discriminate the closure comparison
when no element of the pinned call reaches the boundary.

```expected-classes
probe:src_lib.rs:predicate:8b523f65 -> weakly_exposed
probe:src_lib.rs:return_value:3925703a -> weakly_exposed
```

## Must Not

- Credit the exact count pin as discriminating the closure comparison
  when no pinned element is `18`.
- Promote the finding to `exposed`, offer a repair card for it, or read
  it as `no_static_path`.
- Use mutation-runtime outcome vocabulary.
