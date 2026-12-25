# Fixture: rust_build_fixed_guard_passed

Spec: RIPR-SPEC-0164

Issue: #21481

## Given

`bulk(qty)` returns `qty == 10` from `if cfg!(not(debug_assertions)) { .. }` before
it compares `qty`. The edit turns `qty > 10` into `qty >= 10`. The test asserts
`bulk(10)` and `!bulk(9)`, both sides of the new boundary.

Executed separately with `cargo test` (not a claim of this analysis): the
test fails on the tree before the edit and passes on the tree after it.

## When

Run `cargo xtask fixtures rust_build_fixed_guard_passed`.

## Then

A test build never takes the earlier return, so the calls reach the changed
comparison and the predicate finding reads `exposed`.

```expected-classes
probe:src_lib.rs:predicate:9aed355e -> exposed
probe:src_lib.rs:return_value:0fbf6368 -> weakly_exposed
```

## Must Not

- Withhold credit for an early return a test build cannot take.
