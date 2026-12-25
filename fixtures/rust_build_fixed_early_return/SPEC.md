# Fixture: rust_build_fixed_early_return

Spec: RIPR-SPEC-0164

Issue: #21481

## Given

`bulk(qty)` returns `qty == 10` from `if cfg!(debug_assertions) { .. }` before
it compares `qty`. The edit turns `qty > 10` into `qty >= 10`. The test asserts
`bulk(10)` and `!bulk(9)`, both sides of the new boundary.

Executed separately with `cargo test` (not a claim of this analysis): the
test passes on the tree before the edit and on the tree after it, because a
test build has debug assertions on.

## When

Run `cargo xtask fixtures rust_build_fixed_early_return`.

## Then

The build takes the earlier return for every call, so neither call is a boundary
row for the changed comparison, and the predicate finding reads
`infection_unknown`.

```expected-classes
probe:src_lib.rs:predicate:9aed355e -> infection_unknown
probe:src_lib.rs:return_value:0fbf6368 -> infection_unknown
```

## Must Not

- Read `exposed` from a call the build sends away before the changed comparison.
