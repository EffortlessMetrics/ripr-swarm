# Fixture: rust_predicate_async_wrapper_observed_spawn_unwrap

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #20329

## Given

A predicate that is an async owner's returned tail changes from `qty > 10` to
`qty >= 10`. The one test spawns the owner at the boundary input, unwraps the
awaited join handle and compares the output with `true`, which only the new
version returns.

## When

`cargo xtask fixtures rust_predicate_async_wrapper_observed_spawn_unwrap` runs the public diff analyzer.

## Then

The predicate finding reads `exposed`: `.unwrap()` takes the task's output
out of the join result, so the compared value is the owner's value (#20329
control).

On the composed history-sync tree the imported #12010 identity gate has no
route for an owner call read through `tokio::spawn(..).await.unwrap()`, so the
`predicate` finding reads `weakly_exposed`. That under-credit is tracked on
#17712; restore `exposed` when it lands.

```expected-classes
probe:src_lib.rs:predicate:63b83c61 -> weakly_exposed
probe:src_lib.rs:return_value:23a22a72 -> weakly_exposed
```

## Must Not

- Withhold `exposed` from an assertion that unwraps the join result and
  compares the task's output.
- Claim a runtime mutation outcome; this is static evidence only.
