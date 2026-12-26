# Fixture: rust_predicate_async_wrapper_masked_spawn_is_ok

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #20329

## Given

A predicate that is an async owner's returned tail changes from `qty > 10` to
`qty >= 10`. The one test spawns the owner at the boundary input and compares
`.is_ok()` of the awaited join handle, which is `true` for either version.

## When

`cargo xtask fixtures rust_predicate_async_wrapper_masked_spawn_is_ok` runs the public diff analyzer.

## Then

The predicate finding reads `weakly_exposed`: the awaited join handle is a
`Result` around the task's output, and `.is_ok()` reads only its shape
(#20329).

```expected-classes
probe:src_lib.rs:predicate:63b83c61 -> weakly_exposed
probe:src_lib.rs:return_value:23a22a72 -> weakly_exposed
```

## Must Not

- Read `exposed` or a strong oracle from an exact assertion that reads only
  whether a spawned task joined.
- Claim a runtime mutation outcome; this is static evidence only.
